use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{LazyLock, Mutex, OnceLock, PoisonError, RwLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{ItemDisplay, LOADED, MOVED_STATE_CHANGED, STATE_CHANGED, ShapeBox, UNLOADED},
    block_physics,
    content::{
        Block, Content, ContentEvent, EntitySnapshot, Placement, State, World, WorldExtension,
    },
    effects::{self, Effects},
    fluid_world::{self, FluidWorld},
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock},
    item_input::{self, Offer, Take},
    player_transactions::{self, BlockEntityEdit, DurableBlockOverflowGive},
    projectile_world::{self, DispenseTarget, DispenseTargetBehaviour, TargetDispense},
    resources::{self, Resources},
    services::{self, farmersdelight_board},
    stacks::{self, Displays, ItemStacks, StacksExtension},
};
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::{
    HORIZONTAL_FACINGS as FACINGS,
    cutting::{CuttingBoardRecipe, ResultItem},
    horizontal_index,
};

pub(super) const ID: &str = "farmersdelight:cutting_board";
const MODEL: &str = "farmersdelight:block/cutting_board";
const KNIVES: &str = "c:tools/knife";
const SHEARS: &str = "c:tools/shear";
const PLACE_SOUND: &str = "farmersdelight:block.cutting_board.place_item";
const REMOVE_SOUND: &str = "farmersdelight:block.cutting_board.remove_item";
const CARVE_SOUND: &str = "farmersdelight:block.cutting_board.carve_tool";
const KNIFE_SOUND: &str = "farmersdelight:block.cutting_board.knife_cut";

struct Host {
    stacks: ItemStacks,
    effects: Effects,
    give: DurableBlockOverflowGive,
    resources: Resources,
    fluids: FluidWorld,
    displays: Displays,
    dispenser: DispenseTarget,
}

