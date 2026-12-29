use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, RegistrationError, Registry, block_physics,
    content::{self, Block, Content, ContentEvent, EntitySnapshot, Placement, State, World},
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
    inventory_menu::{
        self, Access, Action, Control, Managed, ManagedChange, ManagedSlots, MenuKind, Validity,
    },
    item_input::{self, ItemInput, Offer, OutputQuery, Take},
};
use serde::{Deserialize, Serialize};

use crate::{CONTENT, STACKS, TAGS};

mod smelting;

pub const ID: &str = "saintsdragons:draconic_crucible";
pub const NAME: &str = "Draconic Crucible";
const GRID_SIZE: usize = 9;
const AUTOMATION_SLOTS: u32 = 2 + GRID_SIZE as u32;
const SLOTS: usize = 27;
const GRID: [usize; GRID_SIZE] = [0, 1, 2, 9, 10, 11, 18, 19, 20];
const FUEL: usize = 4;
const OUTPUT: usize = 6;
const START: usize = 15;
const CLOSED: Access = Access {
    take: false,
    insert: false,
};
const OPEN: Access = Access {
    take: true,
    insert: true,
};
#[derive(Clone, Copy)]
struct Thermal {
    capacity: [i32; 4],
    cost: [i32; 4],
}

impl Thermal {
    const DEFAULT: Self = Self {
        capacity: [0, 5, 11, 17],
        cost: [0, 1, 2, 6],
    };

    fn parse(bytes: &[u8]) -> Option<Self> {
        let root: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let mut thermal = Self::DEFAULT;
        for tier in 1..=3 {
            let entry = root.get(format!("level_{tier}"))?;
            let positive = |key| {
                let number = entry.get(key)?.as_i64()?;
                (1..=i64::from(i16::MAX))
                    .contains(&number)
                    .then_some(number as i32)
            };
            thermal.capacity[tier] = positive("charge_capacity")?;
            thermal.cost[tier] = positive("processing_cost")?;
            if thermal.capacity[tier] < thermal.capacity[tier - 1] + thermal.cost[tier] {
                return None;
            }
        }
        Some(thermal)
    }
}

fn thermal() -> Thermal {
    static CACHE: Mutex<Option<(u64, Thermal)>> = Mutex::new(None);
    let Some(resources) = crate::RESOURCES.get() else {
        return Thermal::DEFAULT;
    };
    let generation = resources.generation();
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if cache.as_ref().is_none_or(|(old, _)| *old != generation) {
        let loaded = resources
            .read("saintsdragons:draconic_crucible/thermal.json")
            .and_then(|bytes| Thermal::parse(&bytes));
        if loaded.is_none() && generation != 0 {
            moddedmc_api::warn(
                "Saint's Dragons: missing or invalid Crucible thermal data; using release defaults",
            );
        }
        *cache = Some((generation, loaded.unwrap_or(Thermal::DEFAULT)));
    }
    cache
        .as_ref()
        .map_or(Thermal::DEFAULT, |(_, values)| *values)
}
type Stack = HashMap<String, Value>;

static RECIPES: Mutex<Option<(u64, Arc<[Recipe]>)>> = Mutex::new(None);
static BLOCK_STATES: OnceLock<[u32; 8]> = OnceLock::new();
static AUTOMATION: OnceLock<ItemInput> = OnceLock::new();
static ACTIVE: Mutex<Option<HashMap<usize, HashSet<Pos>>>> = Mutex::new(None);
static HAS_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DIRTY_SCREEN: Mutex<Option<HashMap<usize, HashSet<Pos>>>> = Mutex::new(None);
static SCREEN_GENERATIONS: Mutex<Option<HashMap<usize, u64>>> = Mutex::new(None);
static ANIMATING: Mutex<Option<HashMap<(usize, Pos), i64>>> = Mutex::new(None);
const JAW_DURATION_TICKS: i64 = 20;

fn jaw_clip(was_lit: bool, lit: bool) -> Option<&'static str> {
    match (was_lit, lit) {
        (false, true) => Some("close"),
        (true, false) => Some("open"),
        _ => None,
    }
}

fn jaw_end_tick(start: i64) -> i64 {
    start.saturating_add(JAW_DURATION_TICKS)
}

fn jaw_sound_pitch(roll: f32) -> f32 {
    0.9 + roll * 0.1
}
static MENUS: OnceLock<Managed> = OnceLock::new();
static CURSOR: OnceLock<inventory_menu::Cursor> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();

