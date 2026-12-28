//! Create 6.0.10 blaze burner placement, capture, and fuel.

use rustc_hash::FxHashMap;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, block_light,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox,
        State, World,
    },
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    items::Item,
    mobs,
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, ITEMS, RESOURCES, STACKS, TAGS, manual_machine_pickup,
    nearest_looking_direction,
};

pub(crate) const ID: &str = "create:blaze_burner";
const LIT: &str = "create:lit_blaze_burner";
pub const EMPTY: &str = "create:empty_blaze_burner";
const CREATIVE_FUEL: &str = "create:creative_blaze_cake";
const MAX_HEAT_CAPACITY: u32 = 10_000;
const INSERTION_THRESHOLD: u32 = 500;
const FADING_TICKS: u32 = MAX_HEAT_CAPACITY / 80;
const FACINGS: [u8; 4] = [3, 4, 2, 5];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u8)]
pub enum Heat {
    None,
    Smouldering,
    Fading,
    Kindled,
    Seething,
}

impl Heat {
    const VALUES: [Self; 5] = [
        Self::Smouldering,
        Self::None,
        Self::Fading,
        Self::Kindled,
        Self::Seething,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Smouldering => "smouldering",
            Self::Fading => "fading",
            Self::Kindled => "kindled",
            Self::Seething => "seething",
        }
    }

    const fn model(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Smouldering => "create:block/blaze_burner/blaze/idle",
            Self::Fading | Self::Kindled => "create:block/blaze_burner/blaze/active",
            Self::Seething => "create:block/blaze_burner/blaze/super_active",
        }
    }

    const fn cycle(self) -> Self {
        match self {
            Self::None | Self::Seething => Self::Smouldering,
            Self::Smouldering | Self::Fading => Self::Kindled,
            Self::Kindled => Self::Seething,
        }
    }
}

fn properties(heat: Heat, facing: u8) -> String {
    format!(
        "blaze={},facing={}",
        heat.name(),
        DIRECTIONS[usize::from(facing)]
    )
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let props = Heat::VALUES.map(|heat| FACINGS.map(|facing| properties(heat, facing)));
    let states: [State<'_>; 20] = std::array::from_fn(|index| {
        let row = index / FACINGS.len();
        let facing = FACINGS[index % FACINGS.len()];
        State {
            properties: &props[row][index % FACINGS.len()],
            physical: "minecraft:copper_block",
            model: "create:block/blaze_burner/block",
            rotating_model: Heat::VALUES[row].model(),
            x: 0,
            y: 0,
            orientation: crate::motor_orientation(facing),
            shape: &[ShapeBox {
                min: [1, 0, 1],
                max: [15, 14, 15],
            }],
        }
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Blaze Burner",
            entity: ID,
            item_model: "minecraft:item/blaze_spawn_egg",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, display_name, model) in [
        (EMPTY, "Empty Blaze Burner", "minecraft:item/cauldron"),
        (
            "create:blaze_cake_base",
            "Blaze Cake Base",
            "create:item/blaze_cake_base",
        ),
        ("create:blaze_cake", "Blaze Cake", "create:item/blaze_cake"),
        (
            CREATIVE_FUEL,
            "Creative Blaze Cake",
            "create:item/creative_blaze_cake",
        ),
    ] {
        crate::decor::add_plain_item(
            items,
            registry,
            &Item {
                id,
                display_name,
                carrier: "minecraft:paper",
                model,
            },
        )?;
    }
    register_lit(content, registry)
}

const FLAMES: [(&str, u8, &str); 2] = [
    (
        "flame_type=regular",
        12,
        "create:block/moddedmc/lit_burner_regular",
    ),
    (
        "flame_type=soul",
        9,
        "create:block/moddedmc/lit_burner_soul",
    ),
];

