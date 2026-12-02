//! Source-backed portable processing. A proposal never mutates a physical
//! player slot; all debits, results and remainders must fit one saved bag.
use super::*;
use moddedmc_api::stacks::{self, ItemStacks};

pub const PAGE: u8 = 7;
pub const CRAFT_CHOICES: u8 = 8;
pub const STONE_CHOICES: u8 = 9;
pub const CHOICE_TAG: u64 = 200;
pub fn is_choice_page(page: u8) -> bool {
    matches!(page, CRAFT_CHOICES | STONE_CHOICES)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub result: Vec<u8>,
    id: Option<String>,
    serializer: String,
}

pub fn choices(world: World<'_>, bag: &Bag, page: u8) -> Option<Vec<Choice>> {
    let craft = crafting::require().ok()?;
    if page == CRAFT_CHOICES && Operation::Craft.enabled(bag) {
        let grid = bag
            .items
            .get(..9)?
            .iter()
            .map(|stack| match stack {
                Some(raw) if safe_stack(raw) => with_amount(raw, 1),
                None => Some(Vec::new()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        let matches = craft.enumerate_recipes(world, 3, 3, &grid, 45)?.matches;
        Some(
            matches
                .into_iter()
                .filter(ordinary_recipe)
                .map(|recipe| Choice {
                    result: recipe.result,
                    id: recipe.id,
                    serializer: recipe.serializer,
                })
                .collect(),
        )
    } else if page == STONE_CHOICES && Operation::Stonecut.enabled(bag) {
        let input = bag
            .items
            .first()?
            .as_deref()
            .filter(|raw| safe_stack(raw))?;
        Some(
            craft
                .stonecutting_results(world, &with_amount(input, 1)?, 45)?
                .into_iter()
                .filter(|raw| safe_stack(raw))
                .map(|result| Choice {
                    result,
                    id: None,
                    serializer: "minecraft:stonecutting".into(),
                })
                .collect(),
        )
    } else {
        None
    }
}

pub fn execute_choice(
    world: World<'_>,
    bag: &mut Bag,
    page: u8,
    expected: &[Stack],
    choice: &Choice,
) -> Result<(), &'static str> {
    let op = if page == CRAFT_CHOICES {
        Operation::Craft
    } else {
        Operation::Stonecut
    };
    validate_operation(bag, op, expected)?;
    let current = choices(world, bag, page).ok_or("Recipe choices unavailable.")?;
    if !current.iter().any(|candidate| {
        candidate.id == choice.id
            && candidate.serializer == choice.serializer
            && same_stack(
                &Some(candidate.result.clone()),
                &Some(choice.result.clone()),
            )
    }) {
        return Err("Selected recipe changed. Open the recipe list again.");
    }
    let craft = crafting::require().map_err(|_| "Native recipe service unavailable.")?;
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let plan = if page == CRAFT_CHOICES {
        craft_plan(
            &bag.items,
            |_| {
                Some(crafting::RecipeMatch {
                    id: choice.id.clone(),
                    serializer: choice.serializer.clone(),
                    result: choice.result.clone(),
                })
            },
            |raw| craft.remainder(raw),
        )
    } else {
        Some(Plan {
            debits: vec![(0, 1)],
            outputs: vec![choice.result.clone()],
        })
    }
    .ok_or("Selected recipe is unavailable.")?;
    bag.items = plan
        .apply(&bag.items, |raw| stacks.info(raw).map(|i| i.max_count))
        .ok_or("Processing output or remainder does not fit.")?;
    Ok(())
}
pub const COMPACT: u64 = 90;
pub const CRAFT: u64 = 91;
pub const STONECUT: u64 = 92;
pub const SMITH: u64 = 93;
pub const VOID_FILTER: u64 = 94;
pub const ANVIL: u64 = 95;
pub const COOK: u64 = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Compact,
    Craft,
    Stonecut,
    Smith,
    VoidFilter,
    Anvil,
    Cook,
}

impl Operation {
    pub fn from_tag(tag: u64) -> Option<Self> {
        Some(match tag {
            COMPACT => Self::Compact,
            CRAFT => Self::Craft,
            STONECUT => Self::Stonecut,
            SMITH => Self::Smith,
            VOID_FILTER => Self::VoidFilter,
            ANVIL => Self::Anvil,
            COOK => Self::Cook,
            _ => return None,
        })
    }

    fn enabled(self, bag: &Bag) -> bool {
        if self == Self::Cook {
            return cooking_upgrade(bag).is_some();
        }
        bag.upgrades.iter().flatten().any(|raw| {
            let id = single_item_id(raw);
            matches!(
                (self, id.as_deref().and_then(|id| id.strip_prefix(NS))),
                (
                    Self::Compact,
                    Some("compacting_upgrade" | "advanced_compacting_upgrade")
                ) | (Self::Craft, Some("crafting_upgrade"))
                    | (Self::Stonecut, Some("stonecutter_upgrade"))
                    | (Self::Smith, Some("smithing_upgrade"))
                    | (Self::Anvil, Some("anvil_upgrade"))
                    | (
                        Self::VoidFilter,
                        Some("void_upgrade" | "advanced_void_upgrade")
                    )
            )
        })
    }
}

pub fn enabled(bag: &Bag) -> bool {
    [
        Operation::Compact,
        Operation::Craft,
        Operation::Stonecut,
        Operation::Smith,
        Operation::VoidFilter,
        Operation::Anvil,
        Operation::Cook,
    ]
    .into_iter()
    .any(|op| op.enabled(bag))
}

pub fn controls(bag: &Bag) -> impl Iterator<Item = (u8, u64, &'static str, &'static str)> + '_ {
    [
        (
            Operation::Compact,
            46,
            COMPACT,
            "minecraft:iron_block",
            "Compact the item in slot 1",
        ),
        (
            Operation::Craft,
            48,
            CRAFT,
            "minecraft:crafting_table",
            "Choose crafting recipe using slots 1-9 (3x3)",
        ),
        (
            Operation::Stonecut,
            50,
            STONECUT,
            "minecraft:stonecutter",
            "Choose stonecutting recipe for slot 1",
        ),
        (
            Operation::Smith,
            52,
            SMITH,
            "minecraft:smithing_table",
            "Smith slots 1-3: template, base, addition",
        ),
        (
            Operation::VoidFilter,
            47,
            VOID_FILTER,
            "minecraft:lava_bucket",
            "Set void filter from slot 1 (matching stacks deleted); empty clears",
        ),
        (
            Operation::Anvil,
            51,
            ANVIL,
            "minecraft:anvil",
            "Anvil slots 1-2; costs native experience levels",
        ),
        (
            Operation::Cook,
            49,
            COOK,
            "minecraft:furnace",
            "Start cooking slot 1 with fuel in slot 2",
        ),
    ]
    .into_iter()
    .filter_map(|(op, slot, tag, icon, label)| op.enabled(bag).then_some((slot, tag, icon, label)))
}

