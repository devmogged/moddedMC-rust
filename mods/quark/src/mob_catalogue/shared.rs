//! Quark mob services, Zeta spawn pools and cave habitat checks.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, client_presentation, container_loot,
    content::{self, Difficulty, World, WorldExtension, state_properties},
    effects,
    entities::{self, EntitiesExtension, Entity},
    equipment,
    interaction::{self, InteractionExtension, UseMob, UseResult},
    mob_ai::{self, MobAiExtension},
    mobs::{self, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde_json::Value;

use super::{FOXHOUND, SHIBA, WRAITH, crab, dogs, forgotten, stoneling, toretoise, wraith};
use crate::{
    CONTENT,
    world_generation::{self, Biomes},
};

pub(super) const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

pub(super) struct Host {
    pub mobs: mobs::Mobs,
    pub ai: mob_ai::MobAi,
    pub entities: entities::Entities,
    pub equipment: equipment::Equipment,
    pub effects: effects::Effects,
    pub tags: tags::Tags,
    pub stacks: stacks::ItemStacks,
    pub loot: container_loot::EntityLoot,
    pub presentation: client_presentation::Presentation,
    pub parts: mobs::MobPresentation,
    states: state_properties::StateProperties,
}

pub(super) static HOST: OnceLock<Host> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    for ext in [
        MobsExtension::SpawnContext,
        MobsExtension::Taming,
        MobsExtension::Advancements,
    ] {
        mobs.require_extension(ext)?;
    }
    let ai = mob_ai::require()?;
    for ext in [
        MobAiExtension::Combat,
        MobAiExtension::DamageSource,
        MobAiExtension::VanillaTempt,
        MobAiExtension::NavigationGoals,
        MobAiExtension::NavigatorSelection,
    ] {
        ai.require_extension(ext)?;
    }
    let entities = entities::require()?;
    for ext in [
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::CombatEffects,
    ] {
        entities.require_extension(ext)?;
    }
    let content = content::require()?;
    for ext in [
        WorldExtension::RawBrightness,
        WorldExtension::SkyLight,
        WorldExtension::Weather,
        WorldExtension::Random,
        WorldExtension::RandomDistributions,
        WorldExtension::MobWorldQueries,
    ] {
        content.require_extension(ext)?;
    }
    for ext in [
        InteractionExtension::MobUse,
        InteractionExtension::HandEntityTransaction,
    ] {
        interaction::require()?.require_extension(ext)?;
    }
    let equipment = equipment::require()?;
    equipment.require_living_hands()?;
    let effects = effects::require()?;
    effects.require_mob_sounds()?;
    effects.require_game_events()?;
    mobs::require_lifecycle()?;
    mob_ai::require_goal_control()?;
    let parts = mobs::require_presentation()?;
    parts.require_parts()?;
    let _ = HOST.set(Host {
        mobs,
        ai,
        entities,
        equipment,
        effects,
        parts,
        tags: tags::require()?,
        stacks: stacks::require()?,
        loot: container_loot::require_entity_loot()?,
        presentation: client_presentation::require()?,
        states: state_properties::require()?,
    });
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(missing)?;
    host.ai.replace_goals(reg, kind)?;
    host.ai.on_hurt(reg, kind, hurt)?;
    interaction::require()
        .map_err(|_| missing)?
        .on_use_mob(reg, kind, interact)?;
    register_tick(reg, kind)
}

pub(super) fn register_tick(reg: &mut Registry<'_>, kind: &str) -> Result<(), RegistrationError> {
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(reg, kind, 0, Some(tick), None)
}

fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(host) = HOST.get() else {
        return;
    };
    match host.mobs.kind(mob) {
        Some(crab::ID) => crab::tick(host, world, mob),
        Some(forgotten::ID) => forgotten::tick(host, world, mob),
        Some(WRAITH) => wraith::tick(host, world, mob),
        Some(FOXHOUND | SHIBA) => dogs::tick(host, world, mob),
        Some(stoneling::ID) => stoneling::tick(host, world, mob),
        Some(toretoise::ID) => toretoise::tick(host, world, mob),
        _ => {}
    }
}

fn hurt(world: World<'_>, mob: Entity<'_>, source: &str, _: f32) -> bool {
    let Some(host) = HOST.get() else {
        return true;
    };
    match host.mobs.kind(mob) {
        Some(crab::ID) => crab::hurt(host, mob, source),
        Some(stoneling::ID) => stoneling::hurt(host, world, mob, source),
        Some(toretoise::ID) => toretoise::hurt(host, world, mob),
        _ => true,
    }
}

fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(host), Some(mob)) = (HOST.get(), click.mob) else {
        return UseResult::Pass;
    };
    match host.mobs.kind(mob) {
        Some(crab::ID) => crab::interact(host, click, mob),
        Some(FOXHOUND | SHIBA) => dogs::interact(host, click, mob),
        Some(stoneling::ID) => stoneling::interact(host, click, mob),
        Some(toretoise::ID) => toretoise::interact(host, click, mob),
        _ => UseResult::Pass,
    }
}

pub(super) fn register_combat(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(missing)?;
    let veto = mob_ai::require_target_veto().map_err(|_| missing)?;
    veto.register(reg, allow_target)?;
    host.entities.on_any_damage_accepted(reg, strike)?;
    for (kind, config) in [(FOXHOUND, "foxhounds.json"), (WRAITH, "wraiths.json")] {
        if crate::module_enabled(config) {
            veto.register_active_filter(reg, kind, proactive)?;
            host.entities.on_damage_accepted(reg, kind, hurt_accepted)?;
        }
    }
    Ok(())
}