fn register_lit(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let states = FLAMES.map(|(properties, _, model)| State {
        properties,
        physical: "minecraft:glass",
        model,
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape: &[ShapeBox {
            min: [1, 0, 1],
            max: [15, 14, 15],
        }],
    });
    content.add_block(
        registry,
        &Block {
            id: LIT,
            display_name: "Lit Blaze Burner",
            entity: "",
            item_model: "",
            states: &states,
        },
        None,
    )?;
    content.set_block_itemless(registry, LIT, Some(EMPTY))?;
    content.set_block_entityless(registry, LIT)?;
    content.set_block_material(
        registry,
        LIT,
        &content::BlockMaterial {
            template: "minecraft:gold_block",
            hardness: None,
            map_color: Some("color_gray"),
        },
    )?;
    let light = block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (index, (properties, emission, _)) in FLAMES.into_iter().enumerate() {
        let selector = format!("{LIT}[{properties}]");
        content.set_comparator_output(registry, &selector, (index + 1) as u8)?;
        light.set_emission(registry, &selector, emission)?;
    }
    Ok(())
}

fn lit_state(soul: bool) -> Option<u32> {
    CONTENT
        .get()?
        .state(&format!("{LIT}[{}]", FLAMES[usize::from(soul)].0))
}

/// The empty cage lights with flint and steel; a lit cage extinguishes with
/// a shovel or changes from regular to soul fire using a soul-fire base.
pub fn use_lit(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let regular = lit_state(false)?;
    let soul = lit_state(true)?;
    let empty = states()?
        .get(&context.state)
        .is_some_and(|(heat, _)| *heat == Heat::None);
    if !empty && context.state != regular && context.state != soul {
        return None;
    }
    let bytes = context.stack.read()?;
    let item: Value = fastnbt::from_bytes(&bytes).ok()?;
    let id = crate::processing_recipes::item_id(&item)?;
    let tags = TAGS.get()?;
    let (next, wear, sound, volume, pitch) = if empty && id == "minecraft:flint_and_steel" {
        (
            regular,
            true,
            "minecraft:item.flintandsteel.use",
            1.0,
            lit_use_pitch(),
        )
    } else if !empty && tags.contains("item", "minecraft:shovels", id) {
        (
            CONTENT
                .get()?
                .state(&format!("{ID}[blaze=none,facing=north]"))?,
            true,
            "minecraft:block.fire.extinguish",
            0.5,
            2.0,
        )
    } else if context.state == regular
        && tags.contains("item", "minecraft:soul_fire_base_blocks", id)
    {
        (
            soul,
            false,
            "minecraft:block.soul_sand.place",
            1.0,
            lit_use_pitch(),
        )
    } else {
        return None;
    };
    let worn = wear && !context.creative;
    if worn {
        let Some(after) = STACKS.get()?.damage(&bytes, 1) else {
            return Some(BlockUseResult::Fail);
        };
        if !context.stack.write(&after) {
            return Some(BlockUseResult::Fail);
        }
    }
    if !context.world.compare_transition(
        BlockUpdate {
            position: context.position,
            state: next,
            flags: content::UPDATE_ALL,
        },
        context.state,
        None,
    ) {
        if worn {
            context.stack.write(&bytes);
        }
        return Some(BlockUseResult::Fail);
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            context.world,
            center(context.position),
            sound,
            moddedmc_api::effects::SOUND_BLOCKS,
            volume,
            pitch,
        );
    }
    Some(BlockUseResult::Success)
}

/// Released ignition and soul conversion use nextFloat() * 0.4 + 0.8.
fn lit_use_pitch() -> f32 {
    0.8 + 0.4 * (crate::belt_inventory::next_int(1 << 24) as f32 / (1 << 24) as f32)
}

type States = HashMap<u32, (Heat, u8)>;
static STATES: std::sync::OnceLock<States> = std::sync::OnceLock::new();

fn states() -> Option<&'static States> {
    let content = CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        Heat::VALUES
            .into_iter()
            .flat_map(|heat| {
                FACINGS.into_iter().filter_map(move |facing| {
                    content
                        .state(&format!("{ID}[{}]", properties(heat, facing)))
                        .map(|state| (state, (heat, facing)))
                })
            })
            .collect()
    }))
}

pub fn placed(args: &Placement<'_>) -> Option<u32> {
    states()?.get(&args.state)?;
    let facing = nearest_looking_direction(args.yaw, 0.0) ^ 1;
    CONTENT
        .get()?
        .state(&format!("{ID}[{}]", properties(Heat::Smouldering, facing)))
}

