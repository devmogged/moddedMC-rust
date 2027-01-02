use std::{
    collections::{BTreeMap, BTreeSet, HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{LOADED, MOVED_STATE_CHANGED, NEIGHBOR_CHANGED, STATE_CHANGED, ShapeBox, UNLOADED},
    content::{
        Block, Content, ContentEvent, EntitySnapshot, NativeBlockDrop, NativeBlockLootResult,
        Placement, State, World,
    },
    crafting::{self, Crafting},
    effects::{self, Effects},
    entities::{self, EntitiesExtension, Entity},
    fluid_world::{self, FluidWorld},
    interaction::{self, BlockItemPlaced, BlockUseResult, InteractionExtension, UseBlock},
    inventory_menu::{self, Access, Managed, ManagedChange, ManagedSlots, MenuKind, Validity},
    item_input::{Offer, Take},
    managed_recipe_book::{self, Books},
    mobs::{self, Mobs},
    player_transactions::{self, BlockEntityEdit, SlotEdit, Transactions},
    resources::{self, Resources},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::{
    cooking::{CookingRecipe, INPUT_SLOTS},
    cutting::{Ingredient, ResultItem},
};

pub(super) const ID: &str = "farmersdelight:cooking_pot";
const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
const SUPPORTS: [&str; 3] = ["none", "tray", "handle"];
const MODELS: [&str; 3] = [
    "farmersdelight:block/cooking_pot",
    "farmersdelight:block/cooking_pot_tray",
    "farmersdelight:block/cooking_pot_handle",
];
const MEAL: usize = INPUT_SLOTS;
const CONTAINER: usize = MEAL + 1;
const OUTPUT: usize = CONTAINER + 1;
const SIZE: usize = OUTPUT + 1;
const SCREEN_SLOT: usize = SIZE;
const MENU_SIZE: usize = 18;
const PROGRESS_WIDTH: u32 = 24;
const MEAL_CAPACITY: u32 = 64;
const INGREDIENTS: Access = Access {
    take: true,
    insert: true,
};
const READ_ONLY: Access = Access {
    take: false,
    insert: false,
};
const ACCESS: [Access; MENU_SIZE] = [
    INGREDIENTS,
    INGREDIENTS,
    INGREDIENTS,
    INGREDIENTS,
    INGREDIENTS,
    INGREDIENTS,
    READ_ONLY,
    INGREDIENTS,
    Access {
        take: true,
        insert: false,
    },
    READ_ONLY,
    READ_ONLY,
    READ_ONLY,
    READ_ONLY,
    READ_ONLY,
    READ_ONLY,
    READ_ONLY,
    READ_ONLY,
    READ_ONLY,
];
const SERVING_CONTAINERS: &str = "farmersdelight:serving_containers";
const TRAY_HEAT: &str = "farmersdelight:tray_heat_sources";
const HEAT: &str = "farmersdelight:heat_sources";
const CONDUCTORS: &str = "farmersdelight:heat_conductors";
const DATA_KEY: &str = "farmersdelight:cooking_pot";

struct Host {
    menus: Managed,
    recipe_book: Books,
    stacks: ItemStacks,
    effects: Effects,
    fluids: FluidWorld,
    crafting: Crafting,
    mobs: Mobs,
    tags: Tags,
    resources: Resources,
    transactions: Transactions,
}

static HOST: OnceLock<Host> = OnceLock::new();
static MENU: OnceLock<MenuKind> = OnceLock::new();
static STATES: OnceLock<[[[Option<u32>; 2]; 3]; 4]> = OnceLock::new();
// Empty loaded pots still animate when heated; only active pots need inventory processing.
type LoadedPots = HashMap<&'static str, HashMap<Pos, bool>>;
static POTS: LazyLock<Mutex<LoadedPots>> = LazyLock::new(Mutex::default);
static HAS_POTS: AtomicBool = AtomicBool::new(false);
type Recipes = Vec<(String, CookingRecipe)>;
type RecipeMatchBucket = Vec<(Vec<String>, Option<usize>)>;
const MAX_HEAT_STATE_CACHE: usize = 4096;
const MAX_RECIPE_MATCH_CACHE: usize = 512;

#[derive(Clone, Copy)]
struct HeatProps {
    heat: bool,
    conductor: bool,
    tray_heat: bool,
    default_lit: bool,
}

#[derive(Default)]
struct HeatStateCache {
    generation: u64,
    states: HashMap<u32, HeatProps>,
}

#[derive(Default)]
struct RecipeCache {
    generation: u64,
    recipes: Recipes,
    matches: HashMap<u64, RecipeMatchBucket>,
    match_entries: usize,
}

static HEAT_STATES: LazyLock<RwLock<HeatStateCache>> = LazyLock::new(RwLock::default);
static RECIPES: LazyLock<RwLock<RecipeCache>> = LazyLock::new(RwLock::default);

#[derive(Clone, Deserialize, PartialEq, Serialize)]
pub(super) struct Stack {
    pub id: String,
    pub count: u32,
    #[serde(flatten)]
    fields: HashMap<String, Value>,
}

impl Stack {
    pub(super) fn plain(id: &str) -> Self {
        Self {
            id: id.into(),
            count: 1,
            fields: HashMap::new(),
        }
    }

    pub(super) fn result(result: &ResultItem) -> Option<Self> {
        let mut stack = Self {
            count: result.count,
            ..Self::plain(&result.id)
        };
        if let Some(components) = &result.components {
            let fields = serde_json::from_value(components.clone()).ok()?;
            stack
                .fields
                .insert("components".into(), Value::Compound(fields));
        }
        Some(stack)
    }

    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let mut stack: Self = fastnbt::from_bytes(bytes).ok()?;
        if matches!(stack.fields.get("components"), Some(Value::Compound(fields)) if fields.is_empty())
        {
            stack.fields.remove("components");
        }
        (stack.count > 0).then_some(stack)
    }

    pub(super) fn bytes(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }

    pub(super) fn has_components(&self) -> bool {
        self.fields.contains_key("components")
    }

    pub(super) fn with_count(self, count: u32) -> Self {
        Self { count, ..self }
    }

    pub(super) fn custom_field(&self, key: &str) -> Option<&Value> {
        let Value::Compound(components) = self.fields.get("components")? else {
            return None;
        };
        let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
            return None;
        };
        custom.get(key)
    }

    pub(super) fn custom_fields_mut(&mut self) -> Option<&mut HashMap<String, Value>> {
        let components = self
            .fields
            .entry("components".into())
            .or_insert_with(|| Value::Compound(HashMap::new()));
        let Value::Compound(components) = components else {
            return None;
        };
        let custom = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(HashMap::new()));
        let Value::Compound(custom) = custom else {
            return None;
        };
        Some(custom)
    }

    pub(super) fn clear_custom_fields(&mut self, keys: &[&str]) -> Option<()> {
        let Value::Compound(components) = self.fields.get_mut("components")? else {
            return None;
        };
        let Value::Compound(custom) = components.get_mut("minecraft:custom_data")? else {
            return None;
        };
        for key in keys {
            custom.remove(*key);
        }
        if custom.is_empty() {
            components.remove("minecraft:custom_data");
        }
        Some(())
    }

    pub(super) fn same_item(&self, other: &Self) -> bool {
        self.id == other.id && self.fields == other.fields
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct SavedItem {
    #[serde(rename = "Slot")]
    pub slot: usize,
    #[serde(flatten)]
    pub stack: Stack,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Inventory {
    #[serde(rename = "Size")]
    pub size: usize,
    #[serde(rename = "Items")]
    pub items: Vec<SavedItem>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Data {
    #[serde(rename = "CookTime")]
    progress: u32,
    #[serde(rename = "CookTimeTotal")]
    total: u32,
    #[serde(rename = "Container", skip_serializing_if = "Option::is_none")]
    container: Option<Stack>,
    #[serde(rename = "RecipesUsed")]
    used: BTreeMap<String, u32>,
    #[serde(rename = "Inventory", skip_serializing_if = "Option::is_none")]
    inventory: Option<Inventory>,
    #[serde(flatten)]
    other: HashMap<String, Value>,
}

struct Pot {
    data: Data,
    slots: [Option<Stack>; SIZE],
}

impl Pot {
    fn load(nbt: &[u8]) -> Option<Self> {
        let mut data: Data = fastnbt::from_bytes(nbt).ok()?;
        let mut slots = std::array::from_fn(|_| None);
        if let Some(inventory) = data.inventory.take() {
            if inventory.size != SIZE || inventory.items.len() > SIZE {
                return None;
            }
            for item in inventory.items {
                if slots.get_mut(item.slot)?.replace(item.stack).is_some() {
                    return None;
                }
            }
        }
        Some(Self { data, slots })
    }

    fn bytes(&mut self) -> Option<Vec<u8>> {
        self.data.inventory = Some(Inventory {
            size: SIZE,
            items: self
                .slots
                .iter()
                .enumerate()
                .filter_map(|(slot, stack)| {
                    Some(SavedItem {
                        slot,
                        stack: stack.clone()?,
                    })
                })
                .collect(),
        });
        fastnbt::to_bytes(&self.data).ok()
    }

    fn storage_stacks(&self) -> Option<Vec<Option<Vec<u8>>>> {
        self.slots
            .iter()
            .enumerate()
            .map(|(slot, stack)| {
                let Some(stack) = stack else {
                    return Some(None);
                };
                if slot == MEAL {
                    let limit = HOST.get()?.stacks.info(&stack.bytes()?)?.max_count;
                    return Stack {
                        count: stack.count.min(limit),
                        ..stack.clone()
                    }
                    .bytes()
                    .map(Some);
                }
                stack.bytes().map(Some)
            })
            .collect()
    }

    fn progress_width(&self) -> u32 {
        self.data
            .progress
            .min(self.data.total)
            .saturating_mul(PROGRESS_WIDTH)
            .checked_div(self.data.total)
            .unwrap_or(0)
            + 1
    }

    fn menu_stacks(&self, heated: bool) -> Option<Vec<Option<Vec<u8>>>> {
        let mut stacks = self.storage_stacks()?;
        stacks.resize_with(MENU_SIZE, || None);
        let mut marker = Stack::plain("minecraft:paper");
        marker.fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([(
                    "moddedmc:screen_state".into(),
                    Value::Compound(HashMap::from([
                        ("heated".into(), Value::Int(i32::from(heated))),
                        ("progress".into(), Value::Int(self.progress_width() as i32)),
                        (
                            "recipe_book".into(),
                            Value::Int(i32::from(
                                crate::config::get().crafting.enable_cooking_pot_recipe_book,
                            )),
                        ),
                        (
                            "serving".into(),
                            Value::String(
                                self.data
                                    .container
                                    .as_ref()
                                    .map_or_else(String::new, |stack| stack.id.clone()),
                            ),
                        ),
                    ])),
                )])),
            )])),
        );
        stacks[SCREEN_SLOT] = Some(marker.bytes()?);
        Some(stacks)
    }

    fn active(&self) -> bool {
        self.data.progress > 0 || self.slots[..=MEAL].iter().any(Option::is_some)
    }
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let content = crate::CONTENT.get().ok_or(InterfaceUnavailable {
        name: "moddedmc:content",
        version: 1,
    })?;
    content.require_native_block_loot()?;
    content.require_block_material()?;
    moddedmc_api::block_physics::require()?.require_sound_profile()?;
    interaction::require()?.require_extension(InteractionExtension::BlockItemPlaced)?;
    inventory_menu::require_durable_checkpoint()?;
    inventory_menu::require_before_slots()?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    let _ = HOST.set(Host {
        menus: inventory_menu::require_managed()?,
        recipe_book: managed_recipe_book::require()?,
        stacks: stacks::require()?,
        effects: effects::require()?,
        fluids: fluid_world::require()?,
        crafting: crafting::require()?,
        mobs: mobs::require()?,
        tags: tags::require()?,
        resources: resources::require()?,
        transactions: player_transactions::require()?,
    });
    Ok(())
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let mut properties = Vec::new();
    for facing in FACINGS {
        for support in SUPPORTS {
            for waterlogged in [false, true] {
                properties.push(format!(
                    "facing={facing},support={support},waterlogged={waterlogged}"
                ));
            }
        }
    }
    let states: Vec<_> = properties
        .iter()
        .enumerate()
        .map(|(i, properties)| State {
            properties,
            physical: if i % 2 == 0 {
                "minecraft:cauldron"
            } else {
                "minecraft:stone_slab[type=bottom,waterlogged=true]"
            },
            model: MODELS[i / 2 % SUPPORTS.len()],
            rotating_model: "",
            x: 0,
            y: (i / 6) as i16 * 90,
            orientation: [0., 0., 0., 1.],
            shape: &[ShapeBox {
                min: [2, 0, 2],
                max: [14, 10, 14],
            }],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Cooking Pot",
            entity: ID,
            item_model: "farmersdelight:item/cooking_pot",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    // The dry cauldron and wet slab are physical templates only. The
    // release's registered material is metal with lantern sounds.
    content.set_block_material(
        registry,
        ID,
        &moddedmc_api::content::BlockMaterial {
            template: "minecraft:brewing_stand",
            hardness: Some(0.5),
            map_color: Some("metal"),
        },
    )?;
    let physics =
        moddedmc_api::block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    physics.set(registry, ID, 0.5, 6.0, false, "minecraft:lantern")?;
    physics.set_sound_profile(
        registry,
        ID,
        moddedmc_api::block_physics::SoundProfile {
            break_sound: "minecraft:block.lantern.break",
            step_sound: "minecraft:block.lantern.step",
            place_sound: "minecraft:block.lantern.place",
            hit_sound: "minecraft:block.lantern.hit",
            fall_sound: "minecraft:block.lantern.fall",
            volume: 1.0,
            pitch: 1.0,
        },
    )?;
    content.allow_sneak_use(registry, ID)?;
    content.on_native_block_loot(registry, pot_drop)?;
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_block_item_placed(registry, placed_item)?;
    let defaults = moddedmc_api::items::require_block_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults_bytes = fastnbt::to_bytes(&Stack {
        fields: HashMap::from([(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        )]),
        ..Stack::plain("minecraft:paper")
    })
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.set(registry, ID, &defaults_bytes)?;
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    let kind = host.menus.register(
        registry,
        menu_change,
        |_| {},
        menu_valid,
        |_, _, _| true,
        menu_route,
    )?;
    MENU.set(kind).map_err(|_| RegistrationError::DuplicateId)
}

pub(super) fn menu_kind() -> Option<MenuKind> {
    MENU.get().copied()
}

fn variants() -> Option<&'static [[[Option<u32>; 2]; 3]; 4]> {
    let content = crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        FACINGS.map(|facing| {
            SUPPORTS.map(|support| {
                [false, true].map(|wet| {
                    content.state(&format!(
                        "{ID}[facing={facing},support={support},waterlogged={wet}]"
                    ))
                })
            })
        })
    }))
}

