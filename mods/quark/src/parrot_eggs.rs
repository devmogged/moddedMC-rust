//! Quark 4.1-490 ParrotEggItem / ParrotEgg. The native actor owns the
//! single thrown item, including its variant, across unload and restart.

mod laying;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use crate::actors;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    effects::{self, Effects, SOUND_PLAYERS},
    entities::{self, Entities, EntitiesExtension},
    interaction::{
        self, InteractionExtension, ItemUse, ItemUseResult, ItemUseStagePhase, UseMob, UseResult,
    },
    mobs::{self, EffectProjectileContact, Mobs, MobsExtension},
    native_entity::{self, ActorKind, Event, Phase, Spawn, StagedActorDebit},
    native_mobs::{self, NativeMobs},
    projectile_world::{self, NamedActors, ProjectileContext, ProjectileFactory, Summon},
    resources,
    stacks::{self, Displays, ItemBillboards, ItemDisplay},
};

const ID: &str = "quark:parrot_egg";
const TRIGGER: &str = "quark:throw_parrot_egg";
const ADVANCEMENT: &str = "quark:advancement/content/throw_parrot_egg.json";
const SIZE: f32 = 0.4;
const PARROT: &str = "minecraft:parrot";
const VARIANT: &str = "minecraft:parrot/variant";
const COLORS: [&str; 5] = ["red_blue", "blue", "green", "yellow_blue", "gray"];
pub(crate) const PREFIX: &[u8; 5] = b"QPEG\x01";
const EGGS: [&str; 5] = [
    "quark:egg_parrot_red_blue",
    "quark:egg_parrot_blue",
    "quark:egg_parrot_green",
    "quark:egg_parrot_yellow_blue",
    "quark:egg_parrot_gray",
];

struct Host {
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
    hatch: NativeMobs,
    laying: laying::Laying,
    debit: StagedActorDebit,
    named: NamedActors,
    contacts: ProjectileContext,
    displays: Displays,
    billboards: ItemBillboards,
}

static HOST: OnceLock<Host> = OnceLock::new();
static KIND: OnceLock<ActorKind> = OnceLock::new();
type DisplayIds = HashMap<(usize, [u8; 16]), i32>;
static DISPLAYS: LazyLock<Mutex<DisplayIds>> = LazyLock::new(Mutex::default);

pub(crate) fn active() -> bool {
    HOST.get().is_some()
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if !crate::module_enabled("parrot-eggs.json") {
        resources::require()?;
        return Ok(());
    }
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::ItemUseStages)?;
    interaction.require_extension(InteractionExtension::PreLivingUse)?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::RandomDistributions)?;
    content.require_extension(WorldExtension::DimensionMinimumY)?;
    let entities = entities::require()?;
    for ext in [
        EntitiesExtension::MobGeometry,
        EntitiesExtension::CollisionBox,
        EntitiesExtension::WaterContact,
        EntitiesExtension::Data,
    ] {
        entities.require_extension(ext)?;
    }
    let mobs = mobs::require()?;
    for ext in [
        MobsExtension::Taming,
        MobsExtension::EffectProjectileContact,
        MobsExtension::CriterionTriggers,
    ] {
        mobs.require_extension(ext)?;
    }
    let hatch = native_mobs::require()?;
    let laying = laying::Laying::require()?;
    let effects = effects::require()?;
    effects.require_projectile_owner()?;
    effects.require_item_stack_particles()?;
    native_entity::require()?;
    projectile_world::require_named_commands()?;
    let _ = HOST.set(Host {
        entities,
        mobs,
        hatch,
        laying,
        effects,
        debit: native_entity::require_staged_actor_debit()?,
        named: projectile_world::require_named_actors()?,
        contacts: projectile_world::require_context()?,
        displays: stacks::require_displays()?,
        billboards: stacks::require_item_billboards()?,
    });
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let Some(host) = HOST.get() else {
        return resources::require()
            .map_err(|_| invalid)?
            .disable_pack_resource(reg, ADVANCEMENT);
    };
    let kind = actors::kind(reg, native_entity::require().map_err(|_| invalid)?)?;
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)?;
    host.mobs.register_criterion_trigger(reg, TRIGGER)?;
    host.hatch.on_tick(reg, PARROT, laying::tick)?;
    projectile_world::require_named_commands()
        .map_err(|_| invalid)?
        .register::<Flight>(reg, ID, SIZE, SIZE)
}