static HOST: OnceLock<Host> = OnceLock::new();
static RECIPES: RwLock<(u64, Vec<CuttingBoardRecipe>)> = RwLock::new((0, Vec::new()));
static STATES: OnceLock<[[u32; 2]; 4]> = OnceLock::new();
type DisplayIds = HashMap<(&'static str, Pos), Vec<i32>>;
static DISPLAY_IDS: LazyLock<Mutex<DisplayIds>> = LazyLock::new(Mutex::default);

#[derive(Default, Deserialize, Serialize)]
struct Board {
    #[serde(rename = "Inventory", default, skip_serializing_if = "Option::is_none")]
    inventory: Option<Inventory>,
    #[serde(rename = "IsItemCarved", default)]
    carved: bool,
}

#[derive(Deserialize, Serialize)]
struct Inventory {
    #[serde(rename = "Size")]
    size: i32,
    #[serde(rename = "Items")]
    items: Vec<SavedItem>,
}

#[derive(Deserialize, Serialize)]
struct SavedItem {
    #[serde(rename = "Slot")]
    slot: i32,
    #[serde(flatten)]
    stack: Stack,
}

#[derive(Deserialize, Serialize)]
struct Stack {
    id: String,
    count: u32,
    #[serde(flatten)]
    components: HashMap<String, Value>,
}

impl Stack {
    fn from_bytes(bytes: &[u8]) -> Option<Self> {
        fastnbt::from_bytes(bytes).ok()
    }

    fn with_count(&mut self, count: u32) -> Option<Vec<u8>> {
        self.count = count;
        if count == 0 {
            return Some(Vec::new());
        }
        fastnbt::to_bytes(self).ok()
    }
}

impl Board {
    fn load(nbt: &[u8]) -> Option<Self> {
        fastnbt::from_bytes(nbt).ok()
    }

    fn stored(&self) -> Option<&Stack> {
        self.inventory
            .as_ref()?
            .items
            .first()
            .filter(|item| item.slot == 0 && (1..=64).contains(&item.stack.count))
            .map(|item| &item.stack)
    }

    fn with_item(stack: Stack, carved: bool) -> Self {
        Self {
            inventory: Some(Inventory {
                size: 1,
                items: vec![SavedItem { slot: 0, stack }],
            }),
            carved,
        }
    }

    fn encode(&self, snapshot: &EntitySnapshot) -> Option<Vec<u8>> {
        let mut fields: HashMap<String, Value> = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        fields.remove("Inventory");
        let Value::Compound(inventory) = fastnbt::to_value(self).ok()? else {
            return None;
        };
        fields.extend(inventory);
        fastnbt::to_bytes(&fields).ok()
    }
}

pub(super) fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    block_physics::require()?;
    content.require_replaced()?;
    content.require_dynamic_comparator_output()?;
    content.require_sneak_use()?;
    for extension in [
        WorldExtension::ContentEntityTransaction,
        WorldExtension::Dimension,
        WorldExtension::FaceSturdy,
        WorldExtension::CollisionShape,
    ] {
        content.require_extension(extension)?;
    }
    interaction::require()?.require_extension(InteractionExtension::HandBlockTransaction)?;
    moddedmc_api::entities::require()?;
    let stacks = stacks::require()?;
    stacks.require_damage()?;
    for extension in [
        StacksExtension::Match,
        StacksExtension::Component,
        StacksExtension::RegistryId,
    ] {
        stacks.require_extension(extension)?;
    }
    let effects = effects::require()?;
    effects.require_item_stack_particles()?;
    let automation = item_input::require()?;
    automation.require_output()?;
    let _ = HOST.set(Host {
        stacks,
        effects,
        give: player_transactions::require_durable_block_overflow_give()?,
        resources: resources::require()?,
        fluids: fluid_world::require()?,
        displays: stacks::require_displays()?,
        dispenser: projectile_world::require_dispense_target()?,
    });
    Ok(())
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let properties = FACINGS.map(|facing| {
        [false, true].map(|waterlogged| format!("facing={facing},waterlogged={waterlogged}"))
    });
    let states: Vec<_> = properties
        .iter()
        .enumerate()
        .flat_map(|(facing, variants)| {
            variants
                .iter()
                .enumerate()
                .map(move |(wet, properties)| State {
                    properties,
                    // Match the dry board's one-pixel height without blocking
                    // light to the food. The oak physics are set separately.
                    physical: if wet == 0 {
                        "minecraft:white_carpet"
                    } else {
                        "minecraft:oak_slab[type=bottom,waterlogged=true]"
                    },
                    model: MODEL,
                    rotating_model: "",
                    x: 0,
                    y: facing as i16 * 90,
                    orientation: [0., 0., 0., 1.],
                    shape: &[ShapeBox {
                        min: [1, 0, 1],
                        max: [15, 1, 15],
                    }],
                })
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Cutting Board",
            entity: ID,
            item_model: "farmersdelight:item/cutting_board",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    // Use oak for both map color and the note block instrument.
    content.set_block_material(
        registry,
        ID,
        &moddedmc_api::content::BlockMaterial {
            template: "minecraft:oak_planks",
            hardness: None,
            map_color: None,
        },
    )?;
    // The release overrides the oak copy with strength(2), including wet boards.
    block_physics::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, ID, 2.0, 2.0, false, "minecraft:oak_planks")?;
    content.allow_sneak_use(registry, ID)?;
    if crate::config::get()
        .overrides
        .enable_cutting_board_dispenser_behavior
    {
        HOST.get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .dispenser
            .register::<BoardDispenser>(registry, ID)?;
    }
    Ok(())
}

fn states() -> Option<&'static [[u32; 2]; 4]> {
    let content = crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        FACINGS.map(|facing| {
            [false, true].map(|wet| {
                content
                    .state(&format!("{ID}[facing={facing},waterlogged={wet}]"))
                    .unwrap_or(moddedmc_api::abi::UNLOADED_STATE)
            })
        })
    }))
}

fn facing(state: u32) -> Option<usize> {
    states()?
        .iter()
        .position(|variants| variants.contains(&state))
}

pub(super) fn place(ctx: Placement<'_>) -> Option<u32> {
    let facing = horizontal_index(ctx.yaw);
    let water = HOST
        .get()?
        .fluids
        .inspect(ctx.world, ctx.position)
        .is_some_and(|fluid| fluid.source && fluid.fluid.as_deref() == Some("minecraft:water"));
    Some(states()?[facing][usize::from(water)])
}

