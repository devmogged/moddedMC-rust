use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::IntArray;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        Block, BlockMaterial, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State,
        UNLOADED, UNLOADED_STATE, UPDATE_ALL, UPDATE_CLIENTS, World,
    },
    effects::SOUND_BLOCKS,
    entities::{ENTITY_SNEAKING, Entity},
    interaction::{BlockUseResult, UseBlock},
    items::{Item, Items},
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, EFFECTS, ENTITIES, MOB_HEALTH, MOBS, ai::random, appearance::Appearance, roster,
    taming,
};

const GROW_TICKS: i32 = 24_000;
const AGE: &str = "saintsdragons:growth";
const STATES: [&str; 3] = ["hatch=0", "hatch=1", "hatch=2"];

struct Species {
    name: &'static str,
    path: &'static str,
    display: &'static str,
    map_color: &'static str,
    ticks: u32,
    shape: ShapeBox,
    juvenile: (f32, f64, f64),
    adult: (f64, f64),
    attack: Option<f64>,
}

const SPECIES: &[Species] = &[
    Species {
        name: "ignivorus",
        path: "ignivorus_egg",
        display: "Ignivorus Egg",
        map_color: "color_red",
        ticks: 36_000,
        shape: ShapeBox {
            min: [3, 0, 3],
            max: [13, 13, 13],
        },
        juvenile: (90.0, 0.0, 0.55),
        adult: (450.0, 4.0),
        attack: Some(50.0),
    },
    Species {
        name: "stegonaut",
        path: "stegonaut_egg",
        display: "Stegonaut Egg",
        map_color: "terracotta_brown",
        ticks: 30_000,
        shape: ShapeBox {
            min: [3, 0, 3],
            max: [13, 10, 13],
        },
        juvenile: (50.0, 5.0, 0.65),
        adult: (100.0, 15.0),
        attack: None,
    },
    Species {
        name: "varasuchus",
        path: "varasuchus_egg",
        display: "Varasuchus Egg",
        map_color: "color_black",
        ticks: 24_000,
        shape: ShapeBox {
            min: [4, 0, 4],
            max: [12, 10, 12],
        },
        juvenile: (80.0, 0.0, 0.5),
        adult: (200.0, 8.0),
        attack: None,
    },
    Species {
        name: "atroxiia",
        path: "atroxiia_egg",
        display: "Atroxiia Egg",
        map_color: "color_light_blue",
        ticks: 24_000,
        shape: ShapeBox {
            min: [5, 0, 5],
            max: [11, 8, 11],
        },
        juvenile: (30.0, 0.0, 0.30),
        adult: (200.0, 10.0),
        attack: None,
    },
    Species {
        name: "volitans",
        path: "volitans_egg",
        display: "Volitans Egg",
        map_color: "color_light_blue",
        ticks: 18_000,
        shape: ShapeBox {
            min: [4, 0, 4],
            max: [12, 10, 12],
        },
        juvenile: (60.0, 0.0, 0.55),
        adult: (160.0, 6.0),
        attack: None,
    },
    Species {
        name: "cindervane",
        path: "cindervane_egg",
        display: "Cindervane Egg",
        map_color: "color_orange",
        ticks: 12_000,
        shape: ShapeBox {
            min: [3, 0, 3],
            max: [13, 10, 13],
        },
        juvenile: (40.0, 0.0, 1.0),
        adult: (80.0, 4.0),
        attack: None,
    },
    Species {
        name: "raevyx",
        path: "raevyx_egg",
        display: "Raevyx Egg",
        map_color: "color_black",
        ticks: 18_000,
        shape: ShapeBox {
            min: [3, 0, 3],
            max: [13, 10, 13],
        },
        juvenile: (60.0, 0.0, 0.4),
        adult: (180.0, 8.0),
        attack: None,
    },
    Species {
        name: "hakuguma",
        path: "hakuguma_egg",
        display: "Hakuguma Egg",
        map_color: "ice",
        ticks: 18_000,
        shape: ShapeBox {
            min: [5, 0, 5],
            max: [11, 8, 11],
        },
        juvenile: (70.0, 0.0, 1.0),
        adult: (100.0, 0.0),
        attack: None,
    },
    Species {
        name: "sylvestria",
        path: "sylvestria_egg",
        display: "Sylvestria Egg",
        map_color: "color_green",
        ticks: 18_000,
        shape: ShapeBox {
            min: [5, 0, 5],
            max: [11, 7, 11],
        },
        juvenile: (112.0, 0.0, 0.5),
        adult: (160.0, 4.0),
        attack: None,
    },
];

struct EggStates {
    stages: Vec<Vec<u32>>,
    water: u32,
    incubator: u32,
    air: u32,
}

static IDS: OnceLock<EggStates> = OnceLock::new();
static ACTIVE: Mutex<Option<HashMap<usize, HashSet<Pos>>>> = Mutex::new(None);
static HAS_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
struct Egg {
    hatch_progress: f64,
    #[serde(rename = "OwnerUUID", skip_serializing_if = "Option::is_none")]
    owner: Option<IntArray>,
    #[serde(
        rename = "MotherUUID",
        skip_deserializing,
        skip_serializing_if = "Option::is_none"
    )]
    mother: Option<IntArray>,
    #[serde(
        rename = "HatchAdvancementOwnerUUID",
        skip_serializing_if = "Option::is_none"
    )]
    hatch_advancement_owner: Option<IntArray>,
    #[serde(skip_serializing_if = "Option::is_none")]
    baby_gender: Option<i8>,
    paused_hatching_particles_shown: bool,
}

fn read_egg(bytes: &[u8]) -> Option<Egg> {
    let mut egg: Egg = fastnbt::from_bytes(bytes).ok()?;
    let mut tag: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(bytes).ok()?;
    // CompoundTag.hasUUID accepts only an int array of exactly four words.
    if let Some(fastnbt::Value::IntArray(uuid)) = tag.remove("MotherUUID")
        && uuid.len() == 4
    {
        egg.mother = Some(uuid);
    }
    if !tag.contains_key("HatchProgress")
        && let Some(fastnbt::Value::Int(ticks)) = tag.get("HatchProgressTicks")
    {
        egg.hatch_progress = f64::from(*ticks) / 18_000.0;
    }
    egg.hatch_progress = egg.hatch_progress.clamp(0.0, 1.0);
    Some(egg)
}

#[derive(Deserialize, Serialize)]
struct Growth {
    remaining: i32,
    #[serde(default)]
    piebald_on_maturity: bool,
    #[serde(default)]
    void_kissed_on_maturity: bool,
    /// `GrowthStunted`: raw moop keeps a tamed juvenile small for good.
    #[serde(default)]
    stunted: bool,
}