pub(crate) fn feed(context: &mut UseMob<'_>) -> UseResult {
    laying::feed(context)
}

pub(crate) fn variant(item: &str) -> Option<u8> {
    EGGS.iter().position(|id| *id == item).map(|i| i as u8)
}

#[derive(Default)]
struct Flight {
    variant: u8,
    owner: [u8; 16],
    velocity: [f64; 3],
    left_owner: bool,
}

impl ProjectileFactory for Flight {
    fn default_payload(_: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        Self::default().encode(&egg_stack(0)?)
    }
    fn summon_payload(_: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        let color = summon.number("Variant").unwrap_or(0.);
        if !(0.0..5.0).contains(&color) || color.fract() != 0. {
            return None;
        }
        let variant = color as u8;
        Self {
            variant,
            owner: summon.uuid("Owner").unwrap_or_default(),
            velocity: summon.motion(),
            left_owner: summon.number("LeftOwner").is_some_and(|v| v != 0.),
        }
        .encode(&egg_stack(variant)?)
    }
}

fn egg_stack(color: u8) -> Option<Vec<u8>> {
    let id = *EGGS.get(usize::from(color))?;
    fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": 1i32})).ok()
}

impl Flight {
    // Fixed-size prefix, variant, owner UUID, velocity, left-owner bit; then the saved stack.
    const HEADER: usize = 47;
    fn encode(&self, stack: &[u8]) -> Option<Vec<u8>> {
        if usize::from(self.variant) >= EGGS.len()
            || !self.velocity.into_iter().all(f64::is_finite)
            || stack.is_empty()
            || stack.len() + Self::HEADER > abi::MAX_ENTITY_DATA_BYTES
        {
            return None;
        }
        let mut data = Vec::with_capacity(Self::HEADER + stack.len());
        data.extend(PREFIX);
        data.push(self.variant);
        data.extend(self.owner);
        for speed in self.velocity {
            data.extend(speed.to_le_bytes());
        }
        data.push(u8::from(self.left_owner));
        data.extend(stack);
        Some(data)
    }

    // Validate the saved stack once on load, not on every tick.
    fn loaded_stack(data: &[u8]) -> Option<&[u8]> {
        #[derive(serde::Deserialize)]
        struct Item {
            id: String,
            count: i32,
        }
        let (flight, stack) = Self::decode(data)?;
        let saved = fastnbt::from_bytes::<Item>(stack).ok()?;
        (saved.count == 1 && variant(&saved.id) == Some(flight.variant)).then_some(stack)
    }

    fn decode(data: &[u8]) -> Option<(Self, &[u8])> {
        if data.len() <= Self::HEADER
            || !data.starts_with(PREFIX)
            || data[46] > 1
            || usize::from(data[5]) >= EGGS.len()
        {
            return None;
        }
        let mut velocity = [0.; 3];
        for (speed, chunk) in velocity.iter_mut().zip(data[22..46].as_chunks::<8>().0) {
            *speed = f64::from_le_bytes(*chunk);
            if !speed.is_finite() {
                return None;
            }
        }
        Some((
            Self {
                variant: data[5],
                owner: data[6..22].try_into().ok()?,
                velocity,
                left_owner: data[46] != 0,
            },
            &data[Self::HEADER..],
        ))
    }
}

pub(crate) fn use_item(ctx: &mut ItemUse<'_, ItemUseStagePhase>, variant: u8) -> ItemUseResult {
    if ctx.phase != ItemUseStagePhase::Start || !active() {
        return ItemUseResult::Pass;
    }
    launch(ctx, variant);
    ItemUseResult::Handled
}

