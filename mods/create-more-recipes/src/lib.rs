//! Create More Recipes 1.2.1-fix1 (NeoForge 1.21.1), by iglee42.
//! The snowman cooler state machine is ported from its block and block entity.
//! Basin processing remains gated on the Create processing service (WS-4-02).

mod arm_deposit;
pub mod block_spout;
pub mod cooler;
mod cooler_effects;
mod cooler_visuals;
mod custom_fan;
pub mod smithing_press;
mod smithing_runtime;
mod spout_visuals;

use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use block_spout::{BlockSpout, Fluid as SpoutFluid, Random as SpoutRandom, Recipe, RecipeBook};
use cooler::{Cooler, Fuel, Heat};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State,
        UNLOADED_STATE, UPDATE_ALL, World, WorldExtension,
    },
    crafting::{self, Crafting},
    effects::{self, Effects, ParticleOption},
    entities::{self, EntitiesExtension},
    interaction::{
        self, BlockUseResult, Interaction, InteractionExtension, UseBlock, UseMob, UseOnBlock,
        UseResult,
    },
    items::{self, Item, Items},
    mobs::{self, Mobs, MobsExtension, ProjectileImpact},
    resources::{self, Resources},
    services::{
        create_fluid_tanks,
        create_heat::{self, Heat as CreateHeat},
    },
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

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
static TAGS: OnceLock<Tags> = OnceLock::new();
static RESOURCES: OnceLock<Resources> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static CRAFTING: OnceLock<Crafting> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static STATES: OnceLock<CoolerStates> = OnceLock::new();
static BLOCK_SPOUT_STATES: OnceLock<BlockSpoutStates> = OnceLock::new();
static RECIPE_BOOK: Mutex<Option<Arc<RecipeBook>>> = Mutex::new(None);
static WORLDS: Mutex<Option<HashMap<usize, WorldEntries>>> = Mutex::new(None);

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
        let _ = ITEMS.set(items::require()?);
        let _ = RESOURCES.set(resources::require()?);
        let _ = STACKS.set(stacks::require()?);
        let effects = effects::require()?;
        effects.require_particle_options()?;
        let _ = EFFECTS.set(effects);
        cooler_effects::require(content)?;
        let _ = CRAFTING.set(crafting::require()?);
        entities::require()?.require_extension(EntitiesExtension::Carriers)?;
        let mobs = mobs::require()?;
        mobs.require_extension(MobsExtension::ProjectileImpacts)?;
        let _ = MOBS.set(mobs);
        let interaction = interaction::require()?;
        interaction.require_extension(InteractionExtension::BlockUse)?;
        interaction.require_extension(InteractionExtension::PlayerBlockPermission)?;
        interaction.require_extension(InteractionExtension::LivingItemUse)?;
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
        // The two cake items are real content in the source, not stand-ins for the fuel
        // logic. Their recipes still need the addon-specific cooler/basin mechanics.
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
                // shortcut: stock-client collision uses a simple 14/16-high box;
                // replace with AllShapes.HEATER_BLOCK_SPECIAL_COLLISION_SHAPE
                // when the host can represent the context-dependent shape.
                shape: &[ShapeBox {
                    min: [0, 0, 0],
                    max: [16, 14, 16],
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
    #[serde(default, rename = "Goggles", skip_serializing_if = "is_false")]
    goggles: bool,
    #[serde(default, rename = "TrainHat", skip_serializing_if = "is_false")]
    train_hat: bool,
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
        let saved = world
            .entity(pos)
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

    fn save(&mut self, world: World<'_>, pos: Pos) -> bool {
        let mut saved = CoolerSaved::from_cooler(self.cooler);
        saved.goggles = self.goggles;
        saved.train_hat = self.train_hat;
        self.unsaved = !world.entity_snapshot(pos).is_some_and(|snapshot| {
            if !states().by_id.contains_key(&snapshot.state) {
                return false;
            }
            let Ok(mut fields) = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt)
            else {
                return false;
            };
            let Ok(encoded) = fastnbt::to_bytes(&saved) else {
                return false;
            };
            let Ok(owned) = fastnbt::from_bytes::<HashMap<String, Value>>(&encoded) else {
                return false;
            };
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
            fastnbt::to_bytes(&fields)
                .is_ok_and(|bytes| world.compare_entity(pos, &snapshot, &bytes))
        });
        !self.unsaved
    }

    fn update_state(&mut self, world: World<'_>, pos: Pos) {
        let wanted = self.cooler.heat();
        if !self.unsaved
            && self.state_heat != wanted
            && let Some(id) = states().lookup(self.facing, wanted)
            && world.write(&[BlockUpdate {
                position: pos,
                state: id,
                flags: UPDATE_ALL,
            }]) == 1
        {
            self.state_heat = wanted;
        }
    }
}

