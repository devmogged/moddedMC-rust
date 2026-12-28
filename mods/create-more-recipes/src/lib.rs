//! Create More Recipes 1.2.1-fix1 (NeoForge 1.21.1), by iglee42.
//! The snowman cooler state machine is ported from its block and block entity.
//! Create owns basin processing and moving contraptions.

mod arm_deposit;
mod block_spout;
mod contraption;
mod cooler;
mod cooler_effects;
mod cooler_payment;
mod cooler_visuals;
mod custom_fan;
mod processing_ingredient;
mod processing_output;
mod smithing_press;
mod smithing_runtime;
mod spout_completion;
mod spout_state;
mod spout_tank;
mod spout_visuals;

use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use block_spout::{BlockSpout, Random as SpoutRandom, Recipe, RecipeBook};
use cooler::{Cooler, Fuel, Heat};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, UNLOADED_STATE, UPDATE_ALL, World, WorldExtension,
    },
    crafting::{self, Crafting},
    effects::{self, Effects, ParticleOption},
    entities::{self, EntitiesExtension},
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, PreUseRay, UseBlock, UseMob,
        UseOnBlock, UseResult,
    },
    items::{self, Item, Items},
    mobs::{self, Mobs, MobsExtension, ProjectileImpact},
    multi_entity_cas::{self, CellOutput},
    resources::{self, Resources},
    services::{
        create_fluid_tanks,
        create_heat::{self, Heat as CreateHeat},
    },
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use serde::{Deserialize, Serialize};

const COOLER: &str = "cmr:snowman_cooler";
const EMPTY_COOLER: &str = "cmr:empty_snowman_cooler";
const ENTITY: &str = "cmr:blaze_heater";
const BLOCK_SPOUT: &str = "cmr:block_spout";
const BLOCK_SPOUT_ENTITY: &str = "cmr:block_spout";
const SPOUT_TANK_FIELD: &str = "Tanks[0].TankContent";
const FACES: [&str; 4] = ["north", "east", "south", "west"];
const HEATS: [&str; 4] = ["idle", "fading", "cooling", "freezing"];
const FROZEN_CAKE: &str = "cmr:frozen_cake";
const CREATIVE_BLAZE_CAKE: &str = "create:creative_blaze_cake";

static CONTENT: OnceLock<Content> = OnceLock::new();
static ITEMS: OnceLock<Items> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static MOB_CONTAINERS: OnceLock<interaction::MobContainers> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static RESOURCES: OnceLock<Resources> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static CRAFTING: OnceLock<Crafting> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static STATES: OnceLock<CoolerStates> = OnceLock::new();
static BLOCK_SPOUT_STATES: OnceLock<BlockSpoutStates> = OnceLock::new();
static BLOCK_SPOUT_OUTPUT: OnceLock<CellOutput> = OnceLock::new();
static RECIPE_BOOK: Mutex<Option<Arc<RecipeBook>>> = Mutex::new(None);
static WORLDS: Mutex<Option<HashMap<usize, WorldEntries>>> = Mutex::new(None);
static HAS_ENTRIES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

const BLOCK_SPOUT_SHAPE: [ShapeBox; 2] = [
    ShapeBox {
        min: [1, 2, 1],
        max: [15, 14, 15],
    },
    ShapeBox {
        min: [2, 0, 2],
        max: [14, 16, 14],
    },
];

struct CreateMoreRecipes;

impl Mod for CreateMoreRecipes {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::ContentEntityTransaction)?;
        let _ = CONTENT.set(content);
        cooler_visuals::require(content)?;
        spout_visuals::require()?;
        let _ = BLOCK_SPOUT_OUTPUT.set(multi_entity_cas::require_output()?);
        let _ = ITEMS.set(items::require()?);
        let _ = RESOURCES.set(resources::require()?);
        let _ = STACKS.set(stacks::require()?);
        let effects = effects::require()?;
        effects.require_particle_options()?;
        let _ = EFFECTS.set(effects);
        cooler_effects::require(content)?;
        moddedmc_api::services::create_contraption::require()?;
        let _ = CRAFTING.set(crafting::require()?);
        entities::require()?.require_extension(EntitiesExtension::Carriers)?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::ProjectileImpacts)?;
        let _ = MOBS.set(mobs);
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::PlayerBlockPermission)?;
        interaction.require_extension(InteractionExtension::LivingItemUse)?;
        interaction.require_extension(InteractionExtension::PreUseRay)?;
        interaction.require_extension(InteractionExtension::UseRayExchange)?;
        cooler_payment::require(interaction)?;
        let _ = MOB_CONTAINERS.set(interaction::require_mob_containers()?);
        let _ = INTERACTION.set(interaction);
        let _ = TAGS.set(tags::require()?);
        custom_fan::start()?;
        smithing_runtime::require(*CONTENT.get().expect("content initialized"))?;
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let Some(&content) = CONTENT.get() else {
            return Err(RegistrationError::InvalidDefinition);
        };
        let Some(&items) = ITEMS.get() else {
            return Err(RegistrationError::InvalidDefinition);
        };
        for (id, name) in [
            ("cmr:frozen_cake_base", "Frozen Cake Base"),
            (FROZEN_CAKE, "Frozen Cake"),
        ] {
            items.add_item(
                registry,
                &Item {
                    id,
                    display_name: name,
                    // Original Item::new has no food or placement behavior.
                    carrier: "minecraft:paper",
                    model: if id == FROZEN_CAKE {
                        "cmr:item/frozen_cake"
                    } else {
                        "cmr:item/frozen_cake_base"
                    },
                },
            )?;
        }
        let properties: Vec<_> = FACES
            .iter()
            .flat_map(|face| HEATS.map(|heat| format!("facing={face},snowman={heat}")))
            .collect();
        let states: Vec<_> = properties
            .iter()
            .map(|properties| State {
                properties,
                physical: "minecraft:iron_block",
                model: "cmr:block/snowman_cooler/block",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                // AllShapes.HEATER_BLOCK_SHAPE for selection and entity collision.
                shape: &[ShapeBox {
                    min: [1, 0, 1],
                    max: [15, 14, 15],
                }],
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: COOLER,
                display_name: "Snowman Cooler",
                entity: ENTITY,
                item_model: "cmr:item/snowman_cooler",
                states: &states,
            },
            Some(placed),
        )?;
        content.add_block(
            registry,
            &Block {
                id: EMPTY_COOLER,
                display_name: "Empty Snowman Cooler",
                entity: "",
                item_model: "cmr:item/empty_snowman_cooler",
                states: &[State {
                    properties: "",
                    physical: "minecraft:iron_block",
                    model: "cmr:block/snowman_cooler/block",
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                }],
            },
            None,
        )?;
        register_block_spout(content, registry)?;
        arm_deposit::register()?;
        let basin_heat =
            create_heat::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for face in FACES {
            for (index, level) in HEATS.into_iter().enumerate() {
                content.set_comparator_output(
                    registry,
                    &format!("{COOLER}[facing={face},snowman={level}]"),
                    index.saturating_sub(1) as u8,
                )?;
            }
            for (level, heat) in [
                ("cooling", CreateHeat::Cooled),
                ("freezing", CreateHeat::Frozen),
            ] {
                let selector = format!("{COOLER}[facing={face},snowman={level}]");
                if !basin_heat.declare_state(&selector, heat) {
                    return Err(RegistrationError::InvalidDefinition);
                }
            }
        }
        smithing_runtime::register(content, registry)?;
        contraption::register()?;
        content.on_replaced(registry, smithing_runtime::replaced)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_player_block_permission(registry, smithing_runtime::permission)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_use_block(registry, use_block)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_pre_use_ray(registry, capture_stacked_spawner)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_use_on_block(registry, capture_spawner)?;
        INTERACTION
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_use_living(registry, capture_living)?;
        MOBS.get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_projectile_impact(registry, projectile_impact)?;
        content.on_tick(registry, tick)
    }
}

