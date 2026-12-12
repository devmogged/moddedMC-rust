//! BottleOfAnnihilationItem and ThrownAnnihilationBottle in Legendary Monsters 2.2.4.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    effects::SOUND_NEUTRAL,
    entities::ENTITY_LIVING,
    interaction::{ItemUse, ItemUseControl, ItemUseStagePhase},
    items::{Item, ItemDefaults},
    mobs::{EffectProjectileContact, MobsExtension},
    native_entity::{Event, Phase},
    projectile_world::{self, NamedProjectiles, ProjectileContext, ProjectileFactory, Summon},
    stacks::{self, Displays, ItemBillboards, ItemDisplay},
};

use crate::{EFFECTS, ENTITIES, MOBS, actors, throwable::Flight};

pub const ID: &str = "legendary_monsters:bottle_of_annihilation";
const PROJECTILE: &str = "legendary_monsters:thrown_annihilation_bottle";
const CARRIER: &str = "minecraft:paper";
pub const PAYLOAD: &[u8; 5] = b"LMAB\x01";
const GRAVITY: f64 = 0.03;
const FIRE_TICKS: u32 = 100;
const PITCH_OFFSET: f32 = -20.;

struct Host {
    projectiles: NamedProjectiles,
    collisions: ProjectileContext,
    displays: Displays,
    billboards: ItemBillboards,
}

static HOST: OnceLock<Host> = OnceLock::new();
type DisplayIds = HashMap<(usize, [u8; 16]), i32>;
static DISPLAYS: LazyLock<Mutex<DisplayIds>> = LazyLock::new(Mutex::default);

pub fn require() -> Result<(), InterfaceUnavailable> {
    projectile_world::require_named_commands()?;
    moddedmc_api::effects::require()?.require_custom_particles()?;
    moddedmc_api::mobs::require()?.require_extension(MobsExtension::CustomStatistics)?;
    let _ = HOST.set(Host {
        projectiles: projectile_world::require_named()?,
        collisions: projectile_world::require_context()?,
        displays: stacks::require_displays()?,
        billboards: stacks::require_item_billboards()?,
    });
    Ok(())
}

struct Bottle;

impl ProjectileFactory for Bottle {
    fn default_payload(_: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        Some(Flight::default().encode(PAYLOAD).to_vec())
    }

    fn summon_payload(_: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        let flight = Flight {
            owner: summon.uuid("Owner").unwrap_or_default(),
            velocity: summon.motion(),
            left_owner: summon.number("LeftOwner").is_some_and(|v| v != 0.),
        };
        Some(flight.encode(PAYLOAD).to_vec())
    }
}

pub fn register_projectile(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let [width, height] = crate::entity_catalog::dimensions(PROJECTILE)
        .ok_or(RegistrationError::InvalidDefinition)?;
    projectile_world::require_named_commands()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Bottle>(registry, PROJECTILE, width, height)
}

pub fn use_control(context: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseControl {
    if context.phase == ItemUseStagePhase::Start {
        throw(context);
    }
    ItemUseControl::Handled
}

fn throw(context: &mut ItemUse<'_, ItemUseStagePhase>) -> Option<()> {
    let host = HOST.get()?;
    let player = context.player?;
    let view = player.view()?;
    let mut at = view.position;
    at[1] += player.eye_height()? - f64::from(0.1_f32);
    // shootFromRotation applies the launch offset only to the vertical component.
    let (sin_yaw, cos_yaw) = view.yaw.to_radians().sin_cos();
    let horizontal = view.pitch.to_radians().cos();
    let direction = [
        -sin_yaw * horizontal,
        -(view.pitch + PITCH_OFFSET).to_radians().sin(),
        cos_yaw * horizontal,
    ]
    .map(f64::from);
    let mut flight = Flight::shoot(context.world, player, direction, 0.5, 1.)?;
    for (i, velocity) in flight.velocity.iter_mut().enumerate() {
        if i != 1 || !view.on_ground {
            *velocity += view.motion[i];
        }
    }
    let mut data = flight.encode(PAYLOAD).to_vec();
    // Preserve item components, including a player-supplied custom item model.
    let mut stack: HashMap<String, Value> = fastnbt::from_bytes(&context.stack.read()?).ok()?;
    stack.insert("count".to_owned(), Value::Int(1));
    data.extend(fastnbt::to_bytes(&stack).ok()?);
    if !host
        .projectiles
        .spawn(context.world, PROJECTILE, actors::uuid(), at, &data)
    {
        return None;
    }
    MOBS.get()?.award_stat(player, "minecraft:used", ID, 1);
    if !context.creative {
        context.stack.shrink(1);
    }
    Some(())
}

pub fn event(event: Event<'_>, mut data: Vec<u8>) -> bool {
    let Some(host) = HOST.get() else { return false };
    match event.phase {
        Phase::Loaded => {
            if let Some(view) = event.actor.entity.view() {
                show(host, &event, &data, view.position);
            }
        }
        Phase::Tick => {
            if tick(host, &event, &mut data).is_none() {
                event.actor.entity.discard();
            }
        }
        Phase::Removed | Phase::Unloaded => {
            let id = DISPLAYS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&(event.world.id(), event.actor.uuid));
            if let Some(id) = id {
                host.displays.remove(event.world, id);
            }
        }
        Phase::Used => {}
    }
    false
}

