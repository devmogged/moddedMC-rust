//! Alex's Mobs 1.22.9 insect and hummingbird registrations.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_phase},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};

pub const ROACH_TICK: u64 = 11;
pub const ROACH_FOOD: u64 = 12;
pub const FLY_ANNOY: u64 = 672100;
const ROACH: &str = "alexsmobs:cockroach";
const ROACH_BREED: &str = "alexsmobs:cockroach_breedables";
const ROACH_FOOD_TAG: &str = "alexsmobs:cockroach_foodstuffs";
const ROACH_TARGET: &str = "alexsmobs:cockroach_food_target";
pub(super) const FLY: &str = "alexsmobs:fly";
const FLY_TARGET: &str = "alexsmobs:fly_annoy_target";
const FLY_BITE_COOLDOWN: &str = "alexsmobs:fly_annoy_cooldown";
const FLY_TARGET_TAG: &str = "alexsmobs:fly_hurt_targets";
const BIRD: &str = "alexsmobs:hummingbird";
const MOSQUITO: &str = "alexsmobs:crimson_mosquito";
pub(super) const ANT: &str = "alexsmobs:leafcutter_ant";

type Species = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, f64)],
);
pub const SPECIES: &[Species] = &[
    (
        "alexsmobs:hummingbird",
        "Hummingbird",
        "minecraft:parrot",
        &[
            ("minecraft:max_health", 4.),
            ("minecraft:flying_speed", 7.),
            ("minecraft:attack_damage", 0.),
            ("minecraft:movement_speed", 0.45_f32 as f64),
        ],
    ),
    (
        "alexsmobs:fly",
        "Fly",
        "minecraft:bat",
        &[
            ("minecraft:max_health", 2.),
            ("minecraft:flying_speed", 0.8_f32 as f64),
            ("minecraft:attack_damage", 1.),
            ("minecraft:movement_speed", 0.25_f32 as f64),
        ],
    ),
    (
        "alexsmobs:crimson_mosquito",
        "Crimson Mosquito",
        "minecraft:spider",
        &[
            ("minecraft:max_health", 10.),
            ("minecraft:follow_range", 32.),
            ("minecraft:armor", 0.),
            ("minecraft:attack_damage", 5.),
            ("minecraft:movement_speed", 0.25_f32 as f64),
        ],
    ),
    (
        "alexsmobs:cockroach",
        "Cockroach",
        "minecraft:rabbit",
        &[
            ("minecraft:max_health", 6.),
            ("minecraft:movement_speed", 0.35_f32 as f64),
        ],
    ),
    (
        "alexsmobs:leafcutter_ant",
        "Leafcutter Ant",
        "minecraft:rabbit",
        &[
            ("minecraft:max_health", 8.),
            ("minecraft:follow_range", 32.),
            ("minecraft:movement_speed", 0.25_f32 as f64),
            ("minecraft:attack_damage", 2.),
        ],
    ),
];

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    let items = items::require().map_err(missing)?;
    // shortcut: stock carriers supply living actors; released flight, native
    // goal replacement, geometry and client assets are separate capabilities.
    for &(id, _, carrier, attributes) in SPECIES {
        mobs.add_mob(
            reg,
            &Mob {
                id,
                carrier,
                attributes,
            },
        )?;
    }
    for kind in [FLY, BIRD, ROACH, MOSQUITO, ANT] {
        interaction::require()
            .map_err(missing)?
            .on_use_mob(reg, kind, interact)?;
    }
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ANT)?;
    for kind in [FLY, BIRD] {
        mobs.add_carrier_breeding_goal(reg, kind, 1, 1.)?;
    }
    mobs.on_bred(reg, FLY, fly_bred)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: FLY,
            key: FLY_ANNOY,
            priority: 4,
            controls: mob_ai::goal_control::MOVE,
        },
    )?;
    mobs.add_breeding_goal(reg, ROACH, 2, 1.)?;
    mobs.on_bred(reg, ROACH, roach_bred)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: ROACH,
            key: ROACH_FOOD,
            priority: 1,
            controls: mob_ai::goal_control::MOVE,
        },
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: ROACH,
            key: ROACH_TICK,
            priority: 0,
            controls: 0,
        },
    )?;
    for kind in [FLY, MOSQUITO, ANT] {
        mobs::require_lifecycle().map_err(missing)?.configure(
            reg,
            kind,
            0,
            Some(super::pack5::lifecycle_tick),
            None,
        )?;
    }
    for kind in [FLY, MOSQUITO, ROACH, ANT] {
        ai.on_hurt(reg, kind, super::hurt_veto)?;
    }
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        FLY,
        "alexsmobs:fly_idle",
        "alexsmobs:fly_hurt",
        "alexsmobs:fly_hurt",
        "",
    )?;
    for kind in [
        "alexsmobs:crimson_mosquito",
        "alexsmobs:cockroach",
        "alexsmobs:leafcutter_ant",
    ] {
        mobs.on_death(reg, kind, select_loot)?;
    }
    for (kind, category, weight, min_count, max_count, biomes) in SPAWNS {
        for biome in *biomes {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind,
                    biomes: biome,
                    category: *category,
                    weight: *weight,
                    min_count: *min_count,
                    max_count: *max_count,
                    location: SpawnLocation::OnGround,
                    carrier_rules: false,
                },
                super::spawn_rule,
            )?;
        }
    }
    for (id, display_name, model) in [
        (
            "alexsmobs:blood_sac",
            "Blood Sac",
            "minecraft:item/redstone",
        ),
        (
            "alexsmobs:cockroach_wing_fragment",
            "Cockroach Wing Fragment",
            "minecraft:item/feather",
        ),
        (
            "alexsmobs:cockroach_wing",
            "Cockroach Wing",
            "minecraft:item/phantom_membrane",
        ),
        (
            "alexsmobs:cockroach_ootheca",
            "Cockroach Ootheca",
            "minecraft:item/cocoa_beans",
        ),
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    Ok(())
}

