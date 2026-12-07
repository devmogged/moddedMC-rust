use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, RegistrationError, Registry,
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
static KIND: OnceLock<MenuKind> = OnceLock::new();

pub(crate) fn managed_menu() -> Option<(Managed, MenuKind)> {
    Some((*MENUS.get()?, *KIND.get()?))
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let menus = inventory_menu::require_managed()?;
    menus.require_limits()?;
    let _ = MENUS.set(menus);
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

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menus = MENUS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let kind = menus.register(registry, changed, action, valid, accepts, route)?;
    let _ = KIND.set(kind);
    let model = if cfg!(feature = "original-assets") {
        "saintsdragons:block/draconic_crucible"
    } else {
        "minecraft:block/blast_furnace"
    };
    let properties = std::array::from_fn::<_, 8, _>(|index| {
        format!("facing={},lit={}", FACINGS[index % 4], index >= 4)
    });
    let states = std::array::from_fn::<_, 8, _>(|index| State {
        properties: &properties[index],
        physical: if index >= 4 {
            "minecraft:blast_furnace[lit=true]"
        } else {
            "minecraft:blast_furnace[lit=false]"
        },
        model: if cfg!(feature = "original-assets") {
            ""
        } else {
            model
        },
        rotating_model: if cfg!(feature = "original-assets") {
            model
        } else {
            ""
        },
        x: 0,
        y: [0, 90, 180, 270][index % 4],
        orientation: {
            let (sin, cos) = (-((index % 4) as f32) * std::f32::consts::FRAC_PI_4).sin_cos();
            [0.0, sin, 0.0, cos]
        },
        shape: &[],
    });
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
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default()
        .insert(pos);
}

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    if states().is_none() {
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
        positions.clone()
    };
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

#[cfg(test)]
mod tests {
    use super::*;

    fn released_recipes() -> Arc<[Recipe]> {
        macro_rules! released {
            ($($name:literal),+ $(,)?) => {
                ordered_recipes([$(($name.to_owned(), Recipe::parse(include_bytes!(concat!("../resources/data/saintsdragons/recipe/", $name, ".json"))).unwrap())),+])
            };
        }
        released!(
            "blood_tempest_boots",
            "blood_tempest_chestplate",
            "blood_tempest_helmet",
            "blood_tempest_katana",
            "blood_tempest_leggings",
            "dragon_binder_core",
            "dragonheart_alloy",
            "dragonlord_boots",
            "dragonlord_chestplate",
            "dragonlord_helmet",
            "dragonlord_leggings",
            "dragonlord_sword",
            "ignivorus_incubator_block",
            "worldroot_ingot",
        )
    }

    #[test]
    fn stack_automation_tops_up_then_fills_and_respects_physical_slots() {
        let mut machine = Crucible::default();
        let offered = stack("minecraft:raw_iron", 12);
        machine.input[1] = stack("minecraft:raw_iron", 60);
        assert_eq!(machine.insert_stack(Some(0), &offered, 64, false), 0);
        assert_eq!(machine.insert_stack(Some(1), &offered, 64, false), 0);
        assert_eq!(machine.insert_stack(Some(11), &offered, 64, false), 0);
        assert_eq!(machine.insert_stack(None, &offered, 64, false), 12);
        assert_eq!(count(&machine.input[1]), 64);
        assert_eq!(count(&machine.input[0]), 8);

        let different = stack("minecraft:raw_gold", 7);
        assert_eq!(machine.insert_stack(Some(2), &different, 64, false), 0);
        assert_eq!(machine.insert_stack(Some(4), &different, 4, false), 4);
        assert_eq!(count(&machine.input[2]), 4);
        assert!(machine.fuel.is_empty());

        let fuel = stack("minecraft:blaze_powder", 5);
        assert_eq!(machine.insert_stack(Some(1), &fuel, 64, true), 5);
        assert_eq!(count(&machine.fuel), 5);
    }