pub(super) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> bool {
    if facing(state).is_none() {
        return true;
    }
    let floor = Pos {
        y: pos.y - 1,
        ..pos
    };
    world.face_sturdy(floor, 1)
        || world.collision_shape(floor).is_some_and(|boxes| {
            boxes.iter().any(|b| {
                b.min[0] <= 7.0 / 16.0
                    && b.min[2] <= 7.0 / 16.0
                    && b.max[0] >= 9.0 / 16.0
                    && b.max[2] >= 9.0 / 16.0
                    && b.max[1] >= 1.0
            })
        })
}

pub(super) fn comparator(world: World<'_>, pos: Pos, _: u32) -> u8 {
    let info = world
        .block_entity(pos)
        .and_then(|nbt| Board::load(&nbt))
        .and_then(|board| fastnbt::to_bytes(board.stored()?).ok())
        .and_then(|bytes| HOST.get()?.stacks.info(&bytes));
    info.map_or(0, |info| {
        let capacity = info.max_count.clamp(1, 64);
        (info.count.min(capacity) * 14 / capacity + 1) as u8
    })
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    if matches!(event.reason, UNLOADED | MOVED_STATE_CHANGED)
        || facing(event.previous).is_none()
        || facing(event.state).is_some()
    {
        return;
    }
    let stack = world
        .block_entity(event.position)
        .and_then(|nbt| Board::load(&nbt))
        .and_then(|board| fastnbt::to_bytes(board.stored()?).ok());
    if let Some((host, bytes)) = HOST.get().zip(stack) {
        host.stacks
            .spawn(world, center(event.position), [0.0, 0.125, 0.0], &bytes);
    }
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if facing(event.state).is_none() && facing(event.previous).is_none() {
            continue;
        }
        if matches!(
            event.reason,
            LOADED | STATE_CHANGED | MOVED_STATE_CHANGED | UNLOADED
        ) {
            let current = (event.reason != UNLOADED)
                .then(|| facing(event.state))
                .flatten();
            let board = current.and_then(|_| Board::load(&world.block_entity(event.position)?));
            refresh_display(world, event.position, current.zip(board.as_ref()));
        }
    }
}

fn refresh_display(world: World<'_>, pos: Pos, board: Option<(usize, &Board)>) {
    let Some((dimension, host)) = world.dimension_id().zip(HOST.get()) else {
        return;
    };
    let mut displays = DISPLAY_IDS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(ids) = displays.remove(&(dimension, pos)) {
        for id in ids {
            host.displays.remove(world, id);
        }
    }
    let Some((facing, board)) = board else { return };
    let Some(stack) = board.stored() else { return };
    let Ok(bytes) = fastnbt::to_bytes(stack) else {
        return;
    };
    let Some(info) = host.stacks.info(&bytes) else {
        return;
    };
    let block = info.block
        && host
            .stacks
            .in_tag(&bytes, "farmersdelight:flat_on_cutting_board")
            != Some(true);
    let yaw = -(facing as f32) * std::f32::consts::FRAC_PI_2;
    let mut ids = Vec::new();
    let count = if info.count > 1 {
        1 + (info.count * 4).div_ceil(info.max_count)
    } else {
        1
    };
    let mut rng = rand::rng();
    for i in 0..count {
        let mut pos = center(pos);
        pos[1] -= 0.5;
        if count > 1 {
            pos[0] += rng.random_range(-0.075..0.075);
            pos[2] += rng.random_range(-0.075..0.075);
        }
        let (rot, scale) = if board.carved {
            pos[1] += 0.23;
            let angle = if stack.id.ends_with("_hoe") || stack.id.ends_with("_pickaxe") {
                225.0_f32
            } else if stack.id == "minecraft:trident" {
                135.0
            } else {
                180.0
            };
            let (s, c) = (angle.to_radians() / 2.0).sin_cos();
            let (y, w) = ((yaw + std::f32::consts::PI) / 2.0).sin_cos();
            ([y * s, y * c, w * s, w * c], 0.6)
        } else {
            let (y, w) = (yaw / 2.0).sin_cos();
            let height = f64::from(i + 1) * 0.03;
            if block {
                pos[1] += 0.27 + height;
                ([0.0, y, 0.0, w], 0.8)
            } else {
                pos[1] += 0.08 + height;
                let half = std::f32::consts::FRAC_1_SQRT_2;
                ([w * half, y * half, -y * half, w * half], 0.6)
            }
        };
        if let Some(id) = host.displays.spawn_item(
            world,
            &bytes,
            &ItemDisplay {
                position: pos,
                rotation: rot,
                scale,
                context: 8,
                interpolation: 0,
            },
        ) {
            ids.push(id);
        }
    }
    if !ids.is_empty() {
        displays.insert((dimension, pos), ids);
    }
}

