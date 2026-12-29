use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ItemDisplay, LOADED, MOVED_STATE_CHANGED, NEIGHBOR_CHANGED, STATE_CHANGED, ShapeBox,
        UNLOADED,
    },
    block_physics,
    content::{
        Block, Content, ContentEvent, EntitySnapshot, NativeBlockDrop, NativeBlockLootResult,
        Placement, State, World, WorldExtension,
    },
    effects::{self, Effects},
    entities::{self, EntitiesExtension, Entity},
    equipment::{self, Equipment},
    fluid_world::{self, FluidWorld},
    interaction::{
        self, BlockItemPlaced, BlockUseResult, ItemUse, ItemUseResult, ItemUseStagePhase, UseBlock,
        UseOnBlock, UseResult,
    },
    items,
    mobs::{self, Mobs, MobsExtension},
    player_actions::{self, ACTION_PRESSED},
    player_transactions::{self, BlockEntityEdit, SlotEdit, Transactions},
    resources::{self, Resources},
    stacks::{self, Displays, ItemStacks},
    tags::{self, Tags},
};
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::{
    cooking::campfire_recipe,
    pot::{Inventory, SavedItem, Stack},
};

pub(super) const ID: &str = "farmersdelight:skillet";
const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
const MINIMUM_COOKING_TIME: u32 = 60;
const TICKS_PER_SECOND: u32 = 20;
const RAW: &str = "farmersdelight:skillet_ingredient";
const COOKING_TIME: &str = "farmersdelight:cooking_time_length";
const HELD_PRESENTATION: &str = "moddedmc:held_ingredient";
const FLIP_TIME: i64 = 12;
const FLIP_TIMESTAMP: &str = "farmersdelight:skillet_flip_timestamp";
const FLIPPED: &str = "farmersdelight:skillet_flipped";
const FLIP_ACTION: &str = "farmersdelight:flip_skillet";
const ADD_SOUND: &str = "farmersdelight:block.skillet.add_food";
const SIZZLE: &str = "farmersdelight:block.skillet.sizzle";

struct Host {
    tags: Tags,
    resources: Resources,
    stacks: ItemStacks,
    displays: Displays,
    effects: Effects,
    fluids: FluidWorld,
    transactions: Transactions,
    equipment: Equipment,
    mobs: Mobs,
}