pub fn icon(id: &str, label: &str) -> Stack {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String(label.into()),
            )])),
        ),
    ]))
    .ok()
}

/// Keep recipe operations away from opaque carrier identities, mod item
/// finishers and container stacks until their complete transaction contracts
/// are available. Native ordinary vanilla recipes are still datapack driven.
pub(super) fn safe_stack(raw: &[u8]) -> bool {
    let Some(fields) = stack_fields(raw) else {
        return false;
    };
    let Some(Value::String(id)) = fields.get("id") else {
        return false;
    };
    if !id.starts_with("minecraft:") || id.ends_with("shulker_box") || id.ends_with("bundle") {
        return false;
    }
    match fields.get("components") {
        None => true,
        Some(Value::Compound(components)) => components.iter().all(|(key, value)| {
            key.starts_with("minecraft:")
                && !matches!(
                    key.as_str(),
                    "minecraft:container"
                        | "minecraft:bundle_contents"
                        | "minecraft:block_entity_data"
                        | "minecraft:entity_data"
                        | "minecraft:bucket_entity_data"
                        | "minecraft:charged_projectiles"
                )
                && (key != "minecraft:custom_data"
                    || matches!(value, Value::Compound(data) if data.is_empty()))
        }),
        _ => false,
    }
}

fn amount(raw: &[u8]) -> Option<u32> {
    match stack_fields(raw)?.get("count")? {
        Value::Int(n) => u32::try_from(*n).ok().filter(|n| *n > 0),
        _ => None,
    }
}

fn with_amount(raw: &[u8], count: u32) -> Option<Vec<u8>> {
    let mut fields = stack_fields(raw)?;
    fields.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
    fastnbt::to_bytes(&fields).ok()
}

fn same_item(a: &[u8], b: &[u8]) -> bool {
    match (stack_fields(a), stack_fields(b)) {
        (Some(mut a), Some(mut b)) => {
            a.remove("count");
            b.remove("count");
            a == b
        }
        _ => false,
    }
}

pub fn has_void(bag: &Bag) -> bool {
    Operation::VoidFilter.enabled(bag)
}

/// A disabled or empty allowlist never destroys items. Identity-bearing and
/// container stacks remain outside all destructive processing.
pub(super) fn void_matches(
    bag: &Bag,
    raw: &[u8],
    mode: filters::VoidMode,
    in_gui: bool,
    native: &impl filters::Native,
) -> bool {
    safe_stack(raw)
        && bag.upgrades.iter().flatten().any(|upgrade| {
            filters::kind(upgrade).is_some_and(|(kind, _, _)| kind == filters::Kind::Void)
                && filters::Filter::read(upgrade).is_some_and(|filter| {
                    filter.enabled
                        && filter.void_mode == mode
                        && (!in_gui || filter.void_in_gui)
                        && filter.matches(raw, &bag.items, &bag.settings, native) == Some(true)
                })
        })
}

/// Record exact post-click preimages. A later click, filter change or upgrade
/// removal cannot cause an unrelated stack to be destroyed.
pub(super) fn schedule_gui_void(
    bag: &mut Bag,
    page: u8,
    before: &[Stack],
    after: &[Stack],
    native: &impl filters::Native,
) {
    if bag.infinity() != 0 {
        return;
    }
    let start = usize::from(if page == PAGE { 0 } else { page }) * PAGE_SIZE;
    for (i, (old, new)) in before.iter().zip(after).enumerate() {
        if same_stack(old, new) {
            continue;
        }
        let index = start + i;
        bag.pending_void.remove(&index);
        if let Some(raw) = new
            && void_matches(bag, raw, filters::VoidMode::Always, true, native)
        {
            bag.pending_void.insert(index, raw.clone());
        }
    }
}

fn drain_gui_void(bag: &mut Bag, native: &impl filters::Native) -> bool {
    let pending = std::mem::take(&mut bag.pending_void);
    let changed = !pending.is_empty();
    for (index, raw) in pending {
        if bag.infinity() == 0
            && bag
                .items
                .get(index)
                .is_some_and(|slot| same_stack(slot, &Some(raw.clone())))
            && void_matches(bag, &raw, filters::VoidMode::Always, true, native)
        {
            bag.items[index] = None;
        }
    }
    changed
}

/// A missing filter is deliberately inert. Never void custom carrier identities
/// or container stacks. Matching includes the complete native components.
pub fn filtered_void(bag: &mut Bag) -> bool {
    let pending = stacks::require()
        .ok()
        .is_some_and(|native| drain_gui_void(bag, &native));
    if !has_void(bag) {
        return pending;
    }
    let Some(filter) = bag.void_filter.as_deref().filter(|raw| safe_stack(raw)) else {
        return pending;
    };
    let mut changed = false;
    for slot in &mut bag.items {
        if slot
            .as_deref()
            .is_some_and(|raw| safe_stack(raw) && same_item(raw, filter))
        {
            *slot = None;
            changed = true;
        }
    }
    changed | pending
}

fn debit(slot: &mut Stack, count: u32) -> Option<()> {
    let raw = slot.as_deref()?;
    let remaining = amount(raw)?.checked_sub(count)?;
    *slot = if remaining == 0 {
        None
    } else {
        Some(with_amount(raw, remaining)?)
    };
    Some(())
}