fn register_block_spout(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let tanks = create_fluid_tanks::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let properties: Vec<_> = (0..=15).map(|signal| format!("signal={signal}")).collect();
    let states: Vec<_> = properties
        .iter()
        .map(|properties| State {
            properties,
            physical: "minecraft:copper_block",
            model: "create:block/spout/block",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &BLOCK_SPOUT_SHAPE,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: BLOCK_SPOUT,
            display_name: "Block Spout",
            entity: BLOCK_SPOUT_ENTITY,
            item_model: "cmr:item/block_spout",
            states: &states,
        },
        None,
    )?;
    content
        .require_comparator_output()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    for (signal, properties) in properties.iter().enumerate() {
        let selector = format!("{BLOCK_SPOUT}[{properties}]");
        content.set_comparator_output(registry, &selector, signal as u8)?;
        if !tanks.declare_state(&selector, block_spout::CAPACITY_MB, 0x3e, SPOUT_TANK_FIELD) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    Ok(())
}

#[derive(Default)]
struct BlockSpoutStates {
    by_id: HashMap<u32, u8>,
    by_signal: [Option<u32>; 16],
}

impl BlockSpoutStates {
    fn resolve(content: Content) -> Option<Self> {
        let mut states = Self::default();
        for signal in 0..=15u8 {
            let selector = format!("{BLOCK_SPOUT}[signal={signal}]");
            let id = content.state(&selector)?;
            states.by_id.insert(id, signal);
            states.by_signal[signal as usize] = Some(id);
        }
        Some(states)
    }

    // Content events can lag a replacement. Do not ask the host to read or
    // materialize a block entity until the actual loaded cell is our spout;
    // the returned snapshot must also still belong to a spout state.
    fn admit_snapshot(
        &self,
        live_state: u32,
        snapshot: impl FnOnce() -> Option<EntitySnapshot>,
    ) -> Option<EntitySnapshot> {
        if !self.by_id.contains_key(&live_state) {
            return None;
        }
        snapshot().filter(|saved| self.by_id.contains_key(&saved.state))
    }

    fn snapshot(&self, world: World<'_>, pos: Pos) -> Option<EntitySnapshot> {
        let mut live = [UNLOADED_STATE];
        if !world.read(&[pos], &mut live) {
            return None;
        }
        self.admit_snapshot(live[0], || world.entity_snapshot(pos))
    }
}

#[derive(Default)]
struct WorldEntries {
    coolers: HashMap<Pos, CoolerEntry>,
    spouts: HashMap<Pos, BlockSpoutEntry>,
    visuals: HashMap<Pos, cooler_visuals::Visual>,
    spout_visuals: HashMap<Pos, spout_visuals::Visual>,
}

#[derive(Default)]
struct CoolerStates {
    by_id: HashMap<u32, (usize, Heat)>,
    by_value: [[Option<u32>; 4]; 4],
}

impl CoolerStates {
    fn resolve() -> Self {
        let mut ids = Self::default();
        let Some(content) = CONTENT.get() else {
            return ids;
        };
        for (facing, face) in FACES.iter().enumerate() {
            for (heat_idx, heat) in HEATS.iter().enumerate() {
                let selector = format!("{COOLER}[facing={face},snowman={heat}]");
                if let Some(id) = content.state(&selector) {
                    let level = match heat_idx {
                        0 => Heat::Idle,
                        1 => Heat::Fading,
                        2 => Heat::Cooling,
                        _ => Heat::Freezing,
                    };
                    ids.by_id.insert(id, (facing, level));
                    ids.by_value[facing][heat_idx] = Some(id);
                }
            }
        }
        ids
    }

    fn lookup(&self, facing: usize, heat: Heat) -> Option<u32> {
        self.by_value
            .get(facing)?
            .get(heat as usize)
            .copied()
            .flatten()
    }

    fn live_state(world: World<'_>, pos: Pos) -> u32 {
        let mut live = [UNLOADED_STATE];
        if world.read(&[pos], &mut live) {
            live[0]
        } else {
            UNLOADED_STATE
        }
    }

    fn admit<T>(&self, live_state: u32, operation: impl FnOnce() -> Option<T>) -> Option<T> {
        if !self.by_id.contains_key(&live_state) {
            return None;
        }
        operation()
    }

    fn admit_read(
        &self,
        mut live_state: impl FnMut() -> u32,
        entity: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Option<Vec<u8>> {
        self.admit(live_state(), entity)
            .filter(|_| self.by_id.contains_key(&live_state()))
    }

    fn read_entity(&self, world: World<'_>, pos: Pos) -> Option<Vec<u8>> {
        self.admit_read(|| Self::live_state(world, pos), || world.entity(pos))
    }

    fn admit_snapshot(
        &self,
        live_state: u32,
        snapshot: impl FnOnce() -> Option<EntitySnapshot>,
    ) -> Option<EntitySnapshot> {
        self.admit(live_state, snapshot)
            .filter(|snapshot| self.by_id.contains_key(&snapshot.state))
    }

    fn snapshot(&self, world: World<'_>, pos: Pos) -> Option<EntitySnapshot> {
        // A stale callback must not ask the host to materialize a known
        // foreign entity. Check the returned state too, before decoding NBT.
        self.admit_snapshot(Self::live_state(world, pos), || world.entity_snapshot(pos))
    }
}

fn states() -> &'static CoolerStates {
    STATES.get_or_init(CoolerStates::resolve)
}

fn facing_for_yaw(yaw: f32) -> usize {
    // BlockPlaceContext#getHorizontalDirection().getOpposite:
    // yaw 0 (player faces south) places the cooler facing north.
    (((yaw / 90.0) + 0.5).floor() as i32).rem_euclid(4) as usize
}

fn placed(context: Placement<'_>) -> Option<u32> {
    if smithing_runtime::is_state(context.state) {
        return smithing_runtime::place(context);
    }
    states().lookup(facing_for_yaw(context.yaw), Heat::Idle)
}

#[derive(Clone, Copy)]
struct CoolerEntry {
    facing: usize,
    state_heat: Heat,
    cooler: Cooler,
    goggles: bool,
    train_hat: bool,
    /// The last NBT save failed, so it is retried on the next tick.
    unsaved: bool,
}

#[derive(Default, Clone, Copy, Deserialize, Serialize)]
struct CoolerSaved {
    #[serde(default, rename = "fuelLevel", skip_serializing_if = "Option::is_none")]
    fuel_level: Option<i32>,
    #[serde(
        default,
        rename = "burnTimeRemaining",
        skip_serializing_if = "Option::is_none"
    )]
    burn_time_remaining: Option<i32>,
    #[serde(default, rename = "isCreative", skip_serializing_if = "is_false")]
    is_creative: bool,
    #[serde(
        default,
        rename = "Goggles",
        deserialize_with = "present_decoration",
        skip_serializing_if = "is_false"
    )]
    goggles: bool,
    #[serde(
        default,
        rename = "TrainHat",
        deserialize_with = "present_decoration",
        skip_serializing_if = "is_false"
    )]
    train_hat: bool,
}