static HOST: OnceLock<Host> = OnceLock::new();
static STATES: OnceLock<[[[Option<u32>; 2]; 2]; 4]> = OnceLock::new();
type Active = HashMap<&'static str, HashSet<Pos>>;
static ACTIVE: LazyLock<Mutex<Active>> = LazyLock::new(Mutex::default);
static HAS_ACTIVE: AtomicBool = AtomicBool::new(false);
type DisplayIds = HashMap<(&'static str, Pos), i32>;
static DISPLAY_IDS: LazyLock<Mutex<DisplayIds>> = LazyLock::new(Mutex::default);

struct FlipRequest {
    pan: Stack,
    main_hand: bool,
    elapsed: i32,
    game_time: i64,
    received: Instant,
}

static FLIP_REQUESTS: LazyLock<Mutex<HashMap<[u8; 16], FlipRequest>>> =
    LazyLock::new(Mutex::default);

#[derive(Deserialize, Serialize)]
struct Skillet {
    #[serde(rename = "Inventory", default = "inventory")]
    inventory: Inventory,
    #[serde(rename = "CookTime", default)]
    progress: u32,
    #[serde(rename = "CookTimeTotal", default)]
    total: u32,
    #[serde(rename = "Skillet", default, skip_serializing_if = "Option::is_none")]
    item: Option<Stack>,
    #[serde(flatten)]
    fields: HashMap<String, Value>,
}

fn inventory() -> Inventory {
    Inventory {
        size: 1,
        items: Vec::new(),
    }
}

impl Skillet {
    fn read(nbt: &[u8]) -> Option<Self> {
        let skillet: Self = fastnbt::from_bytes(nbt).ok()?;
        (skillet.inventory.items.len() <= 1
            && skillet
                .inventory
                .items
                .iter()
                .all(|item| item.slot == 0 && item.stack.count > 0))
        .then_some(skillet)
    }

    fn ingredient(&self) -> Option<&Stack> {
        self.inventory.items.first().map(|item| &item.stack)
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    let transactions = player_transactions::require()?;
    transactions.require_item_use()?;
    interaction::require()?.require_extension(interaction::InteractionExtension::ItemUseStages)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerActivity)?;
    let equipment = equipment::require()?;
    equipment.require_living_hands()?;
    equipment.require_living_use_details()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    moddedmc_api::content::require()?.require_extension(WorldExtension::GameTime)?;
    player_actions::require()?;
    let effects = effects::require()?;
    effects.require_player_sound()?;
    block_physics::require()?;
    items::require_block_defaults()?;
    let _ = HOST.set(Host {
        tags: tags::require()?,
        resources: resources::require()?,
        stacks: stacks::require()?,
        displays: stacks::require_displays()?,
        effects,
        fluids: fluid_world::require()?,
        transactions,
        equipment,
        mobs,
    });
    Ok(())
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            registry,
            FLIP_ACTION,
            "key.farmersdelight.flip_skillet",
            "moddedmc:active_use_attack/farmersdelight:skillet",
            ACTION_PRESSED,
            flip_action,
        )?;
    let selectors = FACINGS.map(|facing| {
        [false, true].map(|tray| {
            [false, true].map(|wet| format!("facing={facing},support={tray},waterlogged={wet}"))
        })
    });
    let states: Vec<_> = selectors
        .iter()
        .enumerate()
        .flat_map(|(facing, supports)| {
            supports.iter().enumerate().flat_map(move |(tray, states)| {
                states
                    .iter()
                    .enumerate()
                    .map(move |(wet, properties)| State {
                        properties,
                        physical: if wet == 1 {
                            "minecraft:stone_slab[type=bottom,waterlogged=true]"
                        } else {
                            "minecraft:lantern[hanging=false,waterlogged=false]"
                        },
                        model: if tray == 1 {
                            "farmersdelight:block/skillet_tray"
                        } else {
                            "farmersdelight:block/skillet"
                        },
                        rotating_model: "",
                        x: 0,
                        y: facing as i16 * 90,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[ShapeBox {
                            min: [1, 0, 1],
                            max: [15, 4, 15],
                        }],
                    })
            })
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Skillet",
            entity: ID,
            item_model: "farmersdelight:item/skillet",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    block_physics::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, ID, 0.5, 6.0, false, "minecraft:lantern")?;
    let components = fastnbt::nbt!({
        "id": "minecraft:paper",
        "count": 1,
        "components": {
            "minecraft:max_stack_size": 1,
            "minecraft:max_damage": 250,
            "minecraft:enchantable": {"value": 14},
            "minecraft:repairable": {"items": "minecraft:iron_ingot"},
            "minecraft:attribute_modifiers": [
                {"type": "minecraft:attack_damage", "id": "minecraft:base_attack_damage", "amount": 7.0, "operation": "add_value", "slot": "mainhand"},
                {"type": "minecraft:attack_speed", "id": "minecraft:base_attack_speed", "amount": -3.1, "operation": "add_value", "slot": "mainhand"},
                {"type": "minecraft:attack_knockback", "id": "farmersdelight:base_attack_knockback", "amount": 1.0, "operation": "add_value", "slot": "mainhand"},
            ],
            "minecraft:weapon": {"item_damage_per_attack": 1},
            "minecraft:tool": {"can_destroy_blocks_in_creative": 0i8, "damage_per_block": 1, "rules": []},
        }
    });
    let bytes = fastnbt::to_bytes(&components).map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_block_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, ID, &bytes)
}

fn states() -> Option<&'static [[[Option<u32>; 2]; 2]; 4]> {
    let content = crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        FACINGS.map(|facing| {
            [false, true].map(|tray| {
                [false, true].map(|wet| {
                    content.state(&format!(
                        "{ID}[facing={facing},support={tray},waterlogged={wet}]"
                    ))
                })
            })
        })
    }))
}

fn variant(state: u32) -> Option<(usize, usize, usize)> {
    for (facing, support) in states()?.iter().enumerate() {
        for (tray, states) in support.iter().enumerate() {
            if let Some(wet) = states.iter().position(|&value| value == Some(state)) {
                return Some((facing, tray, wet));
            }
        }
    }
    None
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let facing = (((context.yaw / 90.0 + 0.5).floor() as i32) + 2).rem_euclid(4) as usize;
    let wet = HOST
        .get()?
        .fluids
        .inspect(context.world, context.position)
        .is_some_and(|fluid| fluid.source && fluid.fluid.as_deref() == Some("minecraft:water"));
    states()?[facing][crate::pot::tray(context.world, context.position)][usize::from(wet)]
}

