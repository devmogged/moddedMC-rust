//! Quark 4.1-490 Stoneling. The carried stack belongs to the mob until
//! exchanged with a hand or released by the host's death journal.
mod goals;
mod model;

use std::{cell::Cell, sync::OnceLock};

use fastnbt::ByteArray;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects::{ParticleOption, SOUND_BLOCKS, SOUND_NEUTRAL},
    entities::{self, ENTITY_ALIVE, ENTITY_PLAYER, EntitiesExtension, Entity},
    equipment::{SpawnRandom, vanilla_spawn_reason},
    interaction::{UseMob, UseOnBlock, UseResult},
    mob_ai::{self, MobAiExtension},
    mobs::{self, MobsExtension, SpawnCheck},
    stacks,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::shared::{self, HOST, Habitat, Host};
use crate::{CONTENT, change_count, item_id, module_enabled};

pub(super) use goals::goal;
pub(super) const ID: &str = "quark:stoneling";
const WEALD: &str = "quark:glimmering_weald";
const CARRY: &str = "quark:misc/stoneling_carry";

// Ordinals are part of StonelingVariant's save format.
const VARIANTS: &[(&str, &[&str])] = &[
    ("stone", &["minecraft:cobblestone", "minecraft:stone"]),
    (
        "andesite",
        &["minecraft:andesite", "minecraft:polished_andesite"],
    ),
    (
        "diorite",
        &["minecraft:diorite", "minecraft:polished_diorite"],
    ),
    (
        "granite",
        &["minecraft:granite", "minecraft:polished_granite"],
    ),
    (
        "limestone",
        &["quark:limestone", "quark:polished_limestone"],
    ),
    ("calcite", &["minecraft:calcite"]),
    ("shale", &["quark:shale", "quark:polished_shale"]),
    ("jasper", &["quark:jasper", "quark:polished_jasper"]),
    (
        "deepslate",
        &["minecraft:deepslate", "minecraft:polished_deepslate"],
    ),
    ("tuff", &["minecraft:tuff", "minecraft:polished_tuff"]),
    (
        "dripstone",
        &["minecraft:dripstone_block", "quark:polished_dripstone"],
    ),
];

fn variant(item: &str) -> Option<u8> {
    VARIANTS
        .iter()
        .position(|(_, ids)| ids.contains(&item))
        .map(|v| v as u8)
}

struct Config {
    habitat: Habitat,
    food: &'static str,
    tag: &'static str,
    tamable: bool,
    cautious: bool,
    drop_heart: bool,
    displays: stacks::Displays,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct State {
    variant: u8,
    player_made: bool,
    #[serde(rename = "has_lichen")]
    lichen: bool,
    item_angle: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    carrying_item: Option<ByteArray>,
}

impl State {
    fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() {
            return Some(Self::default());
        }
        let state: Self = fastnbt::from_bytes(bytes).ok()?;
        (usize::from(state.variant) < VARIANTS.len() && state.item_angle.is_finite())
            .then_some(state)
    }

    fn stack(&self) -> Vec<u8> {
        self.carrying_item
            .as_ref()
            .map(|s| s.iter().map(|b| *b as u8).collect())
            .unwrap_or_default()
    }

