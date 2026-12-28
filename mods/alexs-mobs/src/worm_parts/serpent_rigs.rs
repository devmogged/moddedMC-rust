//! Presentation for the existing linked serpent entities.
use super::{ANACONDA, BONE, Part, VOID};
use crate::{anaconda_digestion, pack5};
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    mobs::{self, MobPart},
};
use serde::{Deserialize, Serialize};

const COAT: &str = "alexsmobs:anaconda_coat";
const MOTION: &str = "alexsmobs:serpent_motion";

#[derive(Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Motion {
    stride: f32,
    amount: f32,
    roll: f32,
    previous_roll: f32,
    progress: u8,
}

impl Motion {
    fn read(mob: Entity<'_>) -> Self {
        mob.opaque_data(MOTION)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(self, mob: Entity<'_>, before: Self) {
        if self != before
            && let Ok(bytes) = serde_json::to_vec(&self)
        {
            mob.set_opaque_data(MOTION, &bytes);
        }
    }

    fn walk(&mut self, mob: Entity<'_>) {
        let Some(view) = mob.view() else {
            return;
        };
        let previous = mob.previous_position().unwrap_or(view.position);
        let distance = (view.position[0] - previous[0]).hypot(view.position[2] - previous[2]);
        let speed = (distance as f32 * 4.).min(1.);
        self.amount += (speed - self.amount) * 0.4;
        if self.amount < 0.0001 {
            self.amount = 0.;
        }
        self.stride += self.amount;
    }

    fn approach(&mut self, active: bool) -> f32 {
        self.progress = if active {
            self.progress.saturating_add(1).min(5)
        } else {
            self.progress.saturating_sub(1)
        };
        f32::from(self.progress) * 0.2
    }
}

#[derive(Serialize, Deserialize)]
struct Coat {
    yellow: bool,
}

fn store_coat(mob: Entity<'_>, yellow: bool) {
    if let Ok(bytes) = fastnbt::to_bytes(&Coat { yellow }) {
        mob.set_data(COAT, &bytes);
    }
}

fn yellow(mob: Entity<'_>) -> bool {
    if let Some(saved) = mob
        .data(COAT)
        .and_then(|bytes| fastnbt::from_bytes::<Coat>(&bytes).ok())
    {
        return saved.yellow;
    }
    let value = crate::random(2) != 0;
    store_coat(mob, value);
    value
}

pub(crate) fn inherit(parent: Entity<'_>, baby: Entity<'_>) {
    store_coat(baby, yellow(parent));
}

fn coat_key(yellow: bool, shedding: bool) -> &'static str {
    match (yellow, shedding) {
        (false, false) => "green",
        (false, true) => "shedding",
        (true, false) => "yellow",
        (true, true) => "yellow_shedding",
    }
}

fn anaconda_role(index: usize) -> (&'static str, &'static str, &'static str) {
    // AnacondaPartIndex.sizeAt receives one plus the zero-based body index.
    match index {
        0 | 4 | 5 => ("neck", "neck_anchor", "neck_part"),
        6 => ("tail", "tail_anchor", "tail_part"),
        _ => ("body", "body_anchor", "body_part"),
    }
}

fn void_key(tail: bool, health: f32) -> &'static str {
    match (tail, health <= 5.) {
        (false, false) => "body",
        (false, true) => "body_hurt",
        (true, false) => "tail",
        (true, true) => "tail_hurt",
    }
}

fn publish(world: World<'_>, mob: Entity<'_>, pose: &str, variant: &str, parts: &[MobPart<'_>]) {
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(world, mob, pose, variant);
        presentation.set_parts(world, mob, parts);
    }
}

fn age(mob: Entity<'_>) -> f32 {
    mob.age().unwrap_or_default() as f32
}

fn wave(clock: f32, speed: f32, phase: f32, amplitude: f32) -> f32 {
    ((clock * speed - phase).sin() - 1.) * amplitude
}

fn bone_bob(motion: Motion, ticks: f32, index: Option<(usize, bool)>) -> f32 {
    let (phase, idle_speed, idle_degree) = match index {
        None => (0., 0.1, 0.2),
        Some((i, true)) => (i as f32 + 1., 0.2, 0.7),
        Some((i, false)) => ((i as f32 + 1.) * std::f32::consts::FRAC_PI_2, 0.2, 0.7),
    };
    wave(motion.stride, 0.35, phase, 3. * motion.amount)
        + wave(ticks, idle_speed, phase, idle_degree)
}