type SpawnPool = (
    &'static str,
    SpawnCategory,
    i32,
    i32,
    i32,
    &'static [&'static str],
);
const SPAWNS: &[SpawnPool] = &[
    (
        "alexsmobs:fly",
        SpawnCategory::Ambient,
        3,
        2,
        3,
        &["#minecraft:is_overworld"],
    ),
    (
        "alexsmobs:hummingbird",
        SpawnCategory::Creature,
        19,
        7,
        7,
        &[
            "minecraft:flower_forest",
            "minecraft:sunflower_plains",
            "#minecraft:is_jungle",
            "minecraft:meadow",
            "minecraft:cherry_grove",
            "terralith:blooming_valley",
            "terralith:lavender_forest",
            "terralith:lavender_valley",
            "terralith:moonlight_grove",
            "terralith:moonlight_valley",
            "terralith:sakura_grove",
            "terralith:sakura_valley",
            "terralith:amethyst_canyon",
            "terralith:amethyst_rainforest",
            "terralith:jungle_mountains",
            "terralith:rocky_jungle",
            "terralith:tropical_jungle",
            "terralith:blooming_plateau",
            "terralith:valley_clearing",
            "terralith:orchid_swamp",
            "terralith:skylands_autumn",
            "terralith:skylands_spring",
            "terralith:skylands_summer",
        ],
    ),
    (
        "alexsmobs:crimson_mosquito",
        SpawnCategory::Monster,
        15,
        4,
        4,
        &[
            "minecraft:crimson_forest",
            "byg:crimson_gardens",
            "biomesoplenty:visceral_heap",
            "incendium:ash_barrens",
            "incendium:infernal_dunes",
        ],
    ),
    (
        "alexsmobs:cockroach",
        SpawnCategory::Ambient,
        4,
        5,
        5,
        &["#minecraft:is_overworld"],
    ),
    // Leafcutter ants originate from anthill world generation, not a mob pool.
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    effects::require()?.require_mob_sounds()?;
    mobs::require()?.require_extension(MobsExtension::AgeAndBreeding)?;
    mobs::require()?.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(MobsExtension::CarrierBreeding)?;
    mobs::require()?.require_extension(MobsExtension::ConversionSpawn)?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_loot()?.require_select_default()?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::MobUse)?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    moddedmc_api::stacks::require()?.require_pickup()?;
    moddedmc_api::stacks::require_inspection()?;
    moddedmc_api::equipment::require()?;
    moddedmc_api::crafting::require()?;
    let content = content::require()?;
    for extension in [
        WorldExtension::Surface,
        WorldExtension::SkyLight,
        WorldExtension::WeatherState,
        WorldExtension::BlockSolid,
        WorldExtension::MonsterSpawnDark,
        WorldExtension::Dimension,
    ] {
        content.require_extension(extension)?;
    }
    Ok(())
}

fn roach_state(mob: Entity<'_>) -> super::MobNbt {
    mob.data(ROACH)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        .unwrap_or_default()
}

// EntityFly.tick: conversionTime advances only in the Nether and does not
// reset when a fly returns to another dimension.
fn conversion_tick(elapsed: i32, nether: bool, first_tick: bool) -> (i32, bool) {
    let elapsed = if first_tick { 0 } else { elapsed };
    let elapsed = if nether {
        elapsed.saturating_add(1)
    } else {
        elapsed
    };
    (elapsed, nether && elapsed > 300)
}

