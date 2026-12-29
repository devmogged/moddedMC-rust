//! Farmer's Delight 1.3.4 rotten tomato throws, dispenser launches and impacts.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension, Entity},
    interaction::{ItemUse, ItemUseResult, ItemUseStagePhase},
    mobs::{self, EffectProjectileContact, Mobs, MobsExtension},
    native_entity::{self, Event, Phase},
    projectile_world::{
        self, DispenseBehaviour, NamedProjectiles, ProjectileContext, ProjectileFactory, Summon,
    },
    stacks::{self, Displays, ItemBillboards, ItemDisplay},
    tags::{self, Tags},
};
use rand::Rng;
use serde::{Deserialize, Serialize};

pub(super) const ID: &str = "farmersdelight:rotten_tomato";
pub(super) const HIT_RAIDER: &str = "farmersdelight:hit_raider_with_rotten_tomato";
const THROW: &str = "farmersdelight:entity.rotten_tomato.throw";
const HIT: &str = "farmersdelight:entity.rotten_tomato.hit";
const SPREAD: f64 = 0.017_227_5_f32 as f64;
const GRAVITY: f64 = 0.03;

struct Host {
    projectiles: NamedProjectiles,
    collisions: ProjectileContext,
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
    displays: Displays,
    billboards: ItemBillboards,
    tags: Tags,
    item: Vec<u8>,
}

static HOST: OnceLock<Host> = OnceLock::new();
type DisplayIds = HashMap<(usize, [u8; 16]), i32>;
static DISPLAYS: LazyLock<Mutex<DisplayIds>> = LazyLock::new(Mutex::default);

#[derive(Default, Deserialize, Serialize)]
struct Flight {
    owner: Option<[u8; 16]>,
    velocity: [f64; 3],
    left_owner: bool,
}

struct Tomato;

impl ProjectileFactory for Tomato {
    fn default_payload(_: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        serde_json::to_vec(&Flight::default()).ok()
    }

    fn summon_payload(_: &str, context: Summon<'_>) -> Option<Vec<u8>> {
        serde_json::to_vec(&Flight {
            owner: context.uuid("Owner"),
            velocity: context.motion(),
            left_owner: context.number("LeftOwner").is_some_and(|value| value != 0.),
        })
        .ok()
    }
}

impl DispenseBehaviour for Tomato {
    fn dispense(world: World<'_>, pos: Pos, face: u8, _: &[u8]) -> u8 {
        let Some(&direction) = [
            [0., -1., 0.],
            [0., 1., 0.],
            [0., 0., -1.],
            [0., 0., 1.],
            [-1., 0., 0.],
            [1., 0., 0.],
        ]
        .get(usize::from(face)) else {
            return 0;
        };
        let origin = [pos.x, pos.y, pos.z];
        let at = std::array::from_fn(|i| f64::from(origin[i]) + 0.5 + direction[i] * 0.7);
        let heading = [direction[0], direction[1] + 0.1, direction[2]];
        u8::from(launch(world, at, heading, 1.1, 6., None, [0.; 3]))
    }
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    native_entity::require()?;
    projectile_world::require_named_commands()?;
    content::require()?.require_extension(WorldExtension::FluidId)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Pickable)?;
    let mobs = mobs::require()?;
    for extension in [
        MobsExtension::ControlledProjectiles,
        MobsExtension::EffectProjectileContact,
        MobsExtension::CustomStatistics,
        MobsExtension::CriterionTriggers,
    ] {
        mobs.require_extension(extension)?;
    }
    let effects = effects::require()?;
    effects.require_projectile_owner()?;
    effects.require_item_stack_particles()?;
    let _ = HOST.set(Host {
        projectiles: projectile_world::require_named()?,
        collisions: projectile_world::require_context()?,
        entities,
        mobs,
        effects,
        displays: stacks::require_displays()?,
        billboards: stacks::require_item_billboards()?,
        tags: tags::require()?,
        item: fastnbt::to_bytes(&fastnbt::nbt!({ "id": ID, "count": 1i32 })).unwrap_or_default(),
    });
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    host.mobs.register_criterion_trigger(registry, HIT_RAIDER)?;
    let carrier = "minecraft:paper";
    let prototype = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": carrier,
        "components": {"minecraft:max_stack_size": 16i32}
    }))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    crate::ITEM_DEFAULTS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &moddedmc_api::items::Item {
                id: ID,
                display_name: "Rotten Tomato",
                carrier,
                model: "farmersdelight:item/rotten_tomato",
            },
            &prototype,
        )?;
    native_entity::require()
        .map_err(missing)?
        .register(registry, on_actor)?;
    projectile_world::require_named_commands()
        .map_err(missing)?
        .register::<Tomato>(registry, ID, 0.25, 0.25)?;
    projectile_world::require()
        .map_err(missing)?
        .register_dispense::<Tomato>(registry, ID)
}