fn proactive(world: World<'_>, mob: Entity<'_>, candidate: Entity<'_>, _: u32) -> bool {
    match HOST.get().and_then(|host| host.mobs.kind(mob)) {
        Some(WRAITH) => wraith::can_target(world, mob),
        Some(FOXHOUND) => dogs::prey(world, candidate),
        _ => true,
    }
}

fn allow_target(world: World<'_>, mob: Entity<'_>, candidate: Entity<'_>, _: u32) -> bool {
    let Some(host) = HOST.get() else { return true };
    if host.mobs.kind(mob) == Some(WRAITH) {
        return wraith::can_target(world, mob);
    }
    mob.type_id().trim_start_matches("minecraft:") != "iron_golem"
        || host.mobs.kind(candidate) != Some(FOXHOUND)
        || host.mobs.pet_owner(candidate).is_none()
}

fn hurt_accepted(world: World<'_>, mob: Entity<'_>, _: &str, _: f32, _: f32, _: f32) {
    match HOST.get() {
        Some(host) if host.mobs.kind(mob) == Some(WRAITH) => wraith::hurt(world, mob),
        Some(host) if host.mobs.kind(mob) == Some(FOXHOUND) => dogs::wake(host, mob),
        _ => {}
    }
}

fn strike(world: World<'_>, victim: Entity<'_>, damage: &str, _: f32, _: f32, _: f32) {
    if damage != "minecraft:mob_attack" {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let Some((attacker, direct)) = host.ai.damage_source() else {
        return;
    };
    if attacker == direct {
        host.entities
            .with_entity(world, attacker, |mob| match host.mobs.kind(mob) {
                Some(WRAITH) => wraith::strike(mob, victim),
                Some(FOXHOUND) => dogs::strike(host, victim),
                _ => {}
            });
    }
}

pub(super) fn setting(value: &Value, key: &str, default: i32) -> i32 {
    value[key]
        .as_i64()
        .and_then(|n| n.try_into().ok())
        .unwrap_or(default)
}

pub(super) fn add_pool(
    reg: &mut Registry<'_>,
    kind: &str,
    category: SpawnCategory,
    group: &Value,
    biomes: &str,
    defaults: [i32; 3],
) -> Result<(), RegistrationError> {
    let weight = setting(group, "spawnWeight", defaults[0]);
    if weight <= 0 {
        return Ok(());
    }
    let min_count = setting(group, "minGroupSize", defaults[1]).clamp(1, 64);
    let max_count = setting(group, "maxGroupSize", defaults[2]).clamp(min_count, 64);
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_spawn(
            reg,
            &Spawn {
                kind,
                biomes,
                category,
                weight,
                min_count,
                max_count,
                location: SpawnLocation::OnGroundDefaultMob,
                carrier_rules: false,
            },
            super::can_spawn,
        )
}

pub(super) struct Habitat {
    max_y: i32,
    dimensions: Vec<String>,
    blacklist: bool,
}

impl Habitat {
    pub fn register(
        reg: &mut Registry<'_>,
        kind: &str,
        exclusion: &str,
        config: &Value,
        defaults: [i32; 3],
    ) -> Result<Self, RegistrationError> {
        let group = &config["spawnConfig"];
        if let Some(biomes) = Biomes::load(
            &group["biomes"],
            &["#c:is_void", "#minecraft:is_nether", "#minecraft:is_end"],
            true,
        ) {
            add_pool(
                reg,
                kind,
                SpawnCategory::Monster,
                group,
                &biomes.spawn_expression(Some(exclusion)),
                defaults,
            )?;
        }
        let dims = &config["dimensions"];
        Ok(Self {
            max_y: setting(config, "maxYLevel", 0),
            dimensions: world_generation::strings(
                dims.get("dimensions").unwrap_or(dims),
                &["minecraft:overworld"],
            ),
            blacklist: dims["isBlacklist"].as_bool().unwrap_or(false),
        })
    }

    pub fn permits(
        &self,
        world: World<'_>,
        spawn: &SpawnCheck<'_>,
        floor: u32,
        check_light: bool,
    ) -> bool {
        let pos = spawn.position;
        if pos.y > self.max_y
            || matches!(world.difficulty(), None | Some(Difficulty::Peaceful))
            || !world
                .dimension_id()
                .is_some_and(|dim| self.dimensions.iter().any(|id| id == dim) != self.blacklist)
        {
            return false;
        }
        if check_light {
            let darken = if world.is_thundering() {
                Some(10)
            } else {
                world.sky_darken()
            };
            if !world
                .sky_light(pos)
                .zip(world.random_int(32))
                .is_some_and(|(sky, roll)| i32::from(sky) <= roll)
                || darken.and_then(|value| world.raw_brightness(pos, value)) != Some(0)
            {
                return false;
            }
        }
        stone_based(floor)
    }
}

pub(super) fn stone_based(state: u32) -> bool {
    let Some(host) = HOST.get() else {
        return false;
    };
    host.states.get(state).is_some_and(|floor| {
        floor.instrument == "basedrum"
            || CONTENT
                .get()
                .and_then(|content| content.state("minecraft:stone"))
                .and_then(|state| host.states.get(state))
                .is_some_and(|stone| stone.map_color == floor.map_color)
    })
}

pub(super) fn drop_stack(host: &Host, world: World<'_>, at: [f64; 3], stack: &[u8]) -> bool {
    let horizontal = || world.random_double().unwrap_or(0.5) * 0.2 - 0.1;
    host.stacks
        .spawn(world, at, [horizontal(), 0.2, horizontal()], stack)
        .is_some()
}