pub(super) fn fly_annoy_goal(phase: u32, world: World<'_>, fly: Entity<'_>) -> bool {
    let (Ok(mobs), Ok(entities), Ok(ai), Some(view)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        fly.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        fly.set_opaque_data(FLY_TARGET, &[]);
        return false;
    }
    if fly.vehicle().is_some() || !mobs.passengers(fly).is_empty() {
        return false;
    }
    let position = view.position;
    if phase == goal_phase::CAN_START {
        if !world.game_time().is_some_and(|time| time % 10 == 0) && super::random(8) != 0 {
            return false;
        }
        let Ok(tags) = tags::require() else {
            return false;
        };
        let min = position.map(|coordinate| coordinate - 4.5);
        let max = position.map(|coordinate| coordinate + 5.5);
        let target = entities
            .entities_in(world, min, max, fly.id())
            .into_iter()
            .filter_map(|id| {
                entities.with_entity(world, id, |target| {
                    let kind = mobs.kind(target).unwrap_or(target.registry_id());
                    if target.flags() & entities::ENTITY_ALIVE == 0
                        || !tags.contains("entity_type", FLY_TARGET_TAG, kind)
                        || mobs.health(target).is_some_and(|(health, _)| health < 2.)
                    {
                        return None;
                    }
                    let distance = super::pack2_items::distance(position, target.view()?.position);
                    Some((mobs.uuid(target)?, distance))
                })?
            })
            .min_by(|left, right| left.1.total_cmp(&right.1));
        return target.is_some_and(|(uuid, _)| fly.set_opaque_data(FLY_TARGET, &uuid));
    }
    let Some(id) = fly
        .opaque_data(FLY_TARGET)
        .and_then(|data| <[u8; 16]>::try_from(data).ok())
        .and_then(|uuid| mobs.by_uuid(world, &uuid))
    else {
        return false;
    };
    if phase != goal_phase::TICK {
        return true;
    }
    let old_cooldown = fly
        .opaque_data(FLY_BITE_COOLDOWN)
        .and_then(|data| data.first().copied())
        .unwrap_or(0);
    let mut cooldown = old_cooldown.saturating_sub(1);
    entities.with_entity(world, id, |target| {
        let Some(target_view) = target.view() else {
            return;
        };
        if !ai.navigating(fly) {
            let offset = || super::random(3) as f64 - 1.;
            let height = target
                .body()
                .map_or(1., |body| (body.max[1] - body.min[1]).ceil());
            let [x, y, z] = target_view.position;
            ai.walk_to(fly, [x + offset(), y + offset() * height, z + offset()], 1.);
        }
        if super::pack2_items::distance(position, target_view.position).powi(2) < 3. {
            if mobs.health(target).is_some_and(|(health, _)| health > 2.) {
                if cooldown == 0 {
                    target.hurt("minecraft:generic", 1.);
                    cooldown = 100;
                }
            } else {
                fly.set_opaque_data(FLY_TARGET, &[]);
            }
        }
    });
    if cooldown != old_cooldown {
        fly.set_opaque_data(FLY_BITE_COOLDOWN, &[cooldown]);
    }
    true
}

fn conversion_active(nether: bool, no_ai: bool) -> bool {
    nether && !no_ai
}

pub(super) fn fly_tick(world: World<'_>, mob: Entity<'_>) {
    use fastnbt::Value;
    let (Ok(mobs), Ok(entities), Some(view)) = (mobs::require(), entities::require(), mob.view())
    else {
        return;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 {
        return;
    }
    mob.reset_fall_distance();
    let in_nether = world.dimension_id() == Some("minecraft:the_nether");
    let no_ai = in_nether
        && mobs::require_lifecycle()
            .ok()
            .and_then(|lifecycle| lifecycle.no_ai(mob))
            .unwrap_or_else(|| {
                super::mob_nbt(mob)
                    .is_some_and(|nbt| matches!(nbt.get("NoAI"), Some(Value::Byte(1))))
            });
    let nether = conversion_active(in_nether, no_ai);
    if nether || mobs.is_in_love(mob) == Some(true) {
        mobs.make_persistent(mob);
    }
    let mut state = mob
        .data(FLY)
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
        .unwrap_or_default();
    let elapsed = match state.get("ConversionTime") {
        Some(Value::Int(n)) => *n,
        _ => 0,
    };
    // Java does not save conversionTime. Native age starts at one on the
    // first tick of a newly constructed or reloaded entity.
    let (next, due) = conversion_tick(elapsed, nether, mob.age() == Some(1));
    if next != elapsed {
        state.insert("ConversionTime".into(), Value::Int(next));
        if !fastnbt::to_bytes(&state).is_ok_and(|bytes| mob.set_data(FLY, &bytes)) {
            return;
        }
    }
    if due {
        let converted = super::MobNbt::from([
            ("IsFromFly".into(), Value::Byte(1)),
            ("Shrinking".into(), Value::Byte(0)),
            ("MosquitoScale".into(), Value::Float(0.2)),
        ]);
        if let Ok(bytes) = fastnbt::to_bytes(&converted)
            && let Some(id) = mobs.spawn_conversion(world, MOSQUITO, view.position)
        {
            entities.with_entity(world, id, |mosquito| {
                if !mosquito.set_data(MOSQUITO, &bytes) || !mob.discard() {
                    mosquito.discard();
                } else {
                    mosquito.change(&entities::EntityChange {
                        mask: entities::SET_YAW,
                        yaw: view.yaw,
                        ..Default::default()
                    });
                    mosquito.set_pitch(view.pitch);
                    if let (Ok(fx), Some(body)) = (effects::require(), mosquito.body()) {
                        for _ in 0..4 {
                            let offset = || super::random(1 << 24) as f64 / (1 << 25) as f64;
                            fx.particles_with_options(
                                world,
                                "minecraft:entity_effect",
                                [
                                    view.position[0] + offset(),
                                    (body.min[1] + body.max[1]) * 0.5,
                                    view.position[2] + offset(),
                                ],
                                [0.; 3],
                                0.,
                                1,
                                effects::ParticleOption::EntityEffect {
                                    argb: [255, 128 + super::random(128) as u8, 0, 0],
                                },
                                None,
                            );
                        }
                    }
                    super::warped_mosco::apply_mosquito_scale(mosquito, 0.2);
                }
            });
        }
    }
}

fn flag(state: &super::MobNbt, key: &str) -> bool {
    matches!(state.get(key), Some(fastnbt::Value::Byte(1)))
}

fn save_roach(mob: Entity<'_>, state: &super::MobNbt) -> bool {
    fastnbt::to_bytes(state).is_ok_and(|bytes| mob.set_data(ROACH, &bytes))
}

fn fly_bred(_: World<'_>, _: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    if let Ok(mobs) = mobs::require() {
        mobs.make_persistent(baby);
    }
}