fn launch(
    world: World<'_>,
    position: [f64; 3],
    heading: [f64; 3],
    speed: f64,
    spread: f64,
    owner: Option<[u8; 16]>,
    movement: [f64; 3],
) -> bool {
    let Some(host) = HOST.get() else { return false };
    let length = heading[0].hypot(heading[1]).hypot(heading[2]);
    let mut rng = rand::rng();
    let velocity = std::array::from_fn(|i| {
        let spread = SPREAD * spread * (rng.random::<f64>() - rng.random::<f64>());
        (heading[i] / length + spread) * speed + movement[i]
    });
    let shot = Flight {
        owner,
        velocity,
        left_owner: owner.is_none(),
    };
    let mut uuid: [u8; 16] = rng.random();
    uuid[6] = (uuid[6] & 0x0f) | 0x40;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    serde_json::to_vec(&shot)
        .is_ok_and(|data| host.projectiles.spawn(world, ID, uuid, position, &data))
}

pub(super) fn use_item(context: &mut ItemUse<'_, ItemUseStagePhase>) -> Option<ItemUseResult> {
    if context.item != ID {
        return None;
    }
    if context.phase == ItemUseStagePhase::Start {
        throw(context);
    }
    Some(ItemUseResult::Handled)
}

fn throw(context: &mut ItemUse<'_, ItemUseStagePhase>) -> Option<()> {
    let host = HOST.get()?;
    let player = context.player?;
    let view = player.view()?;
    let eye = player.eye_height()?;
    let owner = host.mobs.uuid(player)?;
    let [x, mut y, z] = view.motion;
    if view.on_ground {
        y = 0.;
    }
    let movement = [x, y, z];
    let [yaw, pitch] = [view.yaw, view.pitch].map(|rotation| f64::from(rotation).to_radians());
    let direction = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let at = [
        view.position[0],
        view.position[1] + eye - 0.1,
        view.position[2],
    ];
    if !launch(context.world, at, direction, 1.5, 1., Some(owner), movement) {
        return None;
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    host.mobs.award_stat(player, "minecraft:used", ID, 1);
    host.effects.play_sound(
        context.world,
        view.position,
        THROW,
        effects::SOUND_NEUTRAL,
        0.5,
        0.4 / (0.8 + rand::random::<f32>() * 0.4),
    );
    Some(())
}

fn on_actor(event: Event<'_>) -> bool {
    let Some(host) = HOST.get() else { return false };
    match event.phase {
        Phase::Loaded => {
            if let Some(view) = event.actor.entity.view() {
                show(host, &event, view.position);
            }
        }
        Phase::Tick => {
            if tick(host, &event).is_none() {
                event.actor.entity.discard();
            }
        }
        Phase::Removed | Phase::Unloaded => {
            if let Some(id) = DISPLAYS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&(event.world.id(), event.actor.uuid))
            {
                host.displays.remove(event.world, id);
            }
        }
        Phase::Used => {}
    }
    false
}

fn show(host: &Host, event: &Event<'_>, position: [f64; 3]) {
    let mut displays = DISPLAYS.lock().unwrap_or_else(PoisonError::into_inner);
    let key = (event.world.id(), event.actor.uuid);
    let visual = ItemDisplay {
        position,
        rotation: [0., 0., 0., 1.],
        scale: 0.5,
        context: 0,
        interpolation: 1,
    };
    if displays
        .get(&key)
        .is_some_and(|&id| host.displays.update(event.world, id, &visual))
    {
        return;
    }
    if let Some(id) = host.displays.spawn_item(event.world, &host.item, &visual) {
        host.billboards.set(event.world, id, 3);
        displays.insert(key, id);
    }
}