fn insert(slots: &mut [Stack], raw: &[u8], max: impl Fn(&[u8]) -> Option<u32>) -> Option<()> {
    if !safe_stack(raw) {
        return None;
    }
    let limit = max(raw)?;
    if limit == 0 {
        return None;
    }
    let mut remaining = amount(raw)?;
    for slot in slots
        .iter_mut()
        .filter(|slot| slot.as_deref().is_some_and(|s| same_item(s, raw)))
    {
        let current = amount(slot.as_deref()?)?;
        let moved = remaining.min(limit.saturating_sub(current));
        if moved > 0 {
            *slot = Some(with_amount(raw, current + moved)?);
            remaining -= moved;
        }
        if remaining == 0 {
            return Some(());
        }
    }
    for slot in slots.iter_mut().filter(|slot| slot.is_none()) {
        let moved = remaining.min(limit);
        *slot = Some(with_amount(raw, moved)?);
        remaining -= moved;
        if remaining == 0 {
            return Some(());
        }
    }
    None
}

/// Exact debit plan plus outputs; apply to a clone, then publish only if every
/// remainder and product fits. The caller owns the store lock and persistence.
#[derive(Debug)]
struct Plan {
    debits: Vec<(usize, u32)>,
    outputs: Vec<Vec<u8>>,
}

impl Plan {
    fn apply(self, items: &[Stack], max: impl Fn(&[u8]) -> Option<u32>) -> Option<Vec<Stack>> {
        let mut next = items.to_vec();
        for (slot, count) in self.debits {
            if !safe_stack(next.get(slot)?.as_deref()?) {
                return None;
            }
            debit(next.get_mut(slot)?, count)?;
        }
        for output in self.outputs {
            insert(&mut next, &output, &max)?;
        }
        Some(next)
    }
}

fn ordinary_recipe(recipe: &crafting::RecipeMatch) -> bool {
    matches!(
        recipe.serializer.as_str(),
        "minecraft:crafting_shaped" | "minecraft:crafting_shapeless"
    ) && safe_stack(&recipe.result)
}