fn tick(world: World<'_>, time: u64, events: &[ContentEvent]) {
    smithing_runtime::tick(world, events);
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
            let entry = entries
                .spouts
                .entry(event.position)
                .or_insert_with(|| BlockSpoutEntry::load(world, event.position, signal));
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
        return;
    }
    let (Some(&resources), Some(&content), Some(&tags), Some(&stacks), Some(&effects)) = (
        RESOURCES.get(),
        CONTENT.get(),
        TAGS.get(),
        STACKS.get(),
        EFFECTS.get(),
    ) else {
        return;
    };
    let Some(recipes) = current_recipes(resources, content) else {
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
            &recipes.recipes,
        );
    }
    spout_visuals::tick(world, &entries.spouts, &mut entries.spout_visuals);
}

fn current_recipes(resources: Resources, content: Content) -> Option<Arc<RecipeBook>> {
    let generation = resources.generation();
    let mut book = RECIPE_BOOK.lock().unwrap_or_else(PoisonError::into_inner);
    if book
        .as_ref()
        .is_none_or(|current| current.generation != generation)
    {
        *book = RecipeBook::load(resources, content).map(Arc::new);
    }
    book.clone()
}

struct BlockSpoutEntry {
    spout: BlockSpout,
    signal: u8,
}

impl BlockSpoutEntry {
    fn load(world: World<'_>, pos: Pos, signal: u8) -> Self {
        let spout = world
            .entity_snapshot(pos)
            .and_then(|snapshot| fastnbt::from_bytes::<block_spout::SpoutSave>(&snapshot.nbt).ok())
            .map(BlockSpout::load)
            .unwrap_or_default();
        Self { spout, signal }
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
        recipes: &[Recipe],
    ) {
        let Some(snapshot) = world.entity_snapshot(pos) else {
            return;
        };
        let Ok(mut entity) = fastnbt::from_bytes::<Value>(&snapshot.nbt) else {
            return;
        };
        let mut fluid = read_spout_fluid(&entity);
        let previous_fluid = fluid.clone();
        let target = Pos {
            x: pos.x,
            y: pos.y.saturating_sub(2),
            z: pos.z,
        };
        let mut target_state = [UNLOADED_STATE];
        if !world.read(&[target], &mut target_state) {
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
        let changed = previous_spout.processing_ticks != self.spout.processing_ticks
            || previous_fluid != fluid;
        if changed {
            if !write_spout_nbt(&mut entity, self.spout.processing_ticks, &fluid) {
                self.spout = previous_spout;
                return;
            }
            let Ok(replacement) = fastnbt::to_bytes(&entity) else {
                self.spout = previous_spout;
                return;
            };
            if !world.compare_entity(pos, &snapshot, &replacement) {
                self.spout = previous_spout;
                return;
            }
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

        if let Some(completed) = effect.completed {
            let output_state = completed
                .block
                .as_deref()
                .and_then(|id| content.state(id))
                .or_else(|| content.state("minecraft:air"));
            if let Some(state) = output_state {
                let _ = world.write(&[BlockUpdate {
                    position: target,
                    state,
                    flags: UPDATE_ALL,
                }]);
            }
            for output in completed.drops {
                let Some(stack) = output_stack_bytes(&output) else {
                    continue;
                };
                let motion = [
                    random.next_float() as f64 * 0.1 - 0.05,
                    0.1,
                    random.next_float() as f64 * 0.1 - 0.05,
                ];
                let _ = stacks.spawn(
                    world,
                    [
                        target.x as f64 + 0.5,
                        target.y as f64 + 0.5,
                        target.z as f64 + 0.5,
                    ],
                    motion,
                    &stack,
                );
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

fn read_spout_fluid(entity: &Value) -> SpoutFluid {
    let Value::Compound(root) = entity else {
        return SpoutFluid::empty();
    };
    let Some(Value::List(tanks)) = root.get("Tanks") else {
        return SpoutFluid::empty();
    };
    let Some(Value::Compound(segment)) = tanks.first() else {
        return SpoutFluid::empty();
    };
    let Some(Value::Compound(content)) = segment.get("TankContent") else {
        return SpoutFluid::empty();
    };
    let Some(Value::Compound(fluid)) = content.get("Fluid") else {
        return SpoutFluid::empty();
    };
    let Some(Value::String(id)) = fluid.get("id") else {
        return SpoutFluid::empty();
    };
    let amount = match fluid.get("amount") {
        Some(Value::Int(amount)) => (*amount).max(0) as u32,
        Some(Value::Long(amount)) => (*amount).clamp(0, u32::MAX as i64) as u32,
        Some(Value::Short(amount)) => (*amount).max(0) as u32,
        Some(Value::Byte(amount)) => (*amount).max(0) as u32,
        _ => 0,
    };
    if amount == 0 {
        SpoutFluid::empty()
    } else {
        SpoutFluid {
            id: id.clone(),
            amount_mb: amount,
        }
    }
}

fn write_spout_nbt(entity: &mut Value, ticks: i32, fluid: &SpoutFluid) -> bool {
    let Value::Compound(root) = entity else {
        return false;
    };
    root.insert("ProcessingTicks".into(), Value::Int(ticks));
    let Some(Value::List(tanks)) = root.get_mut("Tanks") else {
        return fluid.amount_mb == 0;
    };
    let Some(Value::Compound(segment)) = tanks.first_mut() else {
        return fluid.amount_mb == 0;
    };
    let Some(Value::Compound(content)) = segment.get_mut("TankContent") else {
        return fluid.amount_mb == 0;
    };
    if fluid.amount_mb == 0 {
        content.remove("Fluid");
        return true;
    }
    let tank_fluid = content
        .entry("Fluid".into())
        .or_insert_with(|| Value::Compound(HashMap::new()));
    let Value::Compound(tank_fluid) = tank_fluid else {
        return false;
    };
    tank_fluid.insert("id".into(), Value::String(fluid.id.clone()));
    tank_fluid.insert("amount".into(), Value::Int(fluid.amount_mb as i32));
    true
}

fn spout_seed(world: usize, tick: u64, pos: Pos) -> u64 {
    tick ^ (world as u64).rotate_left(17)
        ^ (pos.x as u32 as u64).rotate_left(7)
        ^ (pos.y as u32 as u64).rotate_left(29)
        ^ (pos.z as u32 as u64).rotate_left(43)
}

fn output_stack_bytes(output: &block_spout::OutputStack) -> Option<Vec<u8>> {
    let mut stack = HashMap::new();
    stack.insert("id".into(), Value::String(output.id.clone()));
    stack.insert(
        "count".into(),
        Value::Int(i32::try_from(output.count).ok()?),
    );
    if let Some(components) = &output.components {
        stack.insert("components".into(), json_to_nbt(components)?);
    }
    fastnbt::to_bytes(&Value::Compound(stack)).ok()
}

fn json_to_nbt(value: &JsonValue) -> Option<Value> {
    match value {
        JsonValue::Null => None,
        JsonValue::Bool(value) => Some(Value::Byte(i8::from(*value))),
        JsonValue::Number(value) => {
            if let Some(value) = value.as_i64() {
                Some(if let Ok(value) = i32::try_from(value) {
                    Value::Int(value)
                } else {
                    Value::Long(value)
                })
            } else if let Some(value) = value.as_u64() {
                Some(if let Ok(value) = i32::try_from(value) {
                    Value::Int(value)
                } else {
                    Value::Long(i64::try_from(value).ok()?)
                })
            } else {
                value.as_f64().map(Value::Double)
            }
        }
        JsonValue::String(value) => Some(Value::String(value.clone())),
        JsonValue::Array(values) => Some(Value::List(
            values.iter().map(json_to_nbt).collect::<Option<Vec<_>>>()?,
        )),
        JsonValue::Object(values) => {
            let mut compound = HashMap::new();
            for (key, value) in values {
                if let Some(value) = json_to_nbt(value) {
                    compound.insert(key.clone(), value);
                }
            }
            Some(Value::Compound(compound))
        }
    }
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
    let id = held_id(context);
    let mut locked = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let worlds = locked.get_or_insert_with(HashMap::new);
    let coolers = &mut worlds.entry(context.world.id()).or_default().coolers;
    let entry = coolers
        .entry(context.position)
        .or_insert_with(|| CoolerEntry::load(context.world, context.position, facing, heat));
    let mut next = *entry;
    if context.with_item && id.as_deref() == Some("create:goggles") && !entry.goggles {
        next.goggles = true;
    } else if !context.with_item && entry.goggles {
        next.goggles = false;
    } else if !context.with_item {
        return BlockUseResult::Pass;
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
                next.cooler.apply_creative_fuel();
                true
            }
            Some(fuel) => next.cooler.refuel(fuel, true, false),
        };
        if !accepted {
            return BlockUseResult::TryEmptyHand;
        }

        if !next.save(context.world, context.position) {
            return BlockUseResult::Pass;
        }
        if fuel.is_some() && !context.creative {
            let remainder = context
                .stack
                .read()
                .and_then(|bytes| CRAFTING.get()?.remainder(&bytes))
                .filter(|bytes| !bytes.is_empty())
                .or_else(|| {
                    (id == "minecraft:powder_snow_bucket")
                        .then(|| item_nbt("minecraft:bucket"))
                        .flatten()
                });
            let consumed = match remainder {
                Some(bytes) if context.stack.count() == 1 => context.stack.write(&bytes),
                Some(bytes) if context.give(&bytes) => {
                    context.stack.shrink(1);
                    true
                }
                Some(_) => false,
                None => {
                    context.stack.shrink(1);
                    true
                }
            };
            if !consumed {
                entry.save(context.world, context.position);
                return BlockUseResult::Pass;
            }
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

fn capture_spawner(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.item != EMPTY_COOLER {
        return UseResult::Pass;
    }
    let Some(data) = context
        .world
        .block_entity(context.position)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
    else {
        return UseResult::Pass;
    };
    if !capturable_spawner(&data, |id| {
        TAGS.get()
            .is_some_and(|tags| tags.contains("entity_type", "cmr:snowman_cooler_capturable", id))
    }) {
        return UseResult::Pass;
    }
    let Some(bytes) = item_nbt(COOLER) else {
        return UseResult::Fail;
    };
    if !context.creative && context.stack.count() == 1 {
        if !context.stack.write(&bytes) {
            return UseResult::Fail;
        }
    } else if !context.give(&bytes) {
        return UseResult::Fail;
    } else if !context.creative {
        context.stack.shrink(1);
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
    let kind = target.type_id();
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
    let (Some(view), Some(filled)) = (target.view(), item_nbt(COOLER)) else {
        return UseResult::Fail;
    };
    if !STACKS
        .get()
        .is_some_and(|stacks| stacks.info(&filled).is_some())
    {
        return UseResult::Fail;
    }
    let replace_hand = !context.creative && context.stack.count() == 1;
    if replace_hand && !context.stack.write(&filled) {
        return UseResult::Fail;
    }
    // The host's living-use guard serializes attempts on the same live target.
    // Only a successful removal claim can credit a filled cooler. Fail leaves
    // the original hand unpublished if the target has already disappeared.
    if !target.discard() {
        return UseResult::Fail;
    }
    if !replace_hand {
        if !context.creative {
            context.stack.shrink(1);
        }
        if !context.give(&filled) {
            moddedmc_api::error("CMR: failed to credit a captured snowman cooler");
            return UseResult::Fail;
        }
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
    [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5)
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

moddedmc_api::export_mod!(CreateMoreRecipes);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_uses_weighted_candidates_and_falls_back_only_when_empty() {
        let mut data = HashMap::from([
            ("id".into(), Value::String("minecraft:mob_spawner".into())),
            (
                "SpawnData".into(),
                Value::Compound(HashMap::from([(
                    "entity".into(),
                    Value::Compound(HashMap::from([(
                        "id".into(),
                        Value::String("minecraft:snow_golem".into()),
                    )])),
                )])),
            ),
        ]);
        let allowed = |id: &str| id == "minecraft:snow_golem";
        assert!(capturable_spawner(&data, allowed));
        let zombie = Value::Compound(HashMap::from([(
            "data".into(),
            Value::Compound(HashMap::from([(
                "entity".into(),
                Value::Compound(HashMap::from([(
                    "id".into(),
                    Value::String("minecraft:zombie".into()),
                )])),
            )])),
        )]));
        data.insert("SpawnPotentials".into(), Value::List(vec![zombie.clone()]));
        assert!(!capturable_spawner(&data, allowed));
        data.insert(
            "SpawnPotentials".into(),
            Value::List(vec![
                zombie,
                Value::Compound(HashMap::from([("data".into(), data["SpawnData"].clone())])),
            ]),
        );
        assert!(capturable_spawner(&data, allowed));
        data.insert("SpawnPotentials".into(), Value::List(vec![]));
        assert!(capturable_spawner(&data, allowed));
    }

    #[test]
    fn facing_matches_player_opposite_direction() {
        assert_eq!(facing_for_yaw(0.0), 0);
        assert_eq!(facing_for_yaw(90.0), 1);
        assert_eq!(facing_for_yaw(180.0), 2);
        assert_eq!(facing_for_yaw(-90.0), 3);
        assert_eq!(facing_for_yaw(44.0), 0);
        assert_eq!(facing_for_yaw(45.0), 1);
        assert_eq!(facing_for_yaw(-45.0), 0);
        assert_eq!(facing_for_yaw(-46.0), 3);
        assert_eq!(facing_for_yaw(46.0), 1);
    }

    #[test]
    fn cooler_nbt_uses_original_java_fields() {
        let mut cooler = Cooler::default();
        assert!(cooler.refuel(Fuel::Special, false, false));
        cooler.tick();
        let bytes = fastnbt::to_bytes(&CoolerSaved::from_cooler(cooler)).expect("serialize");
        let value: Value = fastnbt::from_bytes(&bytes).expect("parse");
        let Value::Compound(fields) = value else {
            panic!("expected compound");
        };
        assert_eq!(fields.get("fuelLevel"), Some(&Value::Int(2)));
        assert_eq!(fields.get("burnTimeRemaining"), Some(&Value::Int(3_199)));
        assert!(!fields.contains_key("isCreative"));
        let loaded = fastnbt::from_bytes::<CoolerSaved>(&bytes)
            .expect("parse saved")
            .restore(Heat::Idle);
        assert_eq!(loaded, cooler);
    }

    #[test]
    fn creative_cooler_saves_only_the_original_boolean_field() {
        let mut cooler = Cooler::default();
        cooler.apply_creative_fuel();
        cooler.apply_creative_fuel();
        assert_eq!(cooler.heat(), Heat::Freezing);
        let bytes = fastnbt::to_bytes(&CoolerSaved::from_cooler(cooler)).expect("serialize");
        let Value::Compound(fields) = fastnbt::from_bytes::<Value>(&bytes).expect("parse") else {
            panic!("expected compound");
        };
        assert_eq!(fields.get("isCreative"), Some(&Value::Byte(1)));
        assert!(!fields.contains_key("fuelLevel"));
        assert!(!fields.contains_key("burnTimeRemaining"));
        let restored = fastnbt::from_bytes::<CoolerSaved>(&bytes)
            .expect("parse saved")
            .restore(Heat::Freezing);
        assert_eq!(restored, cooler);
    }

    #[test]
    fn goggles_and_train_hat_nbt_fields_remain_compatible() {
        let mut saved = CoolerSaved::from_cooler(Cooler::default());
        saved.goggles = true;
        saved.train_hat = true;
        let bytes = fastnbt::to_bytes(&saved).expect("serialize");
        let Value::Compound(fields) = fastnbt::from_bytes::<Value>(&bytes).expect("parse") else {
            panic!("expected compound");
        };
        assert_eq!(fields.get("Goggles"), Some(&Value::Byte(1)));
        assert_eq!(fields.get("TrainHat"), Some(&Value::Byte(1)));
        let decoded: CoolerSaved = fastnbt::from_bytes(&bytes).expect("parse saved");
        assert!(decoded.goggles && decoded.train_hat);
    }
}