impl Growth {
    fn stunt(&mut self) {
        self.remaining = GROW_TICKS;
        self.stunted = true;
    }

    fn advance(&mut self, ticks: i32) -> bool {
        if self.stunted {
            return false;
        }
        self.remaining = self.remaining.saturating_sub(ticks).max(0);
        self.remaining == 0
    }
}

fn properties(species: &Species) -> Vec<String> {
    if species.name == "cindervane" {
        (1..=3)
            .flat_map(|count| STATES.map(|stage| format!("eggs={count},{stage}")))
            .collect()
    } else if species.name == "volitans" {
        [false, true]
            .into_iter()
            .flat_map(|wet| STATES.map(|stage| format!("{stage},waterlogged={wet}")))
            .collect()
    } else {
        STATES.map(str::to_owned).into()
    }
}

pub(crate) fn place_volitans(placement: Placement<'_>) -> Option<u32> {
    if placement.world.fluid_id(placement.position).as_deref() == Some("minecraft:water") {
        CONTENT
            .get()?
            .state("saintsdragons:volitans_egg[hatch=0,waterlogged=true]")
    } else {
        None
    }
}

pub fn register(
    content: Content,
    items: Items,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let original = cfg!(feature = "original-assets");
    for species in SPECIES {
        let id = format!("saintsdragons:{}", species.path);
        let properties = properties(species);
        let clutch = species.name == "cindervane";
        let models: Vec<_> = (0..properties.len())
            .map(|index| {
                let stage = index % 3;
                let stem = if clutch {
                    format!("{}_{}", species.path, index / 3 + 1)
                } else {
                    species.path.to_owned()
                };
                format!("saintsdragons:block/{}/{stem}_stage{stage}", species.name)
            })
            .collect();
        let shapes: Vec<_> = (0..properties.len())
            .map(|index| {
                let mut shape = species.shape;
                if clutch {
                    let extra = (index / 3) as i16;
                    for axis in [0, 2] {
                        shape.min[axis] -= extra;
                        shape.max[axis] += extra;
                    }
                }
                [shape]
            })
            .collect();
        let states: Vec<_> = properties
            .iter()
            .enumerate()
            .map(|(index, properties)| State {
                properties,
                physical: if species.name == "volitans" && index >= 3 {
                    "minecraft:iron_bars[waterlogged=true]"
                } else {
                    "minecraft:iron_bars"
                },
                model: if original {
                    &models[index]
                } else {
                    "minecraft:block/dragon_egg"
                },
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &shapes[index],
            })
            .collect();
        let model = format!("saintsdragons:item/{}", species.path);
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: species.display,
                entity: &id,
                states: &states,
                item_model: if original {
                    &model
                } else {
                    "minecraft:block/dragon_egg"
                },
            },
            (species.name == "volitans").then_some(crate::place_block),
        )?;
        // ModBlocks: 0.5 hardness/resistance, METAL sound and no tool requirement.
        // Keep the waterlogged state and the clutch collision boxes independent.
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:turtle_egg",
                hardness: None,
                map_color: Some(species.map_color),
            },
        )?;
        for (index, state) in properties.iter().enumerate() {
            let selector = format!("{id}[{state}]");
            content.set_comparator_output(registry, &selector, (index % STATES.len()) as u8)?;
        }
        items.add_item(
            registry,
            &Item {
                id: &format!("saintsdragons:baby_{}_display", species.name),
                display_name: species.display.trim_end_matches(" Egg"),
                carrier: "minecraft:paper",
                model: "minecraft:item/dragon_head",
            },
        )?;
    }
    items.add_item(
        registry,
        &Item {
            id: "saintsdragons:baby_nulljaw_display",
            display_name: "Nulljaw",
            carrier: "minecraft:paper",
            model: "minecraft:item/dragon_head",
        },
    )?;
    Ok(())
}

pub fn names() -> impl Iterator<Item = (&'static str, &'static str)> {
    SPECIES
        .iter()
        .map(|species| (species.path, species.display))
}

fn ids() -> Option<&'static EggStates> {
    if let Some(ids) = IDS.get() {
        return Some(ids);
    }
    let content = CONTENT.get()?;
    let stages = SPECIES
        .iter()
        .map(|species| {
            let id = species.path;
            properties(species)
                .iter()
                .map(|state| content.state(&format!("saintsdragons:{id}[{state}]")))
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<_>>()?;
    let _ = IDS.set(EggStates {
        stages,
        incubator: content.state("saintsdragons:ignivorus_incubator_block")?,
        air: content.state("minecraft:air")?,
        water: content.state("minecraft:water")?,
    });
    IDS.get()
}

fn center(pos: Pos, y_offset: f64) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + y_offset,
        f64::from(pos.z) + 0.5,
    ]
}

fn sound(world: World<'_>, pos: Pos, name: &str) {
    if let Some(effects) = EFFECTS.get() {
        let pitch = if matches!(
            name,
            "minecraft:entity.turtle.egg_hatch" | "minecraft:entity.turtle.egg_crack"
        ) {
            0.9 + random(1 << 24) as f32 / (1 << 24) as f32 * 0.2
        } else {
            1.0
        };
        effects.play_sound(world, center(pos, 0.5), name, SOUND_BLOCKS, 0.7, pitch);
    }
}

fn particles(world: World<'_>, pos: Pos, starting: bool) {
    if let Some(effects) = EFFECTS.get() {
        if starting {
            effects.particles(
                world,
                "minecraft:happy_villager",
                center(pos, 0.85),
                [0.28, 0.18, 0.28],
                0.02,
                8,
            );
        } else {
            effects.particles(
                world,
                "minecraft:smoke",
                center(pos, 0.7),
                [0.26, 0.18, 0.26],
                0.02,
                10,
            );
        }
    }
}

/// Vanilla 1.20.1 AgeableMob supplies the first half-size factor;
/// DragonEntity.getDimensions applies the species' extra baby hitbox factor.
fn juvenile_scale(hitbox_scale: f64) -> f64 {
    0.5 * hitbox_scale
}

// DragonEntity.applyConfiguredFlyingHealthAndArmor: only Nulljaw retains its
// configured flying speed as a baby. The other flyers restore it at age zero.
fn flight_speed(species: &str, juvenile: bool) -> Option<f64> {
    let fallback = match species {
        "sylvestria" => 0.75,
        "cindervane" => 0.60,
        "raevyx" => 0.50,
        "ignivorus" => 0.35,
        "volitans" => 0.38,
        "nulljaw" => 0.42,
        _ => return None,
    };
    Some(if juvenile && species != "nulljaw" {
        0.0
    } else {
        crate::dragon_config::attribute(species, "minecraft:flying_speed", fallback)
    })
}