// The release checks CompoundTag.contains for these two decorations. Decode
// the present NBT value without interpreting its contents as a Boolean.
fn present_decoration<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    Value::deserialize(deserializer).map(|_| true)
}

fn is_false(value: &bool) -> bool {
    !value
}

impl CoolerSaved {
    fn from_cooler(cooler: Cooler) -> Self {
        Self {
            fuel_level: (!cooler.creative).then_some(cooler.fuel as i32),
            burn_time_remaining: (!cooler.creative)
                .then_some(i32::try_from(cooler.remaining).unwrap_or(i32::MAX)),
            is_creative: cooler.creative,
            goggles: false,
            train_hat: false,
        }
    }

    fn restore(self, heat: Heat) -> Cooler {
        Cooler::restore(
            self.fuel_level.unwrap_or_default(),
            self.burn_time_remaining.unwrap_or_default(),
            self.is_creative,
            heat,
        )
    }
}

impl CoolerEntry {
    fn load(world: World<'_>, pos: Pos, facing: usize, heat: Heat) -> Self {
        let saved = states()
            .read_entity(world, pos)
            .and_then(|bytes| fastnbt::from_bytes::<CoolerSaved>(&bytes).ok())
            .unwrap_or_default();
        Self {
            facing,
            state_heat: heat,
            cooler: saved.restore(heat),
            goggles: saved.goggles,
            train_hat: saved.train_hat,
            unsaved: false,
        }
    }

    fn encoded(&self, nbt: &[u8]) -> Option<Vec<u8>> {
        let mut saved = CoolerSaved::from_cooler(self.cooler);
        saved.goggles = self.goggles;
        saved.train_hat = self.train_hat;
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(nbt).ok()?;
        let encoded = fastnbt::to_bytes(&saved).ok()?;
        let owned: HashMap<String, Value> = fastnbt::from_bytes(&encoded).ok()?;
        for key in [
            "fuelLevel",
            "burnTimeRemaining",
            "isCreative",
            "Goggles",
            "TrainHat",
        ] {
            fields.remove(key);
        }
        fields.extend(owned);
        fastnbt::to_bytes(&fields).ok()
    }

    fn save(&mut self, world: World<'_>, pos: Pos) -> bool {
        self.unsaved = !states().snapshot(world, pos).is_some_and(|snapshot| {
            self.encoded(&snapshot.nbt)
                .is_some_and(|bytes| world.compare_entity(pos, &snapshot, &bytes))
        });
        !self.unsaved
    }

    fn update_state(&mut self, world: World<'_>, pos: Pos) {
        self.update_state_with(
            states(),
            || CoolerStates::live_state(world, pos),
            |id| {
                world.write(&[BlockUpdate {
                    position: pos,
                    state: id,
                    flags: UPDATE_ALL,
                }]) == 1
            },
        );
    }

    fn update_state_with(
        &mut self,
        states: &CoolerStates,
        live_state: impl FnOnce() -> u32,
        write: impl FnOnce(u32) -> bool,
    ) {
        let wanted = self.cooler.heat();
        if !self.unsaved
            && self.state_heat != wanted
            && let Some(id) = states.lookup(self.facing, wanted)
            && states
                .admit(live_state(), || write(id).then_some(()))
                .is_some()
        {
            self.state_heat = wanted;
        }
    }
}

#[cfg(test)]
mod cooler_custody_tests {
    use super::*;