pub(crate) fn managed_menu() -> Option<(Managed, MenuKind)> {
    Some((*MENUS.get()?, *KIND.get()?))
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    block_physics::require()?;
    let menus = inventory_menu::require_managed()?;
    menus.require_limits()?;
    let _ = MENUS.set(menus);
    // Older hosts still open the ordinary empty-cursor screen.
    if let Ok(cursor) = inventory_menu::require_cursor() {
        let _ = CURSOR.set(cursor);
    }
    let automation = item_input::require()?;
    automation.require_output()?;
    automation.require_output_candidates()?;
    automation.require_output_view()?;
    automation.require_stack_access()?;
    let _ = AUTOMATION.set(automation);
    Ok(())
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Ingredient {
    Item { item: String },
    Tag { tag: String },
    Any(Vec<Ingredient>),
}

fn normalize_id(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

impl Ingredient {
    fn normalize(&mut self) {
        match self {
            Self::Item { item } => *item = normalize_id(item),
            Self::Tag { tag } => *tag = normalize_id(tag),
            Self::Any(items) => items.iter_mut().for_each(Self::normalize),
        }
    }

    fn matches(&self, id: &str) -> bool {
        self.matches_with(id, &|tag, item| {
            TAGS.get()
                .is_some_and(|tags| tags.contains("item", tag, item))
        })
    }

    fn matches_with(&self, id: &str, contains: &impl Fn(&str, &str) -> bool) -> bool {
        match self {
            Self::Item { item } => item == id,
            Self::Tag { tag } => contains(tag, id),
            Self::Any(items) => items
                .iter()
                .any(|ingredient| ingredient.matches_with(id, contains)),
        }
    }
}

const fn one() -> i32 {
    1
}
const fn default_heat() -> usize {
    1
}
const fn default_time() -> i32 {
    200
}

#[derive(Deserialize)]
struct ResultStack {
    #[serde(alias = "id")]
    item: String,
    #[serde(default = "one")]
    count: i32,
}

#[derive(Deserialize)]
enum RecipeType {
    #[serde(rename = "saintsdragons:draconic_crucible")]
    Shaped,
    #[serde(rename = "saintsdragons:draconic_crucible_smelting")]
    Smelting,
}

#[derive(Deserialize)]
struct Recipe {
    #[serde(rename = "type")]
    kind: RecipeType,
    pattern: Option<Vec<String>>,
    #[serde(default)]
    key: HashMap<char, Ingredient>,
    ingredient: Option<Ingredient>,
    result: ResultStack,
    #[serde(default = "default_heat")]
    required_heat_level: usize,
    #[serde(default = "default_time")]
    processing_time: i32,
    #[serde(default)]
    priority: i32,
}

impl Recipe {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut recipe: Self = serde_json::from_slice(bytes).ok()?;
        if !(1..=3).contains(&recipe.required_heat_level)
            || recipe.processing_time <= 0
            || recipe.result.count <= 0
        {
            return None;
        }
        match recipe.kind {
            RecipeType::Shaped => {
                let pattern = recipe.pattern.as_ref()?;
                let width = pattern.first()?.chars().count();
                if !(1..=3).contains(&width)
                    || pattern.len() > 3
                    || recipe.key.contains_key(&' ')
                    || pattern.iter().any(|row| row.chars().count() != width)
                    || !pattern.iter().any(|row| row.chars().any(|c| c != ' '))
                    || pattern
                        .iter()
                        .flat_map(|row| row.chars())
                        .any(|c| c != ' ' && !recipe.key.contains_key(&c))
                {
                    return None;
                }
                recipe.ingredient = None;
            }
            RecipeType::Smelting => {
                recipe.ingredient.as_mut()?.normalize();
                recipe.pattern = None;
            }
        }
        recipe.key.values_mut().for_each(Ingredient::normalize);
        recipe.result.item = normalize_id(&recipe.result.item);
        Some(recipe)
    }

    fn result_stack(&self) -> Stack {
        stack(&self.result.item, self.result.count)
    }

    fn matches_grid(&self, grid: &[Stack; GRID_SIZE]) -> bool {
        let Some(pattern) = &self.pattern else {
            return false;
        };
        let width = pattern[0].chars().count();
        let height = pattern.len();
        for top in 0..=3 - height {
            for left in 0..=3 - width {
                for mirrored in [false, true] {
                    let matches = grid.iter().enumerate().all(|(slot, stack)| {
                        let row = slot / 3;
                        let col = slot % 3;
                        let expected = if (top..top + height).contains(&row)
                            && (left..left + width).contains(&col)
                        {
                            let x = if mirrored {
                                width - 1 - (col - left)
                            } else {
                                col - left
                            };
                            let code = pattern[row - top].chars().nth(x).unwrap_or(' ');
                            self.key.get(&code)
                        } else {
                            None
                        };
                        match expected {
                            Some(ingredient) => {
                                item_id(stack).is_some_and(|id| ingredient.matches(id))
                            }
                            None => item_id(stack).is_none(),
                        }
                    });
                    if matches {
                        return true;
                    }
                }
            }
        }
        false
    }
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
struct Crucible {
    input: [Stack; GRID_SIZE],
    fuel: Stack,
    output: Stack,
    charge: i32,
    // Saved separately from active charge; the released machine restores this
    // reserve before consuming a new fuel item once active charge runs out.
    reserved_charge: i32,
    reserved_tier: usize,
    job: Option<Job>,
    // Publish overflow only after the backing inventory mutation commits.
    #[serde(skip)]
    overflow: Vec<Stack>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Job {
    result: Stack,
    minimum_charge: i32,
    #[serde(default)]
    required_heat_level: Option<usize>,
    cost: i32,
    ticks: i32,
    elapsed: i32,
}

impl Job {
    fn advance_charge(&mut self, charge: &mut i32, thermal: Thermal) -> bool {
        // The released job saves its processing cost, but obtains its minimum
        // remaining charge from the currently loaded thermal definition.
        let minimum = self
            .required_heat_level
            .and_then(|level| level.checked_sub(1))
            .filter(|&tier| tier < 3)
            .map_or(self.minimum_charge, |tier| thermal.capacity[tier]);
        let next = self.elapsed.saturating_add(1);
        let spent_at = |elapsed: i32| {
            i64::from(self.cost) * i64::from(elapsed.min(self.ticks)) / i64::from(self.ticks)
        };
        let spent = (spent_at(next) - spent_at(self.elapsed)) as i32;
        if *charge <= minimum || *charge - spent < minimum {
            return false;
        }
        *charge -= spent;
        self.elapsed = next;
        true
    }
}

impl Crucible {
    fn can_accept_result(&self, result: &Stack, max_count: impl Fn(&Stack) -> i32) -> bool {
        if item_id(result).is_none_or(|id| id == "minecraft:air") || count(result) <= 0 {
            return false;
        }
        self.output.is_empty()
            || (same_item(&self.output, result)
                && count(result).saturating_add(count(&self.output)) <= max_count(&self.output))
    }

    /// The released container is unsided: output, fuel, then the nine input slots.
    /// canPlaceItem refuses every automated insertion while processing.
    fn insert_one(&mut self, offered: &Stack, limit: i32, is_fuel: bool) -> bool {
        if self.job.is_some() || count(offered) != 1 || limit < 1 {
            return false;
        }
        for slot in std::iter::once(&mut self.fuel)
            .filter(|_| is_fuel)
            .chain(&mut self.input)
        {
            if slot.is_empty() {
                *slot = offered.clone();
                return true;
            }
            if same_item(slot, offered) && count(slot) < limit {
                slot.insert("count".into(), Value::Int(count(slot) + 1));
                return true;
            }
        }
        false
    }

    fn insert_stack(
        &mut self,
        selected: Option<u32>,
        offered: &Stack,
        limit: i32,
        is_fuel: bool,
    ) -> u32 {
        let total = count(offered);
        if self.job.is_some() || total <= 0 || limit <= 0 {
            return 0;
        }
        if let Some(slot) = selected {
            return self.insert_slot(slot, offered, limit, total, is_fuel) as u32;
        }
        let mut remaining = total;
        for empty in [false, true] {
            for slot in 1..AUTOMATION_SLOTS {
                if self
                    .automation_slot(slot)
                    .is_some_and(|stack| stack.is_empty() == empty)
                {
                    remaining -= self.insert_slot(slot, offered, limit, remaining, is_fuel);
                    if remaining == 0 {
                        return total as u32;
                    }
                }
            }
        }
        (total - remaining) as u32
    }

    fn insert_slot(
        &mut self,
        slot: u32,
        offered: &Stack,
        limit: i32,
        amount: i32,
        is_fuel: bool,
    ) -> i32 {
        if slot == 0 || (slot == 1 && !is_fuel) {
            return 0;
        }
        let Some(stack) = self.automation_slot(slot) else {
            return 0;
        };
        if !stack.is_empty() && !same_item(stack, offered) {
            return 0;
        }
        let previous = count(stack).max(0);
        let accepted = (limit - previous).clamp(0, amount);
        if accepted > 0 {
            if stack.is_empty() {
                *stack = offered.clone();
            }
            set_count(stack, previous + accepted);
        }
        accepted
    }

    fn automation_slot(&mut self, slot: u32) -> Option<&mut Stack> {
        match slot {
            0 => Some(&mut self.output),
            1 => Some(&mut self.fuel),
            2..=10 => self.input.get_mut(slot as usize - 2),
            _ => None,
        }
    }

    fn access(&self) -> [Access; SLOTS] {
        let mut access = [CLOSED; SLOTS];
        for slot in GRID {
            access[slot] = if self.job.is_none() { OPEN } else { CLOSED };
        }
        access[FUEL] = OPEN;
        access[OUTPUT] = Access {
            take: true,
            insert: false,
        };
        access
    }

    fn slots(&self) -> Option<Vec<Option<Vec<u8>>>> {
        let mut slots = vec![None; SLOTS];
        for (slot, item) in GRID
            .into_iter()
            .zip(&self.input)
            .chain([(FUEL, &self.fuel), (OUTPUT, &self.output)])
        {
            if !item.is_empty() {
                slots[slot] = Some(fastnbt::to_bytes(item).ok()?);
            }
        }
        let marker = if self.job.is_some() {
            "minecraft:clock"
        } else {
            "minecraft:lever"
        };
        let mut marker = stack(marker, 1);
        marker.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([(
                    "moddedmc:screen_state".into(),
                    Value::Compound(self.screen_state()),
                )])),
            )])),
        );
        slots[START] = Some(fastnbt::to_bytes(&marker).ok()?);
        Some(slots)
    }

    /// The released DraconicCrucibleScreen fills each strip from its bottom edge.
    fn screen_state(&self) -> Stack {
        let progress = |height: i32| {
            self.job.as_ref().map_or(0, |job| {
                if job.ticks <= 0 {
                    0
                } else {
                    ((i64::from(height) * i64::from(job.elapsed) + i64::from(job.ticks) - 1)
                        / i64::from(job.ticks))
                    .clamp(0, i64::from(height)) as i32
                }
            })
        };
        let can_start = self.job.is_none()
            && self
                .clone()
                .start(&recipes(), max_count, smelting::find, fuel_level);
        HashMap::from([
            (
                "processing".into(),
                Value::Int(i32::from(self.job.is_some())),
            ),
            ("can_start".into(), Value::Int(i32::from(can_start))),
            (
                "cursor_start".into(),
                Value::Int(i32::from(CURSOR.get().is_some())),
            ),
            ("gauge".into(), Value::Int(gauge_height(self.charge))),
            ("arrow".into(), Value::Int(progress(9))),
            ("bar".into(), Value::Int(progress(40))),
        ])
    }

    fn store_fuel(&mut self, fuel_level: impl Fn(&str) -> Option<usize>) {
        let thermal = thermal();
        if self.charge <= 0 && self.reserved_charge > 0 {
            self.charge = self.reserved_charge.min(
                thermal
                    .capacity
                    .get(self.reserved_tier)
                    .copied()
                    .unwrap_or(0),
            );
            self.reserved_charge = 0;
            self.reserved_tier = 0;
        }
        if self.charge == 0
            && let Some(level) = item_id(&self.fuel).and_then(fuel_level)
        {
            self.load_fuel(thermal, level);
            decrement(&mut self.fuel);
        }
    }

    fn load_fuel(&mut self, thermal: Thermal, level: usize) {
        self.charge = thermal.capacity[level];
        self.reserved_charge = 0;
        self.reserved_tier = 0;
    }

    fn has_waiting_fuel(&self) -> bool {
        self.charge <= 0 && (self.reserved_charge > 0 || !self.fuel.is_empty())
    }

    fn start(
        &mut self,
        recipes: &[Recipe],
        max_count: impl Fn(&Stack) -> i32,
        vanilla: impl Fn(&str) -> Option<(Stack, i32)>,
        fuel_level: impl Fn(&str) -> Option<usize>,
    ) -> bool {
        if self.job.is_some() {
            return false;
        }
        self.store_fuel(&fuel_level);

        // The cache orders by descending priority, then ascending recipe ID.
        let shaped = recipes
            .iter()
            .find(|recipe| recipe.matches_grid(&self.input));
        let matched = shaped
            .map(|recipe| {
                (
                    recipe.result_stack(),
                    recipe.required_heat_level,
                    recipe.processing_time,
                    None,
                )
            })
            .or_else(|| {
                self.input.iter().enumerate().find_map(|(slot, stack)| {
                    let id = item_id(stack)?;
                    if let Some(recipe) = recipes.iter().find(|recipe| {
                        recipe
                            .ingredient
                            .as_ref()
                            .is_some_and(|input| input.matches(id))
                    }) {
                        return Some((
                            recipe.result_stack(),
                            recipe.required_heat_level,
                            recipe.processing_time,
                            Some(slot),
                        ));
                    }
                    vanilla(id).map(|(result, ticks)| (result, 1, ticks, Some(slot)))
                })
            });
        let Some((result, level, ticks, slot)) = matched else {
            return false;
        };
        if !self.can_accept_result(&result, &max_count) {
            return false;
        }

        let thermal = thermal();
        let minimum_charge = thermal.capacity[level - 1];
        let cost = thermal.cost[level];
        if self.charge < minimum_charge + cost {
            let Some(fuel) = item_id(&self.fuel).and_then(fuel_level) else {
                return false;
            };
            if thermal.capacity[fuel] < minimum_charge + cost {
                return false;
            }
            self.load_fuel(thermal, fuel);
            decrement(&mut self.fuel);
        }
        if let Some(slot) = slot {
            decrement(&mut self.input[slot]);
        } else {
            for stack in &mut self.input {
                if stack.is_empty() {
                    continue;
                }
                let limit = max_count(stack);
                if let Some(remainder) = consume_shaped_input(stack, limit, crafting_remainder) {
                    self.overflow.push(remainder);
                }
            }
        }
        self.job = Some(Job {
            result,
            minimum_charge,
            required_heat_level: Some(level),
            cost,
            ticks,
            elapsed: 0,
        });
        true
    }

    fn advance(
        &mut self,
        recipes: &[Recipe],
        max_count: impl Fn(&Stack) -> i32,
        vanilla: impl Fn(&str) -> Option<(Stack, i32)>,
        fuel_level: impl Fn(&str) -> Option<usize>,
    ) {
        self.store_fuel(&fuel_level);
        let Some(job) = &mut self.job else {
            return;
        };
        if !job.advance_charge(&mut self.charge, thermal()) {
            return;
        }
        if job.elapsed >= job.ticks
            && self
                .job
                .as_ref()
                .is_some_and(|job| self.can_accept_result(&job.result, &max_count))
        {
            let Some(job) = self.job.take() else {
                return;
            };
            let total = count(&job.result) + count(&self.output);
            self.output = job.result;
            self.output.insert("count".into(), Value::Int(total));
            self.start(recipes, max_count, vanilla, fuel_level);
        }
    }
}