fn roach_bred(_: World<'_>, _: Entity<'_>, _: Entity<'_>, baby: Entity<'_>) {
    let mut state = roach_state(baby);
    state.insert("Breaded".into(), fastnbt::Value::Byte(1));
    save_roach(baby, &state);
    if let Ok(mobs) = mobs::require() {
        mobs.make_persistent(baby);
    }
}

fn roach_edible(raw: &[u8]) -> bool {
    super::pack2_items::item(raw).is_some_and(|id| super::pack2_items::tagged(ROACH_BREED, &id))
        || moddedmc_api::stacks::require_inspection().is_ok_and(|i| i.food(raw).is_some())
}

fn roach_food_bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (at.map(|v| v - 8.5), at.map(|v| v + 9.5))
}

pub fn roach_food_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    use moddedmc_api::{equipment, stacks};
    let (Ok(m), Ok(es), Ok(ai), Ok(st), Some(view)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        stacks::require(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        mob.set_opaque_data(ROACH_TARGET, &[]);
        ai.stop(mob);
        return false;
    }
    if mob.vehicle().is_some()
        || !m.passengers(mob).is_empty()
        || flag(&roach_state(mob), "Dancing")
        || !equipment::require().is_ok_and(|eq| eq.living_held_item(mob, true).is_none())
    {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if !world.game_time().is_some_and(|t| t % 10 == 0) && super::random(10) != 0 {
            return false;
        }
        let (min, max) = roach_food_bounds(view.position);
        let target = es
            .entities_in(world, min, max, mob.id())
            .into_iter()
            .filter_map(|id| {
                es.with_entity(world, id, |e| {
                    if !e.age().is_some_and(|age| age > 0)
                        || !st.entity_stack(e).is_some_and(|raw| roach_edible(&raw))
                    {
                        return None;
                    }
                    Some((
                        m.uuid(e)?,
                        super::pack2_items::distance(view.position, e.view()?.position),
                    ))
                })
                .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        return target.is_some_and(|(uuid, _)| mob.set_opaque_data(ROACH_TARGET, &uuid));
    }
    let Some(id) = mob
        .opaque_data(ROACH_TARGET)
        .and_then(|b| <[u8; 16]>::try_from(b).ok())
        .and_then(|uuid| m.by_uuid(world, &uuid))
    else {
        return false;
    };
    es.with_entity(world, id, |e| {
        let (Some(raw), Some(target)) = (st.entity_stack(e), e.view()) else {
            return false;
        };
        if !roach_edible(&raw) {
            return false;
        }
        let near = super::pack2_items::distance(view.position, target.position).powi(2) < 2.;
        if phase == goal_phase::CONTINUE {
            return near || ai.navigating(mob);
        }
        if phase == goal_phase::TICK && near {
            if let Some(taken) = st.take_one(e, &raw) {
                let item = super::pack2_items::item(&taken);
                if item.as_deref() == Some("alexsmobs:maraca") {
                    let mut state = roach_state(mob);
                    state.insert("Maracas".into(), fastnbt::Value::Byte(1));
                    save_roach(mob, &state);
                } else {
                    m.heal(mob, 5.);
                    if let Some(remainder) = moddedmc_api::crafting::require()
                        .ok()
                        .and_then(|c| c.remainder(&taken))
                    {
                        st.spawn(world, view.position, [0.; 3], &remainder);
                    }
                }
                if item
                    .as_deref()
                    .is_some_and(|id| super::pack2_items::tagged(ROACH_FOOD_TAG, id))
                {
                    let mut state = roach_state(mob);
                    state.insert("Breaded".into(), fastnbt::Value::Byte(1));
                    save_roach(mob, &state);
                    m.make_persistent(mob);
                }
                mob.set_opaque_data(ROACH_TARGET, &[]);
                ai.stop(mob);
            }
        } else if phase == goal_phase::START || phase == goal_phase::TICK {
            ai.walk_to(mob, target.position, 1.);
        }
        true
    })
    .unwrap_or(false)
}

fn next_egg() -> i32 {
    24000 + super::random(24000) as i32
}

fn egg_due(state: &mut super::MobNbt, adult: bool) -> bool {
    use fastnbt::Value;
    let time = match state.get("EggTime") {
        Some(Value::Int(time)) => *time,
        _ => next_egg(),
    };
    let time = if adult { time.saturating_sub(1) } else { time };
    state.insert("EggTime".into(), Value::Int(time));
    adult && time <= 0
}

pub fn roach_goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    use fastnbt::Value;
    if phase != goal_phase::TICK {
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Ok(mobs), Ok(entities), Some(view)) = (mobs::require(), entities::require(), mob.view())
    else {
        return false;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 {
        return false;
    }
    let mut state = roach_state(mob);
    let maracas = flag(&state, "Maracas");
    let dancing = flag(&state, "Dancing");
    // The musician broadcasts on starting and on 30% of every twentieth tick.
    if maracas {
        let timer = match state.get("MusicianTimer") {
            Some(Value::Int(n)) => (n + 1) % 20,
            _ => 1,
        };
        state.insert("MusicianTimer".into(), Value::Int(timer));
        if (!dancing || (timer == 0 && super::random(10) < 3))
            && let Some(uuid) = mobs.uuid(mob)
        {
            for id in entities.entities_matching(
                world,
                view.position.map(|n| n - 10.),
                view.position.map(|n| n + 10.),
                mob.id(),
                0,
            ) {
                entities.with_entity(world, id, |other| {
                    if mobs.kind(other) == Some(ROACH)
                        && other.flags() & entities::ENTITY_ALIVE != 0
                    {
                        let mut other_state = roach_state(other);
                        if !flag(&other_state, "Maracas") {
                            other_state.insert("MusicianId".into(), Value::Int(mob.id()));
                            other_state.insert(
                                "Musician".into(),
                                Value::ByteArray(fastnbt::ByteArray::new(
                                    uuid.into_iter().map(|b| b as i8).collect(),
                                )),
                            );
                            save_roach(other, &other_state);
                        }
                    }
                });
            }
        }
        state.insert("Dancing".into(), Value::Byte(1));
    } else {
        state.remove("MusicianTimer");
        if let (Some(Value::Int(id)), Some(Value::ByteArray(musician))) =
            (state.get("MusicianId"), state.get("Musician"))
        {
            let found = entities
                .with_entity(world, *id, |other| {
                    mobs.kind(other) == Some(ROACH)
                        && other.flags() & entities::ENTITY_ALIVE != 0
                        && mobs.uuid(other).is_some_and(|uuid| {
                            uuid.iter().map(|b| *b as i8).eq(musician.iter().copied())
                        })
                        && flag(&roach_state(other), "Maracas")
                        && other.view().is_some_and(|other| {
                            other
                                .position
                                .into_iter()
                                .zip(view.position)
                                .map(|(a, b)| (a - b).powi(2))
                                .sum::<f64>()
                                <= 100.
                        })
                })
                .unwrap_or(false);
            if !found {
                state.remove("Musician");
                state.remove("MusicianId");
            }
            state.insert("Dancing".into(), Value::Byte(i8::from(found)));
        }
    }
    // shortcut: the native persistence bit cannot be cleared by the current ABI;
    // reversible dancing persistence must be supplied by host-mob-lifecycle.
    if flag(&state, "Breaded") || flag(&state, "Headless") {
        mobs.make_persistent(mob);
    }
    if egg_due(&mut state, mobs.age(mob).is_some_and(|age| age >= 0)) {
        let stack = super::MobNbt::from([
            (
                "id".into(),
                Value::String("alexsmobs:cockroach_ootheca".into()),
            ),
            ("count".into(), Value::Int(1)),
        ]);
        if let (Ok(stacks), Ok(bytes)) =
            (moddedmc_api::stacks::require(), fastnbt::to_bytes(&stack))
        {
            stacks.spawn(world, view.position, [0.; 3], &bytes);
        }
        state.insert("EggTime".into(), Value::Int(next_egg()));
    }
    if flag(&state, "Dancing")
        && let Ok(ai) = mob_ai::require()
    {
        ai.stop(mob);
    }
    save_roach(mob, &state);
    false
}

pub fn roach_hurt(mob: Entity<'_>) {
    let Ok(mobs) = mobs::require() else {
        return;
    };
    if mobs.kind(mob) != Some(ROACH) || !mobs.health(mob).is_some_and(|(health, _)| health <= 1.) {
        return;
    }
    let mut state = roach_state(mob);
    if !flag(&state, "Headless") && super::random(3) == 0 {
        state.insert("Headless".into(), fastnbt::Value::Byte(1));
        save_roach(mob, &state);
    }
}

fn conditional_table(kind: &str, state: &super::MobNbt) -> Option<&'static str> {
    use fastnbt::Value;
    let flag = |key| matches!(state.get(key), Some(Value::Byte(1)));
    match kind {
        "alexsmobs:cockroach" if flag("Maracas") => Some(if flag("Headless") {
            "alexsmobs:entities/cockroach_maracas_headless"
        } else {
            "alexsmobs:entities/cockroach_maracas"
        }),
        "alexsmobs:crimson_mosquito" => match (
            flag("IsFromFly"),
            matches!(state.get("BloodLevel"), Some(Value::Int(n)) if *n > 0),
        ) {
            (true, true) => Some("alexsmobs:entities/crimson_mosquito_fly_full"),
            (true, false) => Some("alexsmobs:entities/crimson_mosquito_fly"),
            (false, true) => Some("alexsmobs:entities/crimson_mosquito_full"),
            _ => None,
        },
        "alexsmobs:leafcutter_ant" if flag("Queen") => {
            Some("alexsmobs:entities/leafcutter_ant_queen")
        }
        _ => None,
    }
}

fn select_loot(_: World<'_>, mob: Entity<'_>) {
    let Some(kind) = mobs::require().ok().and_then(|mobs| mobs.kind(mob)) else {
        return;
    };
    let Some(state) = mob
        .data(kind)
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
    else {
        return;
    };
    if let (Some(table), Ok(loot)) = (conditional_table(kind, &state), mobs::require_loot()) {
        loot.select_default(mob, table);
    }
}

fn ant_state(mob: Entity<'_>) -> super::MobNbt {
    mob.data(ANT)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        .unwrap_or_default()
}

fn ant_can_spawn_baby(state: &super::MobNbt) -> bool {
    flag(state, "Queen")
        && !matches!(state.get("BabyCooldown"), Some(fastnbt::Value::Int(n)) if *n != 0)
}

pub(super) fn ant_tick(world: World<'_>, mob: Entity<'_>) {
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        use mob_ai::native_goal_kind as native;
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::MELEE_ATTACK, 2, 1., ""),
            (native::WANDER, 6, 1., ""),
            (native::LOOK_AT_ENTITY, 7, 6., "minecraft:player"),
            (native::LOOK_AROUND, 8, 1., ""),
            (native::REVENGE, 1, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let queen = flag(&ant_state(mob), "Queen");
    mob.set_step_height(if queen { 1. } else { 0.5 });
    if !queen {
        super::anthill_workers::tick(world, mob);
    }
}

fn feed_ant(click: &mut UseMob<'_>, mob: Entity<'_>, m: mobs::Mobs) -> UseResult {
    let (Some(v), Ok(es), Ok(ai)) = (mob.view(), entities::require(), mob_ai::require()) else {
        return UseResult::Fail;
    };
    let mut state = ant_state(mob);
    if ant_can_spawn_baby(&state) {
        let Some(id) = m.spawn(click.world, ANT, v.position) else {
            return UseResult::Fail;
        };
        es.with_entity(click.world, id, |baby| m.set_age(baby, -24000));
        state.insert("BabyCooldown".into(), fastnbt::Value::Int(24000));
        if let Ok(bytes) = fastnbt::to_bytes(&state) {
            mob.set_data(ANT, &bytes);
        }
        m.set_age(mob, 0);
    } else {
        m.heal(mob, 3.);
    }
    ai.set_target(click.world, mob, None);
    let min = [v.position[0] - 20., v.position[1] - 6., v.position[2] - 20.];
    let max = [v.position[0] + 20., v.position[1] + 6., v.position[2] + 20.];
    for id in es.entities_in(click.world, min, max, mob.id()) {
        es.with_entity(click.world, id, |other| {
            if m.kind(other) == Some(ANT) {
                ai.set_target(click.world, other, None);
            }
        });
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}

pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Ok(mobs)) = (click.mob, mobs::require()) else {
        return UseResult::Pass;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 {
        return UseResult::Pass;
    }
    let held = click
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
        .and_then(|mut stack| match stack.remove("id") {
            Some(fastnbt::Value::String(id)) => Some(id),
            _ => None,
        });
    match mobs.kind(mob) {
        Some(ANT)
            if click.stack.count() > 0
                && held.as_deref().is_some_and(|id| {
                    tags::require().is_ok_and(|t| {
                        t.contains("item", "alexsmobs:leafcutter_ant_foodstuffs", id)
                    })
                }) =>
        {
            feed_ant(click, mob, mobs)
        }
        Some(FLY)
            if held.as_deref().is_some_and(|id| {
                tags::require()
                    .is_ok_and(|tags| tags.contains("item", "alexsmobs:fly_foodstuffs", id))
            }) && click.stack.count() > 0 =>
        {
            if !mobs.make_persistent(mob) {
                return UseResult::Fail;
            }
            mobs.heal(mob, 2.);
            if !click.creative {
                click.stack.shrink(1);
            }
            UseResult::Success
        }
        Some(kind @ (FLY | BIRD)) => {
            let Some(id) = held.as_deref() else {
                return UseResult::Pass;
            };
            let breed = if kind == FLY {
                "alexsmobs:fly_breedables"
            } else {
                "alexsmobs:hummingbird_breedables"
            };
            if super::pack2_items::tagged(breed, id) {
                if click
                    .player
                    .is_some_and(|player| mobs.feed_breeding(mob, player, &mut click.stack))
                {
                    return UseResult::Success;
                }
                return UseResult::Fail;
            }
            if kind == BIRD
                && ["minecraft:parrot_food", "minecraft:parrot_poisonous_food"]
                    .iter()
                    .any(|tag| super::pack2_items::tagged(tag, id))
            {
                return UseResult::Fail;
            }
            UseResult::Pass
        }
        Some(MOSQUITO) => super::warped_mosco::feed_mixture(click, mob, held.as_deref()),
        Some(ROACH) => {
            let result = maraca(click, mob, held.as_deref());
            if result != UseResult::Pass {
                return result;
            }
            if held
                .as_deref()
                .is_some_and(|id| super::pack2_items::tagged(ROACH_BREED, id))
            {
                return if click
                    .player
                    .is_some_and(|player| mobs.feed_breeding(mob, player, &mut click.stack))
                {
                    UseResult::Success
                } else {
                    UseResult::Fail
                };
            }
            if held
                .as_deref()
                .is_some_and(|id| mobs.is_breeding_food(mob, id))
            {
                return UseResult::Fail;
            }
            UseResult::Pass
        }
        _ => UseResult::Pass,
    }
}

pub(super) fn immune(kind: &str, damage: &str) -> bool {
    let in_tag = |tag| tags::require().is_ok_and(|tags| tags.contains("damage_type", tag, damage));
    match kind {
        FLY => damage == "minecraft:fall",
        ANT => damage == "minecraft:fall",
        "alexsmobs:crimson_mosquito" => {
            matches!(
                damage,
                "minecraft:fall" | "minecraft:drown" | "minecraft:in_wall" | "minecraft:lava"
            ) || in_tag("minecraft:is_fire")
        }
        "alexsmobs:cockroach" => {
            matches!(
                damage,
                "minecraft:fall"
                    | "minecraft:drown"
                    | "minecraft:in_wall"
                    | "minecraft:falling_anvil"
            ) || in_tag("minecraft:is_explosion")
        }
        _ => false,
    }
}

fn maraca(click: &mut UseMob<'_>, mob: Entity<'_>, held: Option<&str>) -> UseResult {
    use fastnbt::Value;
    const STATE: &str = "alexsmobs:cockroach";
    const ITEM: &str = "alexsmobs:maraca";
    let mut state = mob
        .data(STATE)
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
        .unwrap_or_default();
    let has_maracas = matches!(state.get("Maracas"), Some(Value::Byte(1)));
    if held == Some("minecraft:shears")
        && !has_maracas
        && shearable(&state, mobs::require().ok().and_then(|mobs| mobs.age(mob)))
    {
        if !click.creative {
            let Some(damaged) = click
                .stack
                .read()
                .and_then(|bytes| moddedmc_api::stacks::require().ok()?.damage(&bytes, 1))
            else {
                return UseResult::Fail;
            };
            if !click.stack.write(&damaged) {
                return UseResult::Fail;
            }
        }
        state.insert("Headless".into(), Value::Byte(1));
        if !save_roach(mob, &state) {
            return UseResult::Fail;
        }
        if let (Ok(fx), Some(view)) = (moddedmc_api::effects::require(), mob.view()) {
            fx.play_sound(
                click.world,
                view.position,
                "minecraft:entity.sheep.shear",
                moddedmc_api::effects::SOUND_PLAYERS,
                1.,
                1.,
            );
            fx.emit_game_event(
                click.world,
                "minecraft:entity_interact",
                view.position,
                Some(mob.id()),
            );
            let [x, y, z] = view.position;
            fx.particles(
                click.world,
                "minecraft:sneeze",
                [x, y + 1., z],
                [0.26, 0., 0.26],
                0.,
                3,
            );
        }
        return UseResult::Success;
    }
    let giving = held == Some(ITEM) && click.stack.count() > 0;
    if giving == has_maracas {
        return UseResult::Pass;
    }
    let old = state.clone();
    state.insert("Maracas".into(), Value::Byte(i8::from(giving)));
    if !giving {
        state.insert("Dancing".into(), Value::Byte(0));
    }
    if !fastnbt::to_bytes(&state).is_ok_and(|bytes| mob.set_data(STATE, &bytes)) {
        return UseResult::Fail;
    }
    if giving {
        click.stack.shrink(1);
    } else {
        let stack = super::MobNbt::from([
            ("id".into(), Value::String(ITEM.into())),
            ("count".into(), Value::Int(1)),
        ]);
        let spawned = mob.view().and_then(|view| {
            let bytes = fastnbt::to_bytes(&stack).ok()?;
            moddedmc_api::stacks::require()
                .ok()?
                .spawn(click.world, view.position, [0.; 3], &bytes)
        });
        if spawned.is_none() {
            if let Ok(bytes) = fastnbt::to_bytes(&old) {
                mob.set_data(STATE, &bytes);
            }
            return UseResult::Fail;
        }
    }
    UseResult::Success
}

fn shearable(state: &super::MobNbt, age: Option<i32>) -> bool {
    age.is_some_and(|age| age >= 0) && !flag(state, "Headless")
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> Option<bool> {
    let pos = check.position;
    let floor = moddedmc_api::Pos {
        y: pos.y - 1,
        ..pos
    };
    let block = || {
        let mut states = [0];
        if !world.read(&[floor], &mut states) {
            return None;
        }
        content::require()
            .ok()?
            .describe_state(states[0])
            .map(|s| s.split('[').next().unwrap_or(&s).to_owned())
    };
    let valid_floor = |tag| {
        block().is_some_and(|id| tags::require().is_ok_and(|tags| tags.contains("block", tag, &id)))
    };
    let bright = || world.raw_brightness(pos, 0).is_some_and(|light| light > 8);
    Some(match check.kind {
        "alexsmobs:fly" => {
            pos.y > 63
                && super::random(4) == 0
                && bright()
                && world.raw_brightness(pos, 15) == Some(0)
                && valid_floor("alexsmobs:fly_spawns")
        }
        "alexsmobs:hummingbird" => {
            bright()
                && (block().as_deref() == Some("minecraft:air")
                    || valid_floor("alexsmobs:hummingbird_spawns"))
        }
        "alexsmobs:crimson_mosquito" => {
            // shortcut: solid floor is the available approximation of canOcclude/isValidSpawn.
            world.in_biome(pos, "#forge:no_default_monsters") != Some(true)
                && world.block_solid(floor) == Some(true)
                && world.monster_spawn_dark(pos) == Some(true)
        }
        "alexsmobs:cockroach" => {
            if pos.y > 64
                || world.can_see_sky(pos)
                || world.in_biome(pos, "#minecraft:is_ocean") == Some(true)
                || world.in_biome(pos, "#forge:is_mushroom") == Some(true)
                || matches!(
                    check.biome,
                    "minecraft:mushroom_fields" | "minecraft:deep_dark"
                )
            {
                return Some(false);
            }
            let Some(sky) = world.sky_light(pos) else {
                return Some(false);
            };
            if u64::from(sky) > super::random(32) {
                return Some(false);
            }
            let darken = if world.weather_state().is_some_and(|s| s.thundering) {
                10
            } else {
                let Some(darken) = world.sky_darken() else {
                    return Some(false);
                };
                darken
            };
            world
                .raw_brightness(pos, darken)
                .is_some_and(|light| u64::from(light) <= super::random(8))
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastnbt::Value;

    #[test]
    fn roach_food_search_uses_offset_nine_block_cube() {
        assert_eq!(
            roach_food_bounds([0., 10., -10.]),
            ([-8.5, 1.5, -18.5], [9.5, 19.5, -0.5])
        );
    }

    #[test]
    fn fly_ignores_fall_damage_but_not_other_damage() {
        assert!(immune(FLY, "minecraft:fall"));
        for damage in [
            "minecraft:generic",
            "minecraft:drown",
            "minecraft:lava",
            "minecraft:mob_attack",
        ] {
            assert!(!immune(FLY, damage));
        }
    }

    #[test]
    fn only_adult_headed_cockroaches_can_be_sheared() {
        let mut state = super::super::MobNbt::new();
        assert!(!shearable(&state, Some(-1)));
        assert!(!shearable(&state, None));
        assert!(shearable(&state, Some(0)));
        assert!(shearable(&state, Some(6000)));
        state.insert("Headless".into(), Value::Byte(1));
        assert!(!shearable(&state, Some(0)));
    }

    #[test]
    fn fly_converts_on_nether_tick_301_and_pauses_outside() {
        assert_eq!(conversion_tick(299, true, false), (300, false));
        assert_eq!(conversion_tick(300, false, false), (300, false));
        assert_eq!(conversion_tick(300, true, false), (301, true));
        assert_eq!(conversion_tick(301, false, false), (301, false));
        assert!(!conversion_active(true, true));
        assert!(!conversion_active(false, false));
        assert!(conversion_active(true, false));
        assert_eq!(
            conversion_tick(300, conversion_active(true, true), false),
            (300, false)
        );
    }

    #[test]
    fn fly_conversion_restarts_on_the_first_native_tick_after_loading() {
        assert_eq!(conversion_tick(300, true, true), (1, false));
        assert_eq!(conversion_tick(300, false, true), (0, false));
        assert_eq!(conversion_tick(300, true, false), (301, true));
    }

    #[test]
    fn adult_egg_timer_pauses_for_babies_and_preserves_due_egg() {
        let mut state = super::super::MobNbt::from([("EggTime".into(), Value::Int(2))]);
        assert!(!egg_due(&mut state, false));
        assert_eq!(state.get("EggTime"), Some(&Value::Int(2)));
        assert!(!egg_due(&mut state, true));
        assert!(egg_due(&mut state, true));
        assert!(egg_due(&mut state, true));
        assert!((24000..48000).contains(&next_egg()));
    }

    #[test]
    fn leafcutter_queen_food_only_spawns_when_cooldown_is_zero() {
        let mut state = super::super::MobNbt::new();
        assert!(!ant_can_spawn_baby(&state));
        state.insert("Queen".into(), Value::Byte(1));
        assert!(ant_can_spawn_baby(&state));
        state.insert("BabyCooldown".into(), Value::Int(24000));
        assert!(!ant_can_spawn_baby(&state));
        assert!(immune(ANT, "minecraft:fall"));
    }

    #[test]
    fn conditional_death_tables_match_release_states() {
        let mut state = super::super::MobNbt::new();
        assert_eq!(
            conditional_table("alexsmobs:crimson_mosquito", &state),
            None
        );
        state.insert("BloodLevel".into(), Value::Int(1));
        assert_eq!(
            conditional_table("alexsmobs:crimson_mosquito", &state),
            Some("alexsmobs:entities/crimson_mosquito_full")
        );
        state.insert("IsFromFly".into(), Value::Byte(1));
        assert_eq!(
            conditional_table("alexsmobs:crimson_mosquito", &state),
            Some("alexsmobs:entities/crimson_mosquito_fly_full")
        );
        state.insert("BloodLevel".into(), Value::Int(0));
        assert_eq!(
            conditional_table("alexsmobs:crimson_mosquito", &state),
            Some("alexsmobs:entities/crimson_mosquito_fly")
        );
        state.insert("Maracas".into(), Value::Byte(1));
        assert_eq!(
            conditional_table("alexsmobs:cockroach", &state),
            Some("alexsmobs:entities/cockroach_maracas")
        );
        state.insert("Headless".into(), Value::Byte(1));
        assert_eq!(
            conditional_table("alexsmobs:cockroach", &state),
            Some("alexsmobs:entities/cockroach_maracas_headless")
        );
        state.insert("Queen".into(), Value::Byte(1));
        assert_eq!(
            conditional_table("alexsmobs:leafcutter_ant", &state),
            Some("alexsmobs:entities/leafcutter_ant_queen")
        );
    }
}
