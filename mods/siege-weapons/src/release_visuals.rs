//! Optional release-model displays. The carrier remains the sole gameplay authority.
use std::{
    collections::BTreeMap,
    f32::consts::TAU,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    RegistrationError, Registry, content::World, items::Item, native_entity::Actor,
    stacks::ItemDisplay,
};
use serde::Serialize;

use crate::{
    Ammunition, BallistaPhase, Cart, CartKind, CatapultPhase, Machine, Projectile, Runtime, Weapon,
    WeaponKind, yaw_pitch_quaternion, yaw_quaternion,
};

const MODELS: [&str; 10] = [
    "rig_catapult",
    "rig_ballista",
    "rig_transport_cart",
    "rig_small_horse_cart",
    "rig_catapult_projectile",
    "rig_catapult_cluster_projectile",
    "rig_catapult_fire_pot_projectile",
    "rig_catapult_explosion_pot_projectile",
    "rig_ballista_projectile",
    "rig_cluster_item",
];

pub(super) fn register(
    items: moddedmc_api::items::Items,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if cfg!(feature = "release-assets") {
        for model in MODELS {
            items.add_item(
                registry,
                &Item {
                    id: &format!("siegeweapons:{model}"),
                    display_name: "Siege presentation",
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct Bone {
    #[serde(skip_serializing_if = "Option::is_none")]
    x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    y: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    z: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    visible: Option<i8>,
}
type Pose = BTreeMap<&'static str, Bone>;

fn visible(pose: &mut Pose, part: &'static str, show: bool) {
    pose.entry(part).or_default().visible = Some(i8::from(show));
}

fn rotate_x(pose: &mut Pose, part: &'static str, angle: f32) {
    // Java's model coordinates are converted to the rig by negating X and Y.
    pose.entry(part).or_default().x = Some(-angle.rem_euclid(TAU));
}

fn rotate_y(pose: &mut Pose, part: &'static str, angle: f32) {
    pose.entry(part).or_default().y = Some(-angle.rem_euclid(TAU));
}

#[derive(Clone, Debug, PartialEq)]
struct Appearance {
    model: &'static str,
    entity: i32,
    pose: Pose,
}

impl Appearance {
    fn stack(&self) -> Option<Vec<u8>> {
        #[derive(Serialize)]
        struct Custom<'a> {
            #[serde(rename = "moddedmc:rig_owner")]
            entity: i32,
            #[serde(rename = "moddedmc:rig_bones")]
            pose: &'a Pose,
        }
        #[derive(Serialize)]
        struct Components<'a> {
            #[serde(rename = "minecraft:custom_data")]
            custom: Custom<'a>,
        }
        #[derive(Serialize)]
        struct Stack<'a> {
            id: String,
            count: i32,
            components: Components<'a>,
        }
        fastnbt::to_bytes(&Stack {
            id: format!("siegeweapons:{}", self.model),
            count: 1,
            components: Components {
                custom: Custom {
                    entity: self.entity,
                    pose: &self.pose,
                },
            },
        })
        .ok()
    }
}

#[derive(Default)]
struct Live {
    display: Option<i32>,
    position: [f64; 3],
    rotation: [f32; 4],
    appearance: Option<Appearance>,
    age: Option<i32>,
    wheel: f32,
    loader: f32,
    chassis_yaw: f32,
    projectile_spin: f32,
}

static LIVE: OnceLock<Mutex<BTreeMap<[u8; 16], Live>>> = OnceLock::new();

fn update(
    runtime: Runtime,
    world: World<'_>,
    actor: Actor<'_>,
    position: [f64; 3],
    appearance: impl FnOnce(&mut Live, f32) -> (&'static str, [f32; 4], Pose),
) -> bool {
    if !cfg!(feature = "release-assets") {
        return false;
    }
    let Ok(mut visuals) = LIVE.get_or_init(|| Mutex::new(BTreeMap::new())).lock() else {
        return false;
    };
    if visuals.len() >= crate::MAX_ACTIVE_VISUALS && !visuals.contains_key(&actor.uuid) {
        return false;
    }
    let live = visuals.entry(actor.uuid).or_default();
    let age = actor.entity.age();
    let ticks = age.zip(live.age).map_or(0, |(now, previous)| {
        now.saturating_sub(previous).clamp(0, 20)
    });
    live.age = age;
    let (model, rotation, pose) = appearance(live, ticks as f32);
    let appearance = Appearance {
        model,
        entity: actor.entity.id(),
        pose,
    };
    let frame = ItemDisplay {
        position,
        rotation,
        scale: 1.,
        context: 0,
        interpolation: 2,
    };
    let displays = runtime.apis.item_displays;
    if let Some(id) = live.display {
        if displays.update(world, id, &frame)
            && (live.appearance.as_ref() == Some(&appearance)
                || appearance
                    .stack()
                    .is_some_and(|stack| displays.set_item(world, id, &stack)))
        {
            live.position = position;
            live.rotation = rotation;
            live.appearance = Some(appearance);
            return true;
        }
        displays.remove(world, id);
        live.display = None;
    }
    live.display = appearance
        .stack()
        .and_then(|stack| displays.spawn_item(world, &stack, &frame));
    live.position = position;
    live.rotation = rotation;
    live.appearance = Some(appearance);
    live.display.is_some()
}

fn machine_pose(machine: &Machine, wheel: f32, loader: f32, chassis_yaw: f32) -> Pose {
    let mut pose = Pose::new();
    match &machine.weapon {
        Weapon::Catapult {
            phase,
            angle,
            ammunition,
            ..
        } => {
            for part in ["wheelsFront", "wheelsBack"] {
                rotate_x(&mut pose, part, wheel);
            }
            rotate_x(&mut pose, "loader", loader);
            rotate_x(&mut pose, "spoon", *angle);
            let loaded = matches!(
                phase,
                CatapultPhase::ProjectileLoaded | CatapultPhase::Shooting
            );
            for (part, ammo) in [
                ("cobbleProjectile", Ammunition::Cobble),
                ("cobbleBundleProjectile", Ammunition::Cluster),
                ("firePotProjectile", Ammunition::FirePot),
                ("explosionPotProjectile", Ammunition::ExplosivePot),
            ] {
                visible(&mut pose, part, loaded && *ammunition == Some(ammo));
            }
        }
        Weapon::Ballista { phase, .. } => {
            rotate_x(&mut pose, "wheels", wheel);
            rotate_x(&mut pose, "loader", loader);
            rotate_x(&mut pose, "crossbow", machine.pitch.to_radians());
            rotate_y(&mut pose, "crossbow", machine.yaw.to_radians());
            rotate_y(&mut pose, "stand", chassis_yaw.to_radians());
            visible(
                &mut pose,
                "arrow",
                *phase == BallistaPhase::ProjectileLoaded,
            );
            visible(&mut pose, "loaded", *phase != BallistaPhase::Unloaded);
            visible(&mut pose, "unloaded", *phase == BallistaPhase::Unloaded);
        }
    }
    pose
}

pub(super) fn machine(
    runtime: Runtime,
    world: World<'_>,
    actor: Actor<'_>,
    position: [f64; 3],
    machine: &Machine,
) -> bool {
    update(runtime, world, actor, position, |live, ticks| {
        live.wheel = (live.wheel + machine.speed * 1.5 * ticks).rem_euclid(TAU);
        let winding = match machine.weapon {
            Weapon::Catapult { phase, .. } => {
                phase == CatapultPhase::Loading
                    || phase == CatapultPhase::Shot && machine.triggering
            }
            Weapon::Ballista { phase, .. } => {
                phase == BallistaPhase::Unloaded && machine.triggering
            }
        };
        if winding {
            live.loader = (live.loader + 0.13 * ticks).rem_euclid(TAU);
        }
        if machine.speed.abs() > 0.005 {
            live.chassis_yaw = machine.yaw;
        }
        let (model, rotation) = match machine.kind() {
            WeaponKind::Catapult => ("rig_catapult", yaw_quaternion(-machine.yaw)),
            WeaponKind::Ballista => ("rig_ballista", yaw_quaternion(0.)),
        };
        (
            model,
            rotation,
            machine_pose(machine, live.wheel, live.loader, live.chassis_yaw),
        )
    })
}

pub(super) fn cart(
    runtime: Runtime,
    world: World<'_>,
    actor: Actor<'_>,
    position: [f64; 3],
    cart: &Cart,
) -> bool {
    update(runtime, world, actor, position, |live, ticks| {
        live.wheel = (live.wheel + cart.speed * 1.5 * ticks).rem_euclid(TAU);
        let mut pose = Pose::new();
        let model = match cart.kind {
            CartKind::Transport => {
                rotate_x(&mut pose, "wheelsFront", live.wheel);
                rotate_x(&mut pose, "wheelsBack", live.wheel);
                // The released transport model assigns the entity yaw to this ModelPart field.
                rotate_y(&mut pose, "wheelsFrontBase", cart.yaw);
                "rig_transport_cart"
            }
            CartKind::SmallHorse => {
                rotate_x(&mut pose, "wheels", live.wheel);
                "rig_small_horse_cart"
            }
        };
        (model, yaw_quaternion(-cart.yaw), pose)
    })
}

pub(super) fn projectile(
    runtime: Runtime,
    world: World<'_>,
    actor: Actor<'_>,
    projectile: &Projectile,
) -> bool {
    update(runtime, world, actor, projectile.position, |live, ticks| {
        let mut pose = Pose::new();
        let bolt = projectile.ammunition == Ammunition::BallistaBolt;
        if projectile.embedded.is_none() {
            live.projectile_spin =
                (live.projectile_spin + (if bolt { 0.055 } else { 0.025 }) * ticks).rem_euclid(TAU);
        }
        let (model, part) = match projectile.ammunition {
            Ammunition::Cobble => ("rig_catapult_projectile", "projectile"),
            Ammunition::Cluster => ("rig_catapult_cluster_projectile", "bb_main"),
            Ammunition::FirePot => ("rig_catapult_fire_pot_projectile", "pot_projectile"),
            Ammunition::ExplosivePot => ("rig_catapult_explosion_pot_projectile", "pot_projectile"),
            Ammunition::BallistaBolt => ("rig_ballista_projectile", "arrow"),
        };
        let rotation = if bolt {
            pose.entry(part).or_default().z = Some(live.projectile_spin);
            if projectile.embedded.is_some() && live.display.is_some() {
                live.rotation
            } else {
                let [x, y, z] = projectile.velocity;
                let yaw = x.atan2(z).to_degrees() as f32;
                let pitch = (-y).atan2(x.hypot(z)).to_degrees() as f32;
                yaw_pitch_quaternion(yaw - 180., pitch)
            }
        } else {
            rotate_x(&mut pose, part, live.projectile_spin);
            rotate_y(&mut pose, part, live.projectile_spin);
            yaw_quaternion(0.)
        };
        (model, rotation, pose)
    })
}

pub(super) fn remove(runtime: Runtime, world: World<'_>, uuid: [u8; 16]) {
    if let Some(visuals) = LIVE.get()
        && let Ok(mut visuals) = visuals.lock()
        && let Some(live) = visuals.remove(&uuid)
        && let Some(id) = live.display
    {
        runtime.apis.item_displays.remove(world, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catapult_only_shows_the_loaded_ammunition() {
        let mut machine = Machine::new(WeaponKind::Catapult, [1; 16], 0.).unwrap();
        let Weapon::Catapult {
            phase, ammunition, ..
        } = &mut machine.weapon
        else {
            unreachable!()
        };
        *phase = CatapultPhase::ProjectileLoaded;
        *ammunition = Some(Ammunition::FirePot);
        let pose = machine_pose(&machine, 0., 0., 0.);
        assert_eq!(pose["firePotProjectile"].visible, Some(1));
        assert_eq!(pose["cobbleProjectile"].visible, Some(0));
        assert_eq!(pose["cobbleBundleProjectile"].visible, Some(0));
        assert_eq!(pose["explosionPotProjectile"].visible, Some(0));
    }
}