fn variant(state: u32) -> Option<(usize, usize, usize)> {
    let states = variants()?;
    for (facing, supports) in states.iter().enumerate() {
        for (support, wet) in supports.iter().enumerate() {
            if let Some(wet) = wet.iter().position(|&id| id == Some(state)) {
                return Some((facing, support, wet));
            }
        }
    }
    None
}

fn below(pos: Pos) -> Pos {
    Pos {
        y: pos.y - 1,
        ..pos
    }
}

static HEAT_SOURCE: OnceLock<moddedmc_api::services::farmersdelight_heat::Source> = OnceLock::new();

pub(super) fn publish_heat(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    use moddedmc_api::services::{self, farmersdelight_heat};

    static TABLE: farmersdelight_heat::Table = farmersdelight_heat::Table {
        size: size_of::<farmersdelight_heat::Table>(),
        register_source,
    };
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: this immutable C table lives for the duration of the process.
    unsafe {
        host.publish(
            registry,
            farmersdelight_heat::NAME,
            farmersdelight_heat::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

extern "C" fn register_source(source: moddedmc_api::services::farmersdelight_heat::Source) -> bool {
    std::ptr::fn_addr_eq(*HEAT_SOURCE.get_or_init(|| source), source)
}

fn raw_state_at(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [0];
    world.read(&[pos], &mut state).then_some(state[0])
}

fn block_id(state: &str) -> &str {
    state.split_once('[').map_or(state, |(id, _)| id)
}

fn in_block_tag(host: &Host, state: &str, tag: &str) -> bool {
    host.tags.contains("block", tag, block_id(state))
}

fn heat_props(state_id: u32) -> Option<HeatProps> {
    let host = HOST.get()?;
    let generation = host.resources.generation();
    {
        let cache = HEAT_STATES.read().unwrap_or_else(PoisonError::into_inner);
        if cache.generation == generation
            && let Some(&props) = cache.states.get(&state_id)
        {
            return Some(props);
        }
    }
    let described = crate::CONTENT.get()?.describe_state(state_id)?;
    let props = HeatProps {
        heat: in_block_tag(host, &described, HEAT),
        conductor: in_block_tag(host, &described, CONDUCTORS),
        tray_heat: in_block_tag(host, &described, TRAY_HEAT),
        default_lit: !described
            .split(['[', ',', ']'])
            .any(|property| property == "lit=false"),
    };
    let mut cache = HEAT_STATES.write().unwrap_or_else(PoisonError::into_inner);
    if cache.generation != generation {
        cache.generation = generation;
        cache.states.clear();
    }
    if cache.states.len() >= MAX_HEAT_STATE_CACHE {
        cache.states.clear();
    }
    cache.states.insert(state_id, props);
    Some(props)
}

pub(super) fn tray(world: World<'_>, pos: Pos) -> usize {
    usize::from(
        raw_state_at(world, below(pos))
            .and_then(heat_props)
            .is_some_and(|props| props.tray_heat),
    )
}

pub(super) fn heated(world: World<'_>, pos: Pos) -> bool {
    heat_ticks(world, pos) != 0
}

pub(super) fn heat_ticks(world: World<'_>, pos: Pos) -> u32 {
    let Some(base_id) = raw_state_at(world, below(pos)) else {
        return 0;
    };
    let Some(base) = heat_props(base_id) else {
        return 0;
    };
    let (id, props) = if base.heat {
        (base_id, base)
    } else if base.conductor {
        let Some(through_id) = raw_state_at(world, below(below(pos))) else {
            return 0;
        };
        let Some(through) = heat_props(through_id) else {
            return 0;
        };
        if !through.heat {
            return 0;
        }
        (through_id, through)
    } else {
        return 0;
    };
    if let Some(resolve) = HEAT_SOURCE.get()
        && let Ok(ticks) = u32::try_from(resolve(id))
    {
        return ticks;
    }
    u32::from(props.default_lit)
}

pub(super) fn heat_near(world: World<'_>, pos: Pos) -> bool {
    let positions = std::array::from_fn::<_, 27, _>(|index| Pos {
        x: pos.x + (index % 3) as i32 - 1,
        y: pos.y + (index / 3 % 3) as i32 - 1,
        z: pos.z + (index / 9) as i32 - 1,
    });
    let mut states = [0; 27];
    world.read(&positions, &mut states)
        && states
            .into_iter()
            .any(|state| heat_props(state).is_some_and(|props| props.heat))
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let facing = ((context.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
    let wet = HOST
        .get()?
        .fluids
        .inspect(context.world, context.position)
        .is_some_and(|fluid| fluid.source && fluid.fluid.as_deref() == Some("minecraft:water"));
    let support = if context.face == 1 {
        2
    } else {
        tray(context.world, context.position)
    };
    variants()?[facing][support][usize::from(wet)]
}

fn mark_active(world: World<'_>, pos: Pos, active: bool) {
    if let Some(dimension) = world.dimension_id() {
        POTS.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(dimension)
            .or_default()
            .insert(pos, active);
        HAS_POTS.store(true, Ordering::Release);
    }
}

fn forget_pot(world: World<'_>, pos: Pos) {
    if let Some(dimension) = world.dimension_id() {
        let mut pots = POTS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(positions) = pots.get_mut(dimension) {
            positions.remove(&pos);
        }
        HAS_POTS.store(
            pots.values().any(|positions| !positions.is_empty()),
            Ordering::Release,
        );
    }
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        let kind = variant(event.state);
        let pos = event.position;
        if matches!(
            event.reason,
            LOADED | STATE_CHANGED | MOVED_STATE_CHANGED | UNLOADED
        ) && (kind.is_some() || variant(event.previous).is_some())
        {
            if event.reason != UNLOADED && kind.is_some() {
                mark_active(
                    world,
                    pos,
                    world
                        .entity(pos)
                        .and_then(|nbt| Pot::load(&nbt))
                        .is_some_and(|pot| pot.active()),
                );
            } else {
                forget_pot(world, pos);
            }
        }
        if event.reason == NEIGHBOR_CHANGED
            && let Some((facing, support, wet)) = kind
        {
            if wet == 1
                && let Some(host) = HOST.get()
            {
                host.fluids
                    .schedule_default_tick(world, pos, "minecraft:water");
            }
            if support != 2
                && let Some(next) = variants().and_then(|ids| ids[facing][tray(world, pos)][wet])
                && next != event.state
            {
                world.compare_state(pos, event.state, next);
            }
            if let Some(snapshot) = world.entity_snapshot(pos)
                && variant(snapshot.state).is_some()
                && let Some(mut pot) = Pot::load(&snapshot.nbt)
            {
                update_menu(world, pos, &snapshot, &mut pot, false);
            }
        }
    }
    if !HAS_POTS.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let positions: Vec<_> = POTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(dimension)
        .into_iter()
        .flatten()
        .map(|(&pos, &active)| (pos, active))
        .collect();
    let Some(host) = HOST.get() else { return };
    let mut random = rand::rng();
    for (pos, active) in positions {
        if active {
            run_pot(world, pos);
        } else {
            ambient(host, world, pos, false, &mut random, || heated(world, pos));
        }
    }
}

fn refresh_recipes(host: &Host) {
    let generation = host.resources.generation();
    if RECIPES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .generation
        == generation
    {
        return;
    }
    let Some(paths) = host.resources.list("recipe") else {
        return;
    };
    let mut recipes = Vec::new();
    for path in paths {
        let Some(bytes) = host.resources.read(&path) else {
            continue;
        };
        if let Some(recipe) = CookingRecipe::read(&bytes)
            && let Some((namespace, file)) = path.split_once(":recipe/")
            && let Some(file) = file.strip_suffix(".json")
        {
            recipes.push((format!("{namespace}:{file}"), recipe));
        }
    }
    let mut cache = RECIPES.write().unwrap_or_else(PoisonError::into_inner);
    cache.generation = generation;
    cache.recipes = recipes;
    cache.matches.clear();
    cache.match_entries = 0;
}

fn input_hash(input: &[&Stack]) -> u64 {
    let mut hasher = DefaultHasher::new();
    input.len().hash(&mut hasher);
    for stack in input {
        stack.id.hash(&mut hasher);
    }
    hasher.finish()
}

fn match_recipe_index(host: &Host, input: &[&Stack]) -> Option<usize> {
    refresh_recipes(host);
    let hash = input_hash(input);
    {
        let cache = RECIPES.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(bucket) = cache.matches.get(&hash)
            && let Some((_, matched)) = bucket.iter().find(|(ids, _)| {
                ids.len() == input.len() && ids.iter().zip(input).all(|(id, stack)| id == &stack.id)
            })
        {
            return *matched;
        }
        let matched = cache.recipes.iter().position(|(_, recipe)| {
            recipe.matches(input, |ingredient, stack| {
                ingredient.matches(
                    &stack.id,
                    &|item, tag| host.tags.contains("item", tag, item),
                    &|_, _| false,
                )
            })
        });
        let generation = cache.generation;
        drop(cache);
        let mut cache = RECIPES.write().unwrap_or_else(PoisonError::into_inner);
        if cache.generation == generation {
            if cache.match_entries >= MAX_RECIPE_MATCH_CACHE {
                cache.matches.clear();
                cache.match_entries = 0;
            }
            let bucket = cache.matches.entry(hash).or_default();
            if !bucket.iter().any(|(ids, _)| {
                ids.len() == input.len() && ids.iter().zip(input).all(|(id, stack)| id == &stack.id)
            }) {
                bucket.push((
                    input.iter().map(|stack| stack.id.clone()).collect(),
                    matched,
                ));
                cache.match_entries += 1;
            }
        }
        matched
    }
}

/// Enumerate the exact released ingredient predicate against the current item tags.
/// Missing optional tags cannot become a wildcard in the placement catalog.
fn ingredient_ids(host: &Host, ingredient: &Ingredient) -> BTreeSet<String> {
    let tagged = |tag: &str| {
        host.tags
            .values("item", tag)
            .unwrap_or_default()
            .into_iter()
            .collect()
    };
    let candidates: BTreeSet<String> = match ingredient {
        Ingredient::Name(name) => name
            .strip_prefix('#')
            .map_or_else(|| BTreeSet::from([name.clone()]), tagged),
        Ingredient::Item { item } => BTreeSet::from([item.clone()]),
        Ingredient::Tag { tag } => tagged(tag),
        Ingredient::Alternatives(children) | Ingredient::Compound { children, .. } => children
            .iter()
            .flat_map(|child| ingredient_ids(host, child))
            .collect(),
        Ingredient::Difference { base, .. } => ingredient_ids(host, base),
        Ingredient::ItemAbility { .. } => BTreeSet::new(),
    };
    candidates
        .into_iter()
        .filter(|id| {
            host.stacks.registry_id(id).is_some()
                && ingredient.matches(
                    id,
                    &|item, tag| host.tags.contains("item", tag, item),
                    &|_, _| false,
                )
        })
        .collect()
}

fn recipe_book_catalog(_context: &[u8]) -> Option<Vec<u8>> {
    let host = HOST.get()?;
    refresh_recipes(host);
    let recipes = RECIPES.read().unwrap_or_else(PoisonError::into_inner);
    let entries = recipes
        .recipes
        .iter()
        .filter_map(|(id, recipe)| {
            let ingredients: Vec<_> = recipe
                .ingredients()
                .iter()
                .map(|ingredient| ingredient_ids(host, ingredient))
                .collect();
            if ingredients.iter().any(BTreeSet::is_empty) {
                return None;
            }
            let result = Stack::result(&recipe.result)?;
            let container = recipe
                .container
                .as_ref()
                .and_then(Stack::result)
                .or_else(|| remainder(host, &result));
            Some(serde_json::json!({
                "id": id, "group": recipe.group, "category": recipe.recipe_book_tab.as_str(),
                "ingredients": ingredients, "result": result.bytes()?,
                "container": container.and_then(|stack| stack.bytes()),
            }))
        })
        .collect::<Vec<_>>();
    serde_json::to_vec(&entries).ok()
}

pub(super) fn unpack_slots(nbt: &[u8]) -> Option<[Option<Vec<u8>>; INPUT_SLOTS]> {
    let pot = Pot::load(nbt)?;
    let mut slots = std::array::from_fn(|_| None);
    for (slot, item) in slots.iter_mut().zip(&pot.slots) {
        if let Some(item) = item {
            *slot = Some(item.bytes()?);
        }
    }
    Some(slots)
}

pub(super) fn compose_unpacking(nbt: &[u8], additions: [&[u8]; INPUT_SLOTS]) -> Option<Vec<u8>> {
    let host = HOST.get()?;
    let mut pot = Pot::load(nbt)?;
    for (index, bytes) in additions.into_iter().enumerate() {
        if bytes.is_empty() {
            continue;
        }
        let item = Stack::read(bytes)?;
        let slot = &mut pot.slots[index];
        let old = slot.as_ref().map_or(0, |old| old.count);
        let count = item.count.checked_add(old)?;
        if count > item_limit(host, &item)? || slot.as_ref().is_some_and(|old| !item.same_item(old))
        {
            return None;
        }
        *slot = Some(item.with_count(count));
    }
    pot.bytes()
}

pub(super) fn unpack_matches(samples: &[&str], mut emit: impl FnMut(&str, &[u32])) -> bool {
    let Some(host) = HOST.get() else { return false };
    refresh_recipes(host);
    let recipes = RECIPES.read().unwrap_or_else(PoisonError::into_inner);
    for (id, recipe) in &recipes.recipes {
        let mut masks = [0_u32; INPUT_SLOTS];
        let ingredients = recipe.ingredients();
        for (ingredient, mask) in ingredients.iter().zip(&mut masks) {
            for (index, sample) in samples.iter().enumerate() {
                if ingredient.matches(
                    sample,
                    &|item, tag| host.tags.contains("item", tag, item),
                    &|_, _| false,
                ) {
                    *mask |= 1 << index;
                }
            }
        }
        if masks[..ingredients.len()].iter().all(|mask| *mask != 0) {
            emit(id, &masks[..ingredients.len()]);
        }
    }
    true
}

pub(super) fn refresh_unpacking(world: World<'_>, pos: Pos) {
    if let Some(before) = world.entity_snapshot(pos)
        && variant(before.state).is_some()
        && let Some(mut pot) = Pot::load(&before.nbt)
    {
        update_menu(world, pos, &before, &mut pot, false);
        world.update_comparator_output(pos);
        mark_active(world, pos, pot.active());
    }
}

fn item_limit(host: &Host, stack: &Stack) -> Option<u32> {
    host.stacks.info(&stack.bytes()?).map(|info| info.max_count)
}

fn remainder(host: &Host, stack: &Stack) -> Option<Stack> {
    if let Some(bytes) = host.crafting.remainder(&stack.bytes()?) {
        return Stack::read(&bytes);
    }
    let id = match stack.id.as_str() {
        "minecraft:powder_snow_bucket"
        | "minecraft:axolotl_bucket"
        | "minecraft:cod_bucket"
        | "minecraft:pufferfish_bucket"
        | "minecraft:salmon_bucket"
        | "minecraft:tropical_fish_bucket" => "minecraft:bucket",
        "minecraft:suspicious_stew"
        | "minecraft:mushroom_stew"
        | "minecraft:rabbit_stew"
        | "minecraft:beetroot_soup" => "minecraft:bowl",
        "minecraft:potion"
        | "minecraft:splash_potion"
        | "minecraft:lingering_potion"
        | "minecraft:experience_bottle" => "minecraft:glass_bottle",
        _ => return None,
    };
    Some(Stack::plain(id))
}

fn decrement(slot: &mut Option<Stack>, count: u32) {
    if let Some(stack) = slot {
        stack.count -= count;
        if stack.count == 0 {
            *slot = None;
        }
    }
}

enum CookStep {
    Progressing,
    Completed(Vec<Stack>),
}

fn cook(host: &Host, pot: &mut Pot, ticks: u32) -> Option<CookStep> {
    let input: Vec<_> = pot.slots[..INPUT_SLOTS].iter().flatten().collect();
    if input.is_empty() {
        return None;
    }
    let index = match_recipe_index(host, &input)?;
    let recipes = RECIPES.read().unwrap_or_else(PoisonError::into_inner);
    let (id, recipe) = recipes.recipes.get(index)?;
    let mut output = Stack::result(&recipe.result)?;
    let limit = item_limit(host, &output)?.max(MEAL_CAPACITY);
    if let Some(meal) = &pot.slots[MEAL] {
        if !meal.same_item(&output) || meal.count.saturating_add(output.count) > limit {
            return None;
        }
        output.count += meal.count;
    }

    pot.data.progress = pot.data.progress.saturating_add(ticks);
    pot.data.total = recipe.cook_time;
    if pot.data.progress < pot.data.total {
        return Some(CookStep::Progressing);
    }
    pot.data.progress = 0;
    let container = recipe
        .container
        .as_ref()
        .and_then(Stack::result)
        .or_else(|| remainder(host, &output));
    pot.data.container = container;
    let count = pot.data.used.entry(id.clone()).or_default();
    *count = count.saturating_add(1);
    let leftovers = input
        .into_iter()
        .filter_map(|stack| remainder(host, stack))
        .collect();
    for ingredient in &mut pot.slots[..INPUT_SLOTS] {
        decrement(ingredient, 1);
    }
    pot.slots[MEAL] = Some(output);
    Some(CookStep::Completed(leftovers))
}

fn portion(host: &Host, pot: &mut Pot) -> Option<()> {
    let meal = pot.slots[MEAL].as_ref()?;
    let output = pot.slots[OUTPUT].as_ref();
    if output.is_some_and(|stack| !stack.same_item(meal)) {
        return None;
    }
    let output_count = output.map_or(0, |stack| stack.count);
    let food_count = meal
        .count
        .min(item_limit(host, meal)?.saturating_sub(output_count));
    let count = if let Some(container) = &pot.data.container {
        let supplied = pot.slots[CONTAINER]
            .as_ref()
            .filter(|stack| stack.id == container.id)?;
        food_count.min(supplied.count)
    } else {
        food_count
    };
    if count == 0 {
        return None;
    }
    pot.slots[OUTPUT] = Some(Stack {
        count: output_count + count,
        ..meal.clone()
    });
    decrement(&mut pot.slots[MEAL], count);
    if pot.data.container.is_some() {
        decrement(&mut pot.slots[CONTAINER], count);
    }
    Some(())
}

fn update_menu(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    pot: &mut Pot,
    save: bool,
) -> Option<()> {
    let host = HOST.get()?;
    let menu = *MENU.get()?;
    let stacks = pot.menu_stacks(heated(world, pos))?;
    let bytes = if save { Some(pot.bytes()?) } else { None };
    host.menus
        .mutate(world, menu, before.incarnation, &ACCESS, &stacks, || {
            if let Some(bytes) = &bytes {
                world.compare_entity(pos, before, bytes)
            } else {
                world.entity_snapshot(pos).is_some_and(|current| {
                    current.incarnation == before.incarnation
                        && current.state == before.state
                        && current.nbt == before.nbt
                })
            }
        })
        .then_some(())
}

fn update_inventory(
    world: World<'_>,
    pos: Pos,
    before: &EntitySnapshot,
    pot: &mut Pot,
) -> Option<()> {
    update_menu(world, pos, before, pot, true)?;
    world.update_comparator_output(pos);
    mark_active(world, pos, pot.active());
    Some(())
}

fn run_pot(world: World<'_>, pos: Pos) -> Option<()> {
    let host = HOST.get()?;
    let Some(before) = world
        .entity_snapshot(pos)
        .filter(|snapshot| variant(snapshot.state).is_some())
    else {
        forget_pot(world, pos);
        return None;
    };
    let facing = variant(before.state)?.0;
    let mut pot = Pot::load(&before.nbt)?;
    let previous_width = pot.progress_width();
    let previous_progress = pot.data.progress;
    let previous_total = pot.data.total;
    let ticks = heat_ticks(world, pos);
    let cooked = (ticks > 0).then(|| cook(host, &mut pot, ticks)).flatten();
    if cooked.is_none() {
        pot.data.progress = pot.data.progress.saturating_sub(2).min(pot.data.total);
    }
    let portioned = portion(host, &mut pot).is_some();
    if matches!(cooked, Some(CookStep::Completed(_))) || portioned {
        update_inventory(world, pos, &before, &mut pot)?;
    } else if pot.progress_width() != previous_width {
        update_menu(world, pos, &before, &mut pot, true)?;
    } else if (pot.data.progress != previous_progress || pot.data.total != previous_total)
        && !world.compare_entity(pos, &before, &pot.bytes()?)
    {
        return None;
    }
    if !pot.active() {
        mark_active(world, pos, false);
    }
    if ticks > 0 {
        ambient(
            host,
            world,
            pos,
            pot.slots[MEAL].is_some(),
            &mut rand::rng(),
            || true,
        );
    }

    if let Some(CookStep::Completed(leftovers)) = cooked {
        let [dx, dz] = [[-1.0, 0.0], [0.0, -1.0], [1.0, 0.0], [0.0, 1.0]][facing];
        let at = [
            f64::from(pos.x) + 0.5 + dx * 0.25,
            f64::from(pos.y) + 0.7,
            f64::from(pos.z) + 0.5 + dz * 0.25,
        ];
        for stack in leftovers {
            host.stacks
                .spawn(world, at, [dx * 0.08, 0.25, dz * 0.08], &stack.bytes()?);
        }
    }
    Some(())
}

fn ambient(
    host: &Host,
    world: World<'_>,
    pos: Pos,
    has_meal: bool,
    random: &mut impl Rng,
    is_heated: impl FnOnce() -> bool,
) {
    // The release samples all three effects independently, even for empty pots.
    // Sample first so idle pots need no world reads on most ticks.
    let bubble = random.random::<f32>() < 0.2;
    let steam = random.random::<f32>() < 0.05;
    let boil = random.random_range(0..10) == 0;
    if !(bubble || steam || boil) || !is_heated() {
        return;
    }
    if bubble {
        host.effects.particles(
            world,
            "minecraft:bubble_pop",
            crate::cooking::particle_position(pos, 0.7, 0.3, random),
            [0.0; 3],
            0.0,
            1,
        );
    }
    if steam {
        crate::cooking::steam(host.effects, world, pos, 0.5, random);
    }
    if boil {
        let sound = if has_meal {
            "farmersdelight:block.cooking_pot.boil_soup"
        } else {
            "farmersdelight:block.cooking_pot.boil"
        };
        host.effects.play_sound(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y),
                f64::from(pos.z) + 0.5,
            ],
            sound,
            effects::SOUND_BLOCKS,
            0.5,
            random.random_range(0.9..1.1),
        );
    }
}

#[derive(Deserialize, Serialize)]
struct View {
    pos: [i32; 3],
    incarnation: u64,
}

impl View {
    fn at(&self) -> Pos {
        let [x, y, z] = self.pos;
        Pos { x, y, z }
    }

    fn snapshot(&self, world: World<'_>) -> Option<EntitySnapshot> {
        let snapshot = world.entity_snapshot(self.at())?;
        (snapshot.incarnation == self.incarnation && variant(snapshot.state).is_some())
            .then_some(snapshot)
    }
}

fn menu_valid(event: Validity<'_>) -> bool {
    if crate::cabinet::menu_context(event.context) {
        return crate::cabinet::menu_valid(event);
    }
    let Some(view) = fastnbt::from_bytes::<View>(event.context).ok() else {
        return false;
    };
    let position = event.player.position();
    let [x, y, z] = view.pos.map(|axis| f64::from(axis) + 0.5);
    let distance_squared =
        (position.x - x).powi(2) + (position.y - y).powi(2) + (position.z - z).powi(2);
    distance_squared <= 64.0 && view.snapshot(event.world).is_some()
}

fn menu_route(context: &[u8], stack: &[u8]) -> u64 {
    if crate::cabinet::menu_context(context) {
        return crate::cabinet::ALL_SLOTS;
    }
    let serving = HOST
        .get()
        .zip(Stack::read(stack))
        .is_some_and(|(host, stack)| host.tags.contains("item", SERVING_CONTAINERS, &stack.id));
    if serving {
        1 << CONTAINER
    } else {
        (1 << INPUT_SLOTS) - 1
    }
}

fn apply_menu_change(event: &mut ManagedChange<'_>) -> Option<()> {
    let view: View = fastnbt::from_bytes(event.context).ok()?;
    let world = event.change.world;
    let snapshot = view.snapshot(world)?;
    let mut pot = Pot::load(&snapshot.nbt)?;
    let saved = pot.storage_stacks()?;
    let before = event.change.before_slots()?;
    if before.len() != MENU_SIZE
        || event.change.slots().len() != MENU_SIZE
        || !saved.iter().zip(before).all(|(saved, current)| {
            saved.as_deref().and_then(Stack::read) == current.and_then(Stack::read)
        })
    {
        return None;
    }
    let old_output = pot.slots[OUTPUT].as_ref().map_or(0, |stack| stack.count);
    for (slot, stack) in event.change.slots().take(SIZE).enumerate() {
        if slot != MEAL {
            pot.slots[slot] = stack.and_then(Stack::read);
        }
    }
    let remaining = pot.slots[OUTPUT].as_ref().map_or(0, |stack| stack.count);
    let used = if remaining < old_output {
        std::mem::take(&mut pot.data.used)
    } else {
        BTreeMap::new()
    };
    if !event.commit_block_entity(view.at(), &snapshot, &pot.bytes()?) {
        return None;
    }
    mark_active(world, view.at(), pot.active());
    world.update_comparator_output(view.at());
    if !used.is_empty() {
        award_experience(world, center(view.at()), &used);
    }
    Some(())
}

fn menu_change(mut event: ManagedChange<'_>) {
    if crate::cabinet::menu_context(event.context) {
        crate::cabinet::menu_change(&mut event);
    } else {
        apply_menu_change(&mut event);
    }
}

pub(super) fn serving_slot(
    player: Entity<'_>,
    hand: u32,
    serving: &Stack,
    limit: u32,
) -> Option<(u32, Vec<u8>, Vec<u8>)> {
    let mut empty = None;
    for slot in (0..36).chain([40]).filter(|slot| *slot != hand) {
        if let Some(bytes) = player.player_inventory_stack(slot) {
            if let Some(stack) = Stack::read(&bytes)
                && stack.same_item(serving)
                && stack.count.saturating_add(serving.count) <= limit
            {
                let count = stack.count + serving.count;
                return Some((slot, bytes, stack.with_count(count).bytes()?));
            }
        } else if slot < 36 {
            empty.get_or_insert(slot);
        }
    }
    Some((empty?, Vec::new(), serving.bytes()?))
}

fn serve(
    host: &Host,
    event: &UseBlock<'_>,
    snapshot: &EntitySnapshot,
    pot: &mut Pot,
    hand_bytes: &[u8],
    hand: Stack,
) -> Option<bool> {
    let serving = pot.slots[MEAL].as_ref()?.clone().with_count(1);
    let serving_bytes = serving.bytes()?;
    let player = event.player?;
    let hand_slot = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let limit = item_limit(host, &serving)?;
    let remainder = hand.clone().with_count(hand.count - 1).bytes()?;
    let menu = *MENU.get()?;
    decrement(&mut pot.slots[MEAL], 1);
    let slots = pot.menu_stacks(heated(event.world, event.position))?;
    let bytes = pot.bytes()?;
    let committed = host.menus.mutate(
        event.world,
        menu,
        snapshot.incarnation,
        &ACCESS,
        &slots,
        || {
            if hand.count == 1 {
                return event.compare_hand_block(hand_bytes, &serving_bytes, snapshot, &bytes);
            }
            if let Some((slot, expected, replacement)) =
                serving_slot(player, hand_slot, &serving, limit)
            {
                host.transactions.compare(
                    event.world,
                    player,
                    &[
                        SlotEdit {
                            slot: hand_slot,
                            expected: hand_bytes,
                            replacement: &remainder,
                        },
                        SlotEdit {
                            slot,
                            expected: &expected,
                            replacement: &replacement,
                        },
                    ],
                    Some(BlockEntityEdit {
                        position: event.position,
                        expected: snapshot,
                        replacement: &bytes,
                    }),
                )
            } else {
                if !event.compare_hand_block(hand_bytes, &remainder, snapshot, &bytes) {
                    return false;
                }
                let pos = player.as_player().map(|player| {
                    let pos = player.position();
                    [pos.x, pos.y + 0.5, pos.z]
                });
                host.stacks.spawn(
                    event.world,
                    pos.unwrap_or_else(|| center(event.position)),
                    [0.0, 0.1, 0.0],
                    &serving_bytes,
                );
                true
            }
        },
    );
    Some(committed)
}

pub(super) fn use_block(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    let (facing, support, wet) = variant(event.state)?;
    let result = use_pot(event, facing, support, wet);
    Some(result.unwrap_or(BlockUseResult::Fail))
}

fn use_pot(
    event: &UseBlock<'_>,
    facing: usize,
    support: usize,
    wet: usize,
) -> Option<BlockUseResult> {
    let host = HOST.get()?;
    let menu = *MENU.get()?;
    let snapshot = event.world.entity_snapshot(event.position)?;
    let mut pot = Pot::load(&snapshot.nbt)?;
    let hand_bytes = event.stack.read().unwrap_or_default();
    if event.with_item && hand_bytes.is_empty() {
        return Some(BlockUseResult::TryEmptyHand);
    }
    if let Some(hand) = Stack::read(&hand_bytes) {
        if let Some(container) = &pot.data.container
            && container.id == hand.id
            && pot.slots[MEAL].is_some()
        {
            if !serve(host, event, &snapshot, &mut pot, &hand_bytes, hand)? {
                return Some(BlockUseResult::Fail);
            }
            event.world.update_comparator_output(event.position);
            host.effects.play_sound(
                event.world,
                center(event.position),
                "farmersdelight:block.food.take_portion",
                effects::SOUND_BLOCKS,
                1.0,
                1.0,
            );
            return Some(BlockUseResult::Success);
        }
    } else if event.sneaking {
        let next = if support == 2 {
            tray(event.world, event.position)
        } else {
            2
        };
        if event
            .world
            .compare_state(event.position, event.state, variants()?[facing][next][wet]?)
        {
            host.effects.play_sound(
                event.world,
                center(event.position),
                "minecraft:block.lantern.place",
                effects::SOUND_BLOCKS,
                0.7,
                1.0,
            );
            return Some(BlockUseResult::Success);
        }
        return Some(BlockUseResult::Fail);
    }
    let player = event.player?.as_player()?;
    let view = View {
        pos: [event.position.x, event.position.y, event.position.z],
        incarnation: snapshot.incarnation,
    };
    let context = fastnbt::to_bytes(&view).ok()?;
    let opened = host.menus.open(
        &player,
        menu,
        snapshot.incarnation,
        "moddedmc:screen/farmersdelight:cooking_pot",
        ManagedSlots {
            world: event.world,
            access: &ACCESS,
            controls: &[],
            context: &context,
        },
        || pot.menu_stacks(heated(event.world, event.position)),
    );
    if opened
        && crate::config::get().crafting.enable_cooking_pot_recipe_book
        && !host.recipe_book.attach(
            &player,
            menu,
            snapshot.incarnation,
            managed_recipe_book::Layout {
                inputs: &[0, 1, 2, 3, 4, 5],
                result: 6,
                container: Some(7),
            },
            recipe_book_catalog,
        )
    {
        moddedmc_api::error("farmersdelight: could not attach cooking pot recipe catalog");
    }
    Some(if opened {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

pub(super) fn comparator(world: World<'_>, pos: Pos, state: u32) -> Option<u8> {
    variant(state)?;
    let host = HOST.get()?;
    let pot = Pot::load(&world.entity(pos)?)?;
    let mut fraction = 0.0;
    for stack in pot.slots.iter().flatten() {
        fraction += stack.count as f32 / item_limit(host, stack)? as f32;
    }
    Some(((fraction / SIZE as f32 * 14.0).floor() as u8 + u8::from(fraction > 0.0)).min(15))
}

fn award_experience(world: World<'_>, pos: [f64; 3], used: &BTreeMap<String, u32>) {
    let Some(host) = HOST.get() else { return };
    refresh_recipes(host);
    let recipes = RECIPES.read().unwrap_or_else(PoisonError::into_inner);
    for (id, recipe) in &recipes.recipes {
        if let Some(count) = used.get(id) {
            let exact = *count as f32 * recipe.experience;
            let extra = exact.fract() > rand::rng().random::<f32>();
            let amount = (exact.floor() as u32).saturating_add(u32::from(extra));
            if amount > 0 {
                host.mobs.award_experience(world, pos, amount);
            }
        }
    }
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    if variant(event.previous).is_none()
        || variant(event.state).is_some()
        || matches!(event.reason, UNLOADED | MOVED_STATE_CHANGED)
    {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let Some(pot) = world
        .block_entity(event.position)
        .and_then(|nbt| Pot::load(&nbt))
    else {
        return;
    };
    for stack in pot
        .slots
        .iter()
        .enumerate()
        .filter(|(slot, _)| *slot != MEAL)
        .filter_map(|(_, stack)| stack.as_ref())
    {
        if let Some(bytes) = stack.bytes() {
            host.stacks
                .spawn(world, center(event.position), [0.0, 0.125, 0.0], &bytes);
        }
    }
    award_experience(world, center(event.position), &pot.data.used);
}

#[derive(Serialize, Deserialize)]
struct PortableMeal {
    meal: Stack,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    container: Option<Stack>,
}

pub(super) fn serve_portable(mut pot: Stack, container: &str) -> Option<(Vec<u8>, Vec<u8>)> {
    if pot.id != ID {
        return None;
    }
    let mut saved: PortableMeal = fastnbt::from_value(pot.custom_field(DATA_KEY)?).ok()?;
    if saved.container.as_ref()?.id != container || saved.meal.count == 0 {
        return None;
    }
    let serving = saved.meal.clone().with_count(1).bytes()?;
    saved.meal.count -= 1;
    if saved.meal.count == 0 {
        pot.clear_custom_fields(&[DATA_KEY])?;
    } else {
        pot.custom_fields_mut()?
            .insert(DATA_KEY.into(), fastnbt::to_value(saved).ok()?);
    }
    Some((serving, pot.with_count(1).bytes()?))
}

fn pot_drop(drop: NativeBlockDrop<'_>) -> NativeBlockLootResult {
    if let Some(result) = crate::skillet::dropped(&drop) {
        return result;
    }
    let preserve = || {
        variant(drop.state)?;
        let pot = Pot::load(drop.block_entity?)?;
        let mut item = Stack::read(drop.stack)?;
        if item.id != ID {
            return None;
        }
        let saved = fastnbt::to_value(PortableMeal {
            meal: pot.slots[MEAL].clone()?,
            container: pot.data.container,
        })
        .ok()?;
        let components = item
            .fields
            .entry("components".into())
            .or_insert_with(|| Value::Compound(HashMap::new()));
        let Value::Compound(components) = components else {
            return None;
        };
        let custom = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(HashMap::new()));
        let Value::Compound(custom) = custom else {
            return None;
        };
        custom.insert(DATA_KEY.into(), saved);
        item.bytes()
    };
    preserve().map_or(NativeBlockLootResult::Keep, NativeBlockLootResult::Replace)
}

fn placed_item(context: &mut BlockItemPlaced<'_>) {
    if crate::skillet::placed(context).is_some()
        || crate::tatami::placed(context).is_some()
        || crate::wild::placed(context).is_some()
        || crate::soil::placed(context).is_some()
    {
        return;
    }
    let load = || {
        variant(context.state)?;
        let item = Stack::read(context.original)?;
        let Value::Compound(components) = item.fields.get("components")? else {
            return None;
        };
        let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
            return None;
        };
        let saved = fastnbt::from_value::<PortableMeal>(custom.get(DATA_KEY)?).ok()?;
        let snapshot = context.world.entity_snapshot(context.position)?;
        let mut pot = Pot::load(&snapshot.nbt)?;
        pot.slots[MEAL] = Some(saved.meal);
        pot.data.container = saved.container;
        update_inventory(context.world, context.position, &snapshot, &mut pot)
    };
    load();
}

pub(super) fn receive(offer: Offer<'_>) -> u32 {
    insert(offer, 1).unwrap_or(0)
}

pub(super) fn offer_containers(
    world: World<'_>,
    position: Pos,
    stack: &[u8],
    simulate: bool,
) -> Option<u32> {
    let state = crate::crops::at(world, position)?;
    variant(state)?;
    insert(
        Offer {
            world,
            position,
            state,
            face: 2,
            stack,
            simulate,
        },
        u32::MAX,
    )
}

fn insert(offer: Offer<'_>, maximum: u32) -> Option<u32> {
    let host = HOST.get()?;
    let before = offer.world.entity_snapshot(offer.position)?;
    if before.state != offer.state {
        return None;
    }
    let mut pot = Pot::load(&before.nbt)?;
    let stack = Stack::read(offer.stack)?;
    let limit = item_limit(host, &stack)?;
    let slots = if offer.face == 1 {
        0..INPUT_SLOTS
    } else {
        CONTAINER..CONTAINER + 1
    };
    let slot = slots
        .clone()
        .find(|&slot| {
            pot.slots[slot]
                .as_ref()
                .is_some_and(|other| other.same_item(&stack) && other.count < limit)
        })
        .or_else(|| slots.clone().find(|&slot| pot.slots[slot].is_none()))?;
    let existing = pot.slots[slot].as_ref().map_or(0, |other| other.count);
    let accepted = stack.count.min(maximum).min(limit.saturating_sub(existing));
    if !offer.simulate {
        pot.slots[slot] = Some(stack.with_count(existing + accepted));
        update_inventory(offer.world, offer.position, &before, &mut pot)?;
    }
    Some(accepted)
}

pub(super) fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    extract_slot(take, 1, false)
}

pub(super) fn take_servings(
    world: World<'_>,
    position: Pos,
    maximum: u32,
    expected: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let state = crate::crops::at(world, position)?;
    variant(state)?;
    extract_slot(
        Take {
            world,
            position,
            state,
            face: 2,
            slot: OUTPUT as u32,
            expected,
        },
        maximum,
        expected.is_none(),
    )
}

fn extract_slot(take: Take<'_>, maximum: u32, simulate: bool) -> Option<Vec<u8>> {
    let before = take.world.entity_snapshot(take.position)?;
    let slot = usize::try_from(take.slot).ok()?;
    if before.state != take.state
        || (take.face == 1 && slot >= INPUT_SLOTS)
        || (take.face != 1 && slot != OUTPUT)
    {
        return None;
    }
    let mut pot = Pot::load(&before.nbt)?;
    let stack = pot.slots[slot].as_ref()?;
    let count = stack.count.min(maximum);
    if let Some(expected) = take.expected
        && !stack.same_item(&Stack::read(expected)?)
    {
        return None;
    }
    let item = stack.clone().with_count(count).bytes()?;
    if !simulate {
        decrement(&mut pot.slots[slot], count);
        update_inventory(take.world, take.position, &before, &mut pot)?;
    }
    Some(item)
}

#[cfg(test)]
mod portable_serving_tests {
    use super::{DATA_KEY, ID, PortableMeal, Stack, Value, serve_portable};

    #[test]
    fn serving_requires_the_saved_container_and_preserves_unrelated_components() {
        let mut meal = Stack::plain("farmersdelight:beef_stew").with_count(2);
        meal.custom_fields_mut()
            .unwrap()
            .insert("fixture_meal".into(), Value::Int(37));
        let payload = PortableMeal {
            meal,
            container: Some(Stack::plain("minecraft:bowl")),
        };
        let mut pot = Stack::plain(ID);
        let fields = pot.custom_fields_mut().unwrap();
        fields.insert("fixture_pot".into(), Value::Int(57));
        fields.insert(DATA_KEY.into(), fastnbt::to_value(payload).unwrap());
        let original = pot.bytes().unwrap();

        assert!(
            serve_portable(Stack::read(&original).unwrap(), "minecraft:glass_bottle").is_none()
        );
        let (first, remainder) =
            serve_portable(Stack::read(&original).unwrap(), "minecraft:bowl").unwrap();
        let after_first = Stack::read(&remainder).unwrap();
        let left: PortableMeal =
            fastnbt::from_value(after_first.custom_field(DATA_KEY).unwrap()).unwrap();
        assert_eq!(left.meal.count, 1);
        assert_eq!(
            after_first.custom_field("fixture_pot"),
            Some(&Value::Int(57))
        );

        let (second, remainder) = serve_portable(after_first, "minecraft:bowl").unwrap();
        for serving in [first, second] {
            let serving = Stack::read(&serving).unwrap();
            assert_eq!(serving.id, "farmersdelight:beef_stew");
            assert_eq!(serving.count, 1);
            assert_eq!(serving.custom_field("fixture_meal"), Some(&Value::Int(37)));
        }
        let empty = Stack::read(&remainder).unwrap();
        assert_eq!(empty.id, ID);
        assert_eq!(empty.count, 1);
        assert!(empty.custom_field(DATA_KEY).is_none());
        assert_eq!(empty.custom_field("fixture_pot"), Some(&Value::Int(57)));
        assert!(serve_portable(empty, "minecraft:bowl").is_none());
    }
}