fn stack(id: &str, count: i32) -> Stack {
    HashMap::from([
        ("id".into(), Value::String(id.into())),
        ("count".into(), Value::Int(count)),
    ])
}

fn gauge_height(charge: i32) -> i32 {
    gauge_height_with(charge, thermal())
}

fn gauge_height_with(charge: i32, thermal: Thermal) -> i32 {
    let capacity = thermal.capacity;
    let heights = [0, 21, 42, 56];
    let charge = charge.clamp(0, capacity[3]);
    let tier = (1..=3).find(|&tier| charge <= capacity[tier]).unwrap_or(3);
    let range = capacity[tier] - capacity[tier - 1];
    let progress = charge - capacity[tier - 1];
    heights[tier - 1] + ((heights[tier] - heights[tier - 1]) * progress + range - 1) / range
}

fn item_id(stack: &Stack) -> Option<&str> {
    match stack.get("id") {
        Some(Value::String(id)) => Some(id),
        _ => None,
    }
}

fn count(stack: &Stack) -> i32 {
    match stack.get("count") {
        Some(Value::Int(count)) => *count,
        _ => 0,
    }
}

fn set_count(stack: &mut Stack, count: i32) {
    if count <= 0 {
        stack.clear();
    } else {
        stack.insert("count".into(), Value::Int(count));
    }
}