fn flight_attribute(mob: Entity<'_>, species: &str, juvenile: bool) -> bool {
    flight_speed(species, juvenile).is_none_or(|speed| {
        MOB_HEALTH
            .get()
            .is_some_and(|health| health.set_attribute(mob, "minecraft:flying_speed", speed))
    })
}

fn juvenile_health(species: &Species) -> f32 {
    if species.name == "sylvestria" {
        return sylvestria_baby_max(crate::dragon_config::attribute(
            species.name,
            "minecraft:max_health",
            species.adult.0,
        )) as f32;
    }
    if species.name == "hakuguma" {
        // Hakuguma.applyConfiguredAttributes uses 70% of the adult profile.
        (crate::dragon_config::attribute("hakuguma", "minecraft:max_health", species.adult.0) * 0.7)
            as f32
    } else {
        species.juvenile.0
    }
}

fn bounded_hatch_ticks(name: &str, ticks: f64) -> f64 {
    if name == "sylvestria" {
        ticks.min(18_000.0)
    } else {
        ticks
    }
}

fn sylvestria_baby_max(adult: f64) -> f64 {
    adult * 0.7
}

pub(crate) fn sylvestria_scale(female: bool, juvenile: bool) -> f64 {
    let gender = if female { 1.0 } else { 0.85 };
    let age = if juvenile { juvenile_scale(0.5) } else { 1.0 };
    gender * age
}

fn attributes(mob: Entity<'_>, species: &Species, juvenile: bool) -> bool {
    let (max, armor, scale) = if juvenile {
        (
            f64::from(juvenile_health(species)),
            species.juvenile.1,
            juvenile_scale(species.juvenile.2),
        )
    } else {
        (
            crate::dragon_config::attribute(species.name, "minecraft:max_health", species.adult.0),
            crate::dragon_config::attribute(species.name, "minecraft:armor", species.adult.1),
            1.0,
        )
    };
    let scale = if species.name == "sylvestria" {
        sylvestria_scale(Appearance::is_female(mob), juvenile)
    } else {
        scale
    };
    growth_attributes(mob, max, armor, scale)
        && flight_attribute(mob, species.name, juvenile)
        // A hatchling can inherit the carrier's movement base. Apply the
        // configured walk speed at both age transitions, as Sylvestria does.
        && (species.name != "sylvestria" || MOB_HEALTH.get().is_some_and(|health| {
            health.set_attribute(
                mob,
                "minecraft:movement_speed",
                crate::dragon_config::sylvestria_ground_speed(false),
            )
        }))
        && species.attack.is_none_or(|attack| {
            MOB_HEALTH.get().is_some_and(|health| {
                health.set_attribute(
                    mob,
                    "minecraft:attack_damage",
                    if juvenile {
                        0.0
                    } else {
                        crate::dragon_config::ability_number(species.name, "bite", "damage", attack)
                    },
                )
            })
        })
}

fn growth_attributes(mob: Entity<'_>, max: f64, armor: f64, scale: f64) -> bool {
    let Some(health) = MOB_HEALTH.get() else {
        return false;
    };
    health.set_attribute(mob, "minecraft:max_health", max)
        && health.set_attribute(mob, "minecraft:armor", armor)
        && health.set_attribute(mob, "minecraft:scale", scale)
}

/// NulljawBreedBehaviour creates a live juvenile with the coordinating parent's owner.
pub fn birth_nulljaw(
    world: World<'_>,
    at: [f64; 3],
    owner: Option<[u8; 16]>,
    mother: Option<[u8; 16]>,
) -> Option<i32> {
    let (entities, health) = (ENTITIES.get()?, MOB_HEALTH.get()?);
    let id = roster::spawn(world, "saintsdragons:nulljaw", at)?;
    let initialized = entities.with_entity(world, id, |mob| {
        if !growth_attributes(mob, 70.0, 4.0, juvenile_scale(0.55))
            || !flight_attribute(mob, "nulljaw", true)
            || !health.set(mob, 70.0)
            || !save_growth(
                mob,
                &Growth {
                    remaining: GROW_TICKS,
                    piebald_on_maturity: false,
                    void_kissed_on_maturity: false,
                    stunted: false,
                },
            )
        {
            mob.discard();
            return false;
        }
        let variant = crate::dragon_variants::breeding_variant("nulljaw");
        if !Appearance::initialize_baby(world, mob, "nulljaw", random(2) == 1, variant.as_deref()) {
            mob.discard();
            return false;
        }
        if let Some(uuid) = owner {
            taming::inherit_owner(mob, uuid);
            crate::codex::remember(world, mob, None);
        }
        // DragonEntity.java:819-827, 888-899 assigns the mother even to tame offspring.
        crate::cindervane_wild::save_link(mob, crate::cindervane_wild::PARENT, mother);
        true
    })?;
    initialized.then_some(id)
}

fn hatch(
    world: World<'_>,
    pos: Pos,
    species: &Species,
    egg: &Egg,
    replacement: u32,
    count: usize,
) -> bool {
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    let mut spawned = Vec::with_capacity(count);
    let kind = format!("saintsdragons:{}", species.name);
    let mut initialized = 0;
    for _ in 0..count {
        let mut at = center(pos, 0.0);
        if count > 1 {
            for axis in [0, 2] {
                at[axis] += (crate::ai::random(1001) as f64 / 1000.0 - 0.5) * 0.5;
            }
        }
        let Some(id) = roster::spawn(world, &kind, at) else {
            break;
        };
        spawned.push(id);
        if entities.with_entity(world, id, |mob| init_hatchling(world, mob, species, egg))
            != Some(true)
        {
            break;
        }
        initialized += 1;
    }
    if initialized == count
        && world.write(&[BlockUpdate {
            position: pos,
            state: replacement,
            flags: UPDATE_ALL,
        }]) == 1
    {
        sound(world, pos, "minecraft:entity.turtle.egg_hatch");
        for id in spawned {
            entities.with_entity(world, id, |mob| {
                if taming::owner(mob).is_some() {
                    crate::codex::remember(world, mob, None);
                }
                world.emit_game_event("minecraft:entity_place", center(pos, 0.5), Some(id));
            });
        }
        let advancement = format!("hatch_{}", species.name);
        award_hatch(world, pos, egg, &advancement, "hatch_dragon");
        return true;
    }
    for id in spawned {
        entities.with_entity(world, id, |mob| mob.discard());
    }
    false
}