fn launch(ctx: &mut ItemUse<'_, ItemUseStagePhase>, variant: u8) -> Option<()> {
    let host = HOST.get()?;
    let player = ctx.player?;
    let view = player.view()?;
    let mut position = view.position;
    position[1] += player.eye_height()? - f64::from(0.1_f32);
    let (sy, cy) = view.yaw.to_radians().sin_cos();
    let (sp, cp) = view.pitch.to_radians().sin_cos();
    let mut velocity = [-sy * cp, -sp, cy * cp].map(f64::from);
    let norm = velocity.into_iter().map(|v| v * v).sum::<f64>().sqrt();
    for (axis, speed) in velocity.iter_mut().enumerate() {
        let noise = ctx.world.random_double()? - ctx.world.random_double()?;
        *speed = (*speed / norm + 0.0172275 * noise) * 1.5;
        if axis != 1 || !view.on_ground {
            *speed += view.motion[axis];
        }
    }
    let mut fields: HashMap<String, fastnbt::Value> =
        fastnbt::from_bytes(&ctx.stack.read()?).ok()?;
    fields.insert("count".into(), fastnbt::Value::Int(1));
    let data = Flight {
        variant,
        velocity,
        owner: host.mobs.uuid(player)?,
        left_owner: false,
    }
    .encode(&fastnbt::to_bytes(&fields).ok()?)?;
    let spawn = Spawn {
        uuid: actors::fresh_id(),
        position,
        width: SIZE,
        height: SIZE,
        physics: false,
        data: &data,
    };
    // The staged operation owns both debit and use statistic. Never shrink again.
    if host
        .debit
        .spawn(ctx.world, player, &mut ctx.stack, *KIND.get()?, &spawn)
    {
        host.effects.play_sound(
            ctx.world,
            view.position,
            "minecraft:entity.egg.throw",
            SOUND_PLAYERS,
            0.5,
            0.4 / (0.8 + 0.4 * ctx.world.random_float().unwrap_or_default()),
        );
        host.mobs.fire_criterion_trigger(player, TRIGGER, "{}");
    }
    Some(())
}

pub(crate) fn event(event: Event<'_>, data: &[u8]) -> bool {
    let Some(host) = HOST.get() else { return false };
    match event.phase {
        Phase::Removed | Phase::Unloaded => {
            let key = (event.world.id(), event.actor.uuid);
            let id = DISPLAYS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key);
            if let Some(id) = id {
                host.displays.remove(event.world, id);
            }
        }
        Phase::Loaded => {
            if let (Some(stack), Some(view)) =
                (Flight::loaded_stack(data), event.actor.entity.view())
            {
                host.named.assign(event.actor.entity, ID);
                host.show(&event, stack, view.position);
            } else {
                event.actor.entity.discard();
            }
        }
        Phase::Tick => {
            if host.tick(&event, data).is_none() {
                event.actor.entity.discard();
            }
        }
        Phase::Used => {}
    }
    false
}