    #[test]
    fn saved_decorations_use_presence_without_changing_fuel_or_serialization() {
        let prior = HashMap::from([
            ("fuelLevel".to_owned(), Value::Int(2)),
            ("burnTimeRemaining".to_owned(), Value::Int(3200)),
            ("isCreative".to_owned(), Value::Byte(0)),
            ("Foreign".to_owned(), Value::String("retained".into())),
        ]);
        let bytes = fastnbt::to_bytes(&prior).unwrap();
        let saved: CoolerSaved = fastnbt::from_bytes(&bytes).unwrap();
        assert!(!saved.goggles && !saved.train_hat && !saved.is_creative);
        assert_eq!(saved.restore(Heat::Freezing).fuel, Fuel::Special);
        assert_eq!(saved.restore(Heat::Freezing).remaining, 3200);

        for key in ["Goggles", "TrainHat"] {
            let other = if key == "Goggles" {
                "TrainHat"
            } else {
                "Goggles"
            };
            for value in [
                Value::Byte(0),
                Value::Byte(1),
                Value::Int(0),
                Value::Double(0.0),
                Value::String(String::new()),
                Value::List(vec![Value::Int(0)]),
                Value::Compound(HashMap::new()),
                Value::IntArray(fastnbt::IntArray::new(vec![0, 1])),
            ] {
                let mut fields = prior.clone();
                fields.insert(key.to_owned(), value);
                let bytes = fastnbt::to_bytes(&fields).unwrap();
                let saved: CoolerSaved = fastnbt::from_bytes(&bytes).unwrap();
                assert_eq!(saved.goggles, key == "Goggles");
                assert_eq!(saved.train_hat, key == "TrainHat");
                assert!(!saved.is_creative);
                let cooler = saved.restore(Heat::Freezing);
                assert_eq!(cooler.fuel, Fuel::Special);
                assert_eq!(cooler.remaining, 3200);
                let entry = CoolerEntry {
                    facing: 0,
                    state_heat: Heat::Freezing,
                    cooler,
                    goggles: saved.goggles,
                    train_hat: saved.train_hat,
                    unsaved: false,
                };
                let written: HashMap<String, Value> =
                    fastnbt::from_bytes(&entry.encoded(&bytes).unwrap()).unwrap();
                assert_eq!(written.get(key), Some(&Value::Byte(1)));
                assert!(!written.contains_key(other));
                assert_eq!(written.get("fuelLevel"), Some(&Value::Int(2)));
                assert_eq!(written.get("burnTimeRemaining"), Some(&Value::Int(3200)));
                assert!(!written.contains_key("isCreative"));
                assert_eq!(written.get("Foreign"), prior.get("Foreign"));
            }
        }

        let mut both = prior;
        both.insert("Goggles".into(), Value::Byte(0));
        both.insert("TrainHat".into(), Value::String(String::new()));
        both.insert("isCreative".into(), Value::Byte(1));
        let saved: CoolerSaved = fastnbt::from_bytes(&fastnbt::to_bytes(&both).unwrap()).unwrap();
        assert!(saved.goggles && saved.train_hat && saved.is_creative);
        let cooler = saved.restore(Heat::Cooling);
        assert!(cooler.creative);
        assert_eq!(cooler.heat(), Heat::Cooling);
    }

    fn owned_states() -> CoolerStates {
        let mut states = CoolerStates::default();
        states.by_id.insert(42, (1, Heat::Cooling));
        states.by_id.insert(43, (1, Heat::Idle));
        states.by_value[1][Heat::Cooling as usize] = Some(42);
        states.by_value[1][Heat::Idle as usize] = Some(43);
        states
    }

    #[test]
    fn known_foreign_and_unloaded_never_request_entity_data() {
        let states = owned_states();
        for live in [900, UNLOADED_STATE] {
            assert!(
                states
                    .admit_read(|| live, || panic!("foreign entity read"))
                    .is_none()
            );
            assert!(
                states
                    .admit_snapshot(live, || panic!("foreign snapshot request"))
                    .is_none()
            );
        }
    }

    #[test]
    fn returned_foreign_data_is_refused_and_owned_data_is_preserved() {
        let states = owned_states();
        let data = vec![1, 2, 3];
        let mut after = [42, 900].into_iter();
        let result = states.admit_read(|| after.next().unwrap(), || Some(data.clone()));
        assert!(result.is_none());
        let mut after = [42, 43].into_iter();
        let result = states.admit_read(|| after.next().unwrap(), || Some(data.clone()));
        assert_eq!(result, Some(data.clone()));
        let foreign = EntitySnapshot {
            state: 900,
            incarnation: 17,
            nbt: data.clone(),
        };
        assert!(states.admit_snapshot(42, || Some(foreign)).is_none());
        assert!(states.admit_snapshot(42, || None).is_none());
        let owned = EntitySnapshot {
            state: 43,
            incarnation: 19,
            nbt: data,
        };
        let actual = states.admit_snapshot(42, || Some(owned.clone())).unwrap();
        assert_eq!(actual.state, owned.state);
        assert_eq!(actual.incarnation, owned.incarnation);
        assert_eq!(actual.nbt, owned.nbt);
    }

    #[test]
    fn stale_heat_transition_never_writes_foreign_or_unloaded_state() {
        let states = owned_states();
        // A cached cooling state may outlive that block, while absent fuel
        // already projects Idle and thus requests a state change without a save.
        let mut entry = CoolerEntry {
            facing: 1,
            state_heat: Heat::Cooling,
            cooler: Cooler::default(),
            goggles: false,
            train_hat: false,
            unsaved: false,
        };
        for live in [900, UNLOADED_STATE] {
            entry.update_state_with(&states, || live, |_| panic!("foreign heat write"));
            assert_eq!(entry.state_heat, Heat::Cooling);
        }
        entry.unsaved = true;
        entry.update_state_with(
            &states,
            || panic!("unsaved heat read"),
            |_| panic!("unsaved heat write"),
        );
        assert_eq!(entry.state_heat, Heat::Cooling);
        entry.unsaved = false;
        let refuse = |wanted| {
            assert_eq!(wanted, 43);
            false
        };
        entry.update_state_with(&states, || 42, refuse);
        assert_eq!(entry.state_heat, Heat::Cooling);
        let accept = |wanted| {
            assert_eq!(wanted, 43);
            true
        };
        entry.update_state_with(&states, || 42, accept);
        assert_eq!(entry.state_heat, Heat::Idle);
        entry.update_state_with(
            &states,
            || panic!("unchanged heat read"),
            |_| panic!("unchanged heat write"),
        );
    }
}

fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    smithing_runtime::tick(world, events);
    if events.is_empty() && !HAS_ENTRIES.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let map = states();
    let Some(content) = CONTENT.get() else {
        return;
    };
    let spout_states =
        BLOCK_SPOUT_STATES.get_or_init(|| BlockSpoutStates::resolve(*content).unwrap_or_default());
    let mut locked = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let worlds = locked.get_or_insert_with(HashMap::new);
    let entries = worlds.entry(world.id()).or_default();
    for event in events {
        if event.reason == content::UNLOADED {
            entries.coolers.remove(&event.position);
            entries.spouts.remove(&event.position);
            continue;
        }
        if let Some((facing, heat)) = map.by_id.get(&event.state).copied() {
            let entry = entries
                .coolers
                .entry(event.position)
                .or_insert_with(|| CoolerEntry::load(world, event.position, facing, heat));
            entry.facing = facing;
            entry.state_heat = heat;
        } else {
            entries.coolers.remove(&event.position);
        }
        if let Some(signal) = spout_states.by_id.get(&event.state).copied() {
            let entry = entries.spouts.entry(event.position).or_insert_with(|| {
                BlockSpoutEntry::load(world, event.position, signal, spout_states)
            });
            entry.signal = signal;
        } else {
            entries.spouts.remove(&event.position);
        }
    }
    for (&pos, entry) in entries.coolers.iter_mut() {
        let before = entry.cooler;
        entry.cooler.tick();
        // A failed save or block write is retried every tick until it lands.
        if before != entry.cooler || entry.unsaved {
            entry.save(world, pos);
        }
        entry.update_state(world, pos);
    }
    cooler_visuals::tick(world, time, &entries.coolers, &mut entries.visuals);
    cooler_effects::tick(world, time, &entries.coolers);
    if entries.spouts.is_empty() {
        spout_visuals::tick(world, &entries.spouts, &mut entries.spout_visuals);
        HAS_ENTRIES.store(
            worlds
                .values()
                .any(|e| !e.coolers.is_empty() || !e.spouts.is_empty()),
            std::sync::atomic::Ordering::Relaxed,
        );
        return;
    }
    HAS_ENTRIES.store(true, std::sync::atomic::Ordering::Relaxed);
    let (
        Some(&resources),
        Some(&content),
        Some(&tags),
        Some(&stacks),
        Some(&effects),
        Some(&output),
    ) = (
        RESOURCES.get(),
        CONTENT.get(),
        TAGS.get(),
        STACKS.get(),
        EFFECTS.get(),
        BLOCK_SPOUT_OUTPUT.get(),
    )
    else {
        return;
    };
    let Some(recipes) = current_recipes(resources, content, tags, stacks) else {
        return;
    };
    for (&pos, entry) in entries.spouts.iter_mut() {
        entry.tick(
            world,
            pos,
            time,
            spout_states,
            content,
            tags,
            stacks,
            effects,
            output,
            &recipes.recipes,
        );
    }
    spout_visuals::tick(world, &entries.spouts, &mut entries.spout_visuals);
}

fn current_recipes(
    resources: Resources,
    content: Content,
    tags: Tags,
    stacks: ItemStacks,
) -> Option<Arc<RecipeBook>> {
    let generation = resources.generation();
    let mut book = RECIPE_BOOK.lock().unwrap_or_else(PoisonError::into_inner);
    if book
        .as_ref()
        .is_none_or(|current| current.generation != generation)
    {
        *book = RecipeBook::load(resources, content, tags, stacks).map(Arc::new);
    }
    book.clone()
}

struct BlockSpoutEntry {
    spout: BlockSpout,
    signal: u8,
    // Volatile like the matched recipe: after a reload the spout re-matches
    // the current work cell rather than restoring a stale reservation.
    work_input: Option<u32>,
}

