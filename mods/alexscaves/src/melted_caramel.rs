//! MeltedCaramelEntity, created by accepted damage to a Caramel Cube (2.0.2).
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, ENTITY_ALIVE, ENTITY_NON_LIVING, EntityChange, SET_MOTION},
    content::{Content, World, WorldExtension},
    entities::{self, Entity},
    native_entity::{Event, Phase},
    projectile_world::{self, ProjectileFactory},
    stacks::{self, Displays, ItemDisplay},
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "alexscaves:melted_caramel";
const BASE_LIFE: u8 = 40;
const MAX_LIFE: u8 = BASE_LIFE * 3;
const STUCK: [f64; 3] = [0.25, 0.05_f32 as f64, 0.25];
const MODEL: &str = "alexscaves:moddedmc/parts/melted_caramel";

struct Native {
    center_support_probe: u32,
    web_state: u32,
    stuck: entities::StuckMovement,
    named: projectile_world::NamedProjectiles,
    displays: Displays,
    display_stack: Vec<u8>,
    visuals: Mutex<HashMap<[u8; 16], Visible>>,
}

struct Visible {
    id: i32,
    position: [f64; 3],
}

static NATIVE: OnceLock<Native> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::CollisionShape,
        WorldExtension::DimensionMinimumY,
        WorldExtension::Survival,
    ] {
        content.require_extension(extension)?;
    }
    projectile_world::require_named_actors()?;
    entities::require_stuck_movement()?;
    stacks::require_displays()?;
    Ok(())
}

struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == ID).then_some(())?;
        Puddle::new(BASE_LIFE, [0.; 3]).save()
    }
}

pub(crate) fn register(
    registry: &mut Registry<'_>,
    width: f32,
    height: f32,
) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let content = crate::CONTENT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let native = Native {
        center_support_probe: content
            .state("minecraft:lantern[hanging=false,waterlogged=false]")
            .ok_or(RegistrationError::InvalidDefinition)?,
        web_state: content
            .state("minecraft:cobweb")
            .ok_or(RegistrationError::InvalidDefinition)?,
        stuck: entities::require_stuck_movement().map_err(missing)?,
        named: projectile_world::require_named().map_err(missing)?,
        displays: stacks::require_displays().map_err(missing)?,
        display_stack: fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {"minecraft:item_model": MODEL},
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)?,
        visuals: Mutex::default(),
    };
    NATIVE
        .set(native)
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    projectile_world::require_named_actors()
        .map_err(missing)?
        .register_physical::<Factory>(registry, ID, width, height)
}

#[derive(Deserialize, Serialize)]
struct Puddle {
    actor: String,
    #[serde(rename = "DespawnsIn")]
    left: u8,
    drift: [f64; 3],
}

impl Puddle {
    fn new(left: u8, drift: [f64; 3]) -> Self {
        Self {
            actor: ID.into(),
            left,
            drift,
        }
    }

    fn save(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }
}

fn closest_height(boxes: &[CollisionBox], [x, z]: [f64; 2]) -> f64 {
    let point = [x, 1., z];
    boxes
        .iter()
        .map(|shape| {
            let closest: [f64; 3] =
                std::array::from_fn(|i| point[i].clamp(shape.min[i], shape.max[i]));
            let distance = closest
                .iter()
                .zip(point)
                .map(|(value, target)| (value - target).powi(2))
                .sum::<f64>();
            (distance, closest[1])
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(0., |(_, height)| f64::from(height as f32))
}

pub(crate) fn ground_below(world: World<'_>, sample: [f64; 3]) -> Option<[f64; 3]> {
    let min = world.min_y()?;
    let mut block = Pos::from_coords(sample);
    // ACMath::getGroundBelowPosition walks down through *empty collision shapes*, not
    // block IDs or fluids, then chooses the closest exposed point in the support shape.
    while block.y >= min {
        let boxes = world.collision_shape(block)?;
        if !boxes.is_empty() {
            let height = closest_height(&boxes, [sample[0] % 1., sample[2] % 1.]);
            return Some([
                f64::from(block.x) + 0.5,
                f64::from(block.y) + height,
                f64::from(block.z) + 0.5,
            ]);
        }
        block.y -= 1;
    }
    None
}

fn splash(size: crate::caramel_cube::Size, angle: f32, spread: f32) -> [f64; 2] {
    let n = (size as u8 + 1) as f32;
    let angle = angle * std::f32::consts::TAU;
    let radius = 0.65 + spread * 0.5;
    let (sin, cos) = angle.sin_cos();
    [
        f64::from(sin * n * 0.5 * radius),
        f64::from(cos * n * 0.5 * radius),
    ]
}

pub(crate) fn splash_accepted(world: World<'_>, mob: Entity<'_>, size: crate::caramel_cube::Size) {
    let (Some(native), Some(view)) = (NATIVE.get(), mob.view()) else {
        return;
    };
    let count = size as u8 + 1;
    let position = view.position;
    let [vx, _, vz] = view.motion;
    for _ in 0..count {
        let (Some(angle), Some(spread)) = (world.random_float(), world.random_float()) else {
            return;
        };
        let [dx, dz] = splash(size, angle, spread);
        let Some(at) = ground_below(
            world,
            [position[0] + dx, position[1] + 0.02, position[2] + dz],
        ) else {
            continue;
        };
        let (Some(uuid), Some(data)) = (
            crate::abyssal_waves::new_uuid(world),
            Puddle::new(BASE_LIFE * count, [-vx, 0., -vz]).save(),
        ) else {
            return;
        };
        native.named.spawn(world, ID, uuid, at, &data);
    }
}

fn tick(event: &Event<'_>, puddle: &mut Puddle, native: &Native) -> bool {
    let actor = event.actor.entity;
    let (Some(view), Some(body), Ok(entities)) = (actor.view(), actor.body(), entities::require())
    else {
        return false;
    };
    if puddle.left == 0
        || puddle.left > MAX_LIFE
        || !puddle.drift.into_iter().all(f64::is_finite)
        // Pumpkin's player-less lantern survival calls the exact vanilla CENTER/UP
        // predicate below this coordinate; this is a read, never a placed block.
        || event.world.can_survive(Pos::from_coords(view.position), native.center_support_probe)
            != Some(true)
    {
        return false;
    }
    for id in entities.entities_matching(
        event.world,
        body.min,
        body.max,
        actor.id(),
        ENTITY_NON_LIVING,
    ) {
        entities.with_entity(event.world, id, |target| {
            if target.flags() & ENTITY_ALIVE != 0
                && crate::mob_catalog::logical_entity_id(target) != crate::caramel_cube::ID
            {
                native.stuck.apply(target, native.web_state, STUCK);
            }
        });
    }
    if puddle.drift != [0.; 3] {
        actor.move_by(puddle.drift);
        puddle.drift = puddle.drift.map(|speed| speed * f64::from(0.2_f32));
        // Motion is applied by this actor only, not separately by the carrier.
        actor.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.; 3],
            ..Default::default()
        });
    }
    puddle.left -= 1;
    true
}

