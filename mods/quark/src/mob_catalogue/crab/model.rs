//! CrabModel and its dynamic jukebox listener. The mesh carries the 90 degree
//! turn. Bone rotations sent to the companion are relative to the bind pose.
use std::{
    collections::BTreeMap,
    f32::consts::{FRAC_PI_4, PI},
    sync::{Mutex, MutexGuard, PoisonError},
};

use moddedmc_api::{
    Pos,
    content::World,
    effects::{ParticleOption, SOUND_BLOCKS},
    entities::Entity,
    mobs::{self, AttributeOperation, MobPart},
};

use super::{CONTENT, HOST, Host, SCALE};
use crate::distance_squared;

const JUKEBOX_RADIUS: f64 = 10.;
const STEP: &str = "minecraft:step_height";
const MODIFIER: &str = "quark:step_height";
const LEFT: [&str; 4] = ["leftLeg1", "leftLeg2", "leftLeg3", "leftLeg4"];
const RIGHT: [&str; 4] = ["rightLeg1", "rightLeg2", "rightLeg3", "rightLeg4"];

struct Motion {
    dimension: &'static str,
    last: [f64; 2],
    speed: f32,
    swing: f32,
    cursor: u64,
    jukebox: Option<Pos>,
    in_water: Option<bool>,
    baby: Option<bool>,
    size: f64,
}

static MOTION: Mutex<BTreeMap<i32, Motion>> = Mutex::new(BTreeMap::new());

fn motions() -> MutexGuard<'static, BTreeMap<i32, Motion>> {
    MOTION.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(in crate::mob_catalogue) fn forget(id: i32) {
    motions().remove(&id);
}

pub(in crate::mob_catalogue) fn clean_up(world: World<'_>) {
    let (Some(host), Some(dimension)) = (HOST.get(), world.dimension_id()) else {
        return;
    };
    let ids: Vec<_> = motions()
        .iter()
        .filter_map(|(&id, motion)| (motion.dimension == dimension).then_some(id))
        .collect();
    for id in ids {
        if host.entities.with_entity(world, id, |_| ()).is_none() {
            forget(id);
        }
    }
}

pub(super) fn raving(id: i32) -> bool {
    motions().get(&id).is_some_and(|m| m.jukebox.is_some())
}

fn block([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}

fn sand(host: &Host, world: World<'_>, at: [f64; 3]) {
    let mut pos = block(at);
    pos.y -= 1;
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return;
    }
    let Some(desc) = CONTENT.get().and_then(|c| c.describe_state(state[0])) else {
        return;
    };
    if host.tags.contains(
        "block",
        "minecraft:sand",
        desc.split('[').next().unwrap_or_default(),
    ) {
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        host.effects
            .play_block_break_sound(world, center, state[0], SOUND_BLOCKS, 1., 0.8);
        host.effects.particles_with_options(
            world,
            "minecraft:block",
            at,
            [0.3, 0.1, 0.3],
            0.1,
            64,
            ParticleOption::Block(state[0]),
            None,
        );
    }
}

impl Motion {
    fn party(&mut self, host: &Host, world: World<'_>, mob: Entity<'_>, age: i32, at: [f64; 3]) {
        if let Some((next, events)) =
            host.entities
                .game_events(world, mob, JUKEBOX_RADIUS, self.cursor)
        {
            self.cursor = next;
            for event in events {
                let pos = block(event.position);
                match event.kind.trim_start_matches("minecraft:") {
                    "jukebox_play" if self.jukebox.is_none() => self.jukebox = Some(pos),
                    "jukebox_stop_play" if self.jukebox == Some(pos) => self.jukebox = None,
                    _ => {}
                }
            }
        }
        if let Some(pos) = self.jukebox {
            if age % 10 == 0 {
                sand(host, world, at);
            }
            if age % 20 == 0 {
                let center = [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 0.5,
                    f64::from(pos.z) + 0.5,
                ];
                if distance_squared(center, at) >= JUKEBOX_RADIUS * JUKEBOX_RADIUS
                    || world.playing_jukebox_nearby(pos, 0) != Some(true)
                {
                    self.jukebox = None;
                }
            }
        }
    }