    #[test]
    fn automation_follows_released_slot_order_and_processing_lock() {
        let mut machine = Crucible::default();
        let fuel = stack("minecraft:blaze_powder", 1);
        let input = stack("minecraft:raw_iron", 1);
        assert!(machine.insert_one(&fuel, 64, true));
        assert!(machine.insert_one(&input, 1, false));
        assert!(machine.insert_one(&input, 1, false));
        assert_eq!(machine.fuel, fuel);
        assert_eq!(machine.input[0], input);
        assert_eq!(machine.input[1], input);
        machine.output = stack("minecraft:iron_ingot", 2);
        assert_eq!(count(machine.automation_slot(0).unwrap()), 2);
        assert_eq!(
            item_id(machine.automation_slot(1).unwrap()),
            Some("minecraft:blaze_powder")
        );
        assert_eq!(
            item_id(machine.automation_slot(2).unwrap()),
            Some("minecraft:raw_iron")
        );
        assert!(machine.automation_slot(11).is_none());
        machine.job = Some(Job {
            result: stack("minecraft:iron_ingot", 1),
            minimum_charge: 1,
            required_heat_level: None,
            cost: 1,
            ticks: 200,
            elapsed: 0,
        });
        assert!(!machine.insert_one(&fuel, 64, true));
        assert!(!machine.insert_one(&input, 64, false));
    }