pub(crate) fn heat_for_state(state: u32) -> Option<Heat> {
    states()
        .and_then(|states| states.get(&state))
        .map(|entry| entry.0)
        .or_else(|| {
            use moddedmc_api::services::create_heat::Heat as Shared;
            Some(match crate::addon_heat::declared_heat(state)? {
                Shared::None => Heat::None,
                Shared::Smouldering => Heat::Smouldering,
                Shared::Fading => Heat::Fading,
                Shared::Kindled => Heat::Kindled,
                Shared::Seething => Heat::Seething,
                Shared::Cooled | Shared::Frozen => Heat::None,
            })
        })
}

pub fn is_burner(state: u32) -> bool {
    states().is_some_and(|states| states.contains_key(&state))
}

/// The native burner's head follows the block's facing, with a smaller idle model.
pub(crate) fn hat_pose(state: u32) -> Option<(u8, bool)> {
    let &(heat, facing) = states()?.get(&state)?;
    (heat != Heat::None).then_some((facing, heat == Heat::Smouldering))
}

#[derive(Clone, Copy, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Burner {
    #[serde(default, rename = "fuelLevel")]
    fuel: u8,
    #[serde(default, rename = "burnTimeRemaining")]
    remaining: u32,
    #[serde(default, rename = "isCreative")]
    creative: bool,
}

/// The release movement behaviour never ticks fuel server-side. Carry the
/// original burner fields unchanged until the stationary block is restored.
pub(crate) fn capture_mounted(world: World<'_>, pos: Pos) -> Option<HashMap<String, Value>> {
    let bytes = world.entity(pos)?;
    let _: Burner = fastnbt::from_bytes(&bytes).ok()?;
    let mut data: HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
    for coordinate in ["x", "y", "z"] {
        data.remove(coordinate);
    }
    Some(data)
}

const NORMAL: u8 = 1;
const SPECIAL: u8 = 2;

impl Burner {
    fn load(world: World<'_>, pos: Pos) -> Self {
        world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default()
    }

    fn heat(self) -> Heat {
        match self.fuel {
            SPECIAL => Heat::Seething,
            NORMAL if self.remaining >= FADING_TICKS => Heat::Kindled,
            NORMAL => Heat::Fading,
            _ => Heat::Smouldering,
        }
    }

    fn save(self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|bytes| world.set_entity(pos, &bytes))
    }

    fn with_fuel(self, kind: u8, mut duration: u32, force_overflow: bool) -> Option<Self> {
        if self.creative || kind < self.fuel {
            return None;
        }
        if kind == self.fuel {
            if self.remaining <= INSERTION_THRESHOLD {
                duration = duration.saturating_add(self.remaining);
            } else if force_overflow && kind == NORMAL {
                duration = self
                    .remaining
                    .saturating_add(duration)
                    .min(MAX_HEAT_CAPACITY.max(self.remaining));
            } else {
                return None;
            }
        }
        Some(Self {
            fuel: kind,
            remaining: duration,
            creative: false,
        })
    }

    fn paid_fuel_image(self, before: &EntitySnapshot, pos: Pos, next: Self) -> Option<Vec<u8>> {
        if self == next || fastnbt::from_bytes::<Self>(&before.nbt).ok()? != self {
            return None;
        }
        let mut fields = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt).ok()?;
        if fields.get("id") != Some(&Value::String(ID.to_owned()))
            || ["x", "y", "z"]
                .into_iter()
                .zip([pos.x, pos.y, pos.z])
                .any(|(key, coordinate)| fields.get(key) != Some(&Value::Int(coordinate)))
        {
            return None;
        }
        // Keep the complete current saved block entity, changing only the
        // same three fuel fields the native burner already serializes.
        let encoded = fastnbt::to_bytes(&next).ok()?;
        let updated = fastnbt::from_bytes::<HashMap<String, Value>>(&encoded).ok()?;
        for (key, value) in updated {
            fields.insert(key, value);
        }
        fastnbt::to_bytes(&fields).ok()
    }

    fn consume_tick(mut self) -> Self {
        self.remaining = self.remaining.saturating_sub(1);
        if self.remaining == 0 {
            if self.fuel == SPECIAL {
                self.fuel = NORMAL;
                self.remaining = MAX_HEAT_CAPACITY / 2;
            } else {
                self.fuel = 0;
            }
        }
        self
    }
}