pub(super) fn use_on_block(event: &UseOnBlock<'_>) -> Option<UseResult> {
    (event.item == ID && !event.sneaking).then_some(UseResult::Fail)
}

pub(super) fn dropped(context: &NativeBlockDrop<'_>) -> Option<NativeBlockLootResult> {
    variant(context.state)?;
    let dropped = Skillet::read(context.block_entity?)?.item?.bytes()?;
    Some(NativeBlockLootResult::Replace(dropped))
}

pub(super) fn placed(context: &BlockItemPlaced<'_>) -> Option<()> {
    variant(context.state)?;
    let mut placed = Stack::read(context.original)?;
    if placed.id != ID {
        return None;
    }
    placed.count = 1;
    let snapshot = context.world.entity_snapshot(context.position)?;
    let mut pot = Skillet::read(&snapshot.nbt)?;
    pot.item = Some(placed);
    context
        .world
        .compare_entity(context.position, &snapshot, &pot.bytes()?)
        .then_some(())
}

fn fire_aspect(host: &Host, item: &Stack) -> u32 {
    if !item.has_components() {
        return 0;
    }
    #[derive(Deserialize)]
    struct Enchantments {
        value: HashMap<String, u32>,
    }
    item.bytes()
        .and_then(|item| host.stacks.component(&item, "minecraft:enchantments"))
        .and_then(|bytes| fastnbt::from_bytes::<Enchantments>(&bytes).ok())
        .and_then(|enchants| enchants.value.get("minecraft:fire_aspect").copied())
        .unwrap_or_default()
}

fn cooking_time(campfire_ticks: u32, fire_aspect: u32) -> u32 {
    let seconds = (if campfire_ticks > 0 {
        campfire_ticks
    } else {
        600
    }) / TICKS_PER_SECOND;
    let reduction = (f64::from(0.2_f32) - f64::from(fire_aspect) * 0.05) as f32;
    let reduced = ((seconds as f32 * reduction) as u32).saturating_mul(TICKS_PER_SECOND);
    reduced
        .max(MINIMUM_COOKING_TIME)
        .min(campfire_ticks.max(MINIMUM_COOKING_TIME))
}

fn position(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.3,
        f64::from(pos.z) + 0.5,
    ]
}

/// Keep a dry empty pan active only while its saved cooking progress needs settling.
fn needs_tick(pan: Option<&Skillet>, wet: bool) -> bool {
    pan.is_some_and(|pan| pan.ingredient().is_some() || (!wet && pan.progress > 0))
}

fn empty_progress_after_tick(progress: u32, total: u32, wet: bool, heated: bool) -> u32 {
    if wet {
        progress
    } else if heated {
        0
    } else {
        progress.saturating_sub(2).min(total)
    }
}

fn track(dim: &'static str, pos: Pos, needs_tick: bool) {
    let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    if needs_tick {
        active.entry(dim).or_default().insert(pos);
        HAS_ACTIVE.store(true, Ordering::Release);
    } else {
        if let Some(positions) = active.get_mut(dim) {
            positions.remove(&pos);
        }
        HAS_ACTIVE.store(
            active.values().any(|positions| !positions.is_empty()),
            Ordering::Release,
        );
    }
}

fn update(world: World<'_>, pos: Pos, facing: usize, wet: bool, pan: Option<&Skillet>) {
    let Some((dim, host)) = world.dimension_id().zip(HOST.get()) else {
        return;
    };
    let ingredient = pan.and_then(Skillet::ingredient);
    track(dim, pos, needs_tick(pan, wet));
    let mut displays = DISPLAY_IDS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(old) = displays.remove(&(dim, pos)) {
        host.displays.remove(world, old);
    }
    let Some(bytes) = ingredient.and_then(Stack::bytes) else {
        return;
    };
    let (y, w) = (-(facing as f32) * std::f32::consts::FRAC_PI_4).sin_cos();
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let [x, y_pos, z] = position(pos);
    if let Some(id) = host.displays.spawn_item(
        world,
        &bytes,
        &ItemDisplay {
            position: [x, y_pos - 0.12, z],
            rotation: [w * half, y * half, -y * half, w * half],
            scale: 0.6,
            context: 8,
            interpolation: 0,
        },
    ) {
        displays.insert((dim, pos), id);
    }
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        let current = variant(event.state);
        let pos = event.position;
        if matches!(
            event.reason,
            STATE_CHANGED | MOVED_STATE_CHANGED | LOADED | UNLOADED
        ) && (current.is_some() || variant(event.previous).is_some())
        {
            if let Some((facing, _, wet)) = current
                && event.reason != UNLOADED
            {
                let pan = world.entity(pos).and_then(|nbt| Skillet::read(&nbt));
                update(world, pos, facing, wet != 0, pan.as_ref());
            } else {
                update(world, pos, 0, false, None);
            }
        }
        if event.reason == NEIGHBOR_CHANGED
            && let Some((facing, _, wet)) = current
            && let Some(host) = HOST.get()
        {
            if wet == 1 {
                host.fluids
                    .schedule_default_tick(world, pos, "minecraft:water");
            }
            if let Some(next) =
                states().and_then(|states| states[facing][crate::pot::tray(world, pos)][wet])
                && next != event.state
            {
                world.compare_state(pos, event.state, next);
            }
        }
    }
    if !HAS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let Some(dim) = world.dimension_id() else {
        return;
    };
    let positions: Vec<_> = ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(dim)
        .into_iter()
        .flatten()
        .copied()
        .collect();
    for pos in positions {
        cook(world, pos);
    }
}