    #[test]
    fn jaw_transition_follows_processing_lock_for_twenty_ticks() {
        assert_eq!(jaw_clip(false, false), None);
        assert_eq!(jaw_clip(true, true), None);
        assert_eq!(jaw_clip(false, true), Some("close"));
        assert_eq!(jaw_clip(true, false), Some("open"));
        assert_eq!(jaw_end_tick(100), 120);
        assert_eq!(jaw_end_tick(i64::MAX), i64::MAX);
        assert!((jaw_sound_pitch(0.0) - 0.9).abs() < 1e-6);
        assert!((jaw_sound_pitch(0.5) - 0.95).abs() < 1e-6);
        assert!((jaw_sound_pitch(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn placement_faces_the_player() {
        for (yaw, expected) in [
            (0.0, "north"),
            (90.0, "east"),
            (180.0, "south"),
            (-90.0, "west"),
            (360.0, "north"),
        ] {
            assert_eq!(FACINGS[facing_index(yaw)], expected);
        }
    }

    #[test]
    fn menu_projects_consumption_and_lock_in_the_same_state() {
        let mut machine = Crucible {
            charge: 5,
            ..Default::default()
        };
        machine.input[0] = stack("minecraft:raw_iron", 2);
        assert!(machine.access()[GRID[0]].insert);
        assert!(machine.start(
            &[],
            |_| 64,
            |_| Some((stack("minecraft:iron_ingot", 1), 2)),
            |_| None
        ));
        let access = machine.access();
        for slot in GRID {
            assert!(!access[slot].take && !access[slot].insert);
        }
        assert!(access[FUEL].insert && access[FUEL].take);
        assert!(access[OUTPUT].take && !access[OUTPUT].insert);
        assert!(!access[START].take && !access[START].insert);
        let slots = machine.slots().unwrap();
        assert_eq!(count(&decode_stack(slots[GRID[0]].as_deref()).unwrap()), 1);
        assert_eq!(
            item_id(&decode_stack(slots[START].as_deref()).unwrap()),
            Some("minecraft:clock")
        );
        let state = machine.screen_state();
        assert_eq!(state["processing"], Value::Int(1));
        assert_eq!(state["can_start"], Value::Int(0));
        assert_eq!(state["gauge"], Value::Int(21));
        assert_eq!(state["arrow"], Value::Int(0));
        machine.job.as_mut().unwrap().elapsed = 1;
        let state = machine.screen_state();
        assert_eq!(state["arrow"], Value::Int(5));
        assert_eq!(state["bar"], Value::Int(20));
        let pos = Pos {
            x: -320,
            y: -64,
            z: 500,
        };
        assert!(decode_pos(&position_context(pos)) == Some(pos));
        let bare = stack("minecraft:iron_ingot", 1);
        let mut host_encoded = bare.clone();
        host_encoded.insert("components".into(), Value::Compound(HashMap::new()));
        assert!(same_item(&bare, &host_encoded));
    }

    #[test]
    fn screen_gauge_matches_released_tier_segments() {
        assert_eq!(gauge_height(-1), 0);
        assert_eq!(gauge_height(1), 5);
        assert_eq!(gauge_height(5), 21);
        assert_eq!(gauge_height(6), 25);
        assert_eq!(gauge_height(11), 42);
        assert_eq!(gauge_height(12), 45);
        assert_eq!(gauge_height(17), 56);
        assert_eq!(gauge_height(99), 56);
    }

    #[test]
    fn saved_reserved_fuel_restores_before_consuming_the_slot() {
        let mut machine = Crucible {
            reserved_charge: 23,
            reserved_tier: 2,
            fuel: stack("minecraft:coal", 2),
            ..Default::default()
        };
        let bytes = fastnbt::to_bytes(&machine).unwrap();
        machine = fastnbt::from_bytes(&bytes).unwrap();
        machine.store_fuel(|_| Some(1));
        assert_eq!(machine.charge, 11);
        assert_eq!(machine.reserved_charge, 0);
        assert_eq!(machine.reserved_tier, 0);
        assert_eq!(count(&machine.fuel), 2);
        machine.charge = 0;
        machine.store_fuel(|_| Some(1));
        assert_eq!(machine.charge, 5);
        assert_eq!(count(&machine.fuel), 1);
    }

    #[test]
    fn idle_crucible_activates_saved_reserve_even_with_empty_fuel_slot() {
        let mut machine = Crucible {
            reserved_charge: 4,
            reserved_tier: 1,
            ..Default::default()
        };
        assert!(machine.has_waiting_fuel());
        machine.advance(&[], |_| 64, |_| None, |_| None);
        assert_eq!(machine.charge, 4);
        assert_eq!(machine.reserved_charge, 0);
        assert!(!machine.has_waiting_fuel());
    }

    #[test]
    fn processing_uses_live_heat_threshold_but_retains_saved_cost_after_reload() {
        let mut job = Job {
            result: stack("minecraft:iron_ingot", 1),
            minimum_charge: 5,
            required_heat_level: Some(2),
            cost: 2,
            ticks: 2,
            elapsed: 0,
        };
        let reloaded = Thermal {
            capacity: [0, 10, 22, 34],
            cost: [0, 2, 4, 12],
        };
        let mut charge = 11;
        assert!(job.advance_charge(&mut charge, reloaded));
        assert_eq!(charge, 10);
        assert!(!job.advance_charge(&mut charge, reloaded));
        assert_eq!(job.elapsed, 1);
        assert!(job.advance_charge(&mut charge, Thermal::DEFAULT));
        assert_eq!(charge, 9);
        assert_eq!(job.elapsed, 2);
    }

    #[test]
    fn output_acceptance_matches_java_empty_and_merge_rules() {
        let mut machine = Crucible::default();
        let result = stack("minecraft:iron_ingot", 65);
        assert!(!machine.can_accept_result(&Stack::new(), |_| 64));
        assert!(!machine.can_accept_result(&stack("minecraft:iron_ingot", 0), |_| 64));
        assert!(!machine.can_accept_result(&stack("minecraft:air", 1), |_| 64));
        assert!(machine.can_accept_result(&result, |_| 64));
        machine.output = stack("minecraft:iron_ingot", 63);
        assert!(machine.can_accept_result(&stack("minecraft:iron_ingot", 1), |_| 64));
        assert!(!machine.can_accept_result(&stack("minecraft:iron_ingot", 2), |_| 64));
        assert!(!machine.can_accept_result(&stack("minecraft:gold_ingot", 1), |_| 64));
    }

    #[test]
    fn shaped_consumption_restores_container_and_returns_only_excess() {
        let bucket = |_: &Stack| Some(stack("minecraft:bucket", 1));
        let mut one = stack("minecraft:milk_bucket", 1);
        assert!(consume_shaped_input(&mut one, 1, bucket).is_none());
        assert_eq!(item_id(&one), Some("minecraft:bucket"));
        let mut stacked = stack("minecraft:milk_bucket", 2);
        assert_eq!(
            consume_shaped_input(&mut stacked, 2, bucket),
            Some(stack("minecraft:bucket", 1))
        );
        assert_eq!(count(&stacked), 1);
        let mut same = stack("minecraft:bucket", 3);
        assert!(consume_shaped_input(&mut same, 4, bucket).is_none());
        assert_eq!(count(&same), 3);
    }

    #[test]
    fn completed_job_waits_for_output_space_without_spending_more_fuel() {
        let mut machine = Crucible {
            charge: 5,
            ..Default::default()
        };
        machine.input[0] = stack("minecraft:raw_iron", 1);
        assert!(machine.start(
            &[],
            |_| 64,
            |_| Some((stack("minecraft:iron_ingot", 1), 2)),
            |_| None
        ));
        machine.output = stack("minecraft:iron_ingot", 64);
        for _ in 0..5 {
            machine.advance(&[], |_| 64, |_| None, |_| None);
        }
        assert_eq!(machine.charge, 4);
        assert_eq!(count(&machine.output), 64);
        assert!(machine.job.is_some());
        machine.output = stack("minecraft:gold_ingot", 1);
        machine.advance(&[], |_| 64, |_| None, |_| None);
        assert_eq!(item_id(&machine.output), Some("minecraft:gold_ingot"));
        assert!(machine.job.is_some());
        machine.output.clear();
        machine.advance(&[], |_| 64, |_| None, |_| None);
        assert_eq!(machine.charge, 4);
        assert_eq!(item_id(&machine.output), Some("minecraft:iron_ingot"));
        assert_eq!(count(&machine.output), 1);
        assert!(machine.job.is_none());
    }

    #[test]
    fn new_fuel_discards_legacy_reserve_as_in_release() {
        let mut machine = Crucible {
            charge: 1,
            reserved_charge: 5,
            reserved_tier: 1,
            ..Default::default()
        };
        machine.load_fuel(Thermal::DEFAULT, 3);
        assert_eq!(machine.charge, 17);
        assert_eq!(machine.reserved_charge, 0);
        assert_eq!(machine.reserved_tier, 0);
    }

    #[test]
    fn reloadable_thermal_values_validate_every_tier_and_scale_the_gauge() {
        let mut root = serde_json::json!({
            "level_1": {"charge_capacity": 10, "processing_cost": 2},
            "level_2": {"charge_capacity": 22, "processing_cost": 4},
            "level_3": {"charge_capacity": 34, "processing_cost": 12}
        });
        let parse = |root: &serde_json::Value| Thermal::parse(&serde_json::to_vec(root).unwrap());
        let values = parse(&root).unwrap();
        assert_eq!(values.capacity, [0, 10, 22, 34]);
        assert_eq!(values.cost, [0, 2, 4, 12]);
        assert_eq!(gauge_height_with(10, values), 21);
        assert_eq!(gauge_height_with(22, values), 42);
        assert_eq!(gauge_height_with(34, values), 56);
        root["level_3"]["processing_cost"] = 13.into();
        assert!(parse(&root).is_none());
        root["level_3"]["processing_cost"] = 12.into();
        root["level_1"]["charge_capacity"] = 32768.into();
        assert!(parse(&root).is_none());
    }

    #[test]
    fn released_shaped_recipes_match_mirrored_and_translated() {
        let recipes = released_recipes();
        assert_eq!(recipes.len(), 14);
        for recipe in recipes.iter() {
            let Some(pattern) = &recipe.pattern else {
                continue;
            };
            let top = 3 - pattern.len();
            let left = 3 - pattern[0].len();
            let mut grid: [Stack; GRID_SIZE] = Default::default();
            for (row, line) in pattern.iter().enumerate() {
                for (col, code) in line.chars().rev().enumerate() {
                    if let Some(Ingredient::Item { item }) = recipe.key.get(&code) {
                        grid[left + col + (top + row) * 3] = stack(item, 1);
                    }
                }
            }
            assert!(recipe.matches_grid(&grid), "{}", recipe.result.item);
            let empty = grid.iter_mut().find(|stack| stack.is_empty());
            if let Some(empty) = empty {
                *empty = stack("minecraft:dirt", 1);
                assert!(!recipe.matches_grid(&grid), "{}", recipe.result.item);
            }
        }
    }

    #[test]
    fn crucible_uses_the_released_charge_threshold_and_reserves_the_result() {
        let recipes = released_recipes();
        let mut machine = Crucible {
            charge: 11,
            ..Default::default()
        };
        for (slot, item) in [
            (1, "saintsdragons:dragonheart_chunk"),
            (2, "saintsdragons:dragonheart_chunk"),
            (4, "saintsdragons:dragonheart_chunk"),
            (5, "saintsdragons:dragonheart_chunk"),
            (7, "saintsdragons:worldroot_ingot"),
            (8, "saintsdragons:worldroot_ingot"),
        ] {
            machine.input[slot] = stack(item, 2);
        }
        assert!(!machine.start(
            &recipes,
            |_| 64,
            |_| None,
            |id| (id == "minecraft:dragon_breath").then_some(3)
        ));
        assert_eq!(count(&machine.input[1]), 2);
        machine.fuel = stack("minecraft:dragon_breath", 1);
        assert!(machine.start(
            &recipes,
            |_| 64,
            |_| None,
            |id| (id == "minecraft:dragon_breath").then_some(3)
        ));
        assert_eq!(machine.charge, 17);
        assert!(machine.fuel.is_empty());
        assert_eq!(count(&machine.input[1]), 1);
        for _ in 0..1799 {
            machine.advance(
                &recipes,
                |_| 64,
                |_| None,
                |id| (id == "minecraft:dragon_breath").then_some(3),
            );
        }
        assert_eq!(machine.charge, 12);
        assert!(machine.output.is_empty());
        let bytes = fastnbt::to_bytes(&machine).unwrap();
        let mut machine: Crucible = fastnbt::from_bytes(&bytes).unwrap();
        machine.advance(
            &recipes,
            |_| 64,
            |_| None,
            |id| (id == "minecraft:dragon_breath").then_some(3),
        );
        assert_eq!(machine.charge, 11);
        assert_eq!(
            item_id(&machine.output),
            Some("saintsdragons:dragonheart_alloy")
        );
        assert_eq!(count(&machine.output), 2);
        assert!(machine.job.is_none());
        assert_eq!(count(&machine.input[1]), 1);
    }

    #[test]
    fn custom_recipe_priority_then_id_selects_the_released_winner() {
        let recipe = |priority, result| {
            Recipe::parse(
                &serde_json::to_vec(&serde_json::json!({
                    "type": "saintsdragons:draconic_crucible_smelting",
                    "ingredient": {"item": "raw_iron"},
                    "result": {"item": result},
                    "priority": priority,
                }))
                .unwrap(),
            )
            .unwrap()
        };
        let recipes = ordered_recipes([
            ("z:low".into(), recipe(0, "gold_ingot")),
            ("z:high".into(), recipe(5, "copper_ingot")),
            ("a:high".into(), recipe(5, "iron_ingot")),
        ]);
        let mut machine = Crucible {
            charge: 5,
            ..Default::default()
        };
        machine.input[0] = stack("minecraft:raw_iron", 1);
        assert!(machine.start(&recipes, |_| 64, |_| None, |_| None));
        let job = machine.job.unwrap();
        assert_eq!(item_id(&job.result), Some("minecraft:iron_ingot"));
        assert_eq!(job.ticks, 200);
        assert_eq!(job.required_heat_level, Some(1));
    }

    #[test]
    fn recipe_parser_supports_tags_alternatives_and_rejects_invalid_patterns() {
        let mut ingredient: Ingredient =
            serde_json::from_str(r#"[{"item":"stick"},{"tag":"planks"}]"#).unwrap();
        ingredient.normalize();
        let tags =
            |tag: &str, item: &str| tag == "minecraft:planks" && item == "minecraft:oak_planks";
        assert!(ingredient.matches_with("minecraft:stick", &tags));
        assert!(ingredient.matches_with("minecraft:oak_planks", &tags));
        assert!(!ingredient.matches_with("minecraft:stone", &tags));
        let mut value = serde_json::json!({
            "type": "saintsdragons:draconic_crucible",
            "pattern": ["A"], "key": {"A":{"item":"stick"}},
            "result":{"item":"torch"}
        });
        let parse = |v: &serde_json::Value| Recipe::parse(&serde_json::to_vec(v).unwrap());
        assert!(parse(&value).is_some());
        for pattern in [
            serde_json::json!([]),
            serde_json::json!(["AAAA"]),
            serde_json::json!(["A", "AA"]),
            serde_json::json!(["B"]),
            serde_json::json!([" "]),
        ] {
            value["pattern"] = pattern;
            assert!(parse(&value).is_none());
        }
        value["pattern"] = serde_json::json!(["A"]);
        value["required_heat_level"] = 0.into();
        assert!(parse(&value).is_none());
    }
}