fn set_heat(world: World<'_>, position: Pos, facing: u8, heat: Heat) {
    if let Some(state) = CONTENT
        .get()
        .and_then(|content| content.state(&format!("{ID}[{}]", properties(heat, facing))))
    {
        world.write(&[BlockUpdate {
            position,
            state,
            flags: content::UPDATE_ALL,
        }]);
    }
}

pub fn event(world: World<'_>, burners: &mut FxHashMap<Pos, Burner>, event: &ContentEvent) {
    let Some(states) = states() else { return };
    if event.reason != content::UNLOADED
        && states
            .get(&event.state)
            .is_some_and(|(heat, _)| *heat != Heat::None)
    {
        burners
            .entry(event.position)
            .or_insert_with(|| Burner::load(world, event.position));
    } else if states.contains_key(&event.previous) {
        burners.remove(&event.position);
    }
}

pub fn tick(world: World<'_>, burners: &mut FxHashMap<Pos, Burner>) {
    let Some(states) = states() else { return };
    for (&pos, burner) in burners {
        if burner.creative || burner.fuel == 0 {
            continue;
        }
        let mut state = [content::UNLOADED_STATE];
        world.read(&[pos], &mut state);
        let Some(&(current, facing)) = states.get(&state[0]) else {
            continue;
        };
        let next = burner.consume_tick();
        if next.save(world, pos) {
            *burner = next;
            let heat = next.heat();
            if heat != current {
                set_heat(world, pos, facing, heat);
            }
        }
    }
}

#[derive(Deserialize)]
struct FuelMap {
    values: HashMap<String, FuelDuration>,
}

#[derive(Deserialize)]
struct FuelDuration {
    burn_time: u32,
}

type Fuels = HashMap<String, (u8, u32)>;
static FUEL_MAP: Mutex<Option<(u64, Fuels)>> = Mutex::new(None);

fn mapped_fuel(id: &str) -> Option<(u8, u32)> {
    let resources = RESOURCES.get()?;
    let generation = resources.generation();
    let mut cached = FUEL_MAP.lock().unwrap_or_else(PoisonError::into_inner);
    if cached
        .as_ref()
        .is_none_or(|(previous, _)| *previous != generation)
    {
        let mut fuels = HashMap::default();
        for (file, fuel) in [("regular", NORMAL), ("superheated", SPECIAL)] {
            if let Some(data) = resources.read(&format!(
                "create:data_maps/item/{file}_blaze_burner_fuels.json"
            )) && let Ok(map) = serde_json::from_slice::<FuelMap>(&data)
            {
                fuels.extend(
                    map.values
                        .into_iter()
                        .filter(|(_, duration)| duration.burn_time > 0)
                        .map(|(id, duration)| (id, (fuel, duration.burn_time))),
                );
            }
        }
        *cached = Some((generation, fuels));
    }
    cached.as_ref()?.1.get(id).copied()
}

fn fuel(id: &str, bytes: &[u8]) -> Option<(u8, u32, Vec<u8>)> {
    if let Some((fuel, duration)) = mapped_fuel(id) {
        return Some((fuel, duration, Vec::new()));
    }
    let tags = TAGS.get()?;
    if tags.contains("item", "create:blaze_burner_fuel/special", id) {
        return Some((SPECIAL, 3_200, Vec::new()));
    }
    if let Some((duration, remainder)) = STACKS.get()?.fuel(bytes) {
        return Some((NORMAL, duration, remainder));
    }
    tags.contains("item", "create:blaze_burner_fuel/regular", id)
        .then_some((NORMAL, 1_600, Vec::new()))
}