fn cook(world: World<'_>, pos: Pos) -> Option<()> {
    let host = HOST.get()?;
    let snapshot = world.entity_snapshot(pos)?;
    let (facing, _, wet) = variant(snapshot.state)?;
    let mut skillet = Skillet::read(&snapshot.nbt)?;
    let previous = skillet.progress;
    let ticks = crate::pot::heat_ticks(world, pos);
    let mut dropped = None;
    if skillet.ingredient().is_none() {
        skillet.progress = empty_progress_after_tick(previous, skillet.total, wet != 0, ticks > 0);
    } else if wet == 1 {
        dropped = skillet
            .inventory
            .items
            .pop()
            .map(|item| (item.stack, [0.0, 0.125, 0.0]));
    } else if ticks > 0 {
        skillet.progress = skillet.progress.saturating_add(ticks);
        if skillet.progress >= skillet.total
            && let Some(ingredient) = skillet.ingredient()
            && let Some(recipe) = campfire_recipe(host.resources, host.tags, &ingredient.id)
            && let Some(result) = Stack::result(&recipe.result)
        {
            let [dx, dz] = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]][facing];
            dropped = Some((result, [dx * 0.08, 0.25, dz * 0.08]));
            let stack = &mut skillet.inventory.items.first_mut()?.stack;
            stack.count -= 1;
            if stack.count == 0 {
                skillet.inventory.items.clear();
            }
            skillet.progress = 0;
        }
    } else {
        skillet.progress = skillet.progress.saturating_sub(2).min(skillet.total);
    }
    if (dropped.is_some() || skillet.progress != previous)
        && !world.compare_entity(pos, &snapshot, &skillet.bytes()?)
    {
        return None;
    }
    if let Some((stack, speed)) = dropped {
        host.stacks
            .spawn(world, position(pos), speed, &stack.bytes()?);
        if skillet.ingredient().is_none() {
            update(world, pos, facing, wet != 0, Some(&skillet));
        }
    } else if !needs_tick(Some(&skillet), wet != 0)
        && let Some(dim) = world.dimension_id()
    {
        // Only bookkeeping changes here. A residual timer does not recreate the display.
        track(dim, pos, false);
    }
    if ticks > 0 && wet == 0 && skillet.ingredient().is_some() {
        let random = &mut rand::rng();
        if random.random::<f32>() < 0.2 {
            crate::cooking::steam(host.effects, world, pos, 0.1, random);
        }
        let fire = skillet
            .item
            .as_ref()
            .map_or(0, |item| fire_aspect(host, item));
        if fire > 0 && random.random::<f32>() < fire as f32 * 0.05 {
            host.effects.particles(
                world,
                "minecraft:enchanted_hit",
                crate::cooking::particle_position(pos, 0.1, 0.2, random),
                [
                    random.random_range(-0.5..0.5),
                    random.random_range(0.2..0.7),
                    random.random_range(-0.5..0.5),
                ],
                1.0,
                0,
            );
        }
        if random.random_range(0..10) == 0 {
            host.effects.play_sound(
                world,
                position(pos),
                SIZZLE,
                effects::SOUND_BLOCKS,
                0.4,
                random.random_range(0.9..1.1),
            );
        }
    }
    Some(())
}

pub(super) fn use_block(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    let (facing, _, wet) = variant(event.state)?;
    Some(interact(event, facing, wet).unwrap_or(BlockUseResult::Pass))
}