fn show(host: &Host, event: &Event<'_>, data: &[u8], position: [f64; 3]) {
    let key = (event.world.id(), event.actor.uuid);
    let visual = ItemDisplay {
        position,
        rotation: [0., 0., 0., 1.],
        scale: 1.,
        context: 7, // ThrownItemRenderer uses the ground transform.
        interpolation: 1,
    };
    let mut displays = DISPLAYS.lock().unwrap_or_else(PoisonError::into_inner);
    if displays
        .get(&key)
        .is_some_and(|&id| host.displays.update(event.world, id, &visual))
    {
        return;
    }
    let default;
    let stack = match data.get(Flight::LEN..) {
        Some([]) => {
            let Ok(bytes) = fastnbt::to_bytes(&fastnbt::nbt!({"id": ID, "count": 1i32})) else {
                return;
            };
            default = bytes;
            &default[..]
        }
        Some(stack) => stack,
        None => return,
    };
    if let Some(id) = host.displays.spawn_item(event.world, stack, &visual) {
        host.billboards.set(event.world, id, 3);
        displays.insert(key, id);
    }
}

fn tick(host: &Host, event: &Event<'_>, data: &mut [u8]) -> Option<()> {
    let actor = event.actor.entity;
    let world = event.world;
    let effects = EFFECTS.get()?;
    let mut flight = Flight::decode(data.get(..Flight::LEN)?, PAYLOAD)?;
    let velocity = flight.velocity;
    let step = flight.step(event, GRAVITY, |_| true)?;
    match step.contact {
        EffectProjectileContact::Miss(at) => {
            if step.wet {
                let origin = std::array::from_fn(|i| at[i] - velocity[i] * 0.25);
                for _ in 0..4 {
                    effects.particles(world, "minecraft:bubble", origin, velocity, 1., 0);
                }
            }
            data[..Flight::LEN].copy_from_slice(&flight.encode(PAYLOAD));
            event.actor.set_data(data).then_some(())?;
            show(host, event, data, at);
            return Some(());
        }
        EffectProjectileContact::Block {
            position,
            block_face,
        } => {
            if let Some((block, _)) = block_face {
                host.collisions.block_impact(actor, block, position);
            }
        }
        EffectProjectileContact::Entity { target, .. } => {
            let entities = ENTITIES.get()?;
            let mobs = MOBS.get()?;
            entities.with_entity(world, target, |victim| {
                if !victim
                    .view()
                    .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
                {
                    return;
                }
                entities.with_entity(world, step.owner, |owner| {
                    if owner
                        .view()
                        .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
                    {
                        // setRemainingFireTicks replaces even a longer existing burn.
                        mobs.set_on_fire(victim, 0);
                        mobs.set_on_fire(victim, FIRE_TICKS);
                        mobs.hurt_from(victim, owner, owner, "legendary_monsters:void", 1.);
                    }
                });
            });
        }
    }
    effects.play_sound(
        world,
        step.origin,
        "minecraft:entity.splash_potion.break",
        SOUND_NEUTRAL,
        1.,
        1.,
    );
    let [x, y, z] = step.origin;
    effects.custom_particles(
        world,
        "legendary_monsters:green_fire_strike",
        [x, y + 2., z],
        [0.; 3],
        0.,
        1,
        32.,
    );
    None
}

pub fn register(
    defaults: ItemDefaults,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let components = Value::Compound(HashMap::from([
        ("minecraft:max_stack_size".to_owned(), Value::Int(64)),
        (
            "minecraft:rarity".to_owned(),
            Value::String("rare".to_owned()),
        ),
    ]));
    let item = HashMap::from([
        ("id", Value::String(CARRIER.to_owned())),
        ("components", components),
    ]);
    let nbt = fastnbt::to_bytes(&item).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        registry,
        &Item {
            id: ID,
            display_name: "Bottle of Annihilation",
            carrier: CARRIER,
            model: "legendary_monsters:item/bottle_of_annihilation",
        },
        &nbt,
    )
}