pub(crate) fn init_family_baby(
    world: World<'_>,
    mob: Entity<'_>,
    name: &str,
    female: bool,
) -> bool {
    let (Some(species), Some(health)) = (
        SPECIES.iter().find(|species| species.name == name),
        MOB_HEALTH.get(),
    ) else {
        return false;
    };
    if !attributes(mob, species, true)
        || !health.set(mob, juvenile_health(species))
        || !save_growth(
            mob,
            &Growth {
                remaining: GROW_TICKS,
                piebald_on_maturity: false,
                void_kissed_on_maturity: false,
                stunted: false,
            },
        )
    {
        return false;
    }
    Appearance::initialize_baby(world, mob, name, female, None)
}

fn init_hatchling(world: World<'_>, mob: Entity<'_>, species: &Species, egg: &Egg) -> bool {
    let (Some(health), Some(mobs)) = (MOB_HEALTH.get(), MOBS.get()) else {
        return false;
    };
    let female = egg.baby_gender.map_or_else(
        || mobs.uuid(mob).is_some_and(|id| id[15] & 1 != 0),
        |gender| gender == 1,
    );
    let variant_override = match species.name {
        "cindervane" => cindervane_piebald(female, crate::ai::random(100))
            .then(|| "saintsdragons:piebald".to_owned()),
        "varasuchus" => (world.dimension_id() == Some("minecraft:the_end"))
            .then(|| "saintsdragons:void_kissed".to_owned()),
        "raevyx" => None,
        name => crate::dragon_variants::breeding_variant(name),
    };
    let Ok(age) = fastnbt::to_bytes(&Growth {
        remaining: GROW_TICKS,
        piebald_on_maturity: false,
        void_kissed_on_maturity: false,
        stunted: false,
    }) else {
        return false;
    };
    if !attributes(mob, species, true)
        || !health.set(mob, juvenile_health(species))
        || !mob.set_data(AGE, &age)
        || !Appearance::initialize_baby(
            world,
            mob,
            species.name,
            female,
            variant_override.as_deref(),
        )
    {
        return false;
    }
    if let Some(mother) = mother_uuid(egg) {
        use crate::cindervane_wild::{PARENT, link, save_link};
        save_link(mob, PARENT, Some(mother));
        if link(mob, PARENT) != Some(mother) {
            return false;
        }
    }
    if let Some(uuid) = owner_uuid(egg) {
        taming::inherit_owner(mob, uuid);
    }
    true
}

fn mother_uuid(egg: &Egg) -> Option<[u8; 16]> {
    decode_uuid(egg.mother.as_ref()?)
}

fn owner_uuid(egg: &Egg) -> Option<[u8; 16]> {
    decode_uuid(egg.owner.as_ref()?)
}

fn decode_uuid(owner: &IntArray) -> Option<[u8; 16]> {
    if owner.len() != 4 {
        return None;
    }
    let mut uuid = [0; 16];
    for (dst, value) in uuid.as_chunks_mut::<4>().0.iter_mut().zip(owner.iter()) {
        dst.copy_from_slice(&value.to_be_bytes());
    }
    Some(uuid)
}

fn encode_uuid(uuid: [u8; 16]) -> IntArray {
    IntArray::new(
        uuid.as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| i32::from_be_bytes(*chunk))
            .collect(),
    )
}

fn advancement_owner(egg: &Egg) -> Option<[u8; 16]> {
    egg.hatch_advancement_owner
        .as_ref()
        .and_then(decode_uuid)
        .or_else(|| owner_uuid(egg))
}

fn record_placer(egg: &mut Egg, uuid: [u8; 16]) {
    egg.hatch_advancement_owner = Some(encode_uuid(uuid));
}

/// Placement grants hatch credit, but does not make a wild hatchling tame.
pub fn placed(world: World<'_>, player: Entity<'_>, pos: Pos, state: u32) {
    if !ids().is_some_and(|ids| ids.stages.iter().any(|stages| stages.contains(&state))) {
        return;
    }
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(player)) else {
        return;
    };
    let Some(mut egg) = world.entity(pos).and_then(|bytes| read_egg(&bytes)) else {
        return;
    };
    record_placer(&mut egg, uuid);
    save(world, pos, &egg);
}

/// `awardHatchAdvancement`: prefer the placer (or inherited owner) in any dimension.
fn award_hatch(world: World<'_>, pos: Pos, egg: &Egg, advancement: &str, criterion: &str) {
    if advancement_owner(egg).is_some_and(|uuid| {
        ENTITIES
            .get()
            .and_then(|entities| {
                entities.with_entity_uuid(world, uuid, |_, player| {
                    crate::advancements::award(player, advancement, criterion);
                })
            })
            .is_some()
    }) {
        return;
    }
    let center = [pos.x, pos.y, pos.z].map(|c| f64::from(c) + 0.5);
    crate::advancements::award_near(world, center, 32.0, false, advancement, criterion);
}

pub fn stack_clutch(click: &mut UseBlock<'_>) -> BlockUseResult {
    if !click.with_item || click.sneaking {
        return BlockUseResult::Pass;
    }
    let Some(stages) = ids().and_then(|ids| {
        SPECIES
            .iter()
            .position(|species| species.name == "cindervane")
            .map(|i| &ids.stages[i])
    }) else {
        return BlockUseResult::Pass;
    };
    let Some(index) = stages[..6].iter().position(|&state| state == click.state) else {
        return BlockUseResult::Pass;
    };
    let Some(stack) = click
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, fastnbt::Value>>(&bytes).ok())
    else {
        return BlockUseResult::Pass;
    };
    if !matches!(stack.get("id"), Some(fastnbt::Value::String(id)) if id == "saintsdragons:cindervane_egg")
    {
        return BlockUseResult::Pass;
    }
    if click.world.write(&[BlockUpdate {
        position: click.position,
        state: stages[index + 3],
        flags: UPDATE_ALL,
    }]) != 1
    {
        return BlockUseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    // Java calls setPlacedBy even when placement grows an existing clutch.
    if let Some(player) = click.player {
        placed(click.world, player, click.position, stages[index + 3]);
    }
    sound(click.world, click.position, "minecraft:block.metal.place");
    BlockUseResult::Success
}