fn commit_hand(
    event: &UseBlock<'_>,
    before: &[u8],
    after: &[u8],
    block: &EntitySnapshot,
    pan: &Skillet,
) -> Option<bool> {
    let bytes = pan.bytes()?;
    if event.creative {
        return Some(event.world.compare_entity(event.position, block, &bytes));
    }
    if event.with_item {
        return Some(event.compare_hand_block(before, after, block, &bytes));
    }
    let player = event.player?;
    let slot = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    Some(HOST.get()?.transactions.compare(
        event.world,
        player,
        &[SlotEdit {
            slot,
            expected: before,
            replacement: after,
        }],
        Some(BlockEntityEdit {
            position: event.position,
            expected: block,
            replacement: &bytes,
        }),
    ))
}

fn interact(event: &UseBlock<'_>, facing: usize, wet: usize) -> Option<BlockUseResult> {
    let host = HOST.get()?;
    let snapshot = event.world.entity_snapshot(event.position)?;
    let mut pan = Skillet::read(&snapshot.nbt)?;
    let bytes = event.stack.read().unwrap_or_default();
    let Some(held) = Stack::read(&bytes) else {
        if event.with_item {
            return Some(BlockUseResult::TryEmptyHand);
        }
        if let Some(stored) = pan.inventory.items.pop() {
            if !commit_hand(event, &[], &stored.stack.bytes()?, &snapshot, &pan)? {
                return Some(BlockUseResult::Fail);
            }
            update(event.world, event.position, facing, wet != 0, Some(&pan));
        }
        return Some(BlockUseResult::Success);
    };
    let recipe = campfire_recipe(host.resources, host.tags, &held.id);
    if pan.ingredient().is_some() || recipe.is_none() {
        event.action_bar("The skillet needs an empty pan and an ingredient it can cook.");
        return None;
    }
    if wet == 1 {
        event.action_bar("The skillet cannot cook underwater.");
        return None;
    }
    let count = held.count.min(host.stacks.info(&bytes)?.max_count).min(64);
    let leftover = if count == held.count {
        Vec::new()
    } else {
        held.clone().with_count(held.count - count).bytes()?
    };
    set_ingredient(host, &mut pan, held.with_count(count), recipe?.cook_time);
    if !commit_hand(event, &bytes, &leftover, &snapshot, &pan)? {
        return Some(BlockUseResult::Fail);
    }
    show_ingredient(host, event.world, event.position, facing, &pan);
    host.effects.play_sound(
        event.world,
        position(event.position),
        "minecraft:block.lantern.place",
        effects::SOUND_BLOCKS,
        0.7,
        1.0,
    );
    Some(BlockUseResult::Success)
}

fn set_ingredient(host: &Host, pan: &mut Skillet, stack: Stack, campfire_time: u32) {
    pan.inventory.items.push(SavedItem { slot: 0, stack });
    pan.total = cooking_time(
        campfire_time,
        pan.item.as_ref().map_or(0, |item| fire_aspect(host, item)),
    );
    pan.progress = 0;
}

fn show_ingredient(host: &Host, world: World<'_>, pos: Pos, facing: usize, pan: &Skillet) {
    // Both callers already rejected waterlogged placement.
    update(world, pos, facing, false, Some(pan));
    if crate::pot::heated(world, pos) {
        host.effects.play_sound(
            world,
            position(pos),
            ADD_SOUND,
            effects::SOUND_BLOCKS,
            0.8,
            1.0,
        );
    }
}

pub(super) fn offer_food(
    world: World<'_>,
    pos: Pos,
    state: u32,
    bytes: &[u8],
    simulate: bool,
) -> Option<u32> {
    let (facing, _, wet) = variant(state)?;
    if wet != 0 {
        return None;
    }
    let host = HOST.get()?;
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != state {
        return None;
    }
    let mut pan = Skillet::read(&snapshot.nbt)?;
    if pan.ingredient().is_some() {
        return None;
    }
    let stack = Stack::read(bytes)?;
    let recipe = campfire_recipe(host.resources, host.tags, &stack.id)?;
    let count = stack.count.min(host.stacks.info(bytes)?.max_count).min(64);
    if count == 0 {
        return None;
    }
    if !simulate {
        set_ingredient(host, &mut pan, stack.with_count(count), recipe.cook_time);
        world
            .compare_entity(pos, &snapshot, &pan.bytes()?)
            .then_some(())?;
        show_ingredient(host, world, pos, facing, &pan);
    }
    Some(count)
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    if variant(event.previous).is_none()
        || variant(event.state).is_some()
        || matches!(event.reason, MOVED_STATE_CHANGED | UNLOADED)
    {
        return;
    }
    if let Some((host, bytes)) = HOST.get().zip(
        world
            .block_entity(event.position)
            .and_then(|nbt| Skillet::read(&nbt))
            .and_then(|pan| pan.ingredient()?.bytes()),
    ) {
        host.stacks
            .spawn(world, position(event.position), [0.0, 0.1, 0.0], &bytes);
    }
}