fn with_recipes<T>(host: &Host, f: impl FnOnce(&[CuttingBoardRecipe]) -> T) -> T {
    let generation = host.resources.generation();
    let recipes = RECIPES.read().unwrap_or_else(PoisonError::into_inner);
    if recipes.0 == generation {
        return f(&recipes.1);
    }
    drop(recipes);
    let mut recipes = RECIPES.write().unwrap_or_else(PoisonError::into_inner);
    if recipes.0 != generation {
        let mut next = Vec::new();
        for id in host.resources.list("recipe").unwrap_or_default() {
            let Some(bytes) = host.resources.read(&id) else {
                continue;
            };
            let Ok(json) = std::str::from_utf8(&bytes) else {
                continue;
            };
            if json.contains("\"farmersdelight:cutting\"")
                && !json.contains("\"neoforge:conditions\"")
                && let Ok(recipe) = CuttingBoardRecipe::from_json(json)
            {
                next.push(recipe);
            }
        }
        *recipes = (generation, next);
    }
    f(&recipes.1)
}

fn in_tag(host: &Host, bytes: &[u8], item: &str, tag: &str) -> bool {
    (tag == SHEARS && item == "minecraft:shears") || host.stacks.in_tag(bytes, tag) == Some(true)
}

fn fortune(host: &Host, tool: &[u8]) -> u32 {
    #[derive(Deserialize)]
    struct Enchantments {
        value: HashMap<String, u32>,
    }
    host.stacks
        .component(tool, "minecraft:enchantments")
        .and_then(|nbt| fastnbt::from_bytes::<Enchantments>(&nbt).ok())
        .and_then(|data| data.value.get("minecraft:fortune").copied())
        .unwrap_or_default()
}

fn result_bytes(host: &Host, result: ResultItem) -> Option<Vec<u8>> {
    host.stacks.registry_id(&result.id)?;
    let mut fields = HashMap::new();
    if let Some(components) = result.components {
        let values = serde_json::from_value::<HashMap<String, Value>>(components).ok()?;
        fields.insert("components".into(), Value::Compound(values));
    }
    fastnbt::to_bytes(&Stack {
        id: result.id,
        count: result.count,
        components: fields,
    })
    .ok()
}

pub(super) fn receive(offer: Offer<'_>) -> u32 {
    accept(offer, 1).unwrap_or(0)
}

pub(super) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    static TABLE: farmersdelight_board::Table = farmersdelight_board::Table {
        size: size_of::<farmersdelight_board::Table>(),
        offer: recipe_offer,
    };
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: TABLE is an immutable process-lifetime C service table.
    unsafe {
        host.publish(
            registry,
            farmersdelight_board::NAME,
            farmersdelight_board::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

unsafe extern "C" fn recipe_offer(
    raw: moddedmc_api::abi::WorldRef,
    position: Pos,
    bytes: moddedmc_api::abi::Str,
    simulate: bool,
) -> u32 {
    if !(1..=moddedmc_api::abi::MAX_STACK_BYTES).contains(&bytes.len) {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller lends world and stack for this synchronous offer.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                recipe_offer_in_world(world, position, bytes.bytes(), simulate)
            })
        }
        .flatten()
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}