impl Host {
    fn show(&self, event: &Event<'_>, stack: &[u8], position: [f64; 3]) {
        let key = (event.world.id(), event.actor.uuid);
        let visual = ItemDisplay {
            position,
            rotation: [0., 0., 0., 1.],
            scale: 1.,
            context: 7,
            interpolation: 1,
        };
        let id = DISPLAYS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .copied();
        if id.is_some_and(|id| self.displays.update(event.world, id, &visual)) {
            return;
        }
        if let Some(id) = self.displays.spawn_item(event.world, stack, &visual) {
            self.billboards.set(event.world, id, 3);
            DISPLAYS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, id);
        }
    }

    fn tick(&self, event: &Event<'_>, data: &[u8]) -> Option<()> {
        let (mut flight, stack) = Flight::decode(data)?;
        let world = event.world;
        let actor = event.actor.entity;
        let view = actor.view()?;
        if view.position[1] < f64::from(world.min_y()? - 64) {
            return None;
        }
        let owner = self.mobs.by_uuid(world, &flight.owner).unwrap_or(-1);
        if !flight.left_owner {
            let body = actor.body()?;
            let min = std::array::from_fn(|i| body.min[i] + flight.velocity[i].min(0.) - 1.);
            let max = std::array::from_fn(|i| body.max[i] + flight.velocity[i].max(0.) + 1.);
            flight.left_owner = self.effects.projectile_left_owner(world, owner, min, max);
        }
        let wet = actor.water_contact().is_some_and(|(water, ..)| water);
        let hit =
            self.mobs
                .step_effect_projectile_contact(actor, flight.velocity, 0.3, |target| {
                    self.effects
                        .projectile_can_hit(world, owner, target.id(), flight.left_owner)
                })?;
        let position = match hit {
            EffectProjectileContact::Miss(at) => {
                let drag = if wet { 0.8_f32 } else { 0.99_f32 };
                flight.velocity = flight.velocity.map(|v| v * f64::from(drag));
                flight.velocity[1] -= f64::from(0.03_f32);
                if !event.actor.set_data(&flight.encode(stack)?) {
                    return None;
                }
                self.show(event, stack, at);
                return Some(());
            }
            EffectProjectileContact::Block {
                position,
                block_face,
            } => {
                if let Some((block, _)) = block_face {
                    self.contacts.block_impact(actor, block, position);
                }
                position
            }
            EffectProjectileContact::Entity { position, target } => {
                self.entities.with_entity(world, target, |victim| {
                    self.entities.with_entity(world, owner, |thrower| {
                        self.mobs
                            .hurt_from(victim, actor, thrower, "minecraft:thrown", 0.);
                    });
                });
                position
            }
        };
        let yaw = flight.velocity[0].atan2(flight.velocity[2]).to_degrees() as f32;
        self.hatch(world, position, yaw, flight.variant);
        self.effects
            .item_stack_particles(world, stack, position, [0.; 3], 0.08, 8, None);
        None
    }

    fn hatch(&self, world: World<'_>, position: [f64; 3], yaw: f32, color: u8) {
        if let Some(variant) = COLORS.get(usize::from(color)) {
            self.hatch.hatch(
                world,
                PARROT,
                &native_mobs::Hatch {
                    position,
                    yaw,
                    age: -24000,
                    variant_component: VARIANT,
                    variant,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_persists_all_five_variants_and_exact_stack() {
        for (index, id) in EGGS.iter().enumerate() {
            let color = variant(id).unwrap();
            assert_eq!(usize::from(color), index);
            let stack = egg_stack(color).unwrap();
            let flight = Flight {
                variant: color,
                owner: [201; 16],
                velocity: [0.1, -0.2, 1.5],
                left_owner: true,
            };
            let payload = flight.encode(&stack).unwrap();
            assert_eq!(Flight::loaded_stack(&payload), Some(stack.as_slice()));
            let (decoded, saved) = Flight::decode(&payload).unwrap();
            assert_eq!(decoded.variant, color);
            assert_eq!(decoded.owner, flight.owner);
            assert_eq!(decoded.velocity, flight.velocity);
            assert!(decoded.left_owner);
            assert_eq!(saved, stack);
        }
        assert_eq!(variant("minecraft:egg"), None);
        assert_eq!(variant("quark:egg_parrot_red"), None);
    }

    #[test]
    fn invalid_flight_is_never_treated_as_a_hatch() {
        let mut data = Flight::default().encode(&egg_stack(0).unwrap()).unwrap();
        for len in 0..=Flight::HEADER {
            assert!(Flight::decode(&data[..len]).is_none());
        }
        for (index, value) in [(0, 0), (4, 2), (5, 5), (46, 2)] {
            let old = data[index];
            data[index] = value;
            assert!(Flight::decode(&data).is_none());
            data[index] = old;
        }
        data[5] = 1;
        assert!(Flight::loaded_stack(&data).is_none());
        data[5] = 0;
        assert!(Flight::loaded_stack(&data[..Flight::HEADER + 1]).is_none());
        data[22..30].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(Flight::decode(&data).is_none());
    }
}