fn compact_at(
    items: &[Stack],
    slot: usize,
    side: u8,
    allow_non_reversible: bool,
    matches: impl Fn(u8, &[Vec<u8>]) -> Option<crafting::RecipeMatch>,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Option<Plan> {
    let input = items.get(slot)?.as_deref()?;
    if !safe_stack(input) {
        return None;
    }
    let one = with_amount(input, 1)?;
    let count = u32::from(side) * u32::from(side);
    let recipe = matches(side, &vec![one.clone(); count as usize])?;
    if !ordinary_recipe(&recipe) || same_item(&recipe.result, input) {
        return None;
    }
    let result_one = with_amount(&recipe.result, 1)?;
    let reversible = amount(&recipe.result)? == 1
        && matches(1, std::slice::from_ref(&result_one)).is_some_and(|inverse| {
            ordinary_recipe(&inverse)
                && same_item(&inverse.result, input)
                && amount(&inverse.result) == Some(count)
        });
    if !reversible && !allow_non_reversible {
        return None;
    }
    // Opt-in non-reversible recipes must not introduce compacting loops.
    if allow_non_reversible && compacting_loop(input, result_one, &matches) {
        return None;
    }
    let mut left = count;
    let mut debits = Vec::new();
    for (slot, stack) in items.iter().enumerate() {
        if let Some(raw) = stack.as_deref().filter(|raw| same_item(raw, input)) {
            let take = left.min(amount(raw)?);
            debits.push((slot, take));
            left -= take;
            if left == 0 {
                break;
            }
        }
    }
    if left != 0 {
        return None;
    }
    let mut outputs = vec![recipe.result];
    if let Some(rest) = remainder(&one).filter(|raw| !raw.is_empty()) {
        outputs.extend(std::iter::repeat_n(rest, count as usize));
    }
    Some(Plan { debits, outputs })
}

fn compacting_loop(
    input: &[u8],
    result: Vec<u8>,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Option<crafting::RecipeMatch>,
) -> bool {
    let mut pending = vec![result];
    let mut visited: Vec<Vec<u8>> = Vec::new();
    while let Some(raw) = pending.pop() {
        if same_item(&raw, input) {
            return true;
        }
        if visited.iter().any(|old| same_item(old, &raw)) {
            continue;
        }
        if visited.len() >= 30 {
            return true;
        }
        for side in [2, 3] {
            if let Some(next) = matches(side, &vec![raw.clone(); usize::from(side * side)])
                .filter(ordinary_recipe)
                .and_then(|recipe| with_amount(&recipe.result, 1))
            {
                pending.push(next);
            }
        }
        visited.push(raw);
    }
    false
}

fn compacting_filters(bag: &Bag, in_gui: bool) -> Vec<(bool, filters::Filter)> {
    bag.upgrades
        .iter()
        .flatten()
        .filter_map(|raw| {
            let (kind, advanced, _) = filters::kind(raw)?;
            if kind != filters::Kind::Compacting {
                return None;
            }
            let filter = filters::Filter::read(raw)?;
            (filter.enabled && (!in_gui || filter.compact_in_gui)).then_some((advanced, filter))
        })
        .collect()
}

fn compact_for_slot(
    bag: &Bag,
    slot: usize,
    policies: &[(bool, filters::Filter)],
    native: &impl filters::Native,
    matches: impl Fn(u8, &[Vec<u8>]) -> Option<crafting::RecipeMatch>,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Option<Plan> {
    let input = bag.items.get(slot)?.as_deref()?;
    policies.iter().find_map(|(advanced, filter)| {
        if filter.matches(input, &bag.items, &bag.settings, native) != Some(true) {
            return None;
        }
        let plan = |side| {
            compact_at(
                &bag.items,
                slot,
                side,
                filter.compact_non_reversible,
                &matches,
                &remainder,
            )
        };
        (if *advanced { plan(3) } else { None }).or_else(|| plan(2))
    })
}

/// Compact eligible storage contents in bounded batches. Each conversion
/// must fit in its entirety, including every native crafting remainder.
pub fn automatic_compaction(world: World<'_>, bag: &mut Bag, in_gui: bool) -> bool {
    let policies = compacting_filters(bag, in_gui);
    if policies.is_empty() {
        return false;
    }
    let (Ok(craft), Ok(stacks)) = (crafting::require(), stacks::require()) else {
        return false;
    };
    let lookup = |side, grid: &[Vec<u8>]| craft.match_recipe(world, side, side, grid);
    let remainder = |raw: &[u8]| craft.remainder(raw);
    let max = |raw: &[u8]| stacks.info(raw).map(|i| i.max_count);
    let mut changed = false;
    for _ in 0..64 {
        let next = (0..bag.items.len()).find_map(|slot| {
            compact_for_slot(bag, slot, &policies, &stacks, lookup, remainder)
                .and_then(|plan| plan.apply(&bag.items, max))
        });
        let Some(next) = next else { break };
        bag.items = next;
        changed = true;
    }
    changed
}

fn craft_plan(
    items: &[Stack],
    matches: impl FnOnce(&[Vec<u8>]) -> Option<crafting::RecipeMatch>,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> Option<Plan> {
    let mut grid = Vec::new();
    let mut debits = Vec::new();
    let mut outputs = Vec::new();
    for (slot, stack) in items.get(..9)?.iter().enumerate() {
        if let Some(raw) = stack {
            if !safe_stack(raw) {
                return None;
            }
            let one = with_amount(raw, 1)?;
            if let Some(rest) = remainder(&one).filter(|raw| !raw.is_empty()) {
                outputs.push(rest);
            }
            grid.push(one);
            debits.push((slot, 1));
        } else {
            grid.push(Vec::new());
        }
    }
    if debits.is_empty() {
        return None;
    }
    let recipe = matches(&grid)?;
    if !ordinary_recipe(&recipe) {
        return None;
    }
    outputs.push(recipe.result);
    Some(Plan { debits, outputs })
}

fn validate_operation(bag: &Bag, op: Operation, expected: &[Stack]) -> Result<(), &'static str> {
    if !op.enabled(bag) || !bag.valid() {
        return Err("Required processing upgrade is missing.");
    }
    if bag.items.get(..expected.len()).is_none_or(|current| {
        current.len() != expected.len()
            || current.iter().zip(expected).any(|(a, b)| !same_stack(a, b))
    }) {
        return Err("Processing slots changed. Reopen the backpack.");
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Cooking {
    fuel: u32,
    job: Option<CookJob>,
    experience: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CookJob {
    result: Vec<u8>,
    remaining: u32,
    experience: f32,
}

impl Cooking {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

fn cooking_kind(raw: &[u8]) -> Option<(crafting::CookingKind, bool)> {
    use crafting::CookingKind::{Blasting, Smelting, Smoking};
    Some(match single_item_id(raw)?.strip_prefix(NS)? {
        "smelting_upgrade" => (Smelting, false),
        "auto_smelting_upgrade" => (Smelting, true),
        "smoking_upgrade" => (Smoking, false),
        "auto_smoking_upgrade" => (Smoking, true),
        "blasting_upgrade" => (Blasting, false),
        "auto_blasting_upgrade" => (Blasting, true),
        _ => return None,
    })
}

fn cooking_upgrade(bag: &Bag) -> Option<(crafting::CookingKind, bool)> {
    bag.upgrades
        .iter()
        .flatten()
        .find_map(|raw| cooking_kind(raw))
}

fn cooking_filter(bag: &Bag, fuel: bool) -> Option<filters::Filter> {
    let raw = bag
        .upgrades
        .iter()
        .flatten()
        .find(|raw| cooking_kind(raw).is_some())?;
    filters::Filter::read_for(raw, fuel)
}

pub(super) fn cooking_filter_accepts(
    world: World<'_>,
    upgrade: &[u8],
    raw: &[u8],
    fuel: bool,
) -> bool {
    let Some((kind, true)) = cooking_kind(upgrade) else {
        return false;
    };
    let Ok(craft) = crafting::require() else {
        return false;
    };
    let Some(one) = with_amount(raw, 1) else {
        return false;
    };
    if fuel {
        craft
            .cooking_fuel(kind, &one)
            .is_some_and(|(ticks, _)| ticks > 0)
    } else {
        craft.cooking_recipe(world, kind, &one).is_some()
    }
}

pub(super) fn native_cooking_view(bag: &Bag) -> bool {
    stack_effects::base_limit(&bag.upgrades) == 64 && cooking_upgrade(bag).is_some()
}

pub(super) fn fits_native(raw: &[u8], stacks: ItemStacks) -> bool {
    amount(raw)
        .zip(with_amount(raw, 1).and_then(|template| stacks.info(&template)))
        .is_some_and(|(count, info)| count <= info.max_count)
}

pub fn same_cooking_upgrade(old: &Bag, new: &[Stack]) -> bool {
    let mut trial = old.clone();
    trial.upgrades.clone_from_slice(new);
    cooking_upgrade(old) == cooking_upgrade(&trial)
}

fn cooking_start(world: World<'_>, bag: &mut Bag, automatic: bool) -> bool {
    let (Ok(craft), Ok(stacks)) = (crafting::require(), stacks::require()) else {
        return false;
    };
    start_cooking_with(
        bag,
        automatic,
        |kind, raw| craft.cooking_recipe(world, kind, raw),
        |kind, raw| craft.cooking_fuel(kind, raw),
        |raw| stacks.info(raw).map(|i| i.max_count),
        &stacks,
    )
}

fn start_cooking_with(
    bag: &mut Bag,
    automatic: bool,
    recipe: impl Fn(crafting::CookingKind, &[u8]) -> Option<crafting::CookingRecipe>,
    fuel_lookup: impl Fn(crafting::CookingKind, &[u8]) -> Option<(u32, Vec<u8>)>,
    max: impl Fn(&[u8]) -> Option<u32>,
    native: &impl filters::Native,
) -> bool {
    let Some((kind, auto)) = cooking_upgrade(bag) else {
        return false;
    };
    if bag.cooking.busy() || bag.infinity() != 0 || automatic && !auto {
        return false;
    }
    let policies = if auto {
        let (Some(input), Some(fuel)) = (cooking_filter(bag, false), cooking_filter(bag, true))
        else {
            return false;
        };
        if !input.enabled {
            return false;
        }
        Some((input, fuel))
    } else {
        None
    };
    let candidates = if automatic { bag.items.len() } else { 1 };
    for input_slot in 0..candidates {
        let Some(input) = bag
            .items
            .get(input_slot)
            .and_then(Option::as_deref)
            .filter(|raw| safe_stack(raw))
        else {
            continue;
        };
        let Some(one) = with_amount(input, 1) else {
            continue;
        };
        if policies
            .as_ref()
            .is_some_and(|(input, _)| !input.cooking_matches(&one, false, native))
        {
            continue;
        }
        let Some(recipe) = recipe(kind, &one).filter(|recipe| safe_stack(&recipe.result)) else {
            continue;
        };
        let mut fuel = bag.cooking.fuel;
        let mut debits = vec![(input_slot, 1)];
        let mut outputs = Vec::new();
        for (slot, raw) in bag.items.iter().enumerate() {
            if fuel >= recipe.ticks {
                break;
            }
            if slot == input_slot || !automatic && slot != 1 {
                continue;
            }
            let Some(raw) = raw.as_deref().filter(|raw| safe_stack(raw)) else {
                continue;
            };
            let Some(one) = with_amount(raw, 1) else {
                continue;
            };
            if policies
                .as_ref()
                .is_some_and(|(_, fuel)| !fuel.cooking_matches(&one, true, native))
            {
                continue;
            }
            let Some((burn, remainder)) = fuel_lookup(kind, &one).filter(|(burn, _)| *burn != 0)
            else {
                continue;
            };
            let Some(count) = amount(raw) else { continue };
            let take = count.min((recipe.ticks - fuel).div_ceil(burn));
            fuel = fuel.saturating_add(take.saturating_mul(burn));
            debits.push((slot, take));
            if !remainder.is_empty() {
                outputs.extend(std::iter::repeat_n(remainder, take as usize));
            }
        }
        if fuel < recipe.ticks {
            continue;
        }
        let Some(next) = (Plan { debits, outputs }).apply(&bag.items, &max) else {
            continue;
        };
        // Reserve the complete input and native fuel budget in the same saved
        // record; a blocked output stays in the job until there is room.
        bag.items = next;
        bag.cooking.fuel = fuel - recipe.ticks;
        bag.cooking.job = Some(CookJob {
            result: recipe.result,
            remaining: recipe.ticks,
            experience: recipe.experience,
        });
        return true;
    }
    false
}

/// Advance only while carried and loaded. Returns whether a durable save is
/// necessary and the whole experience points earned by a completed result.
pub fn cooking_tick(world: World<'_>, bag: &mut Bag, ticks: u32) -> (bool, u32) {
    if cooking_upgrade(bag).is_some_and(|(_, auto)| auto)
        && !cooking_filter(bag, false).is_some_and(|filter| filter.enabled)
    {
        return (false, 0);
    }
    if bag.cooking.job.is_none() {
        if cooking_start(world, bag, true) {
            return (true, 0);
        }
        return (burn_idle_fuel(&mut bag.cooking, ticks), 0);
    }
    let Ok(stacks) = stacks::require() else {
        return (false, 0);
    };
    advance_cooking(bag, ticks, |raw| stacks.info(raw).map(|i| i.max_count))
}

fn burn_idle_fuel(cooking: &mut Cooking, ticks: u32) -> bool {
    let old = cooking.fuel;
    cooking.fuel = old.saturating_sub(ticks);
    old != cooking.fuel
}

fn advance_cooking(bag: &mut Bag, ticks: u32, max: impl Fn(&[u8]) -> Option<u32>) -> (bool, u32) {
    let Some(job) = bag.cooking.job.as_mut() else {
        return (false, 0);
    };
    let old = job.remaining;
    job.remaining = old.saturating_sub(ticks);
    if job.remaining != 0 {
        return (true, 0);
    }
    // The job already reserved its own burn time. Any additional elapsed
    // loaded time consumes surplus fuel, even while the output is blocked.
    let excess = ticks.saturating_sub(old);
    let mut items = bag.items.clone();
    if insert(&mut items, &job.result, max).is_none() {
        let burned = burn_idle_fuel(&mut bag.cooking, excess);
        return (old != 0 || burned, 0);
    }
    bag.items = items;
    bag.cooking.experience += job.experience;
    let xp = bag.cooking.experience.floor() as u32;
    bag.cooking.experience -= xp as f32;
    bag.cooking.job = None;
    burn_idle_fuel(&mut bag.cooking, excess);
    (true, xp)
}

pub fn execute_anvil(
    world: World<'_>,
    player: moddedmc_api::Player<'_>,
    store: &mut Store,
    id: u64,
    expected: &[Stack],
) -> Result<(), &'static str> {
    let bag = store.bags.get(&id).ok_or("Backpack is missing.")?;
    validate_operation(bag, Operation::Anvil, expected)?;
    let base = bag
        .items
        .first()
        .and_then(Option::as_deref)
        .filter(|raw| safe_stack(raw))
        .ok_or("Put an anvil base item in slot 1.")?
        .to_vec();
    let addition = bag
        .items
        .get(1)
        .and_then(Option::as_deref)
        .unwrap_or_default()
        .to_vec();
    if !addition.is_empty() && !safe_stack(&addition) {
        return Err("Invalid anvil addition.");
    }
    let craft = crafting::require().map_err(|_| "Native anvil service unavailable.")?;
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let preview = craft
        .anvil_result(player, &base, &addition, None)
        .ok_or("No native anvil result for these inputs.")?;
    let committed = craft.anvil_commit(player, &base, &addition, None, |result| {
        if result.levels != preview.levels
            || result.base_count != preview.base_count
            || result.addition_count != preview.addition_count
            || !same_stack(&Some(result.result.clone()), &Some(preview.result.clone()))
        {
            return false;
        }
        let mut debits = vec![(0, u32::from(result.base_count))];
        if result.addition_count != 0 {
            debits.push((1, u32::from(result.addition_count)));
        }
        let plan = Plan {
            debits,
            outputs: vec![result.result],
        };
        let Some(bag) = store.bags.get_mut(&id) else {
            return false;
        };
        let Some(next) = plan.apply(&bag.items, |raw| stacks.info(raw).map(|i| i.max_count)) else {
            return false;
        };
        bag.items = next;
        write(world, store)
    });
    if committed {
        player.action_bar(&format!("Anvil complete ({} levels).", preview.levels));
        Ok(())
    } else {
        Err("Anvil failed: insufficient levels, output space or persistence.")
    }
}

pub fn execute(
    world: World<'_>,
    bag: &mut Bag,
    op: Operation,
    expected: &[Stack],
) -> Result<(), &'static str> {
    validate_operation(bag, op, expected)?;
    if op == Operation::Cook {
        return cooking_start(world, bag, false)
            .then_some(())
            .ok_or("Cooking needs a valid input, enough native fuel, and an idle upgrade.");
    }
    if op == Operation::VoidFilter {
        bag.void_filter = match bag.items.first().and_then(Option::as_deref) {
            None => None,
            Some(raw) if safe_stack(raw) => with_amount(raw, 1),
            Some(_) => return Err("This item cannot be used as a void filter."),
        };
        return Ok(());
    }
    let craft = crafting::require().map_err(|_| "Native recipe service unavailable.")?;
    let stacks: ItemStacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let max = |raw: &[u8]| stacks.info(raw).map(|i| i.max_count);
    let remainder = |raw: &[u8]| craft.remainder(raw);
    let plan = match op {
        Operation::Compact => {
            let lookup = |side, grid: &[Vec<u8>]| craft.match_recipe(world, side, side, grid);
            compact_for_slot(
                bag,
                0,
                &compacting_filters(bag, false),
                &stacks,
                lookup,
                remainder,
            )
        }
        Operation::Craft => craft_plan(
            &bag.items,
            |grid| craft.match_recipe(world, 3, 3, grid),
            remainder,
        ),
        Operation::Stonecut => (|| {
            let one = with_amount(bag.items.first()?.as_deref()?, 1)?;
            if !safe_stack(&one) {
                return None;
            }
            let mut results = craft.stonecutting_results(world, &one, 2)?;
            if results.len() != 1 {
                return None;
            }
            Some(Plan {
                debits: vec![(0, 1)],
                outputs: vec![results.pop()?],
            })
        })(),
        Operation::Smith => (|| {
            let inputs: Vec<_> = bag
                .items
                .get(..3)?
                .iter()
                .map(|s| with_amount(s.as_deref()?, 1))
                .collect::<Option<_>>()?;
            if !inputs.iter().all(|s| safe_stack(s)) {
                return None;
            }
            let result = craft.smithing_result(world, &inputs[0], &inputs[1], &inputs[2])?;
            Some(Plan {
                debits: vec![(0, 1), (1, 1), (2, 1)],
                outputs: vec![result],
            })
        })(),
        Operation::VoidFilter | Operation::Anvil | Operation::Cook => unreachable!(),
    }
    .ok_or("No supported recipe for these inputs (stonecutting needs one unambiguous result).")?;
    bag.items = plan
        .apply(&bag.items, max)
        .ok_or("Processing output or remainder does not fit.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct CookingNative;
    impl filters::Native for CookingNative {
        fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
            Some(same_stack(&filters::ghost(a), &filters::ghost(b)))
        }
        fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
            Some(false)
        }
    }
    fn stack(id: &str, count: u32) -> Vec<u8> {
        with_amount(marker(id).as_deref().unwrap(), count).unwrap()
    }
    fn recipe(id: &str, count: u32) -> crafting::RecipeMatch {
        crafting::RecipeMatch {
            result: stack(id, count),
            serializer: "minecraft:crafting_shaped".into(),
            id: None,
        }
    }
    #[test]
    fn all_six_cooking_upgrades_select_the_native_kind_and_mode() {
        use crafting::CookingKind::*;
        for (name, kind, auto) in [
            ("smelting_upgrade", Smelting, false),
            ("auto_smelting_upgrade", Smelting, true),
            ("smoking_upgrade", Smoking, false),
            ("auto_smoking_upgrade", Smoking, true),
            ("blasting_upgrade", Blasting, false),
            ("auto_blasting_upgrade", Blasting, true),
        ] {
            let mut bag = Bag::new(0);
            bag.upgrades[0] = marker(&format!("{NS}{name}"));
            assert_eq!(cooking_upgrade(&bag), Some((kind, auto)));
        }
    }

    #[test]
    fn automatic_cooking_uses_separate_input_and_fuel_policies() {
        let mut bag = Bag::new(0);
        let raw = stack("sophisticatedbackpacks:auto_smelting_upgrade", 1);
        bag.upgrades[0] = Some(raw.clone());
        bag.items[0] = Some(stack("minecraft:gold_ore", 1));
        bag.items[1] = Some(stack("minecraft:iron_ore", 1));
        bag.items[2] = Some(stack("minecraft:coal", 1));
        bag.items[3] = Some(stack("minecraft:charcoal", 1));
        let recipe = |_, raw: &[u8]| {
            let id = match item_id(raw)?.as_str() {
                "minecraft:iron_ore" => "minecraft:iron_ingot",
                "minecraft:gold_ore" => "minecraft:gold_ingot",
                _ => return None,
            };
            Some(crafting::CookingRecipe {
                id: id.into(),
                result: stack(id, 1),
                ticks: 200,
                experience: 0.0,
            })
        };
        let fuel = |_, raw: &[u8]| {
            matches!(
                item_id(raw)?.as_str(),
                "minecraft:coal" | "minecraft:charcoal"
            )
            .then_some((1600, Vec::new()))
        };
        let start = |bag: &mut Bag| {
            start_cooking_with(bag, true, recipe, fuel, |_| Some(64), &CookingNative)
        };
        assert!(!start(&mut bag)); // empty input allowlist
        let mut inputs = filters::Filter::read(&raw).unwrap();
        assert_eq!(inputs.templates.len(), 8);
        assert!(inputs.set_template(0, bag.items[1].as_deref()));
        let raw = inputs.write(&raw).unwrap();
        let mut fuels = filters::Filter::read_for(&raw, true).unwrap();
        assert_eq!(fuels.templates.len(), 4);
        bag.upgrades[0] = Some(raw.clone());
        let mut unrestricted_fuel = bag.clone();
        assert!(start(&mut unrestricted_fuel));
        assert!(unrestricted_fuel.items[2].is_none());
        assert!(fuels.set_template(0, bag.items[3].as_deref()));
        let raw = fuels.write_for(&raw, true).unwrap();
        assert_eq!(filters::Filter::read(&raw), Some(inputs.clone()));
        assert_eq!(filters::Filter::read_for(&raw, true), Some(fuels));
        bag.upgrades[0] = Some(raw.clone());
        let mut disabled = bag.clone();
        inputs.enabled = false;
        disabled.upgrades[0] = inputs.write(&raw);
        assert!(!start(&mut disabled));
        assert!(start(&mut bag));
        assert!(bag.items[0].is_some());
        assert!(bag.items[1].is_none());
        assert!(bag.items[2].is_some());
        assert!(bag.items[3].is_none());
        assert_eq!(
            item_id(&bag.cooking.job.unwrap().result).as_deref(),
            Some("minecraft:iron_ingot")
        );
    }

    #[test]
    fn cooking_reserves_fuel_remainder_and_input_once_across_reload() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker("sophisticatedbackpacks:smelting_upgrade");
        bag.items[0] = Some(stack("minecraft:iron_ore", 2));
        bag.items[1] = Some(stack("minecraft:lava_bucket", 1));
        let lookup = |kind, raw: &[u8]| {
            assert_eq!(kind, crafting::CookingKind::Smelting);
            (item_id(raw).as_deref() == Some("minecraft:iron_ore")).then(|| {
                crafting::CookingRecipe {
                    id: "test:iron".into(),
                    result: stack("minecraft:iron_ingot", 1),
                    ticks: 200,
                    experience: 0.7,
                }
            })
        };
        let fuel = |_, raw: &[u8]| {
            (item_id(raw).as_deref() == Some("minecraft:lava_bucket"))
                .then(|| (20000, stack("minecraft:bucket", 1)))
        };
        assert!(!start_cooking_with(
            &mut bag,
            true,
            lookup,
            fuel,
            |_| Some(64),
            &CookingNative
        ));
        assert!(start_cooking_with(
            &mut bag,
            false,
            lookup,
            fuel,
            |_| Some(64),
            &CookingNative
        ));
        assert_eq!(bag.cooking.fuel, 19800);
        assert_eq!(amount(bag.items[0].as_deref().unwrap()), Some(1));
        assert!(
            bag.items
                .iter()
                .flatten()
                .any(|raw| item_id(raw).as_deref() == Some("minecraft:bucket"))
        );
        assert!(!start_cooking_with(
            &mut bag,
            false,
            lookup,
            fuel,
            |_| Some(64),
            &CookingNative,
        ));
        let mut bag: Bag = serde_json::from_slice(&serde_json::to_vec(&bag).unwrap()).unwrap();
        assert_eq!(advance_cooking(&mut bag, 199, |_| Some(64)), (true, 0));
        assert!(bag.cooking.busy());
        assert_eq!(advance_cooking(&mut bag, 1, |_| Some(64)), (true, 0));
        assert!(!bag.cooking.busy());
        assert!(
            bag.items
                .iter()
                .flatten()
                .any(|raw| item_id(raw).as_deref() == Some("minecraft:iron_ingot"))
        );
    }

    #[test]
    fn full_backpack_retains_completed_cooking_job_until_output_fits() {
        let mut bag = Bag::new(0);
        bag.items.fill(Some(stack("minecraft:stone", 64)));
        bag.cooking.job = Some(CookJob {
            result: stack("minecraft:iron_ingot", 1),
            remaining: 1,
            experience: 1.2,
        });
        assert_eq!(advance_cooking(&mut bag, 1, |_| Some(64)), (true, 0));
        assert!(bag.cooking.busy());
        assert_eq!(advance_cooking(&mut bag, 20, |_| Some(64)), (false, 0));
        bag.items[0] = None;
        assert_eq!(advance_cooking(&mut bag, 20, |_| Some(64)), (true, 1));
        assert!(!bag.cooking.busy());
        assert_eq!(
            item_id(bag.items[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:iron_ingot")
        );
    }

    #[test]
    fn surplus_fuel_burns_during_loaded_idle_and_blocked_output() {
        let mut bag = Bag::new(0);
        bag.cooking.fuel = 45;
        assert!(burn_idle_fuel(&mut bag.cooking, 20));
        assert_eq!(bag.cooking.fuel, 25);
        bag.items.fill(Some(stack("minecraft:stone", 64)));
        bag.cooking.job = Some(CookJob {
            result: stack("minecraft:iron_ingot", 1),
            remaining: 5,
            experience: 1.0,
        });
        assert_eq!(advance_cooking(&mut bag, 20, |_| Some(64)), (true, 0));
        assert_eq!(bag.cooking.fuel, 10);
        assert_eq!(advance_cooking(&mut bag, 20, |_| Some(64)), (true, 0));
        assert_eq!(bag.cooking.fuel, 0);
        assert_eq!(advance_cooking(&mut bag, 20, |_| Some(64)), (false, 0));
        bag.items[0] = None;
        assert_eq!(advance_cooking(&mut bag, 20, |_| Some(64)), (true, 1));
    }

    #[test]
    fn voiding_requires_explicit_filter_and_retains_nonmatching_stacks() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker("sophisticatedbackpacks:void_upgrade");
        bag.items[0] = Some(stack("minecraft:cobblestone", 64));
        bag.items[1] = Some(stack("minecraft:diamond", 1));
        assert!(!filtered_void(&mut bag));
        bag.void_filter = marker("minecraft:cobblestone");
        assert!(filtered_void(&mut bag));
        assert!(bag.items[0].is_none());
        assert_eq!(
            item_id(bag.items[1].as_deref().unwrap()).as_deref(),
            Some("minecraft:diamond")
        );
    }
    #[test]
    fn reversible_compacting_debits_across_slots_and_keeps_remainders() {
        let items = vec![
            Some(stack("minecraft:gold_ingot", 5)),
            Some(stack("minecraft:gold_ingot", 7)),
            None,
        ];
        let plan = compact_at(
            &items,
            0,
            3,
            false,
            |side, grid| {
                assert_eq!(grid.len(), usize::from(side * side));
                Some(if side == 3 {
                    recipe("minecraft:gold_block", 1)
                } else {
                    recipe("minecraft:gold_ingot", 9)
                })
            },
            |_| None,
        )
        .unwrap();
        let result = plan.apply(&items, |_| Some(64)).unwrap();
        assert_eq!(
            result
                .iter()
                .flatten()
                .filter(|s| item_id(s).as_deref() == Some("minecraft:gold_ingot"))
                .map(|s| amount(s).unwrap())
                .sum::<u32>(),
            3
        );
        assert!(
            result
                .iter()
                .flatten()
                .any(|s| item_id(s).as_deref() == Some("minecraft:gold_block"))
        );
        assert!(
            compact_at(
                &items,
                0,
                3,
                false,
                |_, _| Some(recipe("minecraft:gold_block", 1)),
                |_| None
            )
            .is_none()
        );
    }
    #[test]
    fn non_reversible_compaction_requires_opt_in_and_rejects_recipe_loops() {
        let items = vec![Some(stack("minecraft:clay_ball", 5)), None];
        let lookup = |side, grid: &[Vec<u8>]| {
            (side == 2 && item_id(&grid[0]).as_deref() == Some("minecraft:clay_ball"))
                .then(|| recipe("minecraft:clay", 1))
        };
        assert!(compact_at(&items, 0, 2, false, lookup, |_| None).is_none());
        let plan = compact_at(&items, 0, 2, true, lookup, |_| None).unwrap();
        let result = plan.apply(&items, |_| Some(64)).unwrap();
        assert_eq!(amount(result[0].as_deref().unwrap()), Some(1));
        assert_eq!(
            item_id(result[1].as_deref().unwrap()).as_deref(),
            Some("minecraft:clay")
        );
        let cycle = |side, grid: &[Vec<u8>]| {
            if side != 2 {
                return None;
            }
            match item_id(&grid[0]).as_deref() {
                Some("minecraft:clay_ball") => Some(recipe("minecraft:clay", 1)),
                Some("minecraft:clay") => Some(recipe("minecraft:clay_ball", 4)),
                _ => None,
            }
        };
        assert!(compact_at(&items, 0, 2, true, cycle, |_| None).is_none());
    }

    #[test]
    fn compaction_settings_gate_gui_and_match_persisted_filter() {
        struct Native;
        impl filters::Native for Native {
            fn components(&self, _: &[u8], _: &[u8], _: bool, _: bool) -> Option<bool> {
                Some(false)
            }
            fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
                Some(false)
            }
        }
        let mut bag = Bag::new(0);
        let upgrade = stack("sophisticatedbackpacks:compacting_upgrade", 1);
        bag.upgrades[0] = Some(upgrade.clone());
        bag.items[0] = Some(stack("minecraft:clay_ball", 4));
        assert!(compacting_filters(&bag, true).is_empty());
        let mut filter = filters::Filter::read(&upgrade).unwrap();
        assert!(!filter.compact_non_reversible);
        assert!(!filter.compact_in_gui);
        filter.compact_non_reversible = true;
        filter.compact_in_gui = true;
        filter.allow = true;
        assert!(filter.set_template(0, Some(&stack("minecraft:clay_ball", 1))));
        bag.upgrades[0] = filter.write(&upgrade);
        let policies = compacting_filters(&bag, true);
        assert_eq!(policies.len(), 1);
        assert_eq!(policies[0].1, filter);
        let lookup = |side, _: &[Vec<u8>]| (side == 2).then(|| recipe("minecraft:clay", 1));
        assert!(compact_for_slot(&bag, 0, &policies, &Native, lookup, |_| None).is_some());
        bag.items[0] = Some(stack("minecraft:stone", 4));
        assert!(compact_for_slot(&bag, 0, &policies, &Native, lookup, |_| None).is_none());
    }

    #[test]
    fn no_space_for_all_outputs_rolls_back_entire_recipe() {
        let items = vec![
            Some(stack("minecraft:milk_bucket", 2)),
            Some(stack("minecraft:stone", 64)),
        ];
        let plan = Plan {
            debits: vec![(0, 1)],
            outputs: vec![stack("minecraft:cake", 1), stack("minecraft:bucket", 1)],
        };
        assert!(plan.apply(&items, |_| Some(64)).is_none());
        assert_eq!(amount(items[0].as_deref().unwrap()), Some(2));
    }
    #[test]
    fn crafting_consumes_only_occupied_grid_cells_and_conserves_remainder() {
        let mut items = vec![None; 9];
        items[0] = Some(stack("minecraft:milk_bucket", 1));
        items[4] = Some(stack("minecraft:sugar", 3));
        let plan = craft_plan(
            &items,
            |grid| {
                assert_eq!(grid.iter().filter(|s| !s.is_empty()).count(), 2);
                Some(recipe("minecraft:cake", 1))
            },
            |raw| {
                (item_id(raw).as_deref() == Some("minecraft:milk_bucket"))
                    .then(|| stack("minecraft:bucket", 1))
            },
        )
        .unwrap();
        let result = plan.apply(&items, |_| Some(64)).unwrap();
        assert!(
            result
                .iter()
                .flatten()
                .any(|s| item_id(s).as_deref() == Some("minecraft:bucket"))
        );
        assert!(
            result
                .iter()
                .flatten()
                .any(|s| item_id(s).as_deref() == Some("minecraft:cake"))
        );
        assert_eq!(amount(result[4].as_deref().unwrap()), Some(2));
    }
}
