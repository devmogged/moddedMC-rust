//! Pose deltas against the pivots in FoxhoundModel and ShibaModel.
use std::{
    collections::BTreeMap,
    f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_3, FRAC_PI_4, FRAC_PI_8, PI},
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable,
    abi::ItemDisplay,
    content::{Difficulty, World},
    entities::{Entity, EntityView},
    mobs::MobPart,
    stacks,
};

use super::{Host, SOUND_NEUTRAL, State, block};
use crate::{CONTENT, item_id};

#[derive(Default)]
struct Visual {
    last: Option<[f64; 2]>,
    speed: f32,
    swing: f32,
    display: Option<i32>,
    variant: &'static str,
    pose: &'static str,
}

static MOTION: Mutex<BTreeMap<(usize, i32), Visual>> = Mutex::new(BTreeMap::new());

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    stacks::require_displays()?;
    Ok(())
}

pub(super) fn remove(world: World<'_>, id: i32) {
    let visual = MOTION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), id));
    if let Some(display) = visual.and_then(|v| v.display)
        && let Ok(displays) = stacks::require_displays()
    {
        displays.remove(world, display);
    }
}

fn shiba(uuid: [u8; 16], name: &str) -> &'static str {
    let name = name.trim();
    if name.eq_ignore_ascii_case("doge") {
        return "doge";
    }
    if name.eq_ignore_ascii_case("rad shiba") {
        return "rad";
    }
    let least = i64::from_be_bytes(std::array::from_fn(|i| uuid[8 + i])).unsigned_abs();
    if least.is_multiple_of(200) {
        return "rare";
    }
    ["normal0", "normal1", "normal2"][(least % 3) as usize]
}

fn foxhound(uuid: [u8; 16], blue: bool, resting: bool, angry: bool) -> &'static str {
    let textures = if blue {
        ["blue_idle", "blue_hostile", "blue_sleeping"]
    } else if uuid[7] == 0 {
        ["black_idle", "black_hostile", "black_sleeping"]
    } else {
        ["red_idle", "red_hostile", "red_sleeping"]
    };
    textures[if resting { 2 } else { usize::from(angry) }]
}

fn angry(host: &Host, world: World<'_>, mob: Entity<'_>) -> bool {
    (host.mobs.pet_owner(mob).is_none() && world.difficulty() != Some(Difficulty::Peaceful))
        || host.mobs.native_angry(mob) == Some(true)
}

fn appearance(
    host: &Host,
    world: World<'_>,
    mob: Entity<'_>,
    state: &State,
    fox: bool,
) -> (&'static str, &'static str) {
    let uuid = host.mobs.uuid(mob).unwrap_or_default();
    let pose = if state.resting {
        "sleeping"
    } else if state.sitting {
        "sitting"
    } else {
        ""
    };
    let variant = if fox {
        foxhound(uuid, state.is_blue, state.resting, angry(host, world, mob))
    } else {
        shiba(uuid, mob.display_name().as_deref().unwrap_or_default())
    };
    (pose, variant)
}

pub(super) fn show(host: &Host, world: World<'_>, mob: Entity<'_>, state: &State, fox: bool) {
    let (pose, variant) = appearance(host, world, mob, state, fox);
    host.parts.set(world, mob, pose, variant);
    host.presentation.set_mob_overlay(
        world,
        mob,
        if host.mobs.pet_owner(mob).is_some() {
            "collar"
        } else {
            ""
        },
    );
}