fn recipe_offer_in_world(
    world: World<'_>,
    position: Pos,
    stack: &[u8],
    simulate: bool,
) -> Option<u32> {
    let state = crate::crops::at(world, position)?;
    facing(state)?;
    let host = HOST.get()?;
    let input = Stack::from_bytes(stack)?;
    with_recipes(host, |recipes| {
        recipes
            .iter()
            .any(|recipe| recipe.matches_input(&input.id, |id, tag| in_tag(host, stack, id, tag)))
    })
    .then_some(())?;
    accept(
        Offer {
            world,
            position,
            state,
            face: 1,
            stack,
            simulate,
        },
        input.count,
    )
}

fn accept(offer: Offer<'_>, maximum: u32) -> Option<u32> {
    let host = HOST.get()?;
    let facing = facing(offer.state)?;
    let snapshot = offer.world.entity_snapshot(offer.position)?;
    if snapshot.state != offer.state {
        return None;
    }
    let board = Board::load(&snapshot.nbt)?;
    let mut offered = Stack::from_bytes(offer.stack)?;
    let count = board.stored().map_or(0, |stack| stack.count);
    let capacity = host
        .stacks
        .info(offer.stack)?
        .max_count
        .min(64)
        .saturating_sub(count);
    let accepted = offered.count.min(maximum).min(capacity);
    if accepted == 0 || board.carved {
        return None;
    }
    if let Some(stored) = board.stored() {
        let bytes = fastnbt::to_bytes(stored).ok()?;
        if !host
            .stacks
            .matches_components(&bytes, offer.stack, true, true)?
        {
            return None;
        }
    }
    if offer.simulate {
        return Some(accepted);
    }
    offered.count = count + accepted;
    let next = Board::with_item(offered, board.carved);
    let bytes = next.encode(&snapshot)?;
    if !offer
        .world
        .compare_entity(offer.position, &snapshot, &bytes)
    {
        return None;
    }
    changed(offer.world, offer.position, facing, &next);
    Some(accepted)
}

pub(super) fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    if take.slot != 0 {
        return None;
    }
    let host = HOST.get()?;
    let facing = facing(take.state)?;
    let snapshot = take.world.entity_snapshot(take.position)?;
    if snapshot.state != take.state {
        return None;
    }
    let mut board = Board::load(&snapshot.nbt)?;
    let count = board.stored()?.count;
    let stored = &mut board.inventory.as_mut()?.items.first_mut()?.stack;
    let output = stored.with_count(1)?;
    if let Some(expected) = take.expected {
        if host.stacks.info(expected)?.count != 1
            || !host
                .stacks
                .matches_components(expected, &output, true, true)?
        {
            return None;
        }
        if count == 1 {
            board.inventory = None;
        } else {
            stored.count = count - 1;
        }
        let data = board.encode(&snapshot)?;
        if !take.world.compare_entity(take.position, &snapshot, &data) {
            return None;
        }
        changed(take.world, take.position, facing, &board);
    }
    Some(output)
}

fn changed(world: World<'_>, pos: Pos, facing: usize, board: &Board) {
    world.update_comparator_output(pos);
    refresh_display(world, pos, Some((facing, board)));
}

fn play(host: &Host, args: &UseBlock<'_>, sound: &str, vol: f32, pitch: f32) {
    host.effects.play_sound(
        args.world,
        center(args.position),
        sound,
        effects::SOUND_BLOCKS,
        vol,
        pitch,
    );
}

enum CutFailure {
    Unavailable,
    NoRecipe { input_known: bool },
}

struct PreparedCut {
    next: Board,
    worn: Vec<u8>,
    stored: Vec<u8>,
    outputs: Vec<Vec<u8>>,
    sound: String,
    volume: f32,
    pitch: f32,
}