impl Native {
    fn display(&self, event: &Event<'_>) {
        let Some(view) = event.actor.entity.view() else {
            return;
        };
        let mut at = view.position;
        at[1] += f64::from(0.01_f32 + 0.05_f32 * f32::from(event.actor.uuid[5]) / 256.);
        let yaw = (event.actor.entity.id() % 4) as f32 * std::f32::consts::FRAC_PI_4;
        let (sin, cos) = yaw.sin_cos();
        let shown = ItemDisplay {
            position: at,
            rotation: [0., sin, 0., cos],
            scale: 1.,
            context: 0,
            interpolation: 1,
        };
        let mut visuals = self.visuals.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(previous) = visuals.get_mut(&event.actor.uuid) {
            if previous.position == at {
                return;
            }
            if self.displays.update(event.world, previous.id, &shown) {
                previous.position = at;
                return;
            }
        }
        if let Some(id) = self
            .displays
            .spawn_item(event.world, &self.display_stack, &shown)
        {
            visuals.insert(event.actor.uuid, Visible { id, position: at });
        }
    }

    fn hide(&self, event: &Event<'_>) {
        let shown = self
            .visuals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&event.actor.uuid);
        if let Some(shown) = shown {
            self.displays.remove(event.world, shown.id);
        }
    }
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let (Some(native), Some(mut puddle)) = (
        NATIVE.get(),
        event
            .actor
            .data()
            .as_deref()
            .and_then(|data| fastnbt::from_bytes::<Puddle>(data).ok()),
    ) else {
        return false;
    };
    if puddle.actor != ID {
        return false;
    }
    match event.phase {
        Phase::Tick if tick(event, &mut puddle, native) => {
            native.display(event);
            if let Some(data) = puddle.save() {
                event.actor.set_data(&data);
            }
        }
        Phase::Tick => {
            native.hide(event);
            event.actor.entity.discard();
        }
        Phase::Unloaded | Phase::Removed => native.hide(event),
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caramel_cube::Size;

    #[test]
    fn splashes_scale_with_each_exact_size() {
        for (size, count) in [(Size::Small, 1), (Size::Medium, 2), (Size::Large, 3)] {
            let [x, z] = splash(size, 0., 0.5);
            assert_eq!(x, 0.);
            assert!((z - f64::from(count) * 0.45).abs() < 1e-6);
            let data = Puddle::new(BASE_LIFE * count, [-0.25, 0., 0.1])
                .save()
                .unwrap();
            let recovered: Puddle = fastnbt::from_bytes(&data).unwrap();
            assert_eq!(recovered.left, [40, 80, 120][usize::from(count - 1)]);
            assert_eq!(recovered.drift, [-0.25, 0., 0.1]);
        }
    }

    #[test]
    fn ground_uses_the_closest_shape_not_the_highest_shape_at_a_distance() {
        let nearby = CollisionBox {
            min: [0., 0., 0.],
            max: [1., 0.9, 0.6],
        };
        let other = CollisionBox {
            min: [0., 0., 0.9],
            max: [1., 1., 1.],
        };
        assert_eq!(
            closest_height(&[nearby, other], [0.5, 0.2]),
            f64::from(0.9_f32)
        );
        assert_eq!(closest_height(&[nearby, other], [0.5, 0.97]), 1.);
    }
}