pub(super) fn ambient(host: &Host, world: World<'_>, mob: Entity<'_>, state: &State, fox: bool) {
    if state.resting {
        return;
    }
    let (Some(v), Some((hp, max))) = (mob.view(), host.mobs.health(mob)) else {
        return;
    };
    let sound = if fox && angry(host, world, mob) {
        "quark:entity.foxhound.growl"
    } else if mob.world_random_int(3) == Some(0) {
        if fox {
            if host.mobs.pet_owner(mob).is_some() && hp < 10. {
                "quark:entity.foxhound.whine"
            } else {
                "quark:entity.foxhound.pant"
            }
        } else if hp < max * 0.5 {
            "quark:entity.shiba.whine"
        } else {
            "quark:entity.shiba.pant"
        }
    } else if fox {
        "quark:entity.foxhound.ambient"
    } else {
        "quark:entity.shiba.ambient"
    };
    let pitch = if host.mobs.age(mob).is_some_and(|age| age < 0) {
        1.5
    } else {
        1.
    };
    let rand = || world.random_float().unwrap_or_default();
    host.effects.play_sound(
        world,
        v.position,
        sound,
        SOUND_NEUTRAL,
        0.4,
        pitch + (rand() - rand()) * 0.2,
    );
}

fn flames(host: &Host, world: World<'_>, state: &State, [x, y, z]: [f64; 3], young: bool) {
    if world.random_int(2) != Some(0) {
        return;
    }
    let size = if young { 0.4 } else { 0.8 };
    let rand = || world.random_double().unwrap_or(0.5);
    let point = || {
        [
            x + (rand() - 0.5) * size,
            y + rand() * size,
            z + (rand() - 0.5) * size,
        ]
    };
    let particle = if state.resting {
        "minecraft:smoke"
    } else if state.is_blue {
        "minecraft:soul_fire_flame"
    } else {
        "minecraft:flame"
    };
    host.effects
        .particles(world, particle, point(), [0.; 3], 0., 1);
    if state.potato_timer > 0 && rand() < 0.1 {
        host.effects
            .particles(world, "minecraft:large_smoke", point(), [0.; 3], 0., 1);
        host.effects.play_sound(
            world,
            [x, y, z],
            "quark:entity.foxhound.crackle",
            SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
}

pub(super) fn animate(
    host: &Host,
    world: World<'_>,
    mob: Entity<'_>,
    state: &State,
    fox: bool,
    view: EntityView,
) {
    let key = (world.id(), mob.id());
    let mut visual = MOTION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&key)
        .unwrap_or_default();
    let [x, _, z] = view.position;
    let [old_x, old_z] = visual.last.replace([x, z]).unwrap_or([x, z]);
    let distance = (x - old_x).hypot(z - old_z) as f32;
    visual.speed += ((distance * 4.).min(1.) - visual.speed) * 0.4;
    visual.swing = (visual.swing + visual.speed * 0.6662) % (2. * PI);
    let (pose, variant) = appearance(host, world, mob, state, fox);
    if (pose, variant) != (visual.pose, visual.variant) {
        host.parts.set(world, mob, pose, variant);
        visual.pose = pose;
        visual.variant = variant;
    }
    let age = mob.age().unwrap_or_default() as f32;
    let young = host.mobs.age(mob).is_some_and(|a| a < 0);
    let yaw = (view.head_yaw - view.body_yaw).to_radians();
    let step = visual.swing.cos() * visual.speed;
    if fox {
        flames(host, world, state, view.position, young);
        let parts = fox_pose(
            state,
            young,
            age,
            yaw,
            view.pitch.to_radians(),
            step,
            variant.ends_with("_hostile"),
        );
        host.parts.set_parts(world, mob, &parts);
    } else {
        let mut floor = view.position;
        floor[1] -= 0.2;
        let bed = world
            .block_state(block(floor))
            .and_then(|id| CONTENT.get()?.describe_state(id))
            .is_some_and(|name| {
                host.tags.contains(
                    "block",
                    "minecraft:beds",
                    name.split('[').next().unwrap_or_default(),
                )
            });
        let parts = shiba_pose(state, young, bed, age, yaw, step);
        host.parts.set_parts(world, mob, &parts);
        visual.mouth(host, world, state, view);
    }
    MOTION
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, visual);
}