fn decrement(stack: &mut Stack) {
    set_count(stack, count(stack).saturating_sub(1));
}

fn crafting_remainder(stack: &Stack) -> Option<Stack> {
    let bytes = fastnbt::to_bytes(stack).ok()?;
    let remainder = STACKS.get()?.crafting_remainder(&bytes)?;
    let remainder = decode_stack(Some(&remainder))?;
    (count(&remainder) > 0).then_some(remainder)
}

// The remainder belongs to the same grid cell after one ingredient is consumed.
// If a nonmatching ingredient remains in the cell, the excess is dropped.
fn consume_shaped_input(
    input: &mut Stack,
    limit: i32,
    remainder: impl FnOnce(&Stack) -> Option<Stack>,
) -> Option<Stack> {
    let remainder = remainder(input);
    decrement(input);
    let mut remainder = remainder?;
    if input.is_empty() {
        *input = remainder;
        return None;
    }
    if same_item(input, &remainder) {
        let remainder_count = count(&remainder);
        let transfer = (limit - count(input)).max(0).min(remainder_count);
        set_count(input, count(input) + transfer);
        set_count(&mut remainder, remainder_count - transfer);
    }
    (!remainder.is_empty()).then_some(remainder)
}

fn same_item(left: &Stack, right: &Stack) -> bool {
    fn components(stack: &Stack) -> Option<&Value> {
        stack
            .get("components")
            .filter(|value| !matches!(value, Value::Compound(fields) if fields.is_empty()))
    }
    item_id(left) == item_id(right) && components(left) == components(right)
}

fn max_count(stack: &Stack) -> i32 {
    fastnbt::to_bytes(stack)
        .ok()
        .and_then(|bytes| STACKS.get()?.info(&bytes))
        .map_or(0, |info| info.max_count as i32)
}

fn fuel_level(id: &str) -> Option<usize> {
    let tags = TAGS.get()?;
    [
        (3, "saintsdragons:draconic_crucible/fuels/level_3"),
        (2, "saintsdragons:draconic_crucible/fuels/level_2"),
        (1, "saintsdragons:draconic_crucible/fuels/level_1"),
    ]
    .into_iter()
    .find_map(|(level, tag)| tags.contains("item", tag, id).then_some(level))
}

const FACINGS: [&str; 4] = ["north", "east", "south", "west"];

fn states() -> Option<&'static [u32; 8]> {
    if let Some(states) = BLOCK_STATES.get() {
        return Some(states);
    }
    let content = CONTENT.get()?;
    let mut states = [0; 8];
    for (index, facing) in FACINGS.iter().enumerate() {
        for lit in [false, true] {
            states[index + usize::from(lit) * 4] =
                content.state(&format!("{ID}[facing={facing},lit={lit}]"))?;
        }
    }
    Some(BLOCK_STATES.get_or_init(|| states))
}

pub(crate) fn is_crucible(state: u32) -> bool {
    states().is_some_and(|states| states.contains(&state))
}

/// DraconicCrucibleBlock.getStateForPlacement faces opposite the player's yaw.
fn facing_index(yaw: f32) -> usize {
    (yaw / 90.0 + 0.5).floor() as i32 as usize & 3
}

pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    Some(states()?[facing_index(args.yaw)])
}