/// An arm supplies one fuel without extending an already hot burn. The replacement
/// item stays in the claw if it was carrying a single fuel.
pub(crate) fn insert_from_arm(
    world: World<'_>,
    burners: &mut FxHashMap<Pos, Burner>,
    pos: Pos,
    item: &Value,
    simulate: bool,
) -> Option<Option<Value>> {
    let state = crate::belt_tunnel::read(world, pos);
    let &(heat, facing) = states()?.get(&state)?;
    if heat == Heat::None {
        return None;
    }
    let id = crate::processing_recipes::item_id(item)?;
    // The released creative gesture succeeds without shrinking the item;
    // a Mechanical Arm sees no consumed offer, unlike a furnace fuel slot.
    if id == CREATIVE_FUEL {
        return None;
    }
    let bytes = fastnbt::to_bytes(item).ok()?;
    let old = burners
        .get(&pos)
        .copied()
        .unwrap_or_else(|| Burner::load(world, pos));
    let (kind, duration, remainder) = fuel(id, &bytes)?;
    let next = old.with_fuel(kind, duration, false)?;
    if simulate {
        return Some(None);
    }
    let replacement = if remainder.is_empty() {
        None
    } else {
        Some(fastnbt::from_bytes(&remainder).ok()?)
    };
    if !next.save(world, pos) {
        return None;
    }
    if !remainder.is_empty() && crate::belt_inventory::count(item) > 1 {
        let center = [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5);
        if STACKS
            .get()
            .and_then(|stacks| stacks.spawn(world, center, [0.0; 3], &remainder))
            .is_none()
        {
            old.save(world, pos);
            return None;
        }
    }
    burners.insert(pos, next);
    set_heat(world, pos, facing, next.heat());
    Some(replacement.filter(|_| crate::belt_inventory::count(item) == 1))
}

fn plain_bucket_remainder(bytes: &[u8]) -> bool {
    let plain = Value::Compound(HashMap::from([
        (
            "id".to_owned(),
            Value::String("minecraft:bucket".to_owned()),
        ),
        ("count".to_owned(), Value::Int(1)),
    ]));
    manual_machine_pickup::same_saved_stack(&plain, bytes)
}

fn paid_fuel_hand(item: &Value, count: u32, remainder: &[u8]) -> Option<Vec<u8>> {
    if !manual_machine_pickup::stack_shape(item)
        || u32::try_from(crate::belt_inventory::count(item)).ok() != Some(count)
    {
        return None;
    }
    match count.checked_sub(1)? {
        0 => Some(remainder.to_vec()),
        left if remainder.is_empty() => fastnbt::to_bytes(&crate::belt_inventory::with_count(
            item,
            i32::try_from(left).ok()?,
        ))
        .ok(),
        _ => None,
    }
}

fn canonical_paid_stack(bytes: &[u8], item: &Value) -> bool {
    let Some(stacks) = STACKS.get() else {
        return false;
    };
    let Some(info) = stacks.info(bytes) else {
        return false;
    };
    manual_machine_pickup::stack_shape(item)
        && u32::try_from(crate::belt_inventory::count(item)).ok() == Some(info.count)
        && info.count > 0
        && info.count <= info.max_count
        && stacks
            .damage(bytes, 0)
            .is_some_and(|native| manual_machine_pickup::same_saved_stack(item, &native))
}

fn ordinary_paid_fuel(
    context: &UseBlock<'_>,
    kind: u8,
    id: &str,
    remainder: &[u8],
    current: Burner,
    next: Burner,
) -> bool {
    // The release consumes regular fuel even when the already-full timer
    // is unchanged. That, special fuel and other remainder/mode paths are
    // retained by the original route; no empty-effect transaction is invented.
    kind == NORMAL
        && current != next
        && context.with_item
        && context.main_hand
        && !context.creative
        && !context.sneaking
        && context.player.is_some_and(|player| {
            !player.is_simulated_player()
                && player.player_selected_slot().is_some_and(|slot| slot < 9)
                && player.player_inventory_item(40).is_none()
                && mobs::require().ok().and_then(|api| api.game_mode(player)) == Some(0)
        })
        && ((id != "minecraft:lava_bucket" && remainder.is_empty())
            || (id == "minecraft:lava_bucket"
                && context.stack.count() == 1
                && plain_bucket_remainder(remainder)))
}