    fn dimensions(&mut self, host: &Host, mob: Entity<'_>) {
        let water = mob.water_contact().is_some_and(|(wet, _, _)| wet);
        if self.in_water != Some(water)
            && let Ok(modifiers) = mobs::require_attribute_modifiers()
        {
            modifiers.remove(mob, STEP, MODIFIER);
            let base = mob.attribute_value(STEP).unwrap_or_default();
            let step = (base + if water { 1. } else { 0.6 }).max(0.);
            modifiers.set(
                mob,
                STEP,
                MODIFIER,
                step,
                AttributeOperation::AddValue,
                true,
            );
            self.in_water = Some(water);
        }
        let baby = host.mobs.age(mob).is_some_and(|ticks| ticks < 0);
        let size = mob.attribute_value(SCALE).unwrap_or(1.);
        if self.baby != Some(baby) || size != self.size {
            // A frog has no native juvenile dimensions. Attribute scale is applied by the engine.
            let factor = if baby { 0.5 } else { 1. };
            mob.set_mob_dimensions([0.9 * factor, 0.5 * factor, 0.425 * factor]);
            self.baby = Some(baby);
            self.size = size;
            if size >= 2. {
                host.mobs.set_dismount_offsets(
                    mob,
                    &[
                        [size, 0., 0.],
                        [-size, 0., 0.],
                        [size, 0., -size],
                        [-size, 0., -size],
                        [size, 0., size],
                        [-size, 0., size],
                        [0., 0., -size],
                        [0., 0., size],
                    ],
                );
            }
        }
    }
}

pub(super) fn animate(host: &Host, world: World<'_>, mob: Entity<'_>, color: &str) {
    let (Some(view), Some(dimension), Some(age)) = (mob.view(), world.dimension_id(), mob.age())
    else {
        return;
    };
    let [x, _, z] = view.position;
    let mut motion = motions().remove(&mob.id()).unwrap_or(Motion {
        dimension,
        last: [x, z],
        speed: 0.,
        swing: 0.,
        cursor: 0,
        jukebox: None,
        in_water: None,
        baby: None,
        size: 0.,
    });
    motion.dimensions(host, mob);
    let was_raving = motion.jukebox.is_some();
    motion.party(host, world, mob, age, view.position);
    if motion.jukebox.is_some() != was_raving {
        host.parts
            .set(world, mob, if was_raving { "" } else { "raving" }, color);
    }
    let distance = (x - motion.last[0]).hypot(z - motion.last[1]) as f32;
    motion.speed += ((distance * 4.).min(1.) - motion.speed) * 0.4;
    motion.swing = (motion.swing + motion.speed * 0.6662) % (2. * PI);
    motion.last = [x, z];
    let mut group = MobPart::new("group");
    let young = if motion.baby == Some(true) { 0.5 } else { 1. };
    group.scale = [young; 3];
    group.translation[1] = 24. * (1. - young);
    let dance = motion.jukebox.map(|_| {
        let t = age as f32 * (20. / 31.25);
        let sin = t.sin() * 0.5 + 0.5;
        group.translation[2] = -((sin - 0.5) * -0.1 - 0.025) * 16. * young;
        group.translation[1] += (t / 2.).sin() * 0.2 * 16. * young;
        sin
    });
    let claw = |name| {
        let mut part = MobPart::new(name);
        part.rotation[0] = dance.map_or(0., |sin| sin * 0.5 - 1.2);
        part
    };
    let leg = |i: usize, side: f32| {
        let mut part = MobPart::new(if side > 0. { LEFT[i] } else { RIGHT[i] });
        let angle = dance.map_or_else(
            || {
                let base = if i == 0 || i == 3 {
                    0.2618
                } else {
                    2. * 0.2618
                };
                let swing = if i.is_multiple_of(2) {
                    motion.swing.cos()
                } else {
                    -motion.swing.cos()
                };
                base + (1. - swing) * 0.7 * motion.speed
            },
            |sin| sin * 0.8 + 0.6,
        );
        part.rotation[2] = side * (angle - FRAC_PI_4);
        part
    };
    host.parts.set_parts(
        world,
        mob,
        &[
            group,
            claw("leftClaw"),
            claw("rightClaw"),
            leg(0, 1.),
            leg(1, 1.),
            leg(2, 1.),
            leg(3, 1.),
            leg(0, -1.),
            leg(1, -1.),
            leg(2, -1.),
            leg(3, -1.),
        ],
    );
    motions().insert(mob.id(), motion);
}