fn flip_action(world: World<'_>, player: Entity<'_>, id: &str, phase: u8) {
    if id != FLIP_ACTION || phase != ACTION_PRESSED || player.as_player().is_none() {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let Some(use_state) = host.equipment.living_use_details(player) else {
        return;
    };
    let main_hand = match use_state.state & !4 {
        1 => true,
        2 => false,
        _ => return,
    };
    let Some(pan) = host
        .equipment
        .living_held_stack(player, main_hand)
        .and_then(|bytes| Stack::read(&bytes))
    else {
        return;
    };
    if use_state.remaining <= 0
        || pan.id != ID
        || pan.custom_field(RAW).is_none()
        || pan.custom_field(FLIP_TIMESTAMP).is_some()
    {
        return;
    }
    let (Some(uuid), Some(game_time)) = (host.mobs.uuid(player), world.game_time()) else {
        return;
    };
    let received = Instant::now();
    let mut requests = FLIP_REQUESTS.lock().unwrap_or_else(PoisonError::into_inner);
    requests
        .retain(|_, request| received.duration_since(request.received) < Duration::from_secs(2));
    if requests.len() < 1024 {
        requests.entry(uuid).or_insert(FlipRequest {
            pan,
            main_hand,
            elapsed: use_state.elapsed,
            game_time,
            received,
        });
    }
}

fn held_sound(host: &Host, player: Entity<'_>, sound: &str, pitch: f32) -> Option<()> {
    let pos = player.as_player()?.position();
    host.effects.play_player_sound(
        player,
        [pos.x, pos.y, pos.z],
        sound,
        effects::SOUND_PLAYERS,
        0.4,
        pitch,
    );
    Some(())
}

fn tick_held(
    host: &Host,
    player: Entity<'_>,
    event: &mut ItemUse<'_, ItemUseStagePhase>,
    elapsed: u16,
) -> Option<()> {
    let now = event.world.game_time()?;
    let mut pan = Stack::read(&event.stack.read()?)?;
    let uuid = host.mobs.uuid(player)?;
    let request = FLIP_REQUESTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&uuid);
    if pan.custom_field(RAW).is_none() {
        return Some(());
    }
    if pan.custom_field(FLIP_TIMESTAMP).is_none()
        && let Some(request) = request
        && request.main_hand == event.main_hand
        && request.pan == pan
        && (0..=3).contains(&(i32::from(elapsed) - request.elapsed))
        && (0..=3).contains(&now.saturating_sub(request.game_time))
        && request.received.elapsed() < Duration::from_secs(2)
    {
        pan.custom_fields_mut()?
            .insert(FLIP_TIMESTAMP.into(), Value::Long(request.game_time));
        event.stack.write(&pan.bytes()?);
    }
    let mut random = rand::rng();
    let pitch = random.random_range(0.9..1.1);
    if let Some(Value::Long(timestamp)) = pan.custom_field(FLIP_TIMESTAMP) {
        let age = now.saturating_sub(*timestamp);
        if age > FLIP_TIME {
            let flipped = matches!(pan.custom_field(FLIPPED), Some(Value::Byte(1)));
            pan.clear_custom_fields(&[FLIP_TIMESTAMP])?;
            pan.custom_fields_mut()?
                .insert(FLIPPED.into(), Value::Byte(i8::from(!flipped)));
            event.stack.write(&pan.bytes()?);
        } else if age == FLIP_TIME - 8 {
            held_sound(host, player, ADD_SOUND, pitch)?;
        } else if (age < FLIP_TIME - 8 && random.random_range(0..50) == 0) || age > FLIP_TIME - 3 {
            held_sound(host, player, SIZZLE, pitch)?;
        }
    } else if random.random_range(0..50) == 0 {
        held_sound(host, player, SIZZLE, pitch)?;
    }
    Some(())
}