fn ordered_recipes(entries: impl IntoIterator<Item = (String, Recipe)>) -> Arc<[Recipe]> {
    let mut entries: Vec<_> = entries.into_iter().collect();
    entries
        .sort_by(|(a_id, a), (b_id, b)| b.priority.cmp(&a.priority).then_with(|| a_id.cmp(b_id)));
    entries.into_iter().map(|(_, recipe)| recipe).collect()
}

fn recipes() -> Arc<[Recipe]> {
    let Some(resources) = crate::RESOURCES.get() else {
        return Arc::from([]);
    };
    let generation = resources.generation();
    if generation == 0 {
        return Arc::from([]);
    }
    let mut cache = RECIPES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((previous, recipes)) = cache.as_ref()
        && *previous == generation
    {
        return Arc::clone(recipes);
    }
    let Some(ids) = resources.list("recipe") else {
        return Arc::from([]);
    };
    let recipes = ordered_recipes(ids.into_iter().filter_map(|id| {
        if !id.ends_with(".json") {
            return None;
        }
        let recipe = Recipe::parse(&resources.read(&id)?)?;
        let (namespace, path) = id.split_once(':')?;
        let recipe_id = format!(
            "{namespace}:{}",
            path.strip_prefix("recipe/")?.strip_suffix(".json")?
        );
        Some((recipe_id, recipe))
    }));
    *cache = Some((generation, Arc::clone(&recipes)));
    recipes
}

// ModBlocks.DRACONIC_CRUCIBLE: strength(5, 6), correct tool and METAL.
// Gold block provides the stock METAL sound type; iron block uses IRON.
// This overrides only physics on the logical block, not its eight physical
// state templates or their lit light levels.
fn register_physics(
    set: impl FnOnce(&str, f32, f32, bool, &str) -> Result<(), RegistrationError>,
) -> Result<(), RegistrationError> {
    set(ID, 5.0, 6.0, true, "minecraft:gold_block")
}

// ModBlocks.DRACONIC_CRUCIBLE uses COLOR_BLACK independent of facing/lit.
fn register_map_color(
    states: &[State<'_>],
    set: impl FnMut(&str, &str) -> Result<(), RegistrationError>,
) -> Result<(), RegistrationError> {
    crate::blocks::register_state_map_colors(ID, states, "color_black", set)
}

fn block_state_properties() -> [String; 8] {
    std::array::from_fn(|index| format!("facing={},lit={}", FACINGS[index % 4], index >= 4))
}

fn block_states(properties: &[String; 8], original: bool) -> [State<'_>; 8] {
    let model = if original {
        "saintsdragons:block/draconic_crucible"
    } else {
        "minecraft:block/blast_furnace"
    };
    std::array::from_fn(|index| State {
        properties: &properties[index],
        physical: if index >= 4 {
            "minecraft:blast_furnace[lit=true]"
        } else {
            "minecraft:blast_furnace[lit=false]"
        },
        model: if original { "" } else { model },
        rotating_model: if original { model } else { "" },
        x: 0,
        y: [0, 90, 180, 270][index % 4],
        orientation: {
            let (sin, cos) = (-((index % 4) as f32) * std::f32::consts::FRAC_PI_4).sin_cos();
            [0.0, sin, 0.0, cos]
        },
        shape: &[],
    })
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menus = MENUS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let kind = menus.register(registry, changed, action, valid, accepts, route)?;
    let _ = KIND.set(kind);
    let properties = block_state_properties();
    let states = block_states(&properties, cfg!(feature = "original-assets"));
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: NAME,
            entity: ID,
            item_model: if cfg!(feature = "original-assets") {
                "saintsdragons:item/draconic_crucible"
            } else {
                "minecraft:block/blast_furnace"
            },
            states: &states,
        },
        Some(crate::place_block),
    )?;
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    register_physics(|block, hardness, resistance, tool, sound| {
        physics.set(registry, block, hardness, resistance, tool, sound)
    })?;
    register_map_color(&states, |selector, color| {
        content.set_state_map_color(registry, selector, color)
    })?;
    let automation = AUTOMATION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    automation.register(registry, &[ID], receive)?;
    automation.register_output(registry, ID, AUTOMATION_SLOTS, extract)?;
    automation.register_output_candidates(registry, &[ID], output_candidates)?;
    automation.register_output_view(registry, &[ID], output_page, output_limit)?;
    automation.register_stack_access(registry, ID, insert_stack, extract_stack)
}

fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Crucible)> {
    let snapshot = world.entity_snapshot(pos)?;
    if !is_crucible(snapshot.state) {
        return None;
    }
    let machine = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    Some((snapshot, machine))
}

fn replacement(snapshot: &EntitySnapshot, machine: &Crucible) -> Option<Vec<u8>> {
    let mut fields: Stack = fastnbt::from_bytes(&fastnbt::to_bytes(machine).ok()?).ok()?;
    let original: Stack = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    for key in ["id", "x", "y", "z"] {
        fields.insert(key.into(), original.get(key)?.clone());
    }
    fastnbt::to_bytes(&fields).ok()
}

fn mutate(world: World<'_>, pos: Pos, snapshot: &EntitySnapshot, machine: &Crucible) -> bool {
    let (Some(menus), Some(kind), Some(slots), Some(bytes)) = (
        MENUS.get(),
        KIND.get(),
        machine.slots(),
        replacement(snapshot, machine),
    ) else {
        return false;
    };
    let committed = menus.mutate(
        world,
        *kind,
        snapshot.incarnation,
        &machine.access(),
        &slots,
        || world.compare_entity(pos, snapshot, &bytes),
    );
    if committed && let Some(stacks) = STACKS.get() {
        let at = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 1.0,
            f64::from(pos.z) + 0.5,
        ];
        for remainder in &machine.overflow {
            if let Ok(bytes) = fastnbt::to_bytes(remainder) {
                stacks.spawn(world, at, [0.0; 3], &bytes);
            }
        }
    }
    committed
}