fn settle_paid_fuel(
    context: &UseBlock<'_>,
    current: Burner,
    next: Burner,
    bytes: &[u8],
    item: &Value,
    remainder: &[u8],
) -> Option<()> {
    let &(heat, facing) = states()?.get(&context.state)?;
    if heat != current.heat() || !canonical_paid_stack(bytes, item) {
        return None;
    }
    let before = context.world.entity_snapshot(context.position)?;
    if before.state != context.state {
        return None;
    }
    let after = current.paid_fuel_image(&before, context.position, next)?;
    let hand = paid_fuel_hand(item, context.stack.count(), remainder)?;
    if !hand.is_empty() {
        let saved = fastnbt::from_bytes::<Value>(&hand).ok()?;
        if !canonical_paid_stack(&hand, &saved) {
            return None;
        }
    }
    let destination = CONTENT
        .get()?
        .state(&format!("{ID}[{}]", properties(next.heat(), facing)))?;
    let committed = if destination == before.state {
        context.compare_hand_block(bytes, &hand, &before, &after)
    } else {
        context.compare_hand_block_state(bytes, &hand, &before, destination, &after)
    };
    committed.then_some(())
}

pub fn use_item(
    burners: &mut FxHashMap<Pos, Burner>,
    context: &mut UseBlock<'_>,
) -> Option<BlockUseResult> {
    let &(heat, facing) = states()?.get(&context.state)?;
    if heat == Heat::None {
        return None;
    }
    let bytes = context.stack.read()?;
    let item: Value = fastnbt::from_bytes(&bytes).ok()?;
    let id = crate::processing_recipes::item_id(&item)?;
    let (world, pos) = (context.world, context.position);
    let burner = burners
        .entry(pos)
        .or_insert_with(|| Burner::load(world, pos));
    let mut projected_by_journal = false;
    let next_heat = if id == CREATIVE_FUEL {
        let next = Burner {
            creative: true,
            ..Burner::default()
        };
        if !next.save(world, pos) {
            return Some(BlockUseResult::Fail);
        }
        *burner = next;
        heat.cycle()
    } else {
        let (kind, duration, remainder) = fuel(id, &bytes)?;
        let next = burner.with_fuel(kind, duration, true)?;
        if ordinary_paid_fuel(context, kind, id, &remainder, *burner, next) {
            if settle_paid_fuel(context, *burner, next, &bytes, &item, &remainder).is_none() {
                // An admitted physical hand/cell preimage failure is not
                // permission to try the detached legacy debit a second time.
                return Some(BlockUseResult::Consume);
            }
            projected_by_journal = true;
        } else {
            if !next.save(world, pos) {
                return Some(BlockUseResult::Fail);
            }
            if !context.creative {
                if remainder.is_empty() {
                    context.stack.shrink(1);
                } else if context.stack.count() == 1 {
                    if !context.stack.write(&remainder) {
                        burner.save(world, pos);
                        return Some(BlockUseResult::Fail);
                    }
                } else if context.give(&remainder) {
                    context.stack.shrink(1);
                } else {
                    burner.save(world, pos);
                    return Some(BlockUseResult::Fail);
                }
            }
        }
        *burner = next;
        next.heat()
    };
    if !projected_by_journal {
        set_heat(world, pos, facing, next_heat);
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            center(pos),
            "minecraft:entity.blaze.shoot",
            moddedmc_api::effects::SOUND_BLOCKS,
            0.2,
            0.7,
        );
    }
    Some(BlockUseResult::Success)
}