impl Visual {
    fn mouth(&mut self, host: &Host, world: World<'_>, state: &State, view: EntityView) {
        let Ok(displays) = stacks::require_displays() else {
            return;
        };
        let Some(stack) = state.mouth() else {
            if let Some(id) = self.display.take() {
                displays.remove(world, id);
            }
            return;
        };
        let item = item_id(&stack).unwrap_or_default();
        let sword = host.tags.contains("item", "minecraft:swords", &item);
        let trident = item == "minecraft:trident";
        let [x, y, z] = view.position;
        let side = if sword {
            0.3
        } else if trident {
            1.
        } else {
            0.
        };
        let height = if trident { 0.6 } else { 0.15 };
        let depth = if trident { 0.7 } else { 0.5 };
        let (body_s, body_c) = (-view.body_yaw.to_radians()).sin_cos();
        let (s, c) = (-view.head_yaw.to_radians()).sin_cos();
        let (sy, cy) =
            ((if trident { 85. } else { 45. } - view.head_yaw).to_radians() * 0.5).sin_cos();
        let pose = ItemDisplay {
            position: [
                x + f64::from(body_s * 5. / 16. + s * depth - c * side),
                y + 9. / 16. + height,
                z + f64::from(body_c * 5. / 16. + c * depth + s * side),
            ],
            rotation: [cy, sy, -sy, cy].map(|v| v * FRAC_1_SQRT_2),
            scale: if sword || trident { 0.75 } else { 0.5 },
            context: 0,
            interpolation: 1,
        };
        if !self
            .display
            .is_some_and(|id| displays.update(world, id, &pose))
        {
            self.display = displays.spawn_item(world, &stack, &pose);
        }
    }
}

fn child(part: &mut MobPart<'_>, pivot: [f32; 3]) {
    part.scale = [0.5; 3];
    for (i, p) in pivot.iter().enumerate() {
        part.translation[i] = (part.translation[i] - p) * 0.5;
    }
    part.translation[1] += 12.;
}

fn fox_pose(
    state: &State,
    young: bool,
    age: f32,
    yaw: f32,
    pitch: f32,
    step: f32,
    angry: bool,
) -> [MobPart<'static>; 7] {
    let [mut head, mut body, mut tail, mut rf, mut lf, mut rb, mut lb] = [
        "head",
        "body",
        "tail",
        "rightFrontLeg",
        "leftFrontLeg",
        "rightBackLeg",
        "leftBackLeg",
    ]
    .map(MobPart::new);
    let tail_base = -5. * PI / 12.;
    head.rotation = [pitch, yaw, 0.];
    if state.resting {
        head.translation = [1., 6., 0.];
        head.rotation = [0., FRAC_PI_4 + (age / 30.).cos() / 20., -0.04363323];
        body.translation[1] = 3.;
        body.rotation[2] = FRAC_PI_2;
        tail.translation = [0., -1., -0.5];
        tail.rotation = [2.5497515 - tail_base, -0.22759093, 0.];
        rf.translation = [2., 6., 0.];
        lf.translation = [0., 9., -1.];
        rb.translation = [3., 10., 1.5];
        lb.translation = [0., 8., 0.5];
        rf.rotation = [0.21816616, 0.43633232, 5. * PI / 12.];
        lf.rotation[2] = 4. * PI / 9.;
        rb.rotation = [-FRAC_PI_3, -0.08726646, 1.4835298];
        lb.rotation = [-FRAC_PI_4, 0., 1.2217305];
    } else if state.sitting {
        head.translation = [0., -2.5, 2.];
        body.translation = [0., 6., -5.];
        body.rotation[0] = -FRAC_PI_4;
        tail.translation[2] = 0.5;
        tail.rotation[0] = -1.1 - tail_base;
        rf.translation[2] = -0.75;
        lf.translation[2] = -0.75;
        rb.translation = [0., 9., 0.5];
        lb.translation = [0., 9., 0.5];
        rb.rotation = [tail_base, FRAC_PI_8, 0.];
        lb.rotation = [tail_base, -FRAC_PI_8, 0.];
    } else {
        tail.rotation[0] = if angry { -0.65449846 - tail_base } else { step };
        rf.rotation[0] = step * 1.4;
        lf.rotation[0] = -step * 1.4;
        rb.rotation[0] = -step * 1.4;
        lb.rotation[0] = step * 1.4;
    }
    if young {
        head.translation[1] += 5.;
        head.translation[2] += 2.5;
        child(&mut body, [0., 17., 6.5]);
        child(&mut rf, [-2., 12., -3.5]);
        child(&mut lf, [2., 12., -3.5]);
        child(&mut rb, [-3., 12., 4.]);
        child(&mut lb, [3., 12., 4.]);
    }
    [head, body, tail, rf, lf, rb, lb]
}