impl BlockSpoutEntry {
    fn load(world: World<'_>, pos: Pos, signal: u8, states: &BlockSpoutStates) -> Self {
        let spout = states
            .snapshot(world, pos)
            .and_then(|snapshot| fastnbt::from_bytes::<block_spout::SpoutSave>(&snapshot.nbt).ok())
            .map(BlockSpout::load)
            .unwrap_or_default();
        Self {
            spout,
            signal,
            work_input: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tick(
        &mut self,
        world: World<'_>,
        pos: Pos,
        time: u64,
        states: &BlockSpoutStates,
        content: Content,
        tags: Tags,
        stacks: ItemStacks,
        effects: Effects,
        output: CellOutput,
        recipes: &[Recipe],
    ) {
        let Some(snapshot) = states.snapshot(world, pos) else {
            return;
        };
        let Ok(mut entity) = fastnbt::from_bytes::<Value>(&snapshot.nbt) else {
            return;
        };
        let Some(mut fluid) = spout_tank::read(&entity) else {
            // An unreadable save is neither empty nor fuel. Re-match after a
            // repair instead of running a stale recipe against a new tank.
            self.spout.active_recipe = None;
            self.work_input = None;
            return;
        };
        let previous_fluid = fluid.clone();
        let target = Pos {
            x: pos.x,
            y: pos.y.saturating_sub(2),
            z: pos.z,
        };
        let mut target_state = [UNLOADED_STATE];
        if !world.read(&[target], &mut target_state) || target_state[0] == UNLOADED_STATE {
            return;
        }
        if self
            .work_input
            .is_some_and(|expected| expected != target_state[0])
        {
            // Someone changed the matched work cell. Cancel just the clock;
            // the native saved tank and all byproducts remain untouched.
            if spout_tank::write_progress(&mut entity, -1, None).is_some()
                && let Ok(replacement) = fastnbt::to_bytes(&entity)
                && world.compare_entity(pos, &snapshot, &replacement)
            {
                self.spout = BlockSpout::default();
                self.work_input = None;
            }
            return;
        }
        let mut block_below = content
            .block_item(target_state[0])
            .unwrap_or_else(|| "minecraft:air".to_owned());
        let previous_spout = self.spout.clone();
        let mut random = SpoutRandom::new(spout_seed(world.id(), time, pos));
        let effect = self.spout.tick(
            &mut block_below,
            &mut fluid,
            recipes,
            |registry, tag, id| tags.contains(registry, tag, id),
            &mut random,
        );
        let completion = if let Some(rolled) = effect.completed {
            let Some(completion) = spout_completion::Completion::prepare(
                target,
                target_state[0],
                rolled,
                |block| match block {
                    Some(block) => spout_state::output_state(content, target_state[0], block),
                    None => content.state("minecraft:air"),
                },
                &mut random,
            ) else {
                self.spout = previous_spout;
                return;
            };
            Some(completion)
        } else {
            None
        };
        if let Some(completion) = &completion {
            let mut current = [UNLOADED_STATE];
            if !world.read(&[completion.work.position], &mut current)
                || current[0] != completion.work.expected
            {
                self.spout = previous_spout;
                return;
            }
        }
        let remaining = (previous_fluid != fluid).then_some(fluid.amount_mb);
        if completion.is_some()
            || previous_spout.processing_ticks != self.spout.processing_ticks
            || remaining.is_some()
        {
            if spout_tank::write_progress(&mut entity, self.spout.processing_ticks, remaining)
                .is_none()
            {
                self.spout = previous_spout;
                return;
            }
            let Ok(replacement) = fastnbt::to_bytes(&entity) else {
                self.spout = previous_spout;
                return;
            };
            let committed = if let Some(completion) = &completion
                && completion.work.is_retained()
            {
                // There is no world-cell write in this branch. Publish the
                // complete ground stacks with the exact owned tank and clock.
                completion.settle_retained(output, world, pos, &snapshot, &replacement)
            } else {
                world.compare_entity(pos, &snapshot, &replacement)
            };
            if !committed {
                self.spout = previous_spout;
                return;
            }
        }
        if effect.started {
            // A back-to-back recipe can begin in its completion tick. Its
            // preimage is the result cell, not the old input cell.
            self.work_input = Some(
                completion
                    .as_ref()
                    .map_or(target_state[0], |done| done.work.replacement),
            );
        } else if completion.is_some() {
            self.work_input = None;
        }

        if effect.splash
            && self.spout.take_client_splash()
            && let Some(state) = content.state(&fluid.id)
        {
            let _ = effects.particles_with_options(
                world,
                "minecraft:block",
                [pos.x as f64 + 0.5, pos.y as f64 - 1.0, pos.z as f64 + 0.5],
                [0.2, 0.2, 0.2],
                0.0,
                4,
                ParticleOption::Block(state),
                None,
            );
        }

        if let Some(completion) = completion
            && let Some(update) = completion.work.update()
        {
            // The legacy world transition takes a separate path: published
            // v6 admits content block entities, not a plain work-cell edit.
            // This branch is not a recoverable cross-cell transaction.
            let _ = world.write(&[update]);
            for drop in completion.drops {
                let _ = stacks.spawn(world, drop.position, drop.motion, &drop.stack);
            }
        }

        let signal = if fluid.amount_mb == 0 {
            0
        } else {
            (1 + 14 * fluid.amount_mb.min(block_spout::CAPACITY_MB) / block_spout::CAPACITY_MB)
                as u8
        };
        if signal != self.signal
            && let Some(state) = states.by_signal[signal as usize]
            && world.write(&[BlockUpdate {
                position: pos,
                state,
                flags: UPDATE_ALL,
            }]) == 1
        {
            self.signal = signal;
        }
    }
}

fn spout_seed(world: usize, tick: u64, pos: Pos) -> u64 {
    tick ^ (world as u64).rotate_left(17)
        ^ (pos.x as u32 as u64).rotate_left(7)
        ^ (pos.y as u32 as u64).rotate_left(29)
        ^ (pos.z as u32 as u64).rotate_left(43)
}

fn held_id(context: &UseBlock<'_>) -> Option<String> {
    let bytes = context.stack.read()?;
    let value: Value = fastnbt::from_bytes(&bytes).ok()?;
    let Value::Compound(compound) = value else {
        return None;
    };
    let Value::String(id) = compound.get("id")? else {
        return None;
    };
    Some(id.clone())
}

fn use_block(context: &mut UseBlock<'_>) -> BlockUseResult {
    if smithing_runtime::is_state(context.state) {
        return smithing_runtime::use_block(context);
    }
    let Some(&(facing, heat)) = states().by_id.get(&context.state) else {
        return BlockUseResult::Pass;
    };
    // The default block callback gets an empty stand-in even for a held item.
    // Only the actual hand in useItemOn can remove fitted goggles.
    if !context.with_item {
        return BlockUseResult::Pass;
    }
    let empty_hand = context.stack.count() == 0;
    let id = if empty_hand { None } else { held_id(context) };
    let mut locked = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let worlds = locked.get_or_insert_with(HashMap::new);
    let coolers = &mut worlds.entry(context.world.id()).or_default().coolers;
    let entry = coolers
        .entry(context.position)
        .or_insert_with(|| CoolerEntry::load(context.world, context.position, facing, heat));
    HAS_ENTRIES.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut next = *entry;
    if id.as_deref() == Some("create:goggles") {
        if entry.goggles {
            return BlockUseResult::TryEmptyHand;
        }
        next.goggles = true;
    } else if empty_hand {
        if !entry.goggles {
            return BlockUseResult::Pass;
        }
        next.goggles = false;
    } else {
        let Some(id) = id else {
            return BlockUseResult::TryEmptyHand;
        };
        let fuel = if id == CREATIVE_BLAZE_CAKE {
            None
        } else if TAGS
            .get()
            .is_some_and(|tags| tags.contains("item", "cmr:snowman_cooler_fuel/special", &id))
        {
            Some(Fuel::Special)
        } else if TAGS
            .get()
            .is_some_and(|tags| tags.contains("item", "cmr:snowman_cooler_fuel/regular", &id))
        {
            Some(Fuel::Normal)
        } else {
            return BlockUseResult::TryEmptyHand;
        };

        let accepted = match fuel {
            None => {
                next.cooler.apply_creative_fuel(heat);
                true
            }
            Some(fuel) => next.cooler.refuel(
                fuel,
                context.player.is_some_and(|p| !p.is_simulated_player()),
                false,
            ),
        };
        if !accepted {
            // Consume the interaction, not the item, so the refused bucket
            // cannot fall back to placing powder snow.
            return BlockUseResult::Consume;
        }

        if fuel.is_some() && !context.creative {
            if cooler_payment::settle(context, *entry, &mut next, &id).is_none() {
                return BlockUseResult::Consume;
            }
        } else if !next.save(context.world, context.position) {
            return BlockUseResult::Consume;
        }
        let previous_heat = entry.state_heat;
        *entry = next;
        entry.update_state(context.world, context.position);
        cooler_effects::refuel(
            context.world,
            context.position,
            context.player.map(|player| player.id()),
            fuel.is_none(),
            previous_heat,
            next.cooler.heat(),
        );
        return BlockUseResult::Success;
    }
    if !next.save(context.world, context.position) {
        return BlockUseResult::Pass;
    }
    *entry = next;
    entry.update_state(context.world, context.position);
    BlockUseResult::Success
}

fn item_nbt(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Value::Compound(HashMap::from([
        ("id".to_owned(), Value::String(id.to_owned())),
        ("count".to_owned(), Value::Int(1)),
    ])))
    .ok()
}

fn capturable_spawner(data: &HashMap<String, Value>, capturable: impl Fn(&str) -> bool) -> bool {
    if !matches!(data.get("id"), Some(Value::String(id)) if id == "minecraft:mob_spawner") {
        return false;
    }
    let allowed = |data: &Value| {
        let Value::Compound(fields) = data else {
            return false;
        };
        let Some(Value::Compound(entity)) = fields.get("entity") else {
            return false;
        };
        matches!(entity.get("id"), Some(Value::String(id)) if capturable(id))
    };
    match data.get("SpawnPotentials") {
        Some(Value::List(list)) if !list.is_empty() => list.iter().any(|entry| {
            matches!(entry, Value::Compound(entry) if entry.get("data").is_some_and(allowed))
        }),
        _ => data.get("SpawnData").is_some_and(allowed),
    }
}

fn eligible_spawner(world: World<'_>, pos: Pos) -> bool {
    let Some(data) = world
        .block_entity(pos)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
    else {
        return false;
    };
    capturable_spawner(&data, |id| {
        TAGS.get()
            .is_some_and(|tags| tags.contains("entity_type", "cmr:snowman_cooler_capturable", id))
    })
}

// EmptyCoolerBlockItem.giveBurnerItemTo returns a product to the inventory
// when the clicked stack survives. Only the host can journal its overflow
// drop with the matching hand debit; do this before ordinary hand writeback.
fn capture_stacked_spawner(ray: &PreUseRay<'_>) -> bool {
    static SPAWNER: OnceLock<u32> = OnceLock::new();
    let Some((pos, _)) = ray.block else {
        return false;
    };
    if !ray.may_build || ray.stack_nbt.is_empty() {
        return false;
    }
    // This is a global hook. Never decode the held stack or a block entity
    // on unrelated clicks.
    let expected = *SPAWNER.get_or_init(|| {
        CONTENT
            .get()
            .and_then(|content| content.state("minecraft:spawner"))
            .unwrap_or(UNLOADED_STATE)
    });
    let mut state = [UNLOADED_STATE];
    if expected == UNLOADED_STATE || !ray.world.read(&[pos], &mut state) || state[0] != expected {
        return false;
    }
    let Ok(stack) = fastnbt::from_bytes::<HashMap<String, Value>>(ray.stack_nbt) else {
        return false;
    };
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == EMPTY_COOLER)
        || !matches!(stack.get("count"), Some(Value::Int(n)) if *n > 1)
        || !eligible_spawner(ray.world, pos)
    {
        return false;
    }
    let Some(product) = item_nbt(COOLER) else {
        return false;
    };
    if !ray.exchange(pos, expected, &product) {
        return false;
    }
    capture_effects(ray.world, center(pos), Some(ray.player.id()));
    true
}