/// Each world's player positions last tick, to tell who moved.
type Positions = HashMap<i32, [f64; 3]>;
static MOVED: Mutex<Option<HashMap<usize, Positions>>> = Mutex::new(None);
static HAS_MOVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `CindervaneEggBlock.stepOn` and `RaevyxEggBlock.stepOn`: a player who moves on the egg without
/// sneaking breaks it one time in ten, a Cindervane clutch one egg at a time. Vanilla calls
/// `stepOn` from `Entity.move`, which a standing player doesn't run.
pub fn trample(world: World<'_>) {
    let (Some(entities), Some(mobs), Some(ids)) = (ENTITIES.get(), MOBS.get(), ids()) else {
        return;
    };
    let index = |name| SPECIES.iter().position(|species| species.name == name);
    let (Some(cindervane), Some(raevyx)) = (index("cindervane"), index("raevyx")) else {
        return;
    };
    let players = entities.players(world);
    if players.is_empty() && !HAS_MOVED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut stepped = Vec::new();
    {
        let mut moved = MOVED.lock().unwrap_or_else(PoisonError::into_inner);
        if players.is_empty() {
            if let Some(worlds) = moved.as_mut() {
                if let Some(positions) = worlds.get_mut(&world.id()) {
                    positions.clear();
                }
                if worlds.values().all(HashMap::is_empty) {
                    HAS_MOVED.store(false, std::sync::atomic::Ordering::Relaxed);
                }
            }
            return;
        }
        HAS_MOVED.store(true, std::sync::atomic::Ordering::Relaxed);
        let positions = moved.get_or_insert_default().entry(world.id()).or_default();
        positions.retain(|id, _| players.contains(id));
        for id in players {
            entities.with_entity(world, id, |player| {
                let view = player.view()?;
                let prev = positions.insert(id, view.position);
                if prev.is_some_and(|last| last != view.position)
                    && view.on_ground
                    && player.flags() & ENTITY_SNEAKING == 0
                    && mobs.game_mode(player) != Some(3)
                {
                    // `Entity.getOnPosLegacy`.
                    let [x, y, z] = view.position;
                    stepped.push(Pos {
                        x: x.floor() as i32,
                        y: (y - 0.2).floor() as i32,
                        z: z.floor() as i32,
                    });
                }
                Some(())
            });
        }
    }
    for pos in stepped {
        let mut state = [UNLOADED_STATE];
        if !world.read(&[pos], &mut state) {
            continue;
        }
        let clutch = ids.stages[cindervane].iter().position(|&s| s == state[0]);
        if (clutch.is_none() && !ids.stages[raevyx].contains(&state[0])) || random(10) != 0 {
            continue;
        }
        if let Some(effects) = EFFECTS.get() {
            let pitch = 0.9 + random(1000) as f32 / 5000.0;
            effects.play_sound(
                world,
                center(pos, 0.5),
                "minecraft:entity.turtle.egg_break",
                SOUND_BLOCKS,
                0.7,
                pitch,
            );
        }
        match clutch {
            Some(index) if index >= STATES.len() => {
                world.write(&[BlockUpdate {
                    position: pos,
                    state: ids.stages[cindervane][index - STATES.len()],
                    flags: UPDATE_CLIENTS,
                }]);
            }
            _ => {
                world.destroy(pos, false);
            }
        }
    }
}

pub fn is_juvenile(mob: Entity<'_>) -> bool {
    mob.data(AGE).is_some()
}

fn growth(mob: Entity<'_>) -> Option<Growth> {
    mob.data(AGE)
        .and_then(|data| fastnbt::from_bytes::<Growth>(&data).ok())
}

fn save_growth(mob: Entity<'_>, growth: &Growth) -> bool {
    fastnbt::to_bytes(growth).is_ok_and(|bytes| mob.set_data(AGE, &bytes))
}

pub fn is_stunted(mob: Entity<'_>) -> bool {
    growth(mob).is_some_and(|growth| growth.stunted)
}

pub fn stunt(mob: Entity<'_>) -> bool {
    growth(mob).is_some_and(|mut growth| {
        growth.stunt();
        save_growth(mob, &growth)
    })
}

/// `applyBabyGrowth`: reaching age zero changes the dragon to an adult immediately.
/// `None` means growth is stunted.
pub fn feed_growth(world: World<'_>, mob: Entity<'_>, name: &str, ticks: i32) -> Option<bool> {
    let mut growth = growth(mob)?;
    if growth.stunted {
        return None;
    }
    if growth.advance(ticks) && mature(world, mob, name, &growth) {
        return Some(true);
    }
    save_growth(mob, &growth);
    Some(false)
}

fn mature(world: World<'_>, mob: Entity<'_>, name: &str, growth: &Growth) -> bool {
    let applied = if name == "nulljaw" {
        growth_attributes(
            mob,
            crate::dragon_config::attribute(name, "minecraft:max_health", 70.0),
            crate::dragon_config::attribute(name, "minecraft:armor", 4.0),
            1.0,
        ) && flight_attribute(mob, name, false)
    } else {
        SPECIES
            .iter()
            .find(|species| species.name == name)
            .is_some_and(|species| attributes(mob, species, false))
    };
    if !applied
        || (growth.piebald_on_maturity && !Appearance::mature_with_variant(mob, 2))
        || (growth.void_kissed_on_maturity && !Appearance::mature_with_variant(mob, 1))
        || !mob.set_data(AGE, &[])
    {
        return false;
    }
    crate::cindervane_wild::save_link(mob, crate::cindervane_wild::PARENT, None);
    crate::visuals::invalidate_appearance(mob.id());
    taming::feed_particles(world, mob, true);
    if taming::owner(mob).is_some() {
        crate::codex::remember(world, mob, None);
    }
    true
}

pub fn grow(world: World<'_>, mob: Entity<'_>, name: &str) -> bool {
    let Some(mut growth) = growth(mob) else {
        return false;
    };
    // Migrate juveniles saved before the vanilla age factor was accounted for,
    // including permanently stunted dragons. Do not reset unrelated attributes.
    let old_scale = if name == "nulljaw" {
        Some(0.55)
    } else {
        SPECIES
            .iter()
            .find(|species| species.name == name)
            .map(|species| species.juvenile.2)
    };
    if let Some(old_scale) = old_scale
        && mob
            .attribute_value("minecraft:scale")
            .is_some_and(|scale| (scale - old_scale).abs() < 1e-6)
        && let Some(health) = MOB_HEALTH.get()
    {
        health.set_attribute(mob, "minecraft:scale", juvenile_scale(old_scale));
    }
    // Old saves kept the adult flying-speed base on juvenile flyers.
    if matches!(name, "cindervane" | "raevyx" | "ignivorus" | "volitans")
        && mob
            .attribute_value("minecraft:flying_speed")
            .is_some_and(|speed| speed != 0.0)
    {
        flight_attribute(mob, name, true);
    }
    if growth.stunted {
        return true;
    }
    if growth.advance(1) && mature(world, mob, name, &growth) {
        return false;
    }
    save_growth(mob, &growth);
    true
}