fn receive(offer: Offer<'_>) -> u32 {
    let Some(offered) = decode_stack(Some(offer.stack)) else {
        return 0;
    };
    let Some((before, mut machine)) = snapshot(offer.world, offer.position) else {
        return 0;
    };
    if before.state != offer.state
        || !machine.insert_one(
            &offered,
            max_count(&offered),
            item_id(&offered).and_then(fuel_level).is_some(),
        )
    {
        return 0;
    }
    if offer.simulate {
        return 1;
    }
    let committed = mutate(offer.world, offer.position, &before, &machine);
    if committed {
        mark_screen_dirty(offer.world, offer.position);
    }
    u32::from(committed)
}

fn extract(take: Take<'_>) -> Option<Vec<u8>> {
    let (before, mut machine) = snapshot(take.world, take.position)?;
    if before.state != take.state {
        return None;
    }
    let slot = machine.automation_slot(take.slot)?;
    if count(slot) <= 0 {
        return None;
    }
    let mut one = slot.clone();
    one.insert("count".into(), Value::Int(1));
    let bytes = fastnbt::to_bytes(&one).ok()?;
    if let Some(expected) = take.expected {
        let expected = decode_stack(Some(expected))?;
        if count(&expected) != 1 || !same_item(&expected, &one) {
            return None;
        }
        decrement(slot);
        if !mutate(take.world, take.position, &before, &machine) {
            return None;
        }
        mark_screen_dirty(take.world, take.position);
    }
    Some(bytes)
}

fn insert_stack(query: OutputQuery<'_>, slot: Option<u32>, stack: &[u8], simulate: bool) -> u32 {
    let Some(offered) = decode_stack(Some(stack)) else {
        return 0;
    };
    let Some((before, mut machine)) = snapshot(query.world, query.position) else {
        return 0;
    };
    if before.state != query.state {
        return 0;
    }
    let accepted = machine.insert_stack(
        slot,
        &offered,
        max_count(&offered).min(64),
        item_id(&offered).and_then(fuel_level).is_some(),
    );
    if accepted == 0 || simulate {
        return accepted;
    }
    if !mutate(query.world, query.position, &before, &machine) {
        return 0;
    }
    mark_screen_dirty(query.world, query.position);
    accepted
}

fn extract_stack(
    query: OutputQuery<'_>,
    slot: u32,
    amount: u32,
    simulate: bool,
) -> Option<Vec<u8>> {
    let (before, mut machine) = snapshot(query.world, query.position)?;
    if before.state != query.state {
        return None;
    }
    let stack = machine.automation_slot(slot)?;
    let available = count(stack);
    let taken = available.min(i32::try_from(amount).unwrap_or(i32::MAX));
    if taken <= 0 {
        return None;
    }
    let mut extracted = stack.clone();
    set_count(&mut extracted, taken);
    let bytes = fastnbt::to_bytes(&extracted).ok()?;
    if !simulate {
        set_count(stack, available - taken);
        if !mutate(query.world, query.position, &before, &machine) {
            return None;
        }
        mark_screen_dirty(query.world, query.position);
    }
    Some(bytes)
}

fn output_machine(query: OutputQuery<'_>) -> Option<Crucible> {
    let (before, machine) = snapshot(query.world, query.position)?;
    (before.state == query.state).then_some(machine)
}

fn output_candidates(query: OutputQuery<'_>, emit: &mut dyn FnMut(u32)) {
    let Some(mut machine) = output_machine(query) else {
        return;
    };
    for slot in 0..AUTOMATION_SLOTS {
        if machine
            .automation_slot(slot)
            .is_some_and(|stack| count(stack) > 0)
        {
            emit(slot);
        }
    }
}

fn output_page(
    query: OutputQuery<'_>,
    start: u32,
    max: u32,
    emit: &mut dyn FnMut(u32, &[u8]),
) -> Option<u32> {
    let mut machine = output_machine(query)?;
    for slot in start..start.saturating_add(max).min(AUTOMATION_SLOTS) {
        let stack = machine.automation_slot(slot)?;
        if count(stack) > 0 {
            emit(slot, &fastnbt::to_bytes(stack).ok()?);
        }
    }
    Some(AUTOMATION_SLOTS)
}

fn output_limit(query: OutputQuery<'_>, slot: u32) -> u32 {
    output_machine(query)
        .and_then(|mut machine| {
            machine.automation_slot(slot).map(|stack| {
                if stack.is_empty() {
                    64
                } else {
                    max_count(stack).min(64)
                }
            })
        })
        .unwrap_or(0) as u32
}

fn remember(world: World<'_>, pos: Pos) {
    HAS_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .insert(pos);
}

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    if (events.is_empty() && !HAS_ACTIVE.load(std::sync::atomic::Ordering::Relaxed))
        || states().is_none()
    {
        return;
    }
    let positions = {
        let mut worlds = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if events.is_empty() && worlds.is_none() {
            return;
        }
        let positions = worlds
            .get_or_insert_with(HashMap::new)
            .entry(world.id())
            .or_default();
        for event in events {
            if is_crucible(event.previous)
                && (!is_crucible(event.state) || event.reason == content::UNLOADED)
            {
                positions.remove(&event.position);
                if let Some(animations) = ANIMATING
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_mut()
                {
                    animations.remove(&(world.id(), event.position));
                }
            } else if is_crucible(event.state) {
                positions.insert(event.position);
            }
        }
        let cloned = positions.clone();
        let has_any = worlds
            .as_ref()
            .is_some_and(|w| w.values().any(|s| !s.is_empty()));
        HAS_ACTIVE.store(has_any, std::sync::atomic::Ordering::Relaxed);
        cloned
    };
    if positions.is_empty() {
        return;
    }
    let dirty = DIRTY_SCREEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|worlds| worlds.remove(&world.id()))
        .unwrap_or_default();
    let generation = crate::RESOURCES
        .get()
        .map_or(0, |resources| resources.generation());
    let reload = SCREEN_GENERATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(world.id(), generation)
        != Some(generation);
    for pos in positions {
        let Some((before, mut machine)) = snapshot(world, pos) else {
            continue;
        };
        if !reload && !dirty.contains(&pos) && machine.job.is_none() && !machine.has_waiting_fuel()
        {
            sync_lit(world, pos, before.state, false);
            continue;
        }
        machine.advance(&recipes(), max_count, smelting::find, fuel_level);
        if mutate(world, pos, &before, &machine) {
            sync_lit(world, pos, before.state, machine.job.is_some());
        } else if reload || dirty.contains(&pos) {
            mark_screen_dirty(world, pos);
        }
    }
}