pub fn capture(context: &mut UseOnBlock<'_>) -> UseResult {
    let Some(data) = context
        .world
        .block_entity(context.position)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
    else {
        return UseResult::Pass;
    };
    if !matches!(data.get("id"), Some(Value::String(id)) if id == "minecraft:mob_spawner") {
        return UseResult::Pass;
    }
    let capturable = |data: &Value| {
        let Value::Compound(fields) = data else {
            return false;
        };
        let Some(Value::Compound(entity)) = fields.get("entity") else {
            return false;
        };
        matches!(entity.get("id"), Some(Value::String(id)) if TAGS.get().is_some_and(|tags|
            tags.contains("entity_type", "create:blaze_burner_capturable", id)))
    };
    let allowed = match data.get("SpawnPotentials") {
        Some(Value::List(list)) if !list.is_empty() => list.iter().any(|entry| {
            matches!(entry, Value::Compound(entry) if entry.get("data").is_some_and(capturable))
        }),
        _ => data.get("SpawnData").is_some_and(capturable),
    };
    if !allowed {
        return UseResult::Pass;
    }
    let saved = Value::Compound(HashMap::from([
        ("id".to_owned(), Value::String(ID.to_owned())),
        ("count".to_owned(), Value::Int(1)),
    ]));
    let Ok(bytes) = fastnbt::to_bytes(&saved) else {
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
    UseResult::Success
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

#[cfg(test)]
mod ordinary_paid_fuel_tests {
    use super::*;

    fn snapshot(pos: Pos, burner: Burner) -> EntitySnapshot {
        let mut fields =
            fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&burner).unwrap())
                .unwrap();
        fields.extend([
            ("id".to_owned(), Value::String(ID.to_owned())),
            ("x".to_owned(), Value::Int(pos.x)),
            ("y".to_owned(), Value::Int(pos.y)),
            ("z".to_owned(), Value::Int(pos.z)),
            ("Other".to_owned(), Value::Int(9819)),
        ]);
        EntitySnapshot {
            state: 17,
            incarnation: 3,
            nbt: fastnbt::to_bytes(&fields).unwrap(),
        }
    }

    #[test]
    fn ordinary_paid_fuel_preserves_the_complete_other_saved_fields() {
        let pos = Pos { x: 2, y: 3, z: 4 };
        let old = Burner::default();
        let next = old.with_fuel(NORMAL, 1600, true).unwrap();
        let before = snapshot(pos, old);
        let after = old.paid_fuel_image(&before, pos, next).unwrap();
        let mut expected = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt).unwrap();
        expected.extend(
            fastnbt::from_bytes::<HashMap<String, Value>>(&fastnbt::to_bytes(&next).unwrap())
                .unwrap(),
        );
        assert_eq!(
            fastnbt::from_bytes::<HashMap<String, Value>>(&after).unwrap(),
            expected
        );
        assert!(fastnbt::from_bytes::<Burner>(&after).unwrap() == next);
        assert!(
            old.paid_fuel_image(&before, Pos { x: 5, ..pos }, next)
                .is_none()
        );
        assert!(next.paid_fuel_image(&before, pos, old).is_none());
    }

    #[test]
    fn ordinary_paid_fuel_keeps_released_same_heat_refill_and_unchanged_cap_distinct() {
        let pos = Pos { x: 2, y: 3, z: 4 };
        let first = Burner::default().with_fuel(NORMAL, 1600, true).unwrap();
        let second = first.with_fuel(NORMAL, 1600, true).unwrap();
        assert_eq!(first.heat(), second.heat());
        assert_eq!(second.remaining, 3200);
        assert!(
            first
                .paid_fuel_image(&snapshot(pos, first), pos, second)
                .is_some()
        );
        let full = Burner {
            remaining: MAX_HEAT_CAPACITY,
            ..first
        };
        let unchanged = full.with_fuel(NORMAL, 1600, true).unwrap();
        assert!(full == unchanged);
        assert!(
            full.paid_fuel_image(&snapshot(pos, full), pos, unchanged)
                .is_none()
        );
    }

    #[test]
    fn ordinary_paid_fuel_hand_keeps_marked_stack_and_exact_plain_bucket() {
        let item = fastnbt::nbt!({
            "id": "minecraft:coal",
            "count": 2i32,
            "components": {"minecraft:custom_data": {"FuelPaid": 9811i32}},
        });
        let left = paid_fuel_hand(&item, 2, &[]).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Value>(&left).unwrap(),
            crate::belt_inventory::with_count(&item, 1),
        );
        assert!(paid_fuel_hand(&item, 1, &[]).is_none());
        let lava = fastnbt::nbt!({
            "id": "minecraft:lava_bucket","count": 1i32,
            "components": {"minecraft:custom_data": {"FuelPaid": 9812i32}},
        });
        let bucket = fastnbt::to_bytes(&fastnbt::nbt!({
            "id":"minecraft:bucket","count":1i32,"components":{},
        }))
        .unwrap();
        assert!(plain_bucket_remainder(&bucket));
        assert_eq!(paid_fuel_hand(&lava, 1, &bucket).unwrap(), bucket);
        let marked = fastnbt::to_bytes(&fastnbt::nbt!({
            "id":"minecraft:bucket","count":1i32,
            "components":{"minecraft:custom_data":{"FuelPaid":9812i32}},
        }))
        .unwrap();
        assert!(!plain_bucket_remainder(&marked));
        assert!(paid_fuel_hand(&item, 2, &bucket).is_none());
    }
}