fn nearby_lightning(world: World<'_>, pos: Pos) -> bool {
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    let corner = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    entities
        .entities_matching(
            world,
            corner.map(|v| v - 3.0),
            corner.map(|v| v + 4.0),
            0,
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .any(|id| {
            entities.with_entity(world, id, |entity| entity.type_id() == "lightning_bolt")
                == Some(true)
        })
}

#[derive(Debug, PartialEq, Eq)]
enum HatchCause {
    Lightning,
    Timed,
}

#[derive(Debug, PartialEq, Eq)]
enum HatchStep {
    Wait,
    Crack(usize),
    Hatch(HatchCause),
}

fn hatch_stage(progress: f64) -> usize {
    ((progress * 3.0) as usize).min(2)
}

// Both AbstractTimedDragonEggBlock and RaevyxEggBlock increment the actual
// block stage once when incubation crosses a threshold, before testing completion.
fn hatch_step(
    previous_progress: f64,
    next_progress: f64,
    block_stage: usize,
    nearby_lightning: bool,
) -> HatchStep {
    if nearby_lightning {
        HatchStep::Hatch(HatchCause::Lightning)
    } else if hatch_stage(previous_progress) != hatch_stage(next_progress) {
        if block_stage < 2 {
            HatchStep::Crack(block_stage + 1)
        } else {
            HatchStep::Hatch(HatchCause::Timed)
        }
    } else if next_progress >= 1.0 {
        HatchStep::Hatch(HatchCause::Timed)
    } else {
        HatchStep::Wait
    }
}

fn hatch_ticks(normal: f64, thunder: Option<f64>) -> f64 {
    let normal = normal.round().max(1.0);
    thunder.map_or(normal, |ticks| ticks.round().clamp(1.0, normal))
}

/// AbstractColdDragonEggBlock checks the seeded block biome only in the Overworld.
/// Missing terrain is not evidence that the saved egg should change state.
fn cold_incubation(
    dimension: Option<&str>,
    biome: impl FnOnce(&str) -> Option<bool>,
) -> Option<bool> {
    if dimension? != "minecraft:overworld" {
        return Some(false);
    }
    biome("#saintsdragons:cold_dragon_breeding_biomes")
}

pub(crate) fn cold_overworld(world: World<'_>, pos: Pos) -> Option<bool> {
    cold_incubation(world.dimension_id(), |tag| {
        world.in_seeded_biome_or_raw(pos, tag)
    })
}

fn advance(world: World<'_>, pos: Pos, ids: &EggStates) -> bool {
    let below = Pos {
        y: pos.y - 1,
        ..pos
    };
    let mut states = [0; 2];
    if !world.read(&[pos, below], &mut states) {
        return false;
    }
    let Some(index) = ids
        .stages
        .iter()
        .position(|stages| stages.contains(&states[0]))
    else {
        return false;
    };
    let species = &SPECIES[index];
    let stages = &ids.stages[index];
    let mut group = stages
        .iter()
        .position(|&stage| stage == states[0])
        .unwrap_or_default()
        / 3;
    if species.name == "volitans"
        && group == 0
        && world.fluid_id(pos).as_deref() == Some("minecraft:water")
    {
        let stage = stages
            .iter()
            .position(|&state| state == states[0])
            .unwrap_or_default();
        let wet = stages[stage + 3];
        if world.write(&[BlockUpdate {
            position: pos,
            state: wet,
            flags: UPDATE_CLIENTS,
        }]) == 1
        {
            group = 1;
            states[0] = wet;
        }
    }
    let waterlogged = species.name == "volitans" && group == 1;
    let count = if species.name == "cindervane" {
        group + 1
    } else {
        1
    };
    let Some(mut egg) = world.entity(pos).and_then(|bytes| read_egg(&bytes)) else {
        return true;
    };
    let paused = match species.name {
        "ignivorus" => states[1] != ids.incubator,
        "volitans" => !waterlogged,
        "atroxiia" | "hakuguma" => match cold_overworld(world, pos) {
            Some(cold) => !cold,
            None => return true,
        },
        _ => false,
    };
    if paused {
        if !egg.paused_hatching_particles_shown {
            egg.paused_hatching_particles_shown = true;
            particles(world, pos, false);
            save(world, pos, &egg);
        }
        return true;
    }
    egg.paused_hatching_particles_shown = false;
    let raevyx = species.name == "raevyx";
    let lightning = raevyx && nearby_lightning(world, pos);
    let ticks = hatch_ticks(
        crate::dragon_config::extra(
            species.name,
            "egg_hatch_time_ticks_normal",
            f64::from(species.ticks),
        ),
        (raevyx && world.is_thundering()).then(|| {
            crate::dragon_config::extra(species.name, "egg_hatch_time_ticks_thunder", 9_600.0)
        }),
    );
    let ticks = bounded_hatch_ticks(species.name, ticks);
    let next_progress = (egg.hatch_progress + 1.0 / ticks).min(1.0);
    let current_stage = stages
        .iter()
        .position(|&state| state == states[0])
        .unwrap_or_default()
        % 3;
    let step = hatch_step(egg.hatch_progress, next_progress, current_stage, lightning);
    // RaevyxEggBlock.serverTick handles lightning before advancing incubation.
    if !lightning {
        if egg.hatch_progress <= 0.0 {
            particles(world, pos, true);
        }
        egg.hatch_progress = next_progress;
    }
    if let HatchStep::Hatch(cause) = step {
        let hatched = hatch(
            world,
            pos,
            species,
            &egg,
            if waterlogged { ids.water } else { ids.air },
            count,
        );
        if hatched && cause == HatchCause::Lightning {
            award_hatch(
                world,
                pos,
                &egg,
                "raevyx_lightning_hatch",
                "raevyx_lightning_hatch",
            );
        }
        if !hatched && !lightning {
            save(world, pos, &egg);
        }
        return !hatched;
    }
    if let HatchStep::Crack(stage) = step {
        if world.write(&[BlockUpdate {
            position: pos,
            state: stages[stage + group * 3],
            flags: UPDATE_ALL,
        }]) == 1
        {
            sound(world, pos, "minecraft:entity.turtle.egg_crack");
        } else {
            // Keep the previous progress so a failed state write can retry
            // the same threshold on the next loaded tick.
            return true;
        }
    }
    save(world, pos, &egg);
    true
}

fn block(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [0];
    world.read(&[pos], &mut state).then_some(state[0])
}

/// `DragonBreedBehaviour.findGroundBelow`: the air block over the first solid-render block within 8
/// blocks down.
fn ground_below(world: World<'_>, pos: Pos, air: u32) -> Option<Pos> {
    land_floor(
        pos,
        |check| world.block_solid_render(check),
        |above| block(world, above) == Some(air),
    )
}

fn land_floor(
    pos: Pos,
    solid_render: impl Fn(Pos) -> Option<bool>,
    air: impl Fn(Pos) -> bool,
) -> Option<Pos> {
    (0..=8).find_map(|depth| {
        let check = Pos {
            y: pos.y - depth,
            ..pos
        };
        let above = Pos {
            y: check.y + 1,
            ..check
        };
        (solid_render(check) == Some(true) && air(above)).then_some(above)
    })
}

/// `findNearestEggPosition`: the closest open ground within 4 blocks of `center`.
fn egg_spot(
    center: Pos,
    species: &str,
    floor: impl Fn(Pos) -> Option<Pos>,
    cold: impl Fn(Pos) -> Option<bool>,
) -> Option<Pos> {
    let mut best: Option<(i32, Pos)> = None;
    for radius in 0_i32..=4 {
        for x in -radius..=radius {
            for z in -radius..=radius {
                if x.abs().max(z.abs()) != radius {
                    continue;
                }
                let column = Pos {
                    x: center.x + x,
                    z: center.z + z,
                    ..center
                };
                let Some(ground) = floor(column) else {
                    continue;
                };
                let distance = (ground.x - center.x).pow(2)
                    + (ground.y - center.y).pow(2)
                    + (ground.z - center.z).pow(2);
                if best.is_none_or(|(closest, _)| distance < closest)
                    && crate::breed::allows_site(species, || cold(ground))
                {
                    best = Some((distance, ground));
                }
            }
        }
    }
    best.map(|(_, pos)| pos)
}

pub fn water_at(world: World<'_>, pos: Pos) -> bool {
    matches!(
        world.fluid_id(pos).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}

/// VolitansUnderwaterBreedBehaviour: nearest water block above a solid floor,
/// within eight blocks horizontally and twelve down.
fn underwater_spot(world: World<'_>, center: Pos) -> Option<Pos> {
    nearest_underwater_spot(
        center,
        |floor| world.block_solid_render(floor),
        |egg| water_at(world, egg),
    )
}

fn nearest_underwater_spot(
    center: Pos,
    solid_render: impl Fn(Pos) -> Option<bool>,
    water: impl Fn(Pos) -> bool,
) -> Option<Pos> {
    let mut best: Option<(i32, Pos)> = None;
    for x in -8_i32..=8 {
        for z in -8_i32..=8 {
            for depth in 0_i32..=12 {
                let floor = Pos {
                    x: center.x + x,
                    y: center.y - depth,
                    z: center.z + z,
                };
                let egg = Pos {
                    y: floor.y + 1,
                    ..floor
                };
                if solid_render(floor) == Some(true) && water(egg) {
                    let distance = x.pow(2) + (1 - depth).pow(2) + z.pow(2);
                    if best.is_none_or(|(closest, _)| distance < closest) {
                        best = Some((distance, egg));
                    }
                    break;
                }
            }
        }
    }
    best.map(|(_, pos)| pos)
}

fn bred_egg(mother: [u8; 16], owner: Option<[u8; 16]>, gender: i8) -> Egg {
    Egg {
        mother: Some(encode_uuid(mother)),
        owner: owner.map(encode_uuid),
        baby_gender: Some(gender),
        ..Egg::default()
    }
}

/// The laying female supplies both her own identity and the hatchling's player owner.
pub fn lay(world: World<'_>, centers: [Pos; 2], species: &str, mother: Entity<'_>) -> bool {
    let Some(mother_id) = MOBS.get().and_then(|mobs| mobs.uuid(mother)) else {
        return false;
    };
    let (Some(ids), Some(index)) = (ids(), SPECIES.iter().position(|s| s.name == species)) else {
        return false;
    };
    let Some(pos) = centers.into_iter().find_map(|center| {
        if species == "volitans" {
            underwater_spot(world, center)
        } else {
            egg_spot(
                center,
                species,
                |column| ground_below(world, column, ids.air),
                |pos| cold_overworld(world, pos),
            )
        }
    }) else {
        return false;
    };
    let wet = species == "volitans" && water_at(world, pos);
    if world.write(&[BlockUpdate {
        position: pos,
        state: ids.stages[index][if wet { 3 } else { 0 }],
        flags: UPDATE_ALL,
    }]) != 1
    {
        return false;
    }
    let egg = bred_egg(mother_id, taming::owner(mother), random(2) as i8);
    save(world, pos, &egg);
    sound(world, pos, "minecraft:entity.turtle.lay_egg");
    true
}

fn save(world: World<'_>, pos: Pos, egg: &Egg) {
    if let Ok(bytes) = fastnbt::to_bytes(egg) {
        world.set_entity(pos, &bytes);
    }
}

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(ids) = ids() else {
        return;
    };
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    if events.is_empty() && active.is_none() {
        return;
    }
    let positions = active
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default();
    let is_egg = |state| ids.stages.iter().any(|stages| stages.contains(&state));
    for event in events {
        if is_egg(event.state) && event.reason != UNLOADED {
            positions.insert(event.position);
        } else if is_egg(event.previous) || event.reason == UNLOADED {
            positions.remove(&event.position);
        }
    }
    positions.retain(|&pos| advance(world, pos, ids));
    HAS_ACTIVE.store(
        active
            .as_ref()
            .is_some_and(|w| w.values().any(|s| !s.is_empty())),
        std::sync::atomic::Ordering::Relaxed,
    );
}

fn cindervane_piebald(female: bool, roll: u64) -> bool {
    roll < if female { 8 } else { 15 }
}

#[cfg(test)]
mod maternal_inheritance_tests {
    use super::*;

    #[test]
    fn incubation_and_clutch_placement_keep_three_distinct_identities() {
        let mother = [0x80, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 0xff];
        let owner = [0x44; 16];
        let placer = [0x77; 16];
        for gender in [0, 1] {
            let egg = bred_egg(mother, Some(owner), gender);
            let bytes = fastnbt::to_bytes(&egg).unwrap();
            let raw: HashMap<String, fastnbt::Value> = fastnbt::from_bytes(&bytes).unwrap();
            assert_eq!(
                raw.get("MotherUUID"),
                Some(&fastnbt::Value::IntArray(IntArray::new(vec![
                    0x8001_0203_u32 as i32,
                    0x0405_0607,
                    0x0809_0a0b,
                    0x0c0d_0eff,
                ])))
            );
            let mut egg = read_egg(&bytes).unwrap();
            assert_eq!(advancement_owner(&egg), Some(owner));
            egg.hatch_progress = 0.75;
            record_placer(&mut egg, placer);
            let restored = read_egg(&fastnbt::to_bytes(&egg).unwrap()).unwrap();
            assert_eq!(mother_uuid(&restored), Some(mother));
            assert_eq!(owner_uuid(&restored), Some(owner));
            assert_eq!(advancement_owner(&restored), Some(placer));
            assert_eq!(restored.baby_gender, Some(gender));
            assert_eq!(restored.hatch_progress.to_bits(), 0.75_f64.to_bits());
        }
    }

    #[test]
    fn absent_or_malformed_mother_does_not_adopt_the_owner_or_placer() {
        use fastnbt::Value;

        let owner = [0x33; 16];
        let placer = [0x55; 16];
        for invalid in [
            None,
            Some(Value::IntArray(IntArray::new(vec![1, 2, 3]))),
            Some(Value::IntArray(IntArray::new(vec![1, 2, 3, 4, 5]))),
            Some(Value::String("not-a-uuid".to_owned())),
        ] {
            let mut raw = HashMap::from([
                ("OwnerUUID", Value::IntArray(encode_uuid(owner))),
                ("HatchProgressTicks", Value::Int(9_000)),
            ]);
            if let Some(value) = invalid {
                raw.insert("MotherUUID", value);
            }
            let mut egg = read_egg(&fastnbt::to_bytes(&raw).unwrap()).unwrap();
            record_placer(&mut egg, placer);
            let restored = read_egg(&fastnbt::to_bytes(&egg).unwrap()).unwrap();
            assert_eq!(mother_uuid(&restored), None);
            assert_eq!(owner_uuid(&restored), Some(owner));
            assert_eq!(advancement_owner(&restored), Some(placer));
            assert_eq!(restored.hatch_progress.to_bits(), 0.5_f64.to_bits());
            assert_eq!(restored.baby_gender, None);
        }
    }

    #[test]
    fn maternal_identity_alone_neither_tames_nor_grants_player_credit() {
        let mother = [0xa5; 16];
        let egg = bred_egg(mother, None, 1);
        let restored = read_egg(&fastnbt::to_bytes(&egg).unwrap()).unwrap();
        assert_eq!(mother_uuid(&restored), Some(mother));
        assert_eq!(owner_uuid(&restored), None);
        assert_eq!(advancement_owner(&restored), None);
    }
}

#[cfg(test)]
mod cold_incubation_tests {
    use super::cold_incubation;

    #[test]
    fn only_a_loaded_overworld_match_allows_incubation() {
        for answer in [Some(true), Some(false), None] {
            assert_eq!(
                cold_incubation(Some("minecraft:overworld"), |tag| {
                    assert_eq!(tag, "#saintsdragons:cold_dragon_breeding_biomes");
                    answer
                }),
                answer
            );
        }
        for dimension in [
            "minecraft:the_end",
            "minecraft:the_nether",
            "custom:overworld",
        ] {
            assert_eq!(
                cold_incubation(Some(dimension), |_| unreachable!()),
                Some(false)
            );
        }
        assert_eq!(cold_incubation(None, |_| unreachable!()), None);
    }
}

#[cfg(test)]
mod breeding_site_tests {
    use super::{Pos, egg_spot};

    #[test]
    fn nearest_permitted_site_checks_the_actual_egg_height() {
        let center = Pos { x: 5, y: 80, z: -5 };
        let floor = |p: Pos| Some(Pos { y: 81, ..p });
        let near = Pos { x: 6, y: 81, z: -5 };
        let far = Pos { x: 2, ..near };
        let chosen = egg_spot(center, "atroxiia", floor, |egg| {
            if egg.x == 5 {
                return None;
            }
            Some(egg == far || egg == near)
        });
        assert_eq!(chosen, Some(near));
        assert_eq!(egg_spot(center, "atroxiia", floor, |_| Some(false)), None);
        assert_eq!(egg_spot(center, "atroxiia", floor, |_| None), None);
        assert_eq!(
            egg_spot(center, "raevyx", floor, |_| unreachable!()),
            floor(center)
        );
    }
}

#[cfg(test)]
mod hakuguma_tests {
    use super::*;
    #[test]
    fn cold_egg_clock_and_growth() {
        let p = SPECIES.iter().find(|s| s.name == "hakuguma").unwrap();
        assert_eq!(p.ticks, 18000);
        assert_eq!(juvenile_health(p), 70.0);
        assert_eq!(juvenile_scale(p.juvenile.2), 0.5);
        assert_eq!(p.shape.max, [11, 8, 11]);
        let t = 1.0 / f64::from(p.ticks);
        assert_eq!(
            hatch_step(0.666615, 0.666615 + t, 1, false),
            HatchStep::Crack(2)
        );
        assert_eq!(
            hatch_step(0.99999, 1.0, 2, false),
            HatchStep::Hatch(HatchCause::Timed)
        );
    }
}

#[test]
fn sylvestria_egg_growth_and_dimensions() {
    let egg = SPECIES.iter().find(|s| s.name == "sylvestria").unwrap();
    assert_eq!(egg.path, "sylvestria_egg");
    assert_eq!(egg.map_color, "color_green");
    assert_eq!(egg.shape.min, [5, 0, 5]);
    assert_eq!(egg.shape.max, [11, 7, 11]);
    assert_eq!(properties(egg), STATES.map(str::to_owned).to_vec());
    assert_eq!(egg.ticks, 18_000);
    assert_eq!(
        bounded_hatch_ticks(egg.name, hatch_ticks(50_000.0, None)),
        18_000.0
    );
    assert_eq!(bounded_hatch_ticks(egg.name, hatch_ticks(15.6, None)), 16.0);
    assert_eq!(bounded_hatch_ticks(egg.name, hatch_ticks(0.0, None)), 1.0);
    assert_eq!(bounded_hatch_ticks("stegonaut", 30_000.0), 30_000.0);
    assert_eq!(juvenile_health(egg), 112.0);
    assert_eq!(sylvestria_baby_max(200.0), 140.0);
    assert_eq!(flight_speed(egg.name, true), Some(0.0));
    assert_eq!(flight_speed(egg.name, false), Some(0.75));
    for (female, juvenile, expected) in [
        (true, false, 1.0),
        (false, false, 0.85),
        (true, true, 0.25),
        (false, true, 0.2125),
    ] {
        assert!((sylvestria_scale(female, juvenile) - expected).abs() < 1e-9);
    }
    let mut growth = Growth {
        remaining: GROW_TICKS,
        piebald_on_maturity: false,
        void_kissed_on_maturity: false,
        stunted: false,
    };
    assert!(!growth.advance(23_999));
    assert!(growth.advance(1));
    growth.stunt();
    assert!(!growth.advance(48_000));
    assert_eq!(growth.remaining, 24_000);
}