fn shiba_pose(
    state: &State,
    young: bool,
    bed: bool,
    age: f32,
    yaw: f32,
    step: f32,
) -> [MobPart<'static>; 11] {
    let [
        mut main,
        mut head,
        mut torso,
        mut tail,
        mut tongue,
        mut le,
        mut re,
        mut rf,
        mut lf,
        mut rb,
        mut lb,
    ] = [
        "main",
        "head",
        "torso",
        "tail",
        "tongue",
        "lEar",
        "rEar",
        "rFrontLeg",
        "lFrontLeg",
        "rBackLeg",
        "lBackLeg",
    ]
    .map(MobPart::new);
    let cos = |rate: f32| (age * rate).cos();
    let sin = |rate: f32| (age * rate).sin();
    head.rotation = [cos(0.6) * 0.01, yaw, sin(0.06) * 0.06];
    tail.rotation = [cos(0.1) * 0.1, sin(0.15) * 0.12, cos(0.3) * 0.2];
    le.rotation[1] = cos(0.08) * 0.05 - 0.05;
    re.rotation[1] = sin(0.07) * 0.05 + 0.05;
    if state.sitting && bed {
        main.translation = [16., 18., 0.];
        main.rotation[2] = FRAC_PI_2;
        lb.rotation = [cos(0.2) * 0.1, 0., sin(0.18) * 0.12];
        rb.rotation = [sin(0.22) * 0.08, 0., cos(0.16) * 0.11];
        rf.rotation = [cos(0.19) * 0.1, 0., sin(0.21) * 0.12];
        lf.rotation = [sin(0.18) * 0.08, 0., cos(0.2) * 0.11];
    } else if state.sitting {
        torso.rotation[0] = 1. - FRAC_PI_2;
        rb.translation = [0., 4., -2.];
        lb.translation = rb.translation;
        rb.rotation = [-1., -0.5, 0.];
        lb.rotation = rb.rotation;
        rf.rotation = [-0.5, 0.5, 0.];
        lf.rotation = rf.rotation;
    } else {
        rf.rotation[0] = step * 1.4;
        lf.rotation[0] = -step * 1.4;
        rb.rotation[0] = -step * 1.4;
        lb.rotation[0] = step * 1.4;
    }
    if bed {
        main.translation[1] += 0.12 * 16.;
    }
    if state.sitting && state.mouth_item.is_none() {
        tongue.translation[2] = 1.25 + cos(0.19) * 0.25;
        tongue.rotation[0] = cos(0.19) * 0.1 + 0.2;
    } else {
        tongue.translation[2] = 3.;
    }
    if young {
        head.translation[1] += 5.;
        child(&mut torso, [0., 13., -7.]);
        child(&mut rf, [3., 16., -5.]);
        child(&mut lf, [-3., 16., -5.]);
        child(&mut rb, [3., 15., 4.]);
        child(&mut lb, [-3., 15., 4.]);
    }
    [main, head, torso, tail, tongue, le, re, rf, lf, rb, lb]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_soul_sand_take_precedence_over_rare_coats() {
        let mut uuid = [0; 16];
        uuid[8..].copy_from_slice(&(-200i64).to_be_bytes());
        assert_eq!(shiba(uuid, ""), "rare");
        assert_eq!(shiba(uuid, " DOGE "), "doge");
        assert_eq!(shiba(uuid, "Rad Shiba"), "rad");
        uuid[8..].copy_from_slice(&(-202i64).to_be_bytes());
        assert_eq!(shiba(uuid, ""), "normal1");
        assert_eq!(foxhound(uuid, false, false, true), "black_hostile");
        assert_eq!(foxhound(uuid, true, true, true), "blue_sleeping");
    }
}