pub(crate) fn bone_head(world: World<'_>, mob: Entity<'_>) {
    let Some(view) = mob.view() else {
        return;
    };
    let before = Motion::read(mob);
    let mut motion = before;
    motion.walk(mob);
    let mut head = MobPart::new("head");
    head.rotation[0] = view.pitch.to_radians();
    head.translation[1] = bone_bob(motion, age(mob), None);
    publish(world, mob, "head", "", &[head]);
    motion.save(mob, before);
}

fn next_roll(roll: f32, turn: f32) -> f32 {
    if turn > 0.05 {
        roll + 15.
    } else if turn < -0.05 {
        roll - 15.
    } else if roll > 0. {
        (roll - 20.).max(0.)
    } else {
        (roll + 20.).min(0.)
    }
}

pub(crate) fn void_head(world: World<'_>, mob: Entity<'_>, jaw: bool, portal: bool) {
    let Some(view) = mob.view() else {
        return;
    };
    let before = Motion::read(mob);
    let mut motion = before;
    motion.walk(mob);
    motion.previous_roll = before.roll;
    let turn = mob.previous_yaw().unwrap_or(view.yaw) - view.yaw;
    motion.roll = next_roll(before.roll, turn);
    let opening = motion.approach(jaw);
    let mut root = MobPart::new("root");
    root.visible = !portal;
    root.rotation[0] = view.pitch.to_radians();
    root.translation[1] = -3. - (view.pitch * -0.125).clamp(-10., 10.) * 0.3;
    root.translation[2] = -15. + motion.amount * 10.;
    let mut neck = MobPart::new("neck");
    neck.rotation[2] = motion.roll.to_radians() * 0.5;
    let mut top = MobPart::new("topjaw");
    let mut bottom = MobPart::new("bottomjaw");
    top.rotation[0] = -60_f32.to_radians() * opening;
    bottom.rotation[0] = 60_f32.to_radians() * opening;
    top.translation = [0., -2. * opening, -5. * opening];
    bottom.translation = [0., 2. * opening, -5. * opening];
    let pose = if portal {
        "portal"
    } else if opening > 0. {
        "jaw"
    } else {
        "head"
    };
    publish(world, mob, pose, "", &[root, neck, top, bottom]);
    motion.save(mob, before);
}

pub(crate) fn anaconda_head(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(view)) = (mobs::require(), mob.view()) else {
        return;
    };
    let before = Motion::read(mob);
    let mut motion = before;
    motion.walk(mob);
    let progress = motion.approach(pack5::strangling(m, mob));
    let mut root = MobPart::new("root");
    if m.age(mob).is_some_and(|a| a < 0) {
        root.scale = [0.75; 3];
        root.translation[1] = 0.75;
    }
    let mut head = MobPart::new("part");
    head.rotation[1] = (view.head_yaw - view.body_yaw).to_radians();
    head.rotation[0] = view.pitch.min(0.).to_radians() + 10_f32.to_radians() * progress;
    head.translation[0] = motion.stride.sin() * 2. * motion.amount;
    head.translation[1] = 4. * progress;
    let mut jaw = MobPart::new("jaw");
    jaw.rotation[0] = 160_f32.to_radians() * progress;
    jaw.translation[2] = progress;
    let walk = (age(mob) * 0.7 + 1.).cos();
    head.rotation[0] += (walk * 0.2 + 0.05) * progress;
    jaw.rotation[0] -= (walk * 0.4 - 0.05) * progress;
    let variant = coat_key(yellow(mob), anaconda_digestion::shedding(mob));
    publish(
        world,
        mob,
        if progress > 0. { "strangle" } else { "head" },
        variant,
        &[root, head, jaw],
    );
    motion.save(mob, before);
}