fn held_presentation(started_at: i64, ticks: i32) -> Value {
    Value::Compound(HashMap::from([
        ("version".into(), Value::Int(1)),
        (
            "body_model".into(),
            Value::String("farmersdelight:moddedmc/parts/skillet_cooking".into()),
        ),
        ("ingredient_key".into(), Value::String(RAW.into())),
        (
            "flip_timestamp_key".into(),
            Value::String(FLIP_TIMESTAMP.into()),
        ),
        ("flipped_key".into(), Value::String(FLIPPED.into())),
        ("started_at".into(), Value::Long(started_at)),
        ("duration".into(), Value::Int(ticks)),
        ("flip_ticks".into(), Value::Int(FLIP_TIME as i32)),
        ("ingredient_y".into(), Value::Float(1.0 / 16.0)),
        ("ingredient_scale".into(), Value::Float(0.5)),
        ("ingredient_rotation".into(), Value::Float(90.0)),
        ("flip_degrees".into(), Value::Float(180.0)),
        ("hop_height".into(), Value::Float(0.4)),
        ("body_pitch".into(), Value::Float(-15.0)),
        ("body_pivot_z".into(), Value::Float(1.0)),
        ("body_depth".into(), Value::Float(-0.2)),
        ("arm_pitch".into(), Value::Float(-20.0)),
        ("arm_amplitude".into(), Value::Float(-15.0)),
        ("bar_color".into(), Value::Int(0xff8b4f)),
    ]))
}