/// Switch only the facing-preserving property; Pumpkin keeps the block entity
/// and open menu incarnation when the block type does not change.
fn sync_lit(world: World<'_>, pos: Pos, previous: u32, lit: bool) -> bool {
    let Some(states) = states() else { return false };
    let Some(index) = states.iter().position(|&state| state == previous) else {
        return false;
    };
    let next = states[index % 4 + usize::from(lit) * 4];
    let Some(clip) = jaw_clip(index >= 4, lit) else {
        if cfg!(feature = "original-assets")
            && let Some(now) = world.game_time()
            && let Some(effects) = crate::EFFECTS.get()
        {
            let mut animations = ANIMATING.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entries) = animations.as_mut()
                && entries
                    .get(&(world.id(), pos))
                    .is_some_and(|end| now >= *end)
                && effects.block_animation(world, pos, "")
            {
                entries.remove(&(world.id(), pos));
            }
        }
        return false;
    };
    if !world.compare_state(pos, previous, next) {
        return false;
    }
    if let Some(effects) = crate::EFFECTS.get() {
        if cfg!(feature = "original-assets")
            && let Some(now) = world.game_time()
            && effects.block_animation(world, pos, clip)
        {
            ANIMATING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(HashMap::new)
                .insert((world.id(), pos), jaw_end_tick(now));
        }
        let sound = if cfg!(feature = "original-assets") {
            if lit {
                "saintsdragons:draconic_crucible_close"
            } else {
                "saintsdragons:draconic_crucible_open"
            }
        } else if lit {
            "minecraft:block.iron_trapdoor.close"
        } else {
            "minecraft:block.iron_trapdoor.open"
        };
        effects.play_sound(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            sound,
            moddedmc_api::effects::SOUND_BLOCKS,
            0.5,
            jaw_sound_pitch(crate::ai::random(1 << 24) as f32 / (1 << 24) as f32),
        );
    }
    true
}

fn mark_screen_dirty(world: World<'_>, pos: Pos) {
    DIRTY_SCREEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .insert(pos);
}

fn position_context(pos: Pos) -> [u8; 12] {
    let mut bytes = [0; 12];
    for (index, coordinate) in [pos.x, pos.y, pos.z].into_iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&coordinate.to_le_bytes());
    }
    bytes
}

fn decode_pos(bytes: &[u8]) -> Option<Pos> {
    if bytes.len() != 12 {
        return None;
    }
    Some(Pos {
        x: i32::from_le_bytes(bytes[0..4].try_into().ok()?),
        y: i32::from_le_bytes(bytes[4..8].try_into().ok()?),
        z: i32::from_le_bytes(bytes[8..12].try_into().ok()?),
    })
}

fn reachable(player: &Player<'_>, pos: Pos) -> bool {
    let player = player.position();
    let dx = player.x - f64::from(pos.x) - 0.5;
    let dy = player.y - f64::from(pos.y) - 0.5;
    let dz = player.z - f64::from(pos.z) - 0.5;
    dx * dx + dy * dy + dz * dz <= 64.0
}

fn valid(view: Validity<'_>) -> bool {
    if crate::taming::cargo::is_context(view.context) {
        return crate::taming::cargo::valid(view);
    }
    decode_pos(view.context).is_some_and(|pos| {
        reachable(&view.player, pos)
            && snapshot(view.world, pos)
                .is_some_and(|(snapshot, _)| snapshot.incarnation == view.inventory)
    })
}

fn decode_stack(bytes: Option<&[u8]>) -> Option<Stack> {
    bytes.map_or_else(
        || Some(Stack::new()),
        |bytes| fastnbt::from_bytes(bytes).ok(),
    )
}

fn accepts(context: &[u8], slot: u8, bytes: &[u8]) -> bool {
    if crate::taming::cargo::is_context(context) {
        return crate::taming::cargo::accepts(context, slot, bytes);
    }
    let slot = usize::from(slot);
    if slot == FUEL {
        decode_stack(Some(bytes))
            .as_ref()
            .and_then(item_id)
            .and_then(fuel_level)
            .is_some()
    } else {
        GRID.contains(&slot)
    }
}

fn route(context: &[u8], bytes: &[u8]) -> u64 {
    if crate::taming::cargo::is_context(context) {
        return crate::taming::cargo::route(context, bytes);
    }
    if accepts(&[], FUEL as u8, bytes) {
        1 << FUEL
    } else {
        GRID.into_iter().fold(
            moddedmc_api::abi::MENU_ROUTE_PLAYER_FALLBACK,
            |mask, slot| mask | (1 << slot),
        )
    }
}

fn changed(mut event: ManagedChange<'_>) {
    if crate::taming::cargo::is_context(event.context) {
        crate::taming::cargo::changed(event);
        return;
    }
    let Some(pos) = decode_pos(event.context) else {
        return;
    };
    let world = event.change.world;
    let Some((before, mut machine)) = snapshot(world, pos) else {
        return;
    };
    if before.incarnation != event.change.inventory {
        return;
    }
    let Some(proposed) = event
        .change
        .slots()
        .map(decode_stack)
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    if proposed.len() != SLOTS {
        return;
    }
    let input = GRID.map(|slot| proposed[slot].clone());
    let fuel = &proposed[FUEL];
    let output = &proposed[OUTPUT];
    if (machine.job.is_some()
        && input
            .iter()
            .zip(&machine.input)
            .any(|(left, right)| !same_item(left, right) || count(left) != count(right)))
        || (!fuel.is_empty() && item_id(fuel).and_then(fuel_level).is_none())
        || (!output.is_empty()
            && (!same_item(output, &machine.output) || count(output) > count(&machine.output)))
    {
        return;
    }
    machine.input = input;
    machine.fuel = fuel.clone();
    machine.output = output.clone();
    let Some(bytes) = replacement(&before, &machine) else {
        return;
    };
    if event.commit_external(|| world.compare_entity(pos, &before, &bytes)) {
        mark_screen_dirty(world, pos);
    }
}