fn snake_part(world: World<'_>, mob: Entity<'_>, part: &Part) {
    let (Ok(m), Ok(es), Some(view)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    let Some((coat, baby, swell)) = m.by_uuid(world, &part.head).and_then(|id| {
        es.with_entity(world, id, |head| {
            if m.kind(head) != Some(pack5::ANACONDA) {
                return None;
            }
            let (shedding, swell) = anaconda_digestion::appearance(head, part.index);
            Some((
                coat_key(yellow(head), shedding),
                m.age(head).is_some_and(|a| a < 0),
                swell,
            ))
        })
        .flatten()
    }) else {
        return;
    };
    let (role, anchor_name, part_name) = anaconda_role(part.index);
    let mut anchor = MobPart::new(anchor_name);
    anchor.rotation[0] = view.pitch.to_radians();
    if baby {
        anchor.scale = [0.5; 3];
    }
    let mut section = MobPart::new(part_name);
    let thickness = if part.index.is_multiple_of(2) {
        1.01
    } else {
        1.
    };
    section.scale = [
        thickness + swell * 0.15,
        thickness + swell * 0.15,
        thickness,
    ];
    publish(world, mob, role, coat, &[anchor, section]);
}

fn bone_part(world: World<'_>, mob: Entity<'_>, part: &Part) {
    let Some(view) = mob.view() else {
        return;
    };
    let before = Motion::read(mob);
    let mut motion = before;
    motion.walk(mob);
    let (role, anchor_name, joint_name, atlas) = if part.tail {
        ("tail", "tail_anchor", "tail_tail", 2.)
    } else {
        ("body", "body_anchor", "body_middle_section", 1.)
    };
    let mut anchor = MobPart::new(anchor_name);
    anchor.scale = [1. / atlas; 3];
    let mut joint = MobPart::new(joint_name);
    joint.rotation[0] = view.pitch.to_radians();
    joint.rotation[1] = (view.head_yaw - view.body_yaw).to_radians();
    joint.translation[1] = atlas * bone_bob(motion, age(mob), Some((part.index, part.tail)));
    publish(world, mob, role, role, &[anchor, joint]);
    motion.save(mob, before);
}

fn void_part(world: World<'_>, mob: Entity<'_>, part: &Part) {
    let (Ok(m), Ok(es), Some(view)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    let before = Motion::read(mob);
    let mut motion = before;
    motion.previous_roll = before.roll;
    motion.roll = m
        .by_uuid(world, &part.parent)
        .and_then(|id| es.with_entity(world, id, |parent| Motion::read(parent).previous_roll))
        .unwrap_or(before.roll);
    let (role, anchor_name, joint_name, atlas) = if part.tail {
        ("tail", "tail_anchor", "tail_body", 1.)
    } else {
        ("body", "body_anchor", "body_body", 2.)
    };
    let mut anchor = MobPart::new(anchor_name);
    // The existing hitbox uses scale + 0.5. Undo the carrier's attribute
    // before applying the model scale and the common-atlas conversion.
    let carrier = mobs::require_lifecycle()
        .ok()
        .and_then(|lifecycle| lifecycle.attribute_base(mob, "minecraft:scale"))
        .unwrap_or(1.)
        .max(0.0625) as f32;
    anchor.scale = [(part.scale as f32 / carrier / atlas).clamp(0., 16.); 3];
    anchor.visible = part.emergence_ticks <= 1
        && !part
            .portal
            .is_some_and(|portal| (2..=11).contains(&portal.ticks));
    if !part.tail {
        anchor.rotation[0] = view.pitch.to_radians();
    }
    let mut joint = MobPart::new(joint_name);
    joint.rotation[2] = motion.roll.to_radians() * 0.5;
    let health = m.health(mob).map_or(30., |(health, _)| health);
    publish(
        world,
        mob,
        role,
        void_key(part.tail, health),
        &[anchor, joint],
    );
    motion.save(mob, before);
}

pub(super) fn publish_part(world: World<'_>, mob: Entity<'_>, kind: &str, part: &Part) {
    match kind {
        BONE => bone_part(world, mob, part),
        VOID => void_part(world, mob, part),
        ANACONDA => snake_part(world, mob, part),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_anaconda_sections_and_coats() {
        assert_eq!(
            std::array::from_fn::<_, 7, _>(|i| anaconda_role(i).0),
            ["neck", "body", "body", "body", "neck", "neck", "tail"]
        );
        assert_eq!(coat_key(false, false), "green");
        assert_eq!(coat_key(true, false), "yellow");
        assert_eq!(coat_key(false, true), "shedding");
        assert_eq!(coat_key(true, true), "yellow_shedding");
    }

    #[test]
    fn release_void_worm_threshold_and_roll() {
        assert_eq!(void_key(false, 5.), "body_hurt");
        assert_eq!(void_key(true, 5.), "tail_hurt");
        assert_eq!(void_key(true, 5.01), "tail");
        assert_eq!(next_roll(0., 0.1), 15.);
        assert_eq!(next_roll(15., 0.), 0.);
        assert_eq!(next_roll(-30., 0.), -10.);
    }

    #[test]
    fn jaw_progress_and_segment_phases() {
        let mut motion = Motion::default();
        for _ in 0..8 {
            motion.approach(true);
        }
        assert_eq!(motion.progress, 5);
        for _ in 0..8 {
            motion.approach(false);
        }
        assert_eq!(motion.progress, 0);
        assert!((bone_bob(motion, 0., Some((0, false))) + 1.4).abs() < 0.0001);
        assert!((bone_bob(motion, 0., Some((1, false))) + 0.7).abs() < 0.0001);
    }
}
