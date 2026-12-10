//! Pack 6a: release 1.22.9 base attributes, spawning and items.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, UNLOADED_STATE, World, WorldExtension},
    effects::{self, EffectCategory, EffectInstance, EffectModifier, EffectModifierOperation},
    entities::{self, EntitiesExtension, Entity, EntityChange, EntityView},
    equipment::{self, Slot},
    interaction::{self, ItemUse, ItemUseStagePhase, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};

pub const ORCA: &str = "alexsmobs:orca";
pub const SUNBIRD: &str = "alexsmobs:sunbird";
pub const ENDERGRADE: &str = "alexsmobs:endergrade";
const GRADE_SADDLE: &str = "alexsmobs:endergrade_saddled";
const GRADE_FLIGHT: &str = "alexsmobs:endergrade_flight";
const GRADE_BITE: &str = "alexsmobs:endergrade_bite";
const GRADE_FORAGE: u64 = 6031;
const GRADE_FLOWERS: u64 = 6032;
const GRADE_BREED: u64 = 6033;
const GRADE_WANDER: u64 = 6034;
pub const SHARK: &str = "alexsmobs:hammerhead_shark";
pub const LOBSTER: &str = "alexsmobs:lobster";
const LOBSTER_VARIANT: &str = "alexsmobs:lobster_variant";
const LOBSTER_VARIANTS: [&str; 6] = ["red", "blue", "yellow", "redblue", "black", "white"];
#[derive(serde::Serialize, serde::Deserialize)]
struct LobsterVariant {
    variant: u8,
}

fn lobster_variant(roll: u64) -> u8 {
    let fraction = roll as f32 / (1 << 24) as f32;
    if f64::from(fraction) <= 0.00001 {
        5
    } else if f64::from(fraction) <= 0.00002 {
        4
    } else if fraction <= 0.05 {
        3
    } else if fraction <= 0.1 {
        2
    } else if fraction <= 0.25 {
        1
    } else {
        0
    }
}

pub(super) fn lobster_tick(world: World<'_>, mob: Entity<'_>) {
    let saved = mob
        .data(LOBSTER_VARIANT)
        .and_then(|data| fastnbt::from_bytes::<LobsterVariant>(&data).ok())
        .filter(|s| usize::from(s.variant) < LOBSTER_VARIANTS.len());
    let state = saved.unwrap_or_else(|| {
        let state = LobsterVariant {
            variant: lobster_variant(super::random(1 << 24)),
        };
        if let Ok(data) = fastnbt::to_bytes(&state) {
            mob.set_data(LOBSTER_VARIANT, &data);
        }
        state
    });
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(world, mob, "", LOBSTER_VARIANTS[usize::from(state.variant)]);
    }
}
const BLESSING: &str = "alexsmobs:sunbird_blessing";
const CURSE: &str = "alexsmobs:sunbird_curse";
const MIGHT: &str = "alexsmobs:orcas_might";
const OILED: &str = "alexsmobs:oiled";
const FISH_OIL: &str = "alexsmobs:fish_oil";
const FISH_OIL_REMAINDER: &str = "minecraft:glass_bottle";

pub fn is_species(kind: &str) -> bool {
    matches!(kind, ORCA | SUNBIRD | ENDERGRADE | SHARK | LOBSTER)
}

struct Species {
    kind: &'static str,
    carrier: &'static str,
    dimensions: [f32; 3],
    attributes: &'static [(&'static str, f64)],
    biomes: &'static [&'static str],
    category: SpawnCategory,
    location: SpawnLocation,
    weight: i32,
    group: (i32, i32),
}

