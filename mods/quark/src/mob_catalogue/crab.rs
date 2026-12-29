//! Quark 4.1-490 Crab and CrabsModule.
mod bucket;
mod model;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{self, MobNavigator},
    content::{self, Difficulty, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, ENTITY_LIVING, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    interaction::{UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, AttributeOperation, MobsExtension, SpawnCategory},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::shared::{self, HOST, Host};
use crate::{CONTENT, item_id, world_generation::Biomes};

pub(crate) use bucket::empty_bucket;
pub(super) use model::{clean_up, forget};
pub(super) const ID: &str = "quark:crab";
const FOOD: &str = "quark:crab_tempt_items";
const SCALE: &str = "minecraft:scale";

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
struct State {
    variant: i32,
    no_spike: bool,
    from_bucket: bool,
    captured: bool,
    lightning_cooldown: i32,
}

impl State {
    fn random(mut below: impl FnMut(u32) -> u32) -> Self {
        let mut variant = if below(2) == 1 {
            1 + below(2) as i32
        } else {
            0
        };
        if below(3) == 0 {
            variant += 3;
        }
        Self {
            variant,
            ..Self::default()
        }
    }

    fn read(host: &Host, mob: Entity<'_>) -> Option<Self> {
        let bytes = host.mobs.state(mob)?;
        if bytes.is_empty() {
            // Eggs from the earlier catalogue release have no saved variant.
            let state = Self::random(|n| mob.world_random_int(n as i32).unwrap_or(0) as u32);
            return state.save(host, mob).then_some(state);
        }
        Self::decode(&bytes)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let state: Self = fastnbt::from_bytes(bytes).ok()?;
        (0..6).contains(&state.variant).then_some(state)
    }

    fn save(&self, host: &Host, mob: Entity<'_>) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|data| host.mobs.set_state(mob, &data))
    }

    fn color(self) -> &'static str {
        ["red", "blue", "green"][(self.variant % 3) as usize]
    }

    fn show(&self, host: &Host, world: World<'_>, mob: Entity<'_>) {
        host.parts.set(world, mob, "", self.color());
        host.presentation
            .set_mob_overlay(world, mob, if self.variant >= 3 { "mold" } else { "" });
        if self.from_bucket {
            host.mobs.make_persistent(mob);
        }
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    for ext in [
        EntitiesExtension::Damage,
        EntitiesExtension::WorldRandom,
        EntitiesExtension::WaterContact,
        EntitiesExtension::MayBuild,
        EntitiesExtension::Senses,
        EntitiesExtension::EntityEvents,
        EntitiesExtension::NativeMotion,
    ] {
        entities::require()?.require_extension(ext)?;
    }
    for ext in [
        MobsExtension::AgeAndBreeding,
        MobsExtension::LogicalBreeding,
        MobsExtension::CarrierBreeding,
        MobsExtension::PetsSeats,
    ] {
        mobs::require()?.require_extension(ext)?;
    }
    for ext in [
        WorldExtension::Dimension,
        WorldExtension::CompareTransition,
        WorldExtension::BlockEntities,
        WorldExtension::PlayingJukebox,
    ] {
        content::require()?.require_extension(ext)?;
    }
    mobs::require_environment()?;
    mobs::require_attribute_modifiers()?;
    mobs::require_storage()?;
    moddedmc_api::fluid_world::require()?;
    moddedmc_api::effects::require()?.require_block_break_sound()
}

pub(super) fn register(reg: &mut Registry<'_>, value: &Value) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(missing)?;
    shared::register(reg, ID)?;
    mobs::require_environment()
        .map_err(|_| missing)?
        .set_pushed_by_fluids(reg, ID, false)?;
    host.mobs.on_spawn_context(reg, ID, spawned)?;
    host.ai.configure_navigator(reg, ID, MobNavigator::Ground)?;
    host.ai
        .add_navigation_goal(reg, ID, native_goal_kind::ESCAPE_DANGER, 1, 1.25)?;
    host.ai.add_goal(
        reg,
        &Goal {
            kind: ID,
            key: 2,
            priority: 2,
            controls: goal_control::MOVE | goal_control::JUMP | goal_control::REDUCED_TICK,
        },
    )?;
    // The frog carrier would normally lay frogspawn. Crabs have live young.
    host.mobs.add_carrier_breeding_goal(reg, ID, 3, 1.)?;
    let foods = host.tags.values("item", FOOD).unwrap_or_else(|| {
        let mut foods = vec!["minecraft:wheat".into(), "minecraft:chicken".into()];
        foods.extend(
            host.tags
                .values("item", "minecraft:fishes")
                .unwrap_or_default(),
        );
        foods
    });
    for food in foods {
        host.ai.add_vanilla_tempt(reg, ID, &food, 4, 1.2, false)?;
    }
    host.ai
        .add_navigation_goal(reg, ID, native_goal_kind::WATER_AVOIDING_WANDER, 6, 1.)?;
    host.effects.mob_sounds(
        reg,
        ID,
        "quark:entity.crab.idle",
        "quark:entity.crab.hurt",
        "quark:entity.crab.die",
        abi::BLOCK_STEP_SOUND,
    )?;
    let group = &value["spawnConfig"];
    if let Some(biomes) = Biomes::load(&group["biomes"], &["#minecraft:is_beach"], false) {
        shared::add_pool(
            reg,
            ID,
            SpawnCategory::Creature,
            group,
            &biomes.spawn_expression(None),
            [5, 1, 3],
        )?;
    }
    Ok(())
}

pub(super) fn can_spawn(world: World<'_>, pos: Pos, floor: u32) -> bool {
    let Some((host, state)) = HOST
        .get()
        .zip(CONTENT.get().and_then(|c| c.describe_state(floor)))
    else {
        return false;
    };
    let block = state.split('[').next().unwrap_or_default();
    host.tags.contains("block", "quark:crab_spawnable", block)
        && world
            .sky_darken()
            .and_then(|dark| world.raw_brightness(pos, dark))
            .is_some_and(|b| b > 8)
}

fn spawned(world: World<'_>, mob: Entity<'_>, _: u32, mut random: SpawnRandom<'_>) {
    let Some(host) = HOST.get() else { return };
    let state = State::random(|n| random.below(n).unwrap_or(0));
    if state.save(host, mob) {
        state.show(host, world, mob);
    }
}

pub(super) fn goal(phase: u32, mob: Entity<'_>) -> bool {
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => model::raving(mob.id()),
        goal_phase::START => {
            if let Some(host) = HOST.get() {
                host.ai.stop(mob);
            }
            true
        }
        _ => false,
    }
}