/// Prepare the released processStoredItemUsingTool operation independently of
/// the input actor. The caller must settle the tool and board before publishing.
fn prepare_cut(
    host: &Host,
    board: &Board,
    tool: &[u8],
    creative: bool,
) -> Result<PreparedCut, CutFailure> {
    if board.carved {
        return Err(CutFailure::Unavailable);
    }
    let input = board.stored().ok_or(CutFailure::Unavailable)?;
    let held = Stack::from_bytes(tool).ok_or(CutFailure::Unavailable)?;
    let stored = fastnbt::to_bytes(input).map_err(|_| CutFailure::Unavailable)?;
    let (recipe, input_known) = with_recipes(host, |recipes| {
        let matching = recipes
            .iter()
            .find(|recipe| {
                recipe.matches(
                    &input.id,
                    &held.id,
                    |item, tag| {
                        (item == input.id && in_tag(host, &stored, item, tag))
                            || (item == held.id && in_tag(host, tool, item, tag))
                    },
                    |_, _| false,
                )
            })
            .cloned();
        let input_known = matching.is_some()
            || recipes.iter().any(|recipe| {
                recipe.matches_input(&input.id, |item, tag| in_tag(host, &stored, item, tag))
            });
        (matching, input_known)
    });
    let recipe = recipe.ok_or(CutFailure::NoRecipe { input_known })?;
    let mut rng = rand::rng();
    let outputs = recipe
        .roll_results(
            fortune(host, tool),
            crate::config::get().crafting.cutting_board_fortune_bonus,
            || rng.random(),
        )
        .into_iter()
        .map(|result| result_bytes(host, result))
        .collect::<Option<Vec<_>>>()
        .ok_or(CutFailure::Unavailable)?;
    let next = if input.count > 1 {
        let mut remaining = Stack::from_bytes(&stored).ok_or(CutFailure::Unavailable)?;
        remaining.count -= 1;
        Board::with_item(remaining, false)
    } else {
        Board::default()
    };
    let worn = if creative {
        tool.to_vec()
    } else {
        host.stacks.damage(tool, 1).ok_or(CutFailure::Unavailable)?
    };
    let (sound, volume, pitch) = if let Some(sound) = recipe.sound() {
        (sound, 1.0, 1.0)
    } else if in_tag(host, tool, &held.id, SHEARS) {
        ("minecraft:entity.sheep.shear", 1.0, 1.0)
    } else if in_tag(host, tool, &held.id, KNIVES) {
        (KNIFE_SOUND, 0.8, 1.0)
    } else {
        ("minecraft:block.wood.break", 1.0, 0.8)
    };
    Ok(PreparedCut {
        next,
        worn,
        stored,
        outputs,
        sound: sound.to_owned(),
        volume,
        pitch,
    })
}

fn publish_cut(host: &Host, world: World<'_>, pos: Pos, facing: usize, cut: &PreparedCut) {
    let [dx, dz] = [[-1.0, 0.0], [0.0, -1.0], [1.0, 0.0], [0.0, 1.0]][facing];
    let [x, y, z] = center(pos);
    for bytes in &cut.outputs {
        host.stacks.spawn(
            world,
            [x + dx * 0.2, y - 0.3, z + dz * 0.2],
            [dx * 0.2, 0.0, dz * 0.2],
            bytes,
        );
    }
    host.effects
        .item_stack_particles(world, &cut.stored, [x, y - 0.3, z], [0.1; 3], 0.05, 5, None);
    host.effects.play_sound(
        world,
        center(pos),
        &cut.sound,
        effects::SOUND_BLOCKS,
        cut.volume,
        cut.pitch,
    );
}

struct BoardDispenser;

impl DispenseTargetBehaviour for BoardDispenser {
    fn dispense(action: TargetDispense<'_>) {
        let Some(host) = HOST.get() else {
            return;
        };
        let Some(facing) = facing(action.state) else {
            return;
        };
        let Some(snapshot) = action.world.entity_snapshot(action.position) else {
            return;
        };
        if snapshot.state != action.state {
            return;
        }
        let Some(board) = Board::load(&snapshot.nbt) else {
            return;
        };
        let Ok(cut) = prepare_cut(host, &board, action.stack, false) else {
            return;
        };
        let Some(data) = cut.next.encode(&snapshot) else {
            return;
        };
        if action.compare(&snapshot, &data, &cut.worn) {
            publish_cut(host, action.world, action.position, facing, &cut);
            changed(action.world, action.position, facing, &cut.next);
        }
    }
}