// AMEntityRegistry, AMWorldRegistry, AMConfig, each entity's bakeAttributes
// and DefaultBiomes. The existing ABI takes a single biome selector.
// shortcut: use vanilla members of the Forge temperature intersections until
// host-spawn-config supports arbitrary tag intersections and reload.
const SPECIES: &[Species] = &[
    Species {
        kind: ORCA,
        carrier: "minecraft:dolphin",
        dimensions: [3.75, 1.75, 1.],
        attributes: &[
            ("minecraft:max_health", 60.0),
            ("minecraft:follow_range", 64.0),
            ("minecraft:armor", 0.0),
            ("minecraft:attack_damage", 10.0),
            ("minecraft:knockback_resistance", 0.7_f32 as f64),
            ("minecraft:movement_speed", 1.35_f32 as f64),
        ],
        biomes: &[
            "minecraft:cold_ocean",
            "minecraft:deep_cold_ocean",
            "minecraft:frozen_ocean",
            "minecraft:deep_frozen_ocean",
        ],
        category: SpawnCategory::WaterCreature,
        location: SpawnLocation::InWater,
        weight: 2,
        group: (3, 4),
    },
    Species {
        kind: SUNBIRD,
        carrier: "minecraft:parrot",
        dimensions: [2.75, 1.5, 1.275],
        attributes: &[
            ("minecraft:max_health", 20.0),
            ("minecraft:follow_range", 64.0),
            ("minecraft:attack_damage", 2.0),
            ("minecraft:movement_speed", 1.0),
        ],
        biomes: &[
            "minecraft:snowy_slopes",
            "minecraft:frozen_peaks",
            "minecraft:jagged_peaks",
            "minecraft:stony_peaks",
            "minecraft:meadow",
            "minecraft:grove",
            "terralith:blooming_valley",
            "terralith:emerald_peaks",
            "terralith:painted_mountains",
            "terralith:rocky_mountains",
            "terralith:scarlet_mountains",
            "terralith:stony_spires",
            "terralith:volcanic_crater",
            "terralith:volcanic_peaks",
            "terralith:skylands_autumn",
            "terralith:skylands_spring",
            "terralith:skylands_summer",
            "terralith:skylands_winter",
            "terralith:savanna_badlands",
            "terralith:savanna_slopes",
            "terralith:yellowstone",
            "terralith:yosemite_cliffs",
            "terralith:bryce_canyon",
            "terralith:jungle_mountains",
            "terralith:haze_mountain",
            "terralith:windswept_spires",
            "terralith:desert_spires",
            "terralith:desert_canyon",
            "terralith:basalt_cliffs",
            "terralith:granite_cliffs",
            "terralith:white_cliffs",
        ],
        category: SpawnCategory::Creature,
        location: SpawnLocation::Unrestricted,
        weight: 5,
        group: (1, 1),
    },
    Species {
        kind: ENDERGRADE,
        carrier: "minecraft:pig",
        dimensions: [0.95, 0.85, 0.7225],
        attributes: &[
            ("minecraft:max_health", 20.0),
            ("minecraft:armor", 0.0),
            ("minecraft:attack_damage", 2.0),
            ("minecraft:movement_speed", 0.15_f32 as f64),
        ],
        biomes: &[
            "minecraft:end_highlands",
            "minecraft:end_midlands",
            "minecraft:end_barrens",
            "minecraft:small_end_islands",
        ],
        category: SpawnCategory::Creature,
        location: SpawnLocation::Unrestricted,
        weight: 10,
        group: (2, 6),
    },
    Species {
        kind: SHARK,
        carrier: "minecraft:cod",
        dimensions: [2.4, 1.25, 1.0625],
        attributes: &[
            ("minecraft:max_health", 30.0),
            ("minecraft:armor", 0.0),
            ("minecraft:attack_damage", 5.0),
            ("minecraft:movement_speed", 0.5_f32 as f64),
        ],
        biomes: &[
            "minecraft:warm_ocean",
            "minecraft:lukewarm_ocean",
            "minecraft:deep_lukewarm_ocean",
        ],
        category: SpawnCategory::WaterCreature,
        location: SpawnLocation::InWater,
        weight: 8,
        group: (2, 3),
    },
    Species {
        kind: LOBSTER,
        carrier: "minecraft:cod",
        dimensions: [0.7, 0.4, 0.34],
        attributes: &[
            ("minecraft:max_health", 5.0),
            ("minecraft:armor", 2.0),
            ("minecraft:attack_damage", 2.0),
            ("minecraft:movement_speed", 0.15_f32 as f64),
        ],
        biomes: &[
            "#minecraft:is_beach",
            "terralith:gravel_beach",
            "minecraft:stony_shore",
        ],
        category: SpawnCategory::WaterAmbient,
        location: SpawnLocation::InWater,
        weight: 7,
        group: (3, 5),
    },
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::DescribeState)?;
    content::require()?.require_extension(WorldExtension::Destroy)?;
    content::require()?.require_extension(WorldExtension::CollisionShape)?;
    content::require()?.require_extension(WorldExtension::CompareState)?;
    mobs::require_fish_buckets()?;
    items::require_arrow_ammo()?.require_post_hit()?;
    items::require_defaults()?;
    items::require()?.require_crafting_remainder()?;
    effects::require()?.require_custom_effects()?;
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    content::require()?.require_extension(WorldExtension::LocalRain)?;
    content::require()?.require_extension(WorldExtension::Surface)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerFlight)?;
    entities::require()?.require_extension(EntitiesExtension::CombatEffects)?;
    entities::require()?.require_extension(EntitiesExtension::Data)?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    let effects = effects::require()?;
    effects.require_mob_sounds()?;
    effects.require_game_events()?;
    entities::require()?.require_extension(EntitiesExtension::Carriers)?;
    equipment::require()?.require_living_hands()?;
    equipment::require()?.require_living_actions()?;
    stacks::require()?.require_pickup()?;
    tags::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    // shortcut: carrier movement, models and goals are placeholders pending the
    // native lifecycle, navigation and client asset capabilities.
    for species in SPECIES {
        mobs.add_mob(
            reg,
            &Mob {
                id: species.kind,
                carrier: species.carrier,
                attributes: species.attributes,
            },
        )?;
        entities::require().map_err(missing)?.mob_geometry(
            reg,
            species.kind,
            species.dimensions,
            false,
            "",
        )?;
        for &biomes in species.biomes {
            mobs.add_spawn(
                reg,
                &Spawn {
                    kind: species.kind,
                    biomes,
                    category: species.category,
                    weight: species.weight,
                    min_count: species.group.0,
                    max_count: species.group.1,
                    location: species.location,
                    carrier_rules: false,
                },
                super::spawn_rule,
            )?;
        }
    }
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, SUNBIRD, super::hurt_veto)?;
    mob_ai::require()
        .map_err(missing)?
        .replace_goals(reg, SUNBIRD)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        SUNBIRD,
        "alexsmobs:sunbird_idle",
        "alexsmobs:sunbird_hurt",
        "alexsmobs:sunbird_hurt",
        "",
    )?;
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, LOBSTER, super::hurt_veto)?;
    super::sunbird::register(reg)?;
    let lifecycle = mobs::require_lifecycle().map_err(missing)?;
    for kind in [LOBSTER, SUNBIRD, ENDERGRADE, SHARK] {
        lifecycle.configure(reg, kind, 0, Some(super::pack5::lifecycle_tick), None)?;
    }
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        LOBSTER,
        "",
        "alexsmobs:lobster_hurt",
        "alexsmobs:lobster_hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ORCA,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        ORCA,
        "alexsmobs:orca_idle",
        "alexsmobs:orca_hurt",
        "alexsmobs:orca_die",
        "",
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        ENDERGRADE,
        "",
        "alexsmobs:endergrade_hurt",
        "alexsmobs:endergrade_hurt",
        "",
    )?;
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, ENDERGRADE, super::hurt_veto)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ENDERGRADE)?;
    mobs::require()
        .map_err(missing)?
        .on_death(reg, ENDERGRADE, super::pack5::komodo_death)?;
    for (key, priority) in [
        (GRADE_FORAGE, 0),
        (GRADE_FLOWERS, 1),
        (GRADE_BREED, 2),
        (GRADE_WANDER, 4),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: ENDERGRADE,
                key,
                priority,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, ENDERGRADE, super::pack5::use_pet)?;
    let effects = effects::require().map_err(missing)?;
    effects.register_custom_effect(reg, OILED, EffectCategory::Beneficial, 0xffe89c, &[], oiled)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: FISH_OIL,
            display_name: "Fish Oil",
            carrier: "minecraft:paper",
            model: "minecraft:item/honey_bottle",
        },
        &fastnbt::to_bytes(&fish_oil_defaults())
            .map_err(|_| RegistrationError::InvalidDefinition)?,
    )?;
    items::require()
        .map_err(missing)?
        .crafting_remainder(reg, FISH_OIL, FISH_OIL_REMAINDER)?;
    effects.register_custom_effect(
        reg,
        BLESSING,
        EffectCategory::Beneficial,
        0xffeab9,
        &[],
        blessing,
    )?;
    effects.register_custom_effect(reg, CURSE, EffectCategory::Harmful, 0xffeab9, &[], curse)?;
    effects.register_custom_effect(
        reg,
        MIGHT,
        EffectCategory::Beneficial,
        0x4a4a52,
        &[EffectModifier {
            attribute: "minecraft:attack_speed",
            id: "alexsmobs:orcas_might",
            amount: 3.0,
            operation: EffectModifierOperation::AddValue,
        }],
        might,
    )?;
    let items = items::require().map_err(missing)?;
    for (id, display_name, carrier, model) in [
        (
            "alexsmobs:halo",
            "Halo",
            "minecraft:paper",
            "minecraft:item/gold_nugget",
        ),
        (
            "alexsmobs:shark_tooth_arrow",
            "Shark Tooth Arrow",
            "minecraft:arrow",
            "minecraft:item/arrow",
        ),
        (
            "alexsmobs:lobster_bucket",
            "Bucket of Lobster",
            "minecraft:cod_bucket",
            "minecraft:item/cod_bucket",
        ),
    ] {
        items.add_item(
            reg,
            &Item {
                id,
                display_name,
                carrier,
                model,
            },
        )?;
    }
    // The released item is an ordinary, nondamageable stack of size one.
    let defaults = fastnbt::to_bytes(&std::collections::HashMap::from([
        ("id", fastnbt::Value::String("minecraft:paper".into())),
        (
            "components",
            fastnbt::Value::Compound(std::collections::HashMap::from([(
                "minecraft:max_stack_size".into(),
                fastnbt::Value::Int(1),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: "alexsmobs:chorus_on_a_stick",
            display_name: "Chorus Fruit on a Stick",
            carrier: "minecraft:paper",
            model: "minecraft:item/carrot_on_a_stick",
        },
        &defaults,
    )?;
    mobs::require_fish_buckets().map_err(missing)?.bind(
        reg,
        "alexsmobs:lobster_bucket",
        LOBSTER,
    )?;
    // The source Arrow.isInWater always returns false, retaining ordinary
    // air drag in water. The native binding retains pickup item identity.
    items::require_arrow_ammo().map_err(missing)?.bind(
        reg,
        "alexsmobs:shark_tooth_arrow",
        1.0,
        0.99_f32 as f64,
        arrow_hurt,
    )?;
    items::require_arrow_ammo()
        .map_err(missing)?
        .bind_post_hit(reg, "alexsmobs:shark_tooth_arrow", shark_tooth_post_hit)?;
    Ok(())
}

fn arrow_hurt(_: &str, _: Entity<'_>) {}

fn shark_tooth_post_hit(
    _: &str,
    target: Entity<'_>,
    base_damage: f64,
    breathes_underwater: bool,
) -> moddedmc_api::abi::ArrowPostHit {
    let kind = mobs::require()
        .ok()
        .and_then(|m| m.kind(target))
        .unwrap_or_else(|| target.registry_id());
    let (aquatic, undead) = tags::require().ok().map_or((false, false), |tags| {
        (
            tags.contains("entity_type", "minecraft:aquatic", kind),
            tags.contains("entity_type", "minecraft:undead", kind),
        )
    });
    let bonus = matches!(kind, ORCA | SHARK | LOBSTER | "minecraft:drowned")
        || aquatic
        || (!undead && breathes_underwater && !matches!(kind, SUNBIRD | ENDERGRADE));
    moddedmc_api::abi::ArrowPostHit {
        bonus_damage: if bonus { 7.0 } else { 0.0 },
        blocking_item_damage: if base_damage >= 3.0 {
            (base_damage.floor() as u32).saturating_add(1)
        } else {
            0
        },
    }
}

fn might(_: World<'_>, _: Entity<'_>, _: EffectInstance) -> bool {
    true
}

fn set_vertical(entity: Entity<'_>, mut motion: [f64; 3], vertical: f64) {
    motion[1] = vertical;
    entity.change(&entities::EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
}

// AMItemRegistry.java:103; ItemFishOil.java:23–66.
fn fish_oil_defaults() -> super::MobNbt {
    use fastnbt::Value;
    fn map<const N: usize>(fields: [(&str, Value); N]) -> Value {
        Value::Compound(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }
    let string = |s: &str| Value::String(s.to_owned());
    super::MobNbt::from([
        ("id".into(), string("minecraft:paper")),
        (
            "components".into(),
            map([
                (
                    "minecraft:food",
                    map([
                        ("nutrition", Value::Int(0)),
                        ("saturation", Value::Float(0.)),
                        ("can_always_eat", Value::Byte(1)),
                    ]),
                ),
                (
                    "minecraft:consumable",
                    map([
                        ("consume_seconds", Value::Float(2.)),
                        ("animation", string("drink")),
                        ("sound", string("minecraft:item.honey_bottle.drink")),
                        ("has_consume_particles", Value::Byte(0)),
                    ]),
                ),
                (
                    "minecraft:use_remainder",
                    map([("id", string(FISH_OIL_REMAINDER)), ("count", Value::Int(1))]),
                ),
            ]),
        ),
    ])
}

// Leave native consumption and remainder handling in charge. The registered
// custom effect is only resolved at runtime, after content registration.
pub fn finish_fish_oil(ctx: &ItemUse<'_, ItemUseStagePhase>) {
    if ctx.item == FISH_OIL
        && ctx.phase == ItemUseStagePhase::Finish
        && super::config::fish_oil_meme()
        && let Some(player) = ctx.player
    {
        player.add_effect(OILED, 1200, 0, false, true);
    }
}

// EffectOiled.java:14–30: lift, then airborne damping; sneaking resets fall distance.
fn oiled_motion(vertical: f64, sneaking: bool, grounded: bool) -> f64 {
    let vertical = if sneaking { vertical } else { vertical + 0.1 };
    if grounded { vertical } else { vertical * 0.9 }
}

fn oiled(world: World<'_>, entity: Entity<'_>, _: EffectInstance) -> bool {
    if let Some(view) = entity.view() {
        let wet = entity
            .water_contact()
            .is_some_and(|(body, eyes, _)| body || eyes)
            || super::raining_on(world, entity, view.position);
        if wet {
            let sneaking = entity.flags() & entities::ENTITY_SNEAKING != 0;
            if sneaking {
                entity.reset_fall_distance();
            }
            set_vertical(
                entity,
                view.motion,
                oiled_motion(view.motion[1], sneaking, view.on_ground),
            );
        }
    }
    true
}

// EntityEndergrade.isNoGravity and checkFallDamage are unconditional, even
// when the animal is idle or being ridden.
pub fn endergrade_tick(world: World<'_>, grade: Entity<'_>) {
    if let Ok(mobs) = mobs::require() {
        mobs.set_no_gravity(grade, true);
    }
    grade.reset_fall_distance();
    endergrade_ride(world, grade);
    if let Ok(presentation) = mobs::require_presentation() {
        let biting = grade
            .opaque_data(GRADE_BITE)
            .and_then(|bytes| <[u8; 8]>::try_from(bytes).ok())
            .map(i64::from_le_bytes)
            .zip(world.game_time())
            .is_some_and(|(end, now)| now < end);
        presentation.set(
            world,
            grade,
            if biting { "bite" } else { "" },
            if saddled(grade) { "saddled" } else { "" },
        );
    }
    if let Some(view) = grade.view()
        && let Some(velocity) = endergrade_trail(view.motion, view.body_yaw)
        && let Some(body) = grade.body()
        && let Ok(effects) = effects::require()
    {
        let offset = |axis: usize| {
            (body.max[axis] - body.min[axis])
                * (super::random(1 << 24) as f64 / (1 << 24) as f64 - 0.5)
        };
        // A zero particle count sends one particle with the specified velocity.
        effects.particles(
            world,
            "minecraft:end_rod",
            [
                view.position[0] + offset(0),
                view.position[1] + 0.3,
                view.position[2] + offset(2),
            ],
            velocity,
            1.0,
            0,
        );
    }
}

fn endergrade_forage(phase: u32, world: World<'_>, grade: Entity<'_>) -> bool {
    const TARGET: &str = "alexsmobs:endergrade_food_target";
    let (Ok(mobs), Ok(entities), Ok(stacks), Ok(equipment), Some(view)) = (
        mobs::require(),
        entities::require(),
        stacks::require(),
        equipment::require(),
        grade.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP || equipment.living_held_item(grade, true).is_some() {
        if grade
            .opaque_data(TARGET)
            .is_some_and(|bytes| !bytes.is_empty())
        {
            grade.set_opaque_data(TARGET, &[]);
        }
        return false;
    }
    let accepts = |stack: &[u8]| {
        super::pack2_items::item(stack).is_some_and(|item| {
            super::pack2_items::tagged("alexsmobs:endergrade_foodstuffs", &item)
        })
    };
    let current = grade
        .opaque_data(TARGET)
        .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok());
    let target = current
        .as_ref()
        .and_then(|uuid| mobs.by_uuid(world, uuid))
        .or_else(|| {
            if phase != goal_phase::CAN_START
                || (!world.game_time().is_some_and(|time| time % 10 == 0) && super::random(10) != 0)
            {
                return None;
            }
            let center = view.position.map(|axis| axis + 0.5);
            entities
                .entities_matching(
                    world,
                    center.map(|v| v - 9.),
                    center.map(|v| v + 9.),
                    grade.id(),
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                )
                .into_iter()
                .filter_map(|id| {
                    entities
                        .with_entity(world, id, |food| {
                            let at = food.view()?.position;
                            stacks.entity_stack(food).filter(|stack| accepts(stack))?;
                            Some((id, super::pack2_items::distance(view.position, at)))
                        })
                        .flatten()
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id)
        });
    let Some(target) = target else {
        if current.is_some() {
            grade.set_opaque_data(TARGET, &[]);
        }
        return false;
    };
    let active = entities
        .with_entity(world, target, |food| {
            let (Some(food_view), Some(stack)) = (food.view(), stacks.entity_stack(food)) else {
                return false;
            };
            if !accepts(&stack) {
                return false;
            }
            if phase == goal_phase::CAN_START {
                return mobs
                    .uuid(food)
                    .is_some_and(|uuid| grade.set_opaque_data(TARGET, &uuid));
            }
            if phase == goal_phase::CONTINUE {
                return true;
            }
            if phase != goal_phase::TICK {
                return false;
            }
            let distance = super::pack2_items::distance(view.position, food_view.position);
            if distance < 2.0_f64.sqrt() {
                if let Some(single) = stacks.take_one(food, &stack) {
                    if equipment.set_living_equipment(grade, Slot::MainHand, Some(&single), false) {
                        endergrade_bite(world, grade);
                        mobs.heal(grade, 5.);
                        world.emit_game_event("minecraft:eat", view.position, Some(grade.id()));
                        super::desert::mob_sound(world, grade, "minecraft:entity.cat.eat", 1.);
                    } else {
                        stacks.spawn(world, food_view.position, [0.; 3], &single);
                    }
                }
                return false;
            }
            endergrade_fly_toward(
                grade,
                view,
                food_view.position,
                mobs.passengers(grade).is_empty(),
            );
            if let Some(uuid) = mobs.uuid(food)
                && current != Some(uuid)
            {
                grade.set_opaque_data(TARGET, &uuid);
            }
            true
        })
        .unwrap_or(false);
    if !active && current.is_some() {
        grade.set_opaque_data(TARGET, &[]);
    }
    active
}

pub(super) fn endergrade_fly_toward(
    grade: Entity<'_>,
    view: EntityView,
    goal: [f64; 3],
    unmounted: bool,
) {
    if let Ok(ai) = mob_ai::require() {
        ai.stop(grade);
    }
    let distance = super::pack2_items::distance(view.position, goal);
    let size = grade.body().map_or(1., |body| {
        (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.
    });
    let motion = if distance < size || distance <= f64::EPSILON {
        view.motion.map(|axis| axis * 0.5)
    } else {
        let speed = if unmounted { 0.005 } else { 0.0075 };
        std::array::from_fn(|i| view.motion[i] + (goal[i] - view.position[i]) * speed / distance)
    };
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    grade.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct EndergradeFlowerGoal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target: Option<[i32; 3]>,
    next_search: i64,
    deadline: i64,
    idle: u8,
}

fn endergrade_break_flowers(phase: u32, world: World<'_>, grade: Entity<'_>) -> bool {
    const FLOWER_GOAL: &str = "alexsmobs:endergrade_flower_goal";
    let (Ok(mobs), Ok(ai), Ok(content), Ok(tags), Some(view), Some(now)) = (
        mobs::require(),
        mob_ai::require(),
        content::require(),
        tags::require(),
        grade.view(),
        world.game_time(),
    ) else {
        return false;
    };
    if mobs.age(grade).is_none_or(|age| age < 0) {
        return false;
    }
    let mut state = grade
        .data(FLOWER_GOAL)
        .and_then(|bytes| fastnbt::from_bytes::<EndergradeFlowerGoal>(&bytes).ok())
        .unwrap_or_default();
    let previous = state;
    if phase == goal_phase::STOP {
        state.target = None;
        state.idle = 0;
        if let Ok(bytes) = fastnbt::to_bytes(&state) {
            grade.set_data(FLOWER_GOAL, &bytes);
        }
        return false;
    }
    let accepts = |state| {
        state != UNLOADED_STATE
            && content.describe_state(state).is_some_and(|block| {
                tags.contains(
                    "block",
                    "alexsmobs:endergrade_breakables",
                    block.split('[').next().unwrap_or(&block),
                )
            })
    };
    let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
    if state.target.is_none() {
        if phase != goal_phase::CAN_START || now < state.next_search {
            return false;
        }
        state.next_search = now.saturating_add(200 + super::random(200) as i64);
        state.deadline = now.saturating_add(1200);
        state.target = find_endergrade_flower(world, Pos { x, y, z }, accepts)
            .map(|pos| [pos.x, pos.y, pos.z]);
    }
    if let Some([tx, ty, tz]) = state.target {
        let target = Pos {
            x: tx,
            y: ty,
            z: tz,
        };
        let mut block = [UNLOADED_STATE];
        if now >= state.deadline || !world.read(&[target], &mut block) || !accepts(block[0]) {
            state.target = None;
            state.idle = 0;
        } else if phase == goal_phase::TICK {
            let center = [f64::from(tx) + 0.5, f64::from(ty), f64::from(tz) + 0.5];
            let horizontal = f64::from(view.position[0] as i32 - tx)
                .hypot(f64::from(view.position[2] as i32 - tz));
            if horizontal < 2. && (view.position[1] - center[1]).abs() <= 2. {
                ai.stop(grade);
                ai.look_at(grade, center);
                if state.idle == 20 {
                    endergrade_bite(world, grade);
                    world.destroy(target, true);
                    state.target = None;
                    state.idle = 0;
                } else {
                    state.idle += 1;
                }
            } else {
                endergrade_fly_toward(
                    grade,
                    view,
                    [center[0], center[1] - 0.5, center[2]],
                    mobs.passengers(grade).is_empty(),
                );
            }
        }
    }
    if state != previous
        && let Ok(bytes) = fastnbt::to_bytes(&state)
    {
        grade.set_data(FLOWER_GOAL, &bytes);
    }
    state.target.is_some()
}

fn saddled(grade: Entity<'_>) -> bool {
    grade.opaque_data(GRADE_SADDLE).as_deref() == Some(&[1])
}

fn endergrade_bite(world: World<'_>, grade: Entity<'_>) {
    if let Some(now) = world.game_time() {
        grade.set_opaque_data(GRADE_BITE, &now.saturating_add(5).to_le_bytes());
    }
}

pub(super) fn endergrade_death(world: World<'_>, grade: Entity<'_>) {
    if saddled(grade)
        && grade.set_opaque_data(GRADE_SADDLE, &[])
        && !super::pack5::drop_komodo_saddle(world, grade)
    {
        grade.set_opaque_data(GRADE_SADDLE, &[1]);
    }
}

pub(super) fn use_endergrade(
    click: &mut UseMob<'_>,
    grade: Entity<'_>,
    player: Entity<'_>,
    item: &str,
) -> UseResult {
    let Ok(mobs) = mobs::require() else {
        return UseResult::Fail;
    };
    if item == "minecraft:saddle" && !saddled(grade) {
        if !grade.set_opaque_data(GRADE_SADDLE, &[1]) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    }
    if super::pack2_items::tagged("alexsmobs:endergrade_breedables", item) {
        let fed = if grade.remove_effect("alexsmobs:ender_flu") == Some(true) {
            mobs.heal(grade, 8.);
            true
        } else {
            match mobs.age(grade) {
                Some(age) if age < 0 => mobs.set_age(grade, super::pack5::fed_baby_age(age)),
                Some(0) if mobs.is_in_love(grade) == Some(false) => mobs.set_love_ticks(grade, 600),
                _ => false,
            }
        };
        if fed {
            if !click.creative {
                click.stack.shrink(1);
            }
            return UseResult::Success;
        }
        return UseResult::Consume;
    }
    if !click.sneaking && saddled(grade) && mobs.passengers(grade).is_empty() {
        if let Some(body) = grade.body() {
            mobs.set_seat_offset(grade, 0, [0., body.max[1] - body.min[1] - 0.1, -0.25]);
        }
        if player.start_riding(grade.id(), false) {
            return UseResult::Success;
        }
    }
    UseResult::Consume
}

fn endergrade_controller(world: World<'_>, grade: Entity<'_>) -> Option<i32> {
    let (Ok(mobs), Ok(entities), Ok(equipment)) =
        (mobs::require(), entities::require(), equipment::require())
    else {
        return None;
    };
    if !saddled(grade) {
        return None;
    }
    mobs.passengers(grade).into_iter().find(|id| {
        entities.with_entity(world, *id, |rider| {
            mobs.player_input(rider).is_some()
                && [true, false].into_iter().any(|main| {
                    equipment.living_held_item(rider, main).is_some_and(|item| {
                        super::pack2_items::tagged("alexsmobs:endergrade_follows", &item)
                    })
                })
        }) == Some(true)
    })
}

fn endergrade_ride(world: World<'_>, grade: Entity<'_>) {
    let (Some(id), Ok(mobs), Ok(entities), Ok(ai), Some(view)) = (
        endergrade_controller(world, grade),
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        grade.view(),
    ) else {
        return;
    };
    entities.with_entity(world, id, |rider| {
        let (Some(input), Some(rider_view)) = (mobs.player_input(rider), rider.view()) else {
            return;
        };
        ai.stop(grade);
        let axis = |positive, negative| {
            f64::from(i32::from(input & positive != 0) - i32::from(input & negative != 0))
        };
        let forward = axis(mobs::PLAYER_INPUT_FORWARD, mobs::PLAYER_INPUT_BACKWARD);
        let strafe = axis(mobs::PLAYER_INPUT_LEFT, mobs::PLAYER_INPUT_RIGHT);
        grade.change(&EntityChange {
            mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
            yaw: rider_view.yaw,
            body_yaw: rider_view.yaw,
            head_yaw: rider_view.yaw,
            ..Default::default()
        });
        grade.set_pitch(rider_view.pitch * 0.25);
        grade.set_step_height(1.);
        if forward != 0.
            && let Ok(physics) = mobs::require_physics()
        {
            let speed = grade
                .attribute_value("minecraft:movement_speed")
                .unwrap_or(0.3)
                * if view.on_ground { 0.2 } else { 0.8 };
            physics.move_relative(
                grade,
                [
                    strafe,
                    -f64::from(rider_view.pitch).to_radians().sin() * 0.35 * forward.signum(),
                    forward,
                ],
                speed,
            );
        }
    });
}

pub(super) fn owns_endergrade_goal(key: u64) -> bool {
    matches!(
        key,
        GRADE_FORAGE | GRADE_FLOWERS | GRADE_BREED | GRADE_WANDER
    )
}

pub(super) fn endergrade_goal(phase: u32, key: u64, world: World<'_>, grade: Entity<'_>) -> bool {
    if phase != goal_phase::STOP && endergrade_controller(world, grade).is_some() {
        return false;
    }
    match key {
        GRADE_FORAGE => endergrade_forage(phase, world, grade),
        GRADE_FLOWERS => endergrade_break_flowers(phase, world, grade),
        GRADE_BREED => super::pack5::breed(phase, world, grade, ENDERGRADE),
        GRADE_WANDER => endergrade_wander(phase, world, grade),
        _ => false,
    }
}

fn endergrade_wander(phase: u32, world: World<'_>, grade: Entity<'_>) -> bool {
    let (Some(view), Ok(mobs)) = (grade.view(), mobs::require()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        grade.set_opaque_data(GRADE_FLIGHT, &[]);
        return false;
    }
    if phase == goal_phase::CAN_START {
        let radius = (1 + super::random(5)) as f64;
        let offset =
            super::random(1000) as f64 / 1000. * if super::random(2) == 0 { -1. } else { 1. };
        let angle = f64::from(view.body_yaw).to_radians() + std::f64::consts::PI + offset;
        let mut ground = Pos {
            x: (view.position[0] + radius * angle.sin()).floor() as i32,
            y: view.position[1].floor() as i32,
            z: (view.position[2] + radius * angle.cos()).floor() as i32,
        };
        let mut state = [UNLOADED_STATE];
        let Ok(content) = content::require() else {
            return false;
        };
        while ground.y > 1 {
            if !world.read(&[ground], &mut state) || state[0] == UNLOADED_STATE {
                return false;
            }
            if content.describe_state(state[0]).is_none_or(|s| {
                !matches!(
                    s.split('[').next(),
                    Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
                )
            }) {
                break;
            }
            ground.y -= 1;
        }
        if ground.y <= 1 {
            ground.y = world.sea_level().unwrap_or(63);
        }
        let target = [
            ground.x as f64 + 0.5,
            (ground.y + 1 + super::random(6) as i32) as f64 + 0.5,
            ground.z as f64 + 0.5,
        ];
        let mut eye = view.position;
        eye[1] += grade.eye_height().unwrap_or(0.72);
        return super::pack2_items::distance(view.position, target).powi(2) > 6.
            && world
                .raycast(eye, target, Some(grade.id()))
                .is_some_and(|(block, _)| block.is_none())
            && serde_json::to_vec(&target)
                .is_ok_and(|bytes| grade.set_opaque_data(GRADE_FLIGHT, &bytes));
    }
    let Some(target) = grade
        .opaque_data(GRADE_FLIGHT)
        .and_then(|bytes| serde_json::from_slice::<[f64; 3]>(&bytes).ok())
    else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return super::pack2_items::distance(view.position, target).powi(2) > 2.4
            && mobs.movement_collided(grade) != Some(true);
    }
    if phase == goal_phase::TICK {
        endergrade_fly_toward(grade, view, target, mobs.passengers(grade).is_empty());
    }
    false
}

fn find_endergrade_flower(
    world: World<'_>,
    origin: Pos,
    accepts: impl Fn(u32) -> bool,
) -> Option<Pos> {
    let mut eligible = std::collections::HashMap::new();
    let mut positions = Vec::new();
    let mut states = [UNLOADED_STATE; 1024];
    for radius in 0_i32..=32 {
        positions.clear();
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if dx.abs().max(dz.abs()) == radius {
                    positions.extend((-8..=8).map(|dy| Pos {
                        x: origin.x + dx,
                        y: origin.y + dy,
                        z: origin.z + dz,
                    }));
                }
            }
        }
        for locations in positions.chunks(states.len()) {
            let results = &mut states[..locations.len()];
            if world.read(locations, results)
                && let Some((&pos, _)) = locations
                    .iter()
                    .zip(results.iter().copied())
                    .find(|&(_, state)| *eligible.entry(state).or_insert_with(|| accepts(state)))
            {
                return Some(pos);
            }
        }
    }
    None
}

fn endergrade_trail(motion: [f64; 3], body_yaw: f32) -> Option<[f64; 3]> {
    if motion.iter().map(|v| v * v).sum::<f64>() <= f64::from(0.005_f32) {
        return None;
    }
    let angle = f64::from(body_yaw.to_radians());
    Some([0.2 * angle.sin(), 0.0, -0.2 * angle.cos()])
}

// EffectSunbird.applyEffectTick. The host exposes player elytra flight but
// currently cannot query fall-flying for other living entities.
fn blessing(_: World<'_>, entity: Entity<'_>, _: EffectInstance) -> bool {
    entity.reset_fall_distance();
    if let Some(view) = entity.view() {
        if entity.player_fall_flying() == Some(true) {
            if view.pitch < -10.0 {
                let lift = 0.02 + f64::from(view.pitch.abs() / 90.0) * 0.02;
                set_vertical(entity, view.motion, view.motion[1] + lift);
            }
        } else if !view.on_ground
            && entity.flags() & entities::ENTITY_SNEAKING == 0
            && view.motion[1] < 0.0
        {
            set_vertical(entity, view.motion, view.motion[1] * 0.6);
        }
    }
    true
}

fn curse(_: World<'_>, entity: Entity<'_>, _: EffectInstance) -> bool {
    if let Some(view) = entity.view() {
        let player = view.kind & entities::ENTITY_PLAYER != 0;
        if player && entity.player_fall_flying() == Some(true) {
            entity.set_player_fall_flying(false);
        }
        let creative_flight = player
            && mobs::require().ok().and_then(|mobs| mobs.game_mode(entity)) == Some(1)
            && entity.flags() & entities::ENTITY_FLYING != 0;
        if !view.on_ground && !creative_flight {
            set_vertical(entity, view.motion, view.motion[1] - 0.2_f32 as f64);
        }
    }
    true
}

pub fn sunbird_hurt(world: World<'_>) {
    let (Ok(ai), Ok(entities)) = (mob_ai::require(), entities::require()) else {
        return;
    };
    if let Some((attacker, _)) = ai.damage_source() {
        entities.with_entity(world, attacker, |entity| {
            if entity
                .view()
                .is_some_and(|v| v.kind & entities::ENTITY_LIVING != 0)
            {
                entity.remove_effect(BLESSING);
                entity.add_effect(CURSE, 600, 0, false, true);
            }
        });
    }
}

pub(super) fn sunbird_flight_height(y: i32, ground: i32, roll: i32) -> i32 {
    if y - ground > 16 {
        (230 + roll).max(ground) - ground
    } else {
        y + roll % 16 + 1
    }
}

// EntitySunbird.tick: 100-tick scans, 20-tick charge, then 7 pulses over
// 31 ticks. Store progress per entity rather than global transient state.
pub fn sunbird_tick(world: World<'_>, bird: Entity<'_>) {
    let (Ok(mobs), Ok(entities), Ok(effects), Ok(tags), Some(body), Some(age)) = (
        mobs::require(),
        entities::require(),
        effects::require(),
        tags::require(),
        bird.body(),
        bird.age(),
    ) else {
        return;
    };
    mobs.set_no_gravity(bird, true);
    bird.reset_fall_distance();
    super::sunbird::search(world, bird, age);
    let mut state = mobs
        .state(bird)
        .and_then(|s| <[u8; 14]>::try_from(s).ok())
        .unwrap_or([0; 14]);
    let scan = age % 100 == 0;
    let pulse = (19..=49).contains(&state[0]) && (state[0] - 19).is_multiple_of(5);
    if scan || pulse {
        let min = [body.min[0] - 15.0, body.min[1] - 32.0, body.min[2] - 15.0];
        let max = [body.max[0] + 15.0, body.max[1] + 32.0, body.max[2] + 15.0];
        let mut target = false;
        for id in entities.entities_matching(
            world,
            min,
            max,
            bird.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        ) {
            entities.with_entity(world, id, |entity| {
                let Some(view) = entity.view() else { return };
                if scan
                    && view.kind & entities::ENTITY_PLAYER != 0
                    && effects.effect_instance(entity, BLESSING).is_none()
                    && effects.effect_instance(entity, CURSE).is_none()
                {
                    entity.add_effect(BLESSING, 600, 0, false, true);
                }
                if entity.flags() & entities::ENTITY_ALIVE != 0
                    && view.kind & entities::ENTITY_LIVING != 0
                    && tags.contains(
                        "entity_type",
                        "alexsmobs:sunbird_scorch_targets",
                        mobs.kind(entity).unwrap_or_else(|| entity.registry_id()),
                    )
                {
                    target = true;
                    if pulse {
                        mobs.set_on_fire(entity, 80);
                        if entity.registry_id() == "minecraft:phantom" {
                            entity.add_effect(CURSE, 200, 0, false, true);
                        }
                    }
                }
            });
        }
        if scan && state[0] == 0 && target {
            state[0] = 1;
            mobs.set_state(bird, &state);
            return;
        }
    }
    if state[0] != 0 {
        state[0] = if state[0] == 50 { 0 } else { state[0] + 1 };
    }
    mobs.set_state(bird, &state);
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let water = || {
        world
            .fluid_id(check.position)
            .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
    };
    match check.kind {
        ORCA | SHARK => {
            check.position.y > 45
                && check.position.y < world.sea_level().unwrap_or(63)
                && water()
                && (check.kind != ORCA || super::random(6) == 0)
        }
        SUNBIRD => super::random(6) == 0,
        ENDERGRADE => {
            let below = moddedmc_api::Pos {
                y: check.position.y - 1,
                ..check.position
            };
            let mut states = [0];
            world.read(&[below], &mut states)
                && content::require()
                    .ok()
                    .and_then(|content| content.describe_state(states[0]))
                    .is_some_and(|state| {
                        !matches!(
                            state.split('[').next(),
                            Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
                        )
                    })
        }
        // InWater placement already requires water. The additional Java floor
        // tag OR water predicate cannot permit a nonwater natural candidate.
        LOBSTER => water(),
        _ => false,
    }
}

#[cfg(test)]
mod fish_oil_tests {
    use super::*;
    use fastnbt::Value;

    #[test]
    fn sunbird_flight_targets_follow_java_ground_distance() {
        assert_eq!(sunbird_flight_height(80, 64, 15), 96);
        assert_eq!(sunbird_flight_height(81, 64, 0), 166);
        assert_eq!(sunbird_flight_height(100, 64, 39), 205);
    }

    #[test]
    fn endergrade_trail_only_appears_in_motion_and_follows_body_yaw() {
        assert_eq!(endergrade_trail([0.07, 0., 0.], 90.), None);
        assert_eq!(endergrade_trail([0.08, 0., 0.], 0.), Some([0., 0., -0.2]));
        let velocity = endergrade_trail([0., 0.08, 0.], 90.).unwrap();
        assert!((velocity[0] - 0.2).abs() < 1e-6);
        assert!(velocity[2].abs() < 1e-6);
    }

    #[test]
    fn lobster_variant_roll_matches_java_boundaries_and_persists() {
        for (roll, expected) in [
            (0, 5),
            (167, 5),
            (168, 4),
            (335, 4),
            (336, 3),
            (838860, 3),
            (838861, 2),
            (1677721, 2),
            (1677722, 1),
            (4194304, 1),
            (4194305, 0),
        ] {
            assert_eq!(lobster_variant(roll), expected);
        }
        let state = LobsterVariant { variant: 5 };
        let decoded: LobsterVariant =
            fastnbt::from_bytes(&fastnbt::to_bytes(&state).unwrap()).unwrap();
        assert_eq!(decoded.variant, 5);
        assert_eq!(LOBSTER_VARIANTS[usize::from(decoded.variant)], "white");
    }

    #[test]
    fn fish_oil_drinks_for_forty_ticks_and_returns_glass() {
        let data = fish_oil_defaults();
        let Value::Compound(components) = &data["components"] else {
            panic!("components")
        };
        let Value::Compound(consume) = &components["minecraft:consumable"] else {
            panic!("consumable")
        };
        assert_eq!(consume["consume_seconds"], Value::Float(2.));
        assert_eq!(consume["animation"], Value::String("drink".into()));
        let Value::Compound(remainder) = &components["minecraft:use_remainder"] else {
            panic!("remainder")
        };
        assert_eq!(
            remainder["id"],
            Value::String("minecraft:glass_bottle".into())
        );
        let Value::Compound(food) = &components["minecraft:food"] else {
            panic!("food")
        };
        assert_eq!(food["can_always_eat"], Value::Byte(1));
    }

    #[test]
    fn oiled_lifts_before_damping_and_sneaking_suppresses_lift() {
        assert!((oiled_motion(-0.2, false, false) + 0.09).abs() < 1e-9);
        assert!((oiled_motion(-0.2, true, false) + 0.18).abs() < 1e-9);
        assert_eq!(oiled_motion(0., false, true), 0.1);
        assert_eq!(oiled_motion(0., true, true), 0.);
    }
}