fn capture_spawner(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.item != EMPTY_COOLER || !eligible_spawner(context.world, context.position) {
        return UseResult::Pass;
    }
    // A rejected stack exchange must not fall through to a split give/shrink
    // or place an empty cooler. One input instead replaces that exact hand.
    if context.stack.count() != 1 {
        return UseResult::Fail;
    }
    let Some(bytes) = item_nbt(COOLER) else {
        return UseResult::Fail;
    };
    let delivered = if context.creative {
        context.give(&bytes)
    } else {
        context.stack.write(&bytes)
    };
    if !delivered {
        return UseResult::Fail;
    }
    capture_effects(
        context.world,
        center(context.position),
        context.player.map(|player| player.id()),
    );
    UseResult::Success
}

fn capture_living(context: &mut UseMob<'_>) -> UseResult {
    let (Some(player), Some(target), Some(held)) =
        (context.player, context.mob, context.stack.read())
    else {
        return UseResult::Pass;
    };
    let Ok(stack) = fastnbt::from_bytes::<HashMap<String, Value>>(&held) else {
        return UseResult::Pass;
    };
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == EMPTY_COOLER) {
        return UseResult::Pass;
    }
    // The released tag tests EntityType, not the visual carrier of another mod.
    let kind = MOBS
        .get()
        .and_then(|mobs| mobs.kind(target))
        .unwrap_or_else(|| target.registry_id());
    let id = if kind.contains(':') {
        kind.to_owned()
    } else {
        format!("minecraft:{kind}")
    };
    if !TAGS
        .get()
        .is_some_and(|tags| tags.contains("entity_type", "cmr:snowman_cooler_capturable", &id))
    {
        return UseResult::Pass;
    }
    let Some(view) = target.view() else {
        return UseResult::Fail;
    };
    if context.creative {
        // EmptyCoolerBlockItem keeps the Creative input. The container
        // transaction always debits the clicked hand, even in Creative.
        let Some(filled) = item_nbt(COOLER) else {
            return UseResult::Fail;
        };
        if !STACKS
            .get()
            .is_some_and(|stacks| stacks.info(&filled).is_some())
            || !target.discard()
        {
            return UseResult::Fail;
        }
        if !context.give(&filled) {
            moddedmc_api::error("CMR: failed to credit a captured snowman cooler");
            return UseResult::Fail;
        }
    } else if !MOB_CONTAINERS
        .get()
        .is_some_and(|containers| containers.capture(context, |_| item_nbt(COOLER)))
    {
        // The host owns root removal, clicked-hand debit and the filled
        // cooler (including overflow). Never fall back to a split capture.
        return UseResult::Fail;
    }
    capture_effects(context.world, view.position, Some(player.id()));
    UseResult::Consume
}