pub(super) fn use_block(args: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let facing = facing(args.state)?;
    Some(use_board(args, facing).unwrap_or(BlockUseResult::Consume))
}

fn use_board(args: &UseBlock<'_>, facing: usize) -> Option<BlockUseResult> {
    let host = HOST.get()?;
    let pos = args.position;
    let world = args.world;
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != args.state || !args.main_hand {
        return None;
    }
    let board = Board::load(&snapshot.nbt)?;
    let mut next = Board::default();
    let hand = args.stack.read().unwrap_or_default();
    let stored = board
        .stored()
        .map(fastnbt::to_bytes)
        .transpose()
        .ok()?
        .unwrap_or_default();
    let current = board.stored().map_or(0, |stack| stack.count);

    if hand.is_empty() {
        if args.with_item {
            return Some(BlockUseResult::TryEmptyHand);
        }
        if stored.is_empty() {
            return None;
        }
        let empty = next.encode(&snapshot)?;
        let removed = if args.creative {
            world.compare_entity(pos, &snapshot, &empty)
        } else {
            host.give.give_block(
                world,
                args.player?,
                &stored,
                BlockEntityEdit {
                    position: pos,
                    expected: &snapshot,
                    replacement: &empty,
                },
            )
        };
        if !removed {
            return None;
        }
        play(host, args, REMOVE_SOUND, 0.25, 0.5);
    } else {
        let mut held = Stack::from_bytes(&hand)?;
        let capacity = host.stacks.info(&hand)?.max_count.min(64);
        let can_insert = !board.carved
            && current < capacity
            && (stored.is_empty()
                || host.stacks.matches_components(&stored, &hand, true, true) == Some(true));
        if can_insert {
            let amount = held.count.min(capacity - current);
            let carve = args.sneaking
                && amount == held.count
                && (held.id == "minecraft:trident"
                    || [
                        "minecraft:axes",
                        "minecraft:pickaxes",
                        "minecraft:shovels",
                        "minecraft:hoes",
                        "minecraft:swords",
                        KNIVES,
                        SHEARS,
                    ]
                    .iter()
                    .any(|tag| in_tag(host, &hand, &held.id, tag)));
            if args.sneaking && !carve {
                return Some(BlockUseResult::Pass);
            }
            let remaining = held.with_count(held.count - amount)?;
            held.count = current + amount;
            next = Board::with_item(held, carve);
            let data = next.encode(&snapshot)?;
            let committed = if args.creative {
                world.compare_entity(pos, &snapshot, &data)
            } else {
                args.compare_hand_block(&hand, &remaining, &snapshot, &data)
            };
            if !committed {
                return None;
            }
            play(
                host,
                args,
                if carve { CARVE_SOUND } else { PLACE_SOUND },
                1.0,
                0.8,
            );
        } else {
            if args.sneaking {
                return Some(BlockUseResult::Pass);
            }
            let cut = match prepare_cut(host, &board, &hand, args.creative) {
                Ok(cut) => cut,
                Err(CutFailure::NoRecipe { input_known }) => {
                    args.action_bar(if input_known {
                        "This tool doesn't work on this item"
                    } else {
                        "This item cannot be cut"
                    });
                    return None;
                }
                Err(CutFailure::Unavailable) => return None,
            };
            let data = cut.next.encode(&snapshot)?;
            let committed = if cut.worn == hand {
                world.compare_entity(pos, &snapshot, &data)
            } else {
                args.compare_hand_block(&hand, &cut.worn, &snapshot, &data)
            };
            if !committed {
                return None;
            }

            publish_cut(host, world, pos, facing, &cut);
            next = cut.next;
            crate::advancements::fire(args.player, crate::advancements::CUTTING_BOARD);
            let remaining = next.stored().map_or(0, |stack| stack.count);
            if remaining == 0 {
                args.action_bar("");
            } else {
                args.action_bar(&format!("Remaining items: {remaining}"));
            }
        }
    }
    changed(world, pos, facing, &next);
    Some(BlockUseResult::Success)
}