    fn show(&self, host: &Host, world: World<'_>, mob: Entity<'_>) {
        if self.player_made {
            host.mobs.make_persistent(mob);
        }
        host.parts
            .set(world, mob, "", VARIANTS[usize::from(self.variant)].0);
        host.presentation
            .set_mob_overlay(world, mob, if self.lichen { "lichen" } else { "" });
        model::refresh(host, world, mob, self);
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    for ext in [MobsExtension::PetsSeats, MobsExtension::JournaledDeathDrops] {
        mobs::require()?.require_extension(ext)?;
    }
    for ext in [
        WorldExtension::Surface,
        WorldExtension::Survival,
        WorldExtension::CompareTransition,
        WorldExtension::BlockSolid,
        WorldExtension::Raycast,
    ] {
        content::require()?.require_extension(ext)?;
    }
    for ext in [
        EntitiesExtension::MayBuild,
        EntitiesExtension::Carriers,
        EntitiesExtension::NativeMotion,
        EntitiesExtension::DisplayName,
    ] {
        entities::require()?.require_extension(ext)?;
    }
    for ext in [
        MobAiExtension::RandomGroundPosition,
        MobAiExtension::BoundedRoutes,
    ] {
        mob_ai::require()?.require_extension(ext)?;
    }
    mobs::require_environment()?;
    stacks::require_displays()?;
    let effects = moddedmc_api::effects::require()?;
    effects.require_particle_options()?;
    effects.require_block_break_sound()
}

pub(super) fn register(reg: &mut Registry<'_>, value: &Value) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(missing)?;
    shared::register(reg, ID)?;
    mobs::require_environment()
        .map_err(|_| missing)?
        .set_pushed_by_fluids(reg, ID, false)?;
    host.mobs.on_spawn_context(reg, ID, spawned)?;
    host.mobs.on_death_drops_journaled(reg, ID, death_drops)?;
    let (food, tag) = if module_enabled("glimmering-weald.json") {
        ("quark:glow_shroom", "quark:glow_shroom_feedables")
    } else {
        ("minecraft:diamond", "c:gems/diamond")
    };
    let config = Config {
        habitat: Habitat::register(
            reg,
            ID,
            "quark:prevents_stoneling_spawns",
            value,
            [80, 1, 1],
        )?,
        food,
        tag,
        tamable: value["tamableStonelings"].as_bool().unwrap_or(true),
        cautious: value["cautiousStonelings"].as_bool().unwrap_or(false),
        drop_heart: value["enableDiamondHeart"].as_bool().unwrap_or(true),
        displays: stacks::require_displays().map_err(|_| missing)?,
    };
    goals::register(host, reg, &config)?;
    host.effects.mob_sounds(
        reg,
        ID,
        "",
        "quark:entity.stoneling.cry",
        "quark:entity.stoneling.die",
        abi::BLOCK_STEP_SOUND,
    )?;
    CONFIG
        .set(config)
        .map_err(|_| RegistrationError::DuplicateId)
}

pub(super) fn can_spawn(world: World<'_>, spawn: &SpawnCheck<'_>, floor: u32) -> bool {
    CONFIG.get().is_some_and(|config| {
        config.habitat.permits(
            world,
            spawn,
            floor,
            world.in_biome(spawn.position, WEALD) != Some(true),
        )
    })
}

// Only a Heart of Diamond provides a particular variant to finalizeSpawn.
// The engine invokes the spawn callback inline, before the new ID is returned.
thread_local! {
    static MAKING: Cell<Option<(Pos, u8)>> = const { Cell::new(None) };
}

fn spawned(world: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    let (Some(host), Some(view)) = (HOST.get(), mob.view()) else {
        return;
    };
    let [x, y, z] = view.position.map(|v| v.floor() as i32);
    let made = MAKING
        .get()
        .filter(|(pos, _)| reason == vanilla_spawn_reason::STRUCTURE && *pos == Pos { x, y, z });
    let variant = made
        .map(|(_, v)| v)
        .unwrap_or_else(|| random.below(VARIANTS.len() as u32).unwrap_or(0) as u8);
    let lichen = world.in_biome(Pos { x, y: y - 1, z }, WEALD) == Some(true)
        && random.below(5).is_some_and(|n| n < 3);
    let item_angle = random.next_f32() * 90. - 45.;
    let carry = if made.is_none() {
        host.loot
            .roll_at(mob, CARRY)
            .and_then(|loot| loot.into_iter().next())
    } else {
        None
    };
    let state = State {
        variant,
        lichen,
        player_made: made.is_some(),
        item_angle,
        carrying_item: carry.map(bytes),
    };
    if fastnbt::to_bytes(&state).is_ok_and(|data| host.mobs.set_state(mob, &data)) {
        state.show(host, world, mob);
        if made.is_some() {
            MAKING.set(None);
        }
    }
}

fn bytes(raw: Vec<u8>) -> ByteArray {
    ByteArray::new(raw.into_iter().map(|b| b as i8).collect())
}

pub(crate) fn use_heart(args: &mut UseOnBlock<'_>) -> UseResult {
    let (Some(host), Some(content), Some(player), Some(_)) =
        (HOST.get(), CONTENT.get(), args.player, CONFIG.get())
    else {
        return UseResult::Pass;
    };
    let world = args.world;
    let pos = args.position;
    let mut block = [0];
    if !player.may_build()
        || !world.read(&[pos], &mut block)
        || !world.destroy_speed(pos).is_some_and(|v| v >= 0.)
    {
        return UseResult::Pass;
    }
    let Some(kind) = content
        .describe_state(block[0])
        .and_then(|s| variant(s.split('[').next()?))
    else {
        return UseResult::Pass;
    };
    let Some(air) = content.state("minecraft:air") else {
        return UseResult::Fail;
    };
    let replace = |expected, state| {
        world.compare_transition(
            abi::BlockUpdate {
                position: pos,
                state,
                flags: abi::UPDATE_ALL,
            },
            expected,
            None,
        )
    };
    if !replace(block[0], air) {
        return UseResult::Fail;
    }
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    let prior = MAKING.replace(Some((pos, kind)));
    let spawned = host
        .mobs
        .spawn_with_reason(world, ID, at, vanilla_spawn_reason::STRUCTURE);
    let initialized = MAKING.replace(prior).is_none();
    if spawned.is_none() || !initialized {
        if let Some(id) = spawned {
            host.entities.with_entity(world, id, |mob| mob.discard());
        }
        replace(air, block[0]);
        return UseResult::Fail;
    }
    if !args.creative {
        args.stack.shrink(1);
    }
    let center = [at[0], at[1] + 0.5, at[2]];
    host.effects
        .play_block_break_sound(world, center, block[0], SOUND_BLOCKS, 1., 0.8);
    host.effects.particles_with_options(
        world,
        "minecraft:block",
        center,
        [0.25; 3],
        0.1,
        64,
        ParticleOption::Block(block[0]),
        None,
    );
    host.mobs
        .award_advancement(player, "quark:content/make_stoneling", "make_stoneling");
    UseResult::Consume
}

pub(super) fn interact(host: &Host, click: &mut UseMob<'_>, mob: Entity<'_>) -> UseResult {
    if !click.main_hand || mob.flags() & ENTITY_ALIVE == 0 {
        return UseResult::Pass;
    }
    let (Some(config), Some(view), Some(before)) = (CONFIG.get(), mob.view(), host.mobs.state(mob))
    else {
        return UseResult::Fail;
    };
    let Some(mut state) = State::read(&before) else {
        return UseResult::Fail;
    };
    let Some(held) = click
        .stack
        .read()
        .or_else(|| (click.stack.count() == 0).then(Vec::new))
    else {
        return UseResult::Fail;
    };
    let world = click.world;
    let at = view.position;
    if state.player_made && (click.sneaking || held.is_empty()) {
        let treasure = state.stack();
        if held.is_empty() && treasure.is_empty() {
            return UseResult::Pass;
        }
        if held != treasure {
            state.carrying_item = (!held.is_empty()).then(|| bytes(held.clone()));
            if !fastnbt::to_bytes(&state)
                .is_ok_and(|after| click.compare_hand_entity(&held, &treasure, &before, &after))
            {
                return UseResult::Fail;
            }
            model::refresh(host, world, mob, &state);
        }
        let sound = if held.is_empty() {
            "quark:entity.stoneling.give"
        } else {
            "quark:entity.stoneling.take"
        };
        host.effects
            .play_sound(world, at, sound, SOUND_NEUTRAL, 1., 1.);
        return UseResult::Success;
    }

    let Some(item) = item_id(&held) else {
        return UseResult::Pass;
    };
    let was_tame = state.player_made;
    let previous = state.variant;
    if was_tame {
        let Some(target) = variant(&item) else {
            return UseResult::Pass;
        };
        state.variant = target;
    } else if config.tamable
        && (item == config.food || host.tags.contains("item", config.tag, &item))
    {
        state.player_made = true;
    } else {
        return UseResult::Pass;
    }
    if !was_tame || previous != state.variant {
        let Ok(after) = fastnbt::to_bytes(&state) else {
            return UseResult::Fail;
        };
        let committed = if click.creative {
            host.mobs.set_state(mob, &after)
        } else {
            change_count(&held, -1).is_some_and(|remaining| {
                click.compare_hand_entity(&held, &remaining, &before, &after)
            })
        };
        if !committed {
            return UseResult::Fail;
        }
        state.show(host, world, mob);
    } else if !click.creative {
        click.stack.shrink(1);
    }
    let [x, y, z] = at;
    let height = mob.body().map_or(0.9, |b| b.max[1] - b.min[1]);
    if was_tame && previous != state.variant {
        if let Some(block) = CONTENT.get().and_then(|content| content.state(&item)) {
            host.effects.particles_with_options(
                world,
                "minecraft:block",
                [x, y + height * 0.5, z],
                [0.1; 3],
                0.25,
                16,
                ParticleOption::Block(block),
                None,
            );
        }
        host.effects.play_sound(
            world,
            at,
            "quark:entity.stoneling.eat",
            SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
    host.mobs.heal(mob, if was_tame { 1. } else { 8. });
    host.effects.particles(
        world,
        "minecraft:heart",
        [x, y + height, z],
        [0.1; 3],
        0.1,
        if was_tame { 1 } else { 4 },
    );
    host.effects.play_sound(
        world,
        at,
        "quark:entity.stoneling.purr",
        SOUND_NEUTRAL,
        1.,
        1. + world.random_float().unwrap_or(0.),
    );
    UseResult::Success
}

pub(super) fn hurt(host: &Host, world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    if matches!(damage.trim_start_matches("minecraft:"), "cactus" | "drown") {
        return false;
    }
    let Some((attacker, direct)) = host.ai.damage_source() else {
        return true;
    };
    if direct != attacker {
        return false;
    }
    if attacker >= 0
        && host.entities.with_entity(world, attacker, |e| {
            e.view().is_some_and(|v| v.kind & ENTITY_PLAYER != 0)
        }) == Some(true)
    {
        goals::startle(mob.id());
    }
    true
}

pub(super) fn tick(host: &Host, world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    if mob.age() == Some(1)
        && let Some(state) = host.mobs.state(mob).as_deref().and_then(State::read)
    {
        state.show(host, world, mob);
    }
    if mob.air_supply().is_some_and(|air| air < 300) {
        mob.set_air_supply(300);
    }
    model::animate(host, world, mob);
}

pub(super) fn death(world: World<'_>, mob: Entity<'_>) {
    model::remove(world, mob.id());
    if let (Ok(loot), Some(config)) = (mobs::require_loot(), CONFIG.get()) {
        if config.drop_heart {
            loot.select_default(mob, "quark:entities/stoneling");
        } else {
            loot.suppress(mob);
        }
    }
}

#[derive(Deserialize)]
struct Record {
    data: ModData,
}
#[derive(Deserialize)]
struct ModData {
    moddedmc: Saved,
}
#[derive(Deserialize)]
struct Saved {
    #[serde(default)]
    state: Option<ByteArray>,
}

fn death_drops(record: &[u8]) -> Option<Vec<Vec<u8>>> {
    let saved: Record = fastnbt::from_bytes(record).ok()?;
    let Some(data) = saved.data.moddedmc.state else {
        return Some(Vec::new());
    };
    let state = State::read(
        &data
            .into_inner()
            .into_iter()
            .map(|v| v as u8)
            .collect::<Vec<_>>(),
    )?;
    Some(state.carrying_item.iter().map(|_| state.stack()).collect())
}

pub(crate) fn clean_up(world: World<'_>, tick: u64) {
    if tick.is_multiple_of(20) && CONFIG.get().is_some() {
        model::clean_up(world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn death_planner_returns_one_intact_stack_from_the_saved_entity() {
        let item = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:diamond", "count": 3,
            "components": {"minecraft:custom_name":"precious"}
        }))
        .unwrap();
        let state = State {
            carrying_item: Some(bytes(item.clone())),
            player_made: true,
            variant: 3,
            ..State::default()
        };
        let data = fastnbt::to_bytes(&state).unwrap();
        let nbt = fastnbt::to_bytes(
            &fastnbt::nbt!({"data":{"moddedmc":{"state":fastnbt::Value::ByteArray(bytes(data))}}}),
        )
        .unwrap();
        assert_eq!(death_drops(&nbt), Some(vec![item]));
        assert_eq!(death_drops(&nbt[..nbt.len() / 2]), None);
    }
}