fn capture_effects(world: World<'_>, position: [f64; 3], viewer: Option<i32>) {
    if let Some(effects) = EFFECTS.get() {
        // Vanilla SoundSource.HOSTILE is 5 in the existing effects ABI.
        const HOSTILE_SOUND: u8 = 5;
        let sound_position = position.map(|coordinate| coordinate.floor() + 0.5);
        let _ = effects.play_sound(
            world,
            sound_position,
            "minecraft:entity.snow_golem.hurt",
            HOSTILE_SOUND,
            0.25,
            0.75,
        );
        let _ = effects.play_sound(
            world,
            sound_position,
            "minecraft:item.bucket.fill_powder_snow",
            HOSTILE_SOUND,
            0.5,
            0.75,
        );
        // EmptyCoolerBlockItem.spawnCaptureEffects runs its particle loop only
        // on the interacting client. Count zero sends one directed particle.
        let Some(viewer) = viewer else {
            return;
        };
        let mut random = SpoutRandom::new(RandomState::new().hash_one(viewer));
        for _ in 0..40 {
            let motion =
                std::array::from_fn(|_| f64::from((random.next_float() - 0.5) * 2.0 * 0.125));
            for particle in ["minecraft:item_snowball", "minecraft:snowflake"] {
                let _ = effects.particles_with_options(
                    world,
                    particle,
                    position,
                    motion,
                    1.0,
                    0,
                    ParticleOption::None,
                    Some(viewer),
                );
            }
            // Preserve the released code's world-origin X/Z smoke coordinates,
            // rather than offsetting them by the captured entity position.
            let horizontal = motion[0].hypot(motion[2]);
            let circle = if horizontal < 1e-5 {
                [0.0, position[1], 0.0]
            } else {
                [
                    motion[0] / horizontal * 0.5,
                    position[1],
                    motion[2] / horizontal * 0.5,
                ]
            };
            let _ = effects.particles_with_options(
                world,
                "minecraft:smoke",
                circle,
                [0.0, -0.125, 0.0],
                1.0,
                0,
                ParticleOption::None,
                Some(viewer),
            );
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

fn projectile_impact(impact: ProjectileImpact<'_>) -> bool {
    if impact.world_border
        || !matches!(
            impact.projectile.type_id(),
            "snowball" | "minecraft:snowball"
        )
    {
        return false;
    }
    let Some(pos) = impact.block else {
        return false;
    };
    let mut state = [UNLOADED_STATE];
    if !impact.world.read(&[pos], &mut state) {
        return false;
    }
    let Some(&(facing, heat)) = states().by_id.get(&state[0]) else {
        return false;
    };
    let mut locked = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let entries = locked
        .get_or_insert_with(HashMap::new)
        .entry(impact.world.id())
        .or_default();
    let entry = entries
        .coolers
        .entry(pos)
        .or_insert_with(|| CoolerEntry::load(impact.world, pos, facing, heat));
    HAS_ENTRIES.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut next = *entry;
    if next.cooler.snowball_impact() && !next.save(impact.world, pos) {
        return false;
    }
    if !impact.projectile.discard() {
        entry.save(impact.world, pos);
        return false;
    }
    *entry = next;
    entry.update_state(impact.world, pos);
    if let Some(effects) = EFFECTS.get() {
        let _ = effects.play_sound(
            impact.world,
            center(pos),
            "create:blaze_munch",
            effects::SOUND_BLOCKS,
            0.5,
            1.0,
        );
    }
    true
}

#[cfg(test)]
mod spout_custody_tests {
    use super::*;

    fn spout_states() -> BlockSpoutStates {
        let mut states = BlockSpoutStates::default();
        states.by_id.insert(42, 0);
        states.by_id.insert(43, 1);
        states
    }

    #[test]
    fn foreign_and_unloaded_states_never_request_a_block_entity() {
        let states = spout_states();
        for state in [99, UNLOADED_STATE] {
            let saved = states.admit_snapshot(state, || panic!("foreign snapshot requested"));
            assert!(saved.is_none());
        }
    }

    #[test]
    fn a_foreign_snapshot_after_the_live_read_is_refused() {
        let states = spout_states();
        let foreign = EntitySnapshot {
            state: 99,
            incarnation: 7,
            nbt: fastnbt::to_bytes(&fastnbt::nbt!({"Keep": 91i32})).unwrap(),
        };
        assert!(states.admit_snapshot(42, || Some(foreign)).is_none());
        assert!(states.admit_snapshot(42, || None).is_none());
    }

    #[test]
    fn same_kind_signal_changes_keep_the_exact_current_snapshot() {
        let states = spout_states();
        let current = EntitySnapshot {
            state: 43,
            incarnation: 8,
            nbt: fastnbt::to_bytes(&fastnbt::nbt!({"ProcessingTicks": 27i32})).unwrap(),
        };
        let expected = current.clone();
        let admitted = states.admit_snapshot(42, || Some(current)).unwrap();
        assert_eq!(admitted.state, expected.state);
        assert_eq!(admitted.incarnation, expected.incarnation);
        assert_eq!(admitted.nbt, expected.nbt);
    }
}

moddedmc_api::export_mod!(CreateMoreRecipes);