fn action(event: Action<'_>) {
    let positions = ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|worlds| worlds.get(&event.world.id()))
        .cloned();
    let Some(positions) = positions else { return };
    for pos in positions {
        if !reachable(&event.player, pos) {
            continue;
        }
        let Some((before, mut machine)) = snapshot(event.world, pos) else {
            continue;
        };
        if before.incarnation != event.inventory {
            continue;
        }
        if machine.job.is_some() {
            return;
        }
        let previous = machine.clone();
        let started = machine.start(&recipes(), max_count, smelting::find, fuel_level);
        if (started || machine != previous) && mutate(event.world, pos, &before, &machine) {
            sync_lit(event.world, pos, before.state, machine.job.is_some());
        }
        return;
    }
}

pub fn use_block(context: &mut UseBlock<'_>) -> BlockUseResult {
    if !is_crucible(context.state) || !context.main_hand {
        return BlockUseResult::Pass;
    }
    let (Some(player), Some(menus), Some(kind), Some((before, machine))) = (
        context.player.and_then(|entity| entity.as_player()),
        MENUS.get(),
        KIND.get(),
        snapshot(context.world, context.position),
    ) else {
        return BlockUseResult::Fail;
    };
    remember(context.world, context.position);
    let pos = context.position;
    let world = context.world;
    let opened = menus.open(
        &player,
        *kind,
        before.incarnation,
        "moddedmc:screen/saintsdragons:draconic_crucible",
        ManagedSlots {
            world,
            access: &machine.access(),
            controls: &[Control {
                slot: START as u8,
                tag: 1,
            }],
            context: &position_context(pos),
        },
        || {
            let (latest, current) = snapshot(world, pos)?;
            (latest.incarnation == before.incarnation && current == machine)
                .then(|| current.slots())
                .flatten()
        },
    );
    if opened {
        if let Some(cursor) = CURSOR.get() {
            // An action only: this bit cannot edit the held stack or enable any other slot.
            let _ = cursor.accept(&player, *kind, before.incarnation, 1_u64 << START);
        }
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub fn break_block(context: &PlayerWillDestroy<'_>) {
    if !is_crucible(context.state) {
        return;
    }
    let Some(stacks) = STACKS.get() else { return };
    let pos = context.position;
    let at = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ];
    for _ in 0..4 {
        let Some((before, machine)) = snapshot(context.world, pos) else {
            return;
        };
        if !mutate(context.world, pos, &before, &Crucible::default()) {
            continue;
        }
        for stack in machine
            .input
            .into_iter()
            .chain([machine.fuel, machine.output])
        {
            if !stack.is_empty()
                && let Ok(bytes) = fastnbt::to_bytes(&stack)
            {
                stacks.spawn(context.world, at, [0.0; 3], &bytes);
            }
        }
        return;
    }
}

#[test]
fn dragonbloom_needs_tier_two_and_smelts_one_for_one_after_200_ticks() {
    let recipes = [Recipe::parse(include_bytes!(
        "../resources/data/saintsdragons/recipe/dragonbloom.json"
    ))
    .unwrap()];
    let mut machine = Crucible {
        charge: 5,
        ..Default::default()
    };
    let raw = stack("saintsdragons:raw_dragonbloom", 1);
    machine.input[4] = raw.clone();
    assert!(!machine.start(&recipes, |_| 64, |_| None, |_| None));
    assert_eq!(machine.input[4], raw);
    machine.charge = 11;
    assert!(machine.start(&recipes, |_| 64, |_| None, |_| None));
    assert!(machine.input[4].is_empty());
    assert_eq!(machine.job.as_ref().unwrap().required_heat_level, Some(2));
    for _ in 0..199 {
        machine.advance(&recipes, |_| 64, |_| None, |_| None);
    }
    assert!(machine.output.is_empty());
    machine.advance(&recipes, |_| 64, |_| None, |_| None);
    assert_eq!(machine.output, stack("saintsdragons:dragonbloom", 1));
    assert_eq!(machine.charge, 9);
    assert!(machine.job.is_none());
}

#[cfg(test)]
mod physical_profile_tests {
    use super::*;

    #[test]
    fn every_actual_crucible_state_registers_black_without_changing_lit_carrier() {
        let properties = block_state_properties();
        for original in [false, true] {
            let states = block_states(&properties, original);
            let mut calls = Vec::new();
            assert_eq!(
                register_map_color(&states, |selector, color| {
                    calls.push((selector.to_owned(), color.to_owned()));
                    Ok(())
                }),
                Ok(())
            );
            let expected = [
                "facing=north,lit=false",
                "facing=east,lit=false",
                "facing=south,lit=false",
                "facing=west,lit=false",
                "facing=north,lit=true",
                "facing=east,lit=true",
                "facing=south,lit=true",
                "facing=west,lit=true",
            ];
            assert_eq!(calls.len(), expected.len());
            for (index, (call, properties)) in calls.iter().zip(expected).enumerate() {
                assert_eq!(
                    call.0,
                    format!("saintsdragons:draconic_crucible[{properties}]")
                );
                assert_eq!(call.1, "color_black");
                assert_eq!(
                    states[index].physical,
                    if index < 4 {
                        "minecraft:blast_furnace[lit=false]"
                    } else {
                        "minecraft:blast_furnace[lit=true]"
                    }
                );
            }
        }
    }

    #[test]
    fn state_map_color_refusal_stops_registration_before_later_selectors() {
        let properties = block_state_properties();
        let states = block_states(&properties, false);
        let mut calls = 0;
        assert_eq!(
            register_map_color(&states, |_, _| {
                calls += 1;
                if calls == 3 {
                    Err(RegistrationError::InvalidDefinition)
                } else {
                    Ok(())
                }
            }),
            Err(RegistrationError::InvalidDefinition)
        );
        assert_eq!(calls, 3);
    }

    #[test]
    fn registration_uses_exact_crucible_properties_and_propagates_refusal() {
        let mut calls = 0;
        assert_eq!(
            register_physics(|block, hardness, resistance, tool, sound| {
                calls += 1;
                assert_eq!(block, "saintsdragons:draconic_crucible");
                assert_eq!((hardness, resistance, tool), (5.0, 6.0, true));
                assert_eq!(sound, "minecraft:gold_block");
                Ok(())
            }),
            Ok(())
        );
        assert_eq!(calls, 1);
        assert_eq!(
            register_physics(|_, _, _, _, _| Err(RegistrationError::InvalidDefinition)),
            Err(RegistrationError::InvalidDefinition)
        );
    }
}