pub(super) fn interact(host: &Host, click: &mut UseMob<'_>, mob: Entity<'_>) -> UseResult {
    let Some(player) = click.player.filter(|_| mob.flags() & ENTITY_ALIVE != 0) else {
        return UseResult::Pass;
    };
    let held = click.stack.read().and_then(|bytes| item_id(&bytes));
    let food = held
        .as_deref()
        .is_some_and(|id| host.tags.contains("item", FOOD, id));
    if mob.attribute_value(SCALE).unwrap_or(1.) >= 2. {
        if !food && !click.sneaking && host.mobs.passengers(mob).is_empty() {
            player.start_riding(mob.id(), false);
            return UseResult::Success;
        }
    } else if held.as_deref() == Some("minecraft:water_bucket") {
        return bucket::capture(host, click, mob, player);
    }
    if food && host.mobs.feed_breeding(mob, player, &mut click.stack) {
        return UseResult::Success;
    }
    UseResult::Pass
}

fn thunder_hit(host: &Host, mob: Entity<'_>) {
    host.mobs.set_on_fire(mob, 0);
    let (Some(mut state), Some(size), Ok(modifiers)) = (
        State::read(host, mob),
        mob.attribute_value(SCALE),
        mobs::require_attribute_modifiers(),
    ) else {
        return;
    };
    if state.lightning_cooldown > 0 || size > 15. {
        return;
    }
    use AttributeOperation::{AddMultipliedTotal, AddValue};
    for (attribute, name, value, op) in [
        ("minecraft:max_health", "max_health_bonus", 0.5, AddValue),
        (
            "minecraft:movement_speed",
            "speed_debuff",
            -0.05,
            AddMultipliedTotal,
        ),
        ("minecraft:armor", "armor_bonus", 0.125, AddValue),
    ] {
        // Quark uses the old float scale as the key, so these accumulate across strikes.
        let id = format!("quark:lightning_{name}_{:?}", size as f32);
        modifiers.set(mob, attribute, &id, value, op, true);
    }
    // The release adds (old scale + 1) to the base, replacing its previous scale modifier.
    modifiers.set(
        mob,
        SCALE,
        "quark:lightning_size_increase",
        (size + 1.).min(16.),
        AddValue,
        true,
    );
    state.lightning_cooldown = 150;
    state.save(host, mob);
}

pub(super) fn hurt(host: &Host, mob: Entity<'_>, damage: &str) -> bool {
    match damage.trim_start_matches("minecraft:") {
        "cactus" | "sweet_berry_bush" | "on_fire" | "drown" => false,
        "in_fire" | "lava" | "hot_floor" => mob.attribute_value(SCALE).unwrap_or(1.) <= 1.,
        "lightning_bolt" => {
            if host
                .ai
                .damage_source()
                .is_some_and(|(_, direct)| direct >= 0)
            {
                thunder_hit(host, mob);
            }
            false
        }
        _ => true,
    }
}

fn spikes(host: &Host, world: World<'_>, mob: Entity<'_>) {
    if world.difficulty() == Some(Difficulty::Peaceful) {
        return;
    }
    let Some(body) = mob.body() else { return };
    let [x, y, z] = body.min;
    let [xx, yy, zz] = body.max;
    for id in host.entities.entities_matching(
        world,
        [x - 0.2, y, z - 0.2],
        [xx + 0.2, yy, zz + 0.2],
        mob.id(),
        abi::ENTITY_NON_LIVING,
    ) {
        host.entities.with_entity(world, id, |target| {
            if target.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0)
                && target.flags() & ENTITY_ALIVE != 0
                && host.mobs.kind(target) != Some(ID)
                && target.vehicle() != Some(mob.id())
            {
                target.hurt("minecraft:cactus", 1.);
            }
        });
    }
}

pub(super) fn tick(host: &Host, world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let Some(mut state) = State::read(host, mob) else {
        return;
    };
    if state.captured {
        mob.discard();
        return;
    }
    if mob.age() == Some(1) {
        if let Ok(goals) = mob_ai::require_goal_control() {
            goals.add(mob, native_goal_kind::FOLLOW_PARENT, 5, 1.1, "");
            goals.add(
                mob,
                native_goal_kind::LOOK_AT_ENTITY,
                7,
                6.,
                "minecraft:player",
            );
            goals.add(mob, native_goal_kind::LOOK_AROUND, 8, 1., "");
        }
        state.show(host, world, mob);
    }
    if state.lightning_cooldown > 0 {
        state.lightning_cooldown -= 1;
        state.save(host, mob);
        host.mobs.set_on_fire(mob, 0);
    }
    if mob.air_supply().is_some_and(|air| air < 300) {
        mob.set_air_supply(300);
    }
    if !state.no_spike {
        spikes(host, world, mob);
    }
    model::animate(host, world, mob, state.color());
}