fn tick(host: &Host, event: &Event<'_>) -> Option<()> {
    let actor = event.actor.entity;
    let world = event.world;
    let mut flight: Flight = serde_json::from_slice(&event.actor.data()?).ok()?;
    let view = actor.view()?;
    let owner = flight
        .owner
        .and_then(|uuid| host.mobs.by_uuid(world, &uuid));
    let [x, y, z] = view.position.map(|value| value.floor() as i32);
    let wet = world.fluid_id(Pos { x, y, z }).as_deref() == Some("minecraft:water");
    let inertia = f64::from(if wet { 0.8_f32 } else { 0.99 });
    flight.velocity[1] -= GRAVITY;
    flight.velocity = flight.velocity.map(|value| value * inertia);
    if !flight.left_owner
        && let (Some(owner), Some(bounds)) = (owner, actor.body())
    {
        let min = std::array::from_fn(|i| bounds.min[i] + flight.velocity[i].min(0.) - 1.);
        let max = std::array::from_fn(|i| bounds.max[i] + flight.velocity[i].max(0.) + 1.);
        flight.left_owner = host.effects.projectile_left_owner(world, owner, min, max);
    }

    let hit = host
        .mobs
        .step_effect_projectile_contact(actor, flight.velocity, 0.3, |target| {
            target.is_pickable() == Some(true)
                && owner.is_none_or(|owner| {
                    host.effects
                        .projectile_can_hit(world, owner, target.id(), flight.left_owner)
                })
        })?;
    let position = match hit {
        EffectProjectileContact::Miss(at) => at,
        EffectProjectileContact::Block {
            position,
            block_face,
        } => {
            if let Some((block, _)) = block_face {
                host.collisions.block_impact(actor, block, position);
            }
            impact(host, world, position);
            return None;
        }
        EffectProjectileContact::Entity { position, target } => {
            hit_entity(host, world, actor, owner, target);
            hit_sound(host, world, position);
            impact(host, world, position);
            return None;
        }
    };
    event.actor.set_data(&serde_json::to_vec(&flight).ok()?);
    show(host, event, position);
    Some(())
}

fn hit_entity(host: &Host, world: World<'_>, actor: Entity<'_>, owner: Option<i32>, target: i32) {
    host.entities.with_entity(world, target, |target| {
        if let Some(id) = owner {
            host.entities.with_entity(world, id, |player| {
                let hit = host
                    .mobs
                    .hurt_from(target, actor, player, "minecraft:thrown", 0.);
                if hit == Some(true)
                    && host
                        .tags
                        .contains("entity_type", "minecraft:raiders", target.type_id())
                {
                    host.mobs.fire_criterion_trigger(player, HIT_RAIDER, "{}");
                }
            });
        } else {
            target.hurt("minecraft:thrown", 0.);
        }
    });
}

fn hit_sound(host: &Host, world: World<'_>, position: [f64; 3]) {
    host.effects.play_sound(
        world,
        position,
        HIT,
        effects::SOUND_NEUTRAL,
        1.,
        1. + (rand::random::<f32>() - rand::random::<f32>()) * 0.2,
    );
}

fn splash_velocity(samples: [f32; 3]) -> [f64; 3] {
    let scale = f64::from(0.1_f32);
    let [x, y, z] = samples.map(|sample| (2.0 * f64::from(sample) - 1.0) * scale);
    [x, y + scale, z]
}

fn impact(host: &Host, world: World<'_>, position: [f64; 3]) {
    let mut random = rand::rng();
    for _ in 0..12 {
        // Count zero encodes one particle with explicit signed velocity.
        host.effects.item_stack_particles(
            world,
            &host.item,
            position,
            splash_velocity(random.random()),
            1.0,
            0,
            None,
        );
    }
    hit_sound(host, world, position);
}

#[cfg(test)]
mod tests {
    use super::splash_velocity;

    #[test]
    fn impact_velocity_uses_independent_signed_axes_and_upward_bias() {
        let scale = f64::from(0.1_f32);
        assert_eq!(
            splash_velocity([0.0, 0.5, 0.75]),
            [-scale, scale, scale / 2.0]
        );
        assert_eq!(
            splash_velocity([0.75, 0.0, 0.0]),
            [scale / 2.0, 0.0, -scale]
        );
    }
}