pub(super) fn item_use(
    event: &mut ItemUse<'_, ItemUseStagePhase>,
    elapsed: u16,
) -> Option<ItemUseResult> {
    if event.item != ID {
        return None;
    }
    let host = HOST.get()?;
    let player = event.player?;
    if event.phase == ItemUseStagePhase::Tick {
        tick_held(host, player, event, elapsed);
        return Some(ItemUseResult::Handled);
    }
    if let Some(uuid) = host.mobs.uuid(player) {
        FLIP_REQUESTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&uuid);
    }
    let player_pos = player.as_player()?.position();
    let at = Pos {
        x: player_pos.x.floor() as i32,
        y: player_pos.y.floor() as i32,
        z: player_pos.z.floor() as i32,
    };
    let original = event.stack.read()?;
    let mut pan = Stack::read(&original)?;
    let hand_slot = if event.main_hand {
        player.player_selected_slot()?
    } else {
        40
    };
    let other_slot = if event.main_hand {
        40
    } else {
        player.player_selected_slot()?
    };
    match event.phase {
        ItemUseStagePhase::Start => {
            if !player.player_activity()?.burning && !crate::pot::heat_near(event.world, at) {
                return Some(ItemUseResult::Pass);
            }
            if let Some(Value::Int(ticks)) = pan.custom_field(COOKING_TIME) {
                let ticks = u16::try_from(*ticks).ok()?;
                let started_at = event.world.game_time()?;
                pan.custom_fields_mut()?.insert(
                    HELD_PRESENTATION.into(),
                    held_presentation(started_at, i32::from(ticks)),
                );
                if event.stack.write(&pan.bytes()?) {
                    return Some(ItemUseResult::Start(ticks));
                }
                return Some(ItemUseResult::Handled);
            }
            let other = event.other_hand.read()?;
            let held = Stack::read(&other)?;
            let Some(recipe) = campfire_recipe(host.resources, host.tags, &held.id) else {
                event.action_bar("Hold a cookable ingredient in your other hand.");
                return Some(ItemUseResult::Handled);
            };
            let eyes = player_pos.y + player.eye_height()?;
            if event
                .world
                .fluid_id(Pos {
                    y: eyes.floor() as i32,
                    ..at
                })
                .as_deref()
                == Some("minecraft:water")
            {
                event.action_bar("The skillet cannot cook underwater.");
                return Some(ItemUseResult::Handled);
            }
            let ticks = cooking_time(recipe.cook_time, fire_aspect(host, &pan));
            let started_at = event.world.game_time()?;
            let fields = pan.custom_fields_mut()?;
            fields.insert(COOKING_TIME.into(), Value::Int(i32::try_from(ticks).ok()?));
            fields.insert(
                RAW.into(),
                fastnbt::to_value(held.clone().with_count(1)).ok()?,
            );
            fields.insert(
                HELD_PRESENTATION.into(),
                held_presentation(started_at, i32::try_from(ticks).ok()?),
            );
            let pan = pan.bytes()?;
            let leftover = if held.count == 1 {
                Vec::new()
            } else {
                let count = held.count - 1;
                held.with_count(count).bytes()?
            };
            let edits = [
                SlotEdit {
                    slot: hand_slot,
                    expected: &original,
                    replacement: &pan,
                },
                SlotEdit {
                    slot: other_slot,
                    expected: &other,
                    replacement: &leftover,
                },
            ];
            if host
                .transactions
                .compare_item_use(event.world, player, &edits)
            {
                return Some(ItemUseResult::Start(u16::try_from(ticks).ok()?));
            }
        }
        ItemUseStagePhase::Finish | ItemUseStagePhase::Release => {
            let raw = fastnbt::from_value::<Stack>(pan.custom_field(RAW)?).ok()?;
            let result = (event.phase == ItemUseStagePhase::Finish)
                .then(|| campfire_recipe(host.resources, host.tags, &raw.id))
                .flatten()
                .and_then(|recipe| Stack::result(&recipe.result));
            let cooked = result.is_some();
            let credited = result.unwrap_or(raw);
            pan.clear_custom_fields(&[
                COOKING_TIME,
                RAW,
                FLIP_TIMESTAMP,
                FLIPPED,
                HELD_PRESENTATION,
            ])?;
            let updated = pan.bytes()?;
            let stack = credited.bytes()?;
            let limit = host.stacks.info(&stack)?.max_count;
            let mut edits = vec![SlotEdit {
                slot: hand_slot,
                expected: &original,
                replacement: &updated,
            }];
            let destination = crate::pot::serving_slot(player, hand_slot, &credited, limit);
            if let Some((slot, previous, replacement)) = &destination {
                edits.push(SlotEdit {
                    slot: *slot,
                    expected: previous,
                    replacement,
                });
            }
            if host
                .transactions
                .compare_item_use(event.world, player, &edits)
            {
                if destination.is_none() {
                    host.stacks.spawn(
                        event.world,
                        [player_pos.x, player_pos.y + 0.5, player_pos.z],
                        [0.0, 0.1, 0.0],
                        &stack,
                    );
                }
                if cooked {
                    crate::advancements::fire(Some(player), crate::advancements::SKILLET);
                }
            }
        }
        ItemUseStagePhase::Tick => unreachable!("handled above"),
    }
    Some(ItemUseResult::Handled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pan(progress: u32, ingredient: bool) -> Skillet {
        let mut inventory = inventory();
        if ingredient {
            inventory.items.push(SavedItem {
                slot: 0,
                stack: Stack::plain("minecraft:beef"),
            });
        }
        Skillet {
            inventory,
            progress,
            total: 120,
            item: None,
            fields: HashMap::new(),
        }
    }

    #[test]
    fn empty_skillet_progress_resets_when_heated_and_cools_when_cold() {
        assert_eq!(empty_progress_after_tick(31, 120, false, true), 0);
        assert_eq!(empty_progress_after_tick(31, 120, false, false), 29);
        assert_eq!(empty_progress_after_tick(1, 120, false, false), 0);
        assert_eq!(empty_progress_after_tick(0, 120, false, false), 0);
        assert_eq!(empty_progress_after_tick(0, 120, false, true), 0);
        assert_eq!(empty_progress_after_tick(160, 120, false, false), 120);
    }

    #[test]
    fn waterlogged_empty_progress_stays_frozen_until_dry() {
        assert_eq!(empty_progress_after_tick(31, 120, true, true), 31);
        assert_eq!(empty_progress_after_tick(31, 120, true, false), 31);
        let mut skillet = pan(31, false);
        assert!(!needs_tick(Some(&skillet), true));
        assert!(needs_tick(Some(&skillet), false));
        skillet.progress = empty_progress_after_tick(skillet.progress, skillet.total, false, true);
        assert!(!needs_tick(Some(&skillet), false));
    }

    #[test]
    fn only_ingredients_and_dry_residual_timers_need_ticks_after_loading() {
        assert!(!needs_tick(None, false));
        assert!(!needs_tick(None, true));
        let empty = pan(0, false);
        assert!(!needs_tick(Some(&empty), false));
        assert!(!needs_tick(Some(&empty), true));
        let occupied = pan(0, true);
        assert!(needs_tick(Some(&occupied), false));
        assert!(needs_tick(Some(&occupied), true));

        let loaded = Skillet::read(&pan(7, false).bytes().unwrap()).unwrap();
        assert!(loaded.ingredient().is_none());
        assert_eq!((loaded.progress, loaded.total), (7, 120));
        assert!(needs_tick(Some(&loaded), false));
        assert!(!needs_tick(Some(&loaded), true));
    }
}
