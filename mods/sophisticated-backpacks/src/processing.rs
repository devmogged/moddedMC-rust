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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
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
pub const CRAFT: u64 = 91;
pub const STONECUT: u64 = 92;
pub const SMITH: u64 = 93;
pub const VOID_FILTER: u64 = 94;
pub const ANVIL: u64 = 95;
pub const COOK: u64 = 96;
pub const ANVIL_FIRST_PAGE: u8 = 84;
pub const ANVIL_OPEN: u64 = 420;
pub const ANVIL_TAKE: u64 = 427;
pub const RECIPE_SHIFT: u64 = 1_060;
const SHIFT_STORAGE: &str = "sophisticatedcore:shift_click_into_storage";
pub const CRAFT_FIRST_PAGE: u8 = 97;
pub const CRAFT_OPEN: u64 = 440;
pub const CRAFT_TAKE: u64 = 447;
pub const CRAFT_REFILL: u64 = 448;
pub const CRAFT_NEXT: u64 = 449;
pub const GRID_SLOTS: [usize; 9] = [0, 1, 2, 9, 10, 11, 18, 19, 20];
const CRAFT_DATA: &str = "sophisticatedbackpacks:crafting";

pub fn craft_index(page: u8) -> Option<usize> {
    page.checked_sub(CRAFT_FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct CraftGrid {
    pub slots: [Stack; 9],
    #[serde(default)]
    pub refill: bool,
    #[serde(default)]
    selected: Option<Choice>,
}

impl CraftGrid {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some("sophisticatedbackpacks:crafting_upgrade") {
            return None;
        }
        let state: Self = match tank::field(raw, CRAFT_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                serde_json::from_slice(&bytes.iter().map(|&v| v as u8).collect::<Vec<_>>()).ok()?
            }
            _ => return None,
        };
        state
            .slots
            .iter()
            .flatten()
            .all(|raw| safe_stack(raw) && amount(raw).is_some())
            .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        tank::set_field(
            raw,
            CRAFT_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                serde_json::to_vec(self)
                    .ok()?
                    .into_iter()
                    .map(|v| v as i8)
                    .collect(),
            )),
        )
    }

    pub fn replace_inputs(&mut self, before: &[Stack], slots: &[Stack]) -> bool {
        if before.len() != 9
            || slots.len() != 9
            || before
                .iter()
                .zip(&self.slots)
                .any(|(a, b)| !same_stack(a, b))
            || slots
                .iter()
                .flatten()
                .any(|raw| !safe_stack(raw) || amount(raw).is_none())
        {
            return false;
        }
        self.slots.clone_from_slice(slots);
        true
    }

    pub(super) fn previews(&self, world: World<'_>) -> Option<Vec<Choice>> {
        let grid = self
            .slots
            .iter()
            .map(|slot| match slot {
                Some(raw) => with_amount(raw, 1),
                None => Some(Vec::new()),
            })
            .collect::<Option<Vec<_>>>()?;
        let recipes = crafting::require()
            .ok()?
            .enumerate_recipes(world, 3, 3, &grid, 45)?
            .matches
            .into_iter()
            .filter(ordinary_recipe);
        Some(
            recipes
                .map(|recipe| Choice {
                    result: recipe.result,
                    id: recipe.id,
                    serializer: recipe.serializer,
                })
                .collect(),
        )
    }

    pub(super) fn selected_index(&self, choices: &[Choice]) -> usize {
        self.selected
            .as_ref()
            .and_then(|selected| {
                choices.iter().position(|choice| {
                    if selected.id.is_some() {
                        selected.id == choice.id
                    } else {
                        choice.id.is_none()
                            && selected.serializer == choice.serializer
                            && same_stack(
                                &Some(selected.result.clone()),
                                &Some(choice.result.clone()),
                            )
                    }
                })
            })
            .unwrap_or(0)
    }

    fn select_next(&mut self, choices: &[Choice]) -> bool {
        if choices.len() < 2 {
            return false;
        }
        let index = self.selected_index(choices);
        self.selected = Some(choices[(index + 1) % choices.len()].clone());
        true
    }

    #[cfg(test)]
    fn apply(
        &self,
        choice: &Choice,
        items: &[Stack],
        remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
        max: impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<(Self, Vec<Stack>)> {
        self.apply_with_refill(choice, items, remainder, max, 64u32, |items, raw| {
            take_grid_ingredient(items, raw, &same_item)
        })
    }

    #[cfg(test)]
    fn apply_with_refill(
        &self,
        choice: &Choice,
        items: &[Stack],
        remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
        max: impl Fn(&[u8]) -> Option<u32>,
        storage: impl Into<RecipeStorage>,
        mut refill: impl FnMut(&mut [Stack], &[u8]) -> Option<bool>,
    ) -> Option<(Self, Vec<Stack>)> {
        let storage = storage.into();
        let (next, mut items) = self.apply_inputs(items, remainder, &max, storage, &mut refill)?;
        storage.insert(&mut items, &choice.result, same_item, &max)?;
        Some((next, items))
    }

    fn apply_inputs(
        &self,
        items: &[Stack],
        remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
        max: &impl Fn(&[u8]) -> Option<u32>,
        storage: RecipeStorage,
        mut refill: impl FnMut(&mut [Stack], &[u8]) -> Option<bool>,
    ) -> Option<(Self, Vec<Stack>)> {
        let mut next = self.clone();
        let mut items = items.to_vec();
        if self.slots.iter().all(Option::is_none) {
            return None;
        }
        for slot in &mut next.slots {
            let Some(raw) = slot.as_deref() else { continue };
            let rest = remainder(&with_amount(raw, 1)?).filter(|raw| !raw.is_empty());
            if self.refill && rest.is_none() && refill(&mut items, raw)? {
                continue;
            }
            debit(slot, 1)?;
            if let Some(rest) = rest {
                if slot.is_none() && safe_stack(&rest) && amount(&rest)? <= max(&rest)? {
                    *slot = Some(rest);
                } else if let Some(raw) = slot.as_deref().filter(|raw| same_item(raw, &rest)) {
                    let total = amount(raw)?.checked_add(amount(&rest)?)?;
                    if total <= max(raw)? {
                        *slot = Some(with_amount(raw, total)?);
                    } else {
                        storage.insert(&mut items, &rest, same_item, max)?;
                    }
                } else {
                    storage.insert(&mut items, &rest, same_item, max)?;
                }
            }
        }
        Some((next, items))
    }
}

#[derive(Clone, Copy)]
struct RecipeStorage {
    base: u32,
    infinity: u8,
    admin: bool,
}

#[derive(Clone, Copy)]
pub(super) enum OutputTarget {
    Backpack,
    Cursor,
    Inventory,
    Shift { storage_first: bool },
}

impl OutputTarget {
    pub(super) fn for_recipe(self, upgrade: &Stack) -> Self {
        if matches!(self, Self::Inventory) {
            Self::Shift {
                storage_first: upgrade.as_deref().is_none_or(shift_into_storage),
            }
        } else {
            self
        }
    }
}

pub(super) fn recipe_index(page: u8) -> Option<usize> {
    craft_index(page)
        .or_else(|| stone_index(page))
        .or_else(|| smith_index(page))
        .or_else(|| anvil_index(page))
}

pub(super) fn shift_into_storage(raw: &[u8]) -> bool {
    match tank::field(raw, SHIFT_STORAGE).flatten() {
        Some(Value::Byte(flag)) => flag != 0,
        _ => Anvil::decode(raw).is_none_or(|state| state.shift_into_storage),
    }
}

pub(super) fn flip_shift_destination(raw: &[u8]) -> Stack {
    tank::set_field(
        raw,
        SHIFT_STORAGE,
        Value::Byte(i8::from(!shift_into_storage(raw))),
    )
}

pub(super) struct RecipeOutput<'a> {
    pub target: OutputTarget,
    pub inventory: &'a mut [Stack],
    pub cursor: &'a mut Stack,
}

impl RecipeOutput<'_> {
    fn insert(
        &mut self,
        storage: RecipeStorage,
        items: &mut [Stack],
        result: &[u8],
        stacks: stacks::ItemStacks,
    ) -> Option<()> {
        let matches =
            |a: &[u8], b: &[u8]| stacks.matches_components(a, b, true, true) == Some(true);
        let max = |raw: &[u8]| stacks.info(raw).map(|info| info.max_count);
        match self.target {
            OutputTarget::Backpack => storage.insert(items, result, matches, &max),
            OutputTarget::Cursor => {
                insert_matching(std::slice::from_mut(self.cursor), result, matches, max)
            }
            OutputTarget::Inventory => insert_matching(self.inventory, result, matches, max),
            OutputTarget::Shift { storage_first } => split_shift_result(
                storage,
                items,
                self.inventory,
                result,
                storage_first,
                matches,
                max,
            ),
        }
    }
}

fn split_shift_result(
    storage: RecipeStorage,
    items: &mut [Stack],
    inventory: &mut [Stack],
    result: &[u8],
    storage_first: bool,
    matches: impl Fn(&[u8], &[u8]) -> bool,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<()> {
    let mut bag = items.to_vec();
    let mut player = inventory.to_vec();
    let mut into_bag = |raw: &[u8]| storage.insert_remaining(&mut bag, raw, &matches, &max);
    let mut into_player = |raw: &[u8]| insert_matching_remaining(&mut player, raw, &matches, &max);
    let remaining = if storage_first {
        into_bag(result)?
    } else {
        into_player(result)?
    };
    if remaining != 0 {
        let remainder = with_amount(result, remaining)?;
        let remaining = if storage_first {
            into_player(&remainder)?
        } else {
            into_bag(&remainder)?
        };
        if remaining != 0 {
            return None;
        }
    }
    items.clone_from_slice(&bag);
    inventory.clone_from_slice(&player);
    Some(())
}

impl From<u32> for RecipeStorage {
    fn from(base: u32) -> Self {
        Self {
            base,
            infinity: 0,
            admin: false,
        }
    }
}

impl RecipeStorage {
    fn for_bag(bag: &Bag, admin: bool) -> Self {
        Self {
            base: stack_effects::base_limit(&bag.upgrades),
            infinity: bag.infinity(),
            admin,
        }
    }

    fn insert(
        self,
        items: &mut [Stack],
        raw: &[u8],
        matches: impl Fn(&[u8], &[u8]) -> bool,
        max: &impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<()> {
        (self.insert_remaining(items, raw, matches, max)? == 0).then_some(())
    }

    fn insert_remaining(
        self,
        items: &mut [Stack],
        raw: &[u8],
        matches: impl Fn(&[u8], &[u8]) -> bool,
        max: &impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<u32> {
        if (self.infinity == 2 && !self.admin) || !storage_allows(raw) {
            return amount(raw);
        }
        // Occupied infinity slots are immutable seeds. Only an authorized
        // player taking a recipe result may populate a previously empty slot.
        insert_matching_remaining(
            items,
            raw,
            |a, b| self.infinity == 0 && matches(a, b),
            |raw| {
                let native = max(raw)?;
                if self.infinity == 0 {
                    Some(stack_effects::limit(&item_id(raw)?, native, self.base))
                } else {
                    Some(native)
                }
            },
        )
    }

    fn take(
        self,
        items: &mut [Stack],
        raw: &[u8],
        matches: &impl Fn(&[u8], &[u8]) -> bool,
    ) -> Option<bool> {
        if self.infinity == 0 {
            return take_grid_ingredient(items, raw, matches);
        }
        let id = item_id(raw)?;
        Some(items.iter().flatten().any(|seed| {
            safe_stack(seed)
                && item_id(seed).as_ref() == Some(&id)
                && amount(seed).is_some()
                && matches(seed, raw)
        }))
    }
}

pub(super) struct RefillSources {
    children_first: bool,
    nested: Vec<(u64, Bag)>,
}

impl RefillSources {
    pub(super) fn for_menu(world: World<'_>, store: &Store, context: Context) -> Self {
        let id = store.canonical(context.bag);
        let nested = if context.parent.is_none() && inception::inventories_enabled() {
            inception::members(store, id)
                .into_iter()
                .filter(|&child| child != id && no_foreign_carrier(world, None, child))
                .filter_map(|child| Some((child, store.bags.get(&child)?.clone())))
                .collect()
        } else {
            Vec::new()
        };
        let children_first = store.bags.get(&id).is_some_and(inception::children_first);
        Self {
            children_first,
            nested,
        }
    }

    pub(super) fn apply(self, store: &mut Store) {
        store.bags.extend(self.nested);
    }

    fn take(
        &mut self,
        main: &mut [Stack],
        raw: &[u8],
        storage: RecipeStorage,
        native: &impl filters::Native,
    ) -> Option<bool> {
        let matches = |a: &[u8], b: &[u8]| native.components(a, b, true, true) == Some(true);
        if !self.children_first && storage.take(main, raw, &matches)? {
            return Some(true);
        }
        for (_, bag) in &mut self.nested {
            if filters::processing_allowed(bag, true, raw, false, native)
                && RecipeStorage::for_bag(bag, storage.admin).take(&mut bag.items, raw, &matches)?
            {
                return Some(true);
            }
        }
        if self.children_first {
            return storage.take(main, raw, &matches);
        }
        Some(false)
    }
}

fn take_grid_ingredient(
    items: &mut [Stack],
    raw: &[u8],
    matches: &impl Fn(&[u8], &[u8]) -> bool,
) -> Option<bool> {
    let id = item_id(raw)?;
    let Some(source) = items.iter_mut().find(|source| {
        source.as_deref().is_some_and(|candidate| {
            safe_stack(candidate)
                && item_id(candidate).as_ref() == Some(&id)
                && amount(candidate).is_some()
                && matches(candidate, raw)
        })
    }) else {
        return Some(false);
    };
    debit(source, 1)?;
    Some(true)
}

#[cfg(test)]
fn refill_grid_ingredient(
    items: &mut [Stack],
    player_items: &mut [Stack],
    raw: &[u8],
    matches: &impl Fn(&[u8], &[u8]) -> bool,
) -> Option<bool> {
    refill_grid_from_storage(items, player_items, raw, matches, 64u32.into())
}

#[cfg(test)]
fn refill_grid_from_storage(
    items: &mut [Stack],
    player_items: &mut [Stack],
    raw: &[u8],
    matches: &impl Fn(&[u8], &[u8]) -> bool,
    storage: RecipeStorage,
) -> Option<bool> {
    if storage.take(items, raw, matches)? {
        return Some(true);
    }
    take_grid_ingredient(player_items, raw, matches)
}

#[allow(clippy::too_many_arguments)]
pub fn execute_grid(
    world: World<'_>,
    bag: &mut Bag,
    output: &mut RecipeOutput<'_>,
    sources: &mut RefillSources,
    index: usize,
    expected: &Stack,
    preview: Option<&Choice>,
    cycle: bool,
    admin: bool,
) -> Result<(), &'static str> {
    let raw = bag
        .upgrades
        .get(index)
        .filter(|raw| same_stack(raw, expected))
        .and_then(Option::as_deref)
        .ok_or("Crafting upgrade changed. Reopen the backpack.")?;
    let mut state = CraftGrid::decode(raw).ok_or("Crafting upgrade unavailable.")?;
    let Some(preview) = preview else {
        state.refill = !state.refill;
        bag.upgrades[index] = Some(
            state
                .encode(raw)
                .ok_or("Crafting upgrade could not be saved.")?,
        );
        return Ok(());
    };
    let choices = state
        .previews(world)
        .ok_or("No matching crafting recipe.")?;
    let current = choices
        .get(state.selected_index(&choices))
        .ok_or("No matching crafting recipe.")?;
    if current.id != preview.id
        || current.serializer != preview.serializer
        || !same_stack(&Some(current.result.clone()), &Some(preview.result.clone()))
    {
        return Err("Crafting result changed. Reopen the backpack.");
    }
    if cycle {
        if !state.select_next(&choices) {
            return Err("No alternate crafting result.");
        }
        bag.upgrades[index] = Some(
            state
                .encode(raw)
                .ok_or("Crafting upgrade could not be saved.")?,
        );
        return Ok(());
    }
    let storage = RecipeStorage::for_bag(bag, admin);
    let craft = crafting::require().map_err(|_| "Native recipe service unavailable.")?;
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let (next, mut items) = state
        .apply_inputs(
            &bag.items,
            |raw| craft.remainder(raw),
            &|raw| stacks.info(raw).map(|i| i.max_count),
            storage,
            |items, raw| {
                if sources.take(items, raw, storage, &stacks)? {
                    return Some(true);
                }
                take_grid_ingredient(output.inventory, raw, &|a, b| {
                    stacks.matches_components(a, b, true, true) == Some(true)
                })
            },
        )
        .ok_or("Crafting output or remainder does not fit.")?;
    output
        .insert(storage, &mut items, &current.result, stacks)
        .ok_or("Crafting output does not fit.")?;
    let replacement = next
        .encode(raw)
        .ok_or("Crafting upgrade could not be saved.")?;
    bag.upgrades[index] = Some(replacement);
    bag.items = items;
    Ok(())
}
pub const STONE_FIRST_PAGE: u8 = 107;
pub const STONE_OPEN: u64 = 460;
pub const STONE_TAKE: u64 = 467;
pub const STONE_REFILL: u64 = 468;
pub const STONE_SELECT: u64 = 600;
const STONE_DATA: &str = "sophisticatedbackpacks:stonecutter";

pub fn stone_index(page: u8) -> Option<usize> {
    page.checked_sub(STONE_FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Stonecutter {
    pub input: Stack,
    #[serde(default)]
    pub refill: bool,
    // The native service exposes results, not recipe IDs. Preserve the
    // input item and exact result, rather than a reload-sensitive index.
    selected: Option<(Vec<u8>, Vec<u8>)>,
}

impl Stonecutter {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some("sophisticatedbackpacks:stonecutter_upgrade") {
            return None;
        }
        let state: Self = match tank::field(raw, STONE_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                serde_json::from_slice(&bytes.iter().map(|&v| v as u8).collect::<Vec<_>>()).ok()?
            }
            _ => return None,
        };
        state
            .input
            .as_deref()
            .is_none_or(|raw| safe_stack(raw) && amount(raw).is_some())
            .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        tank::set_field(
            raw,
            STONE_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                serde_json::to_vec(self)
                    .ok()?
                    .into_iter()
                    .map(|v| v as i8)
                    .collect(),
            )),
        )
    }

    pub fn replace_input(&mut self, before: &Stack, input: &Stack) -> bool {
        if !same_stack(before, &self.input)
            || input
                .as_deref()
                .is_some_and(|raw| !safe_stack(raw) || amount(raw).is_none())
        {
            return false;
        }
        self.input = input.clone();
        true
    }

    fn input_identity(&self) -> Stack {
        with_amount(self.input.as_deref()?, 1)
    }

    pub fn choices(&self, world: World<'_>) -> Vec<Choice> {
        let Some(input) = self.input_identity() else {
            return Vec::new();
        };
        crafting::require()
            .ok()
            .and_then(|craft| craft.stonecutting_results(world, &input, 45))
            .unwrap_or_default()
            .into_iter()
            .filter(|raw| safe_stack(raw) && amount(raw).is_some())
            .map(|result| Choice {
                result,
                id: None,
                serializer: "minecraft:stonecutting".into(),
            })
            .collect()
    }

    fn select(&mut self, choice: &Choice, choices: &[Choice]) -> Option<()> {
        let input = self.input_identity()?;
        let choice = choices
            .iter()
            .find(|c| same_stack(&Some(c.result.clone()), &Some(choice.result.clone())))?;
        self.selected = Some((input, choice.result.clone()));
        Some(())
    }

    pub fn preview<'a>(&self, choices: &'a [Choice]) -> Option<&'a Choice> {
        let (input, result) = self.selected.as_ref()?;
        if item_id(self.input.as_deref()?)? != item_id(input)? {
            return None;
        }
        choices
            .iter()
            .find(|c| same_stack(&Some(c.result.clone()), &Some(result.clone())))
    }

    #[cfg(test)]
    fn take(
        &self,
        choices: &[Choice],
        items: &[Stack],
        max: impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<(Self, Vec<Stack>)> {
        self.take_with_match(choices, items, same_item, max, 64u32)
    }

    #[cfg(test)]
    fn take_with_match(
        &self,
        choices: &[Choice],
        items: &[Stack],
        matches: impl Fn(&[u8], &[u8]) -> bool,
        max: impl Fn(&[u8]) -> Option<u32>,
        storage: impl Into<RecipeStorage>,
    ) -> Option<(Self, Vec<Stack>)> {
        let storage = storage.into();
        let (next, mut items) = self.take_inputs(choices, items, |items, raw| {
            storage.take(items, raw, &matches)
        })?;
        storage.insert(&mut items, &self.preview(choices)?.result, matches, &max)?;
        Some((next, items))
    }

    fn take_inputs(
        &self,
        choices: &[Choice],
        items: &[Stack],
        refill: impl FnOnce(&mut [Stack], &[u8]) -> Option<bool>,
    ) -> Option<(Self, Vec<Stack>)> {
        self.preview(choices)?;
        let mut next = self.clone();
        let mut items = items.to_vec();
        debit(&mut next.input, 1)?;
        if self.refill {
            let input = self.input.as_deref()?;
            // Core BlockConverterUpgradeWrapper.java:86–90 extracts by
            // ItemResource (effective components, including damage).
            if refill(&mut items, input)? {
                next.input = self.input.clone();
            }
        }
        Some((next, items))
    }
}

#[allow(clippy::too_many_arguments)]
pub fn execute_stone(
    world: World<'_>,
    bag: &mut Bag,
    sources: &mut RefillSources,
    output: &mut RecipeOutput<'_>,
    index: usize,
    expected: &Stack,
    choice: Option<&Choice>,
    take: bool,
    admin: bool,
) -> Result<(), &'static str> {
    let raw = bag
        .upgrades
        .get(index)
        .filter(|raw| same_stack(raw, expected))
        .and_then(Option::as_deref)
        .ok_or("Stonecutter upgrade changed. Reopen the backpack.")?;
    let mut state = Stonecutter::decode(raw).ok_or("Stonecutter upgrade unavailable.")?;
    let choices = state.choices(world);
    let mut items = None;
    if take {
        let choice = choice.ok_or("Stonecutting result is unavailable.")?;
        if !state.preview(&choices).is_some_and(|current| {
            same_stack(&Some(current.result.clone()), &Some(choice.result.clone()))
        }) {
            return Err("Stonecutting result changed. Reopen the backpack.");
        }
        let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
        let storage = RecipeStorage::for_bag(bag, admin);
        let (next, mut after) = state
            .take_inputs(&choices, &bag.items, |items, raw| {
                sources.take(items, raw, storage, &stacks)
            })
            .ok_or("Stonecutting output does not fit.")?;
        output
            .insert(storage, &mut after, &choice.result, stacks)
            .ok_or("Stonecutting output does not fit.")?;
        state = next;
        items = Some(after);
    } else if let Some(choice) = choice {
        state
            .select(choice, &choices)
            .ok_or("Stonecutting recipe changed.")?;
    } else {
        state.refill = !state.refill;
    }
    let replacement = state
        .encode(raw)
        .ok_or("Stonecutter upgrade could not be saved.")?;
    bag.upgrades[index] = Some(replacement);
    if let Some(items) = items {
        bag.items = items;
    }
    Ok(())
}

pub const SMITH_FIRST_PAGE: u8 = 117;
pub const SMITH_OPEN: u64 = 480;
pub const SMITH_TAKE: u64 = 487;
const SMITH_DATA: &str = "sophisticatedbackpacks:smithing";

pub fn smith_index(page: u8) -> Option<usize> {
    page.checked_sub(SMITH_FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Smithing {
    pub slots: [Stack; 3],
}

impl Smithing {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some("sophisticatedbackpacks:smithing_upgrade") {
            return None;
        }
        let state: Self = match tank::field(raw, SMITH_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                serde_json::from_slice(&bytes.iter().map(|&v| v as u8).collect::<Vec<_>>()).ok()?
            }
            _ => return None,
        };
        state
            .slots
            .iter()
            .flatten()
            .all(|raw| safe_stack(raw) && amount(raw).is_some())
            .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        tank::set_field(
            raw,
            SMITH_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                serde_json::to_vec(self)
                    .ok()?
                    .into_iter()
                    .map(|v| v as i8)
                    .collect(),
            )),
        )
    }

    pub const ROLES: [crafting::SmithingRole; 3] = [
        crafting::SmithingRole::Template,
        crafting::SmithingRole::Base,
        crafting::SmithingRole::Addition,
    ];

    pub fn menu_accepts(slot: u8, accepts: impl FnOnce(crafting::SmithingRole) -> bool) -> bool {
        Self::ROLES
            .get(usize::from(slot))
            .copied()
            .is_some_and(accepts)
    }

    pub fn replace_inputs(
        &mut self,
        before: &[Stack],
        slots: &[Stack],
        accepts: impl Fn(crafting::SmithingRole, &[u8]) -> bool,
    ) -> bool {
        if before.len() != 3
            || slots.len() != 3
            || before
                .iter()
                .zip(&self.slots)
                .any(|(a, b)| !same_stack(a, b))
            || slots
                .iter()
                .flatten()
                .any(|raw| !safe_stack(raw) || amount(raw).is_none())
        {
            return false;
        }
        for ((old, new), role) in before.iter().zip(slots).zip(Self::ROLES) {
            let Some(raw) = new.as_deref() else {
                continue;
            };
            // Permit removal of inputs saved before role validation or a recipe reload.
            if old
                .as_deref()
                .is_some_and(|old| same_item(old, raw) && amount(raw) <= amount(old))
            {
                continue;
            }
            if !accepts(role, raw) {
                return false;
            }
        }
        self.slots.clone_from_slice(slots);
        true
    }

    fn preview_with(
        &self,
        recipe: impl FnOnce(&[u8], &[u8], &[u8]) -> Option<Vec<u8>>,
    ) -> Option<Choice> {
        let template = with_amount(self.slots[0].as_deref()?, 1)?;
        let base = with_amount(self.slots[1].as_deref()?, 1)?;
        let addition = with_amount(self.slots[2].as_deref()?, 1)?;
        let result = recipe(&template, &base, &addition)?;
        (safe_stack(&result) && amount(&result).is_some()).then_some(Choice {
            result,
            id: None,
            serializer: "minecraft:smithing".into(),
        })
    }

    pub fn preview(&self, world: World<'_>) -> Option<Choice> {
        let craft = crafting::require().ok()?;
        self.preview_with(|template, base, addition| {
            craft.smithing_result(world, template, base, addition)
        })
    }

    #[cfg(test)]
    fn take(
        &self,
        preview: &Choice,
        items: &[Stack],
        max: impl Fn(&[u8]) -> Option<u32>,
        base: u32,
    ) -> Option<(Self, Vec<Stack>)> {
        let next = self.take_inputs()?;
        let mut items = items.to_vec();
        if !storage_allows(&preview.result) {
            return None;
        }
        insert(&mut items, &preview.result, |raw| {
            Some(stack_effects::limit(&item_id(raw)?, max(raw)?, base))
        })?;
        Some((next, items))
    }

    fn take_inputs(&self) -> Option<Self> {
        let mut next = self.clone();
        for slot in &mut next.slots {
            debit(slot, 1)?;
        }
        Some(next)
    }
}

pub fn execute_smith(
    world: World<'_>,
    bag: &mut Bag,
    output: &mut RecipeOutput<'_>,
    index: usize,
    expected: &Stack,
    preview: &Choice,
) -> Result<(), &'static str> {
    let raw = bag
        .upgrades
        .get(index)
        .filter(|raw| same_stack(raw, expected))
        .and_then(Option::as_deref)
        .ok_or("Smithing upgrade changed. Reopen the backpack.")?;
    let state = Smithing::decode(raw).ok_or("Smithing upgrade unavailable.")?;
    let current = state.preview(world).ok_or("No matching smithing recipe.")?;
    if !same_stack(&Some(current.result.clone()), &Some(preview.result.clone())) {
        return Err("Smithing result changed. Reopen the backpack.");
    }
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let next = state.take_inputs().ok_or("Smithing inputs changed.")?;
    let mut items = bag.items.clone();
    output
        .insert(
            RecipeStorage::for_bag(bag, false),
            &mut items,
            &current.result,
            stacks,
        )
        .ok_or("Smithing output does not fit.")?;
    bag.upgrades[index] = Some(
        next.encode(raw)
            .ok_or("Smithing upgrade could not be saved.")?,
    );
    bag.items = items;
    Ok(())
}

pub const SMELTING_PAGE: u8 = 94;
const SMOKING_PAGE: u8 = 95;
const BLASTING_PAGE: u8 = 96;
const SMELTING_DATA: &str = "sophisticatedbackpacks:smelting";

pub fn cooking_page_kind(page: u8) -> Option<crafting::CookingKind> {
    use crafting::CookingKind::*;
    Some(match page {
        SMELTING_PAGE => Smelting,
        SMOKING_PAGE => Smoking,
        BLASTING_PAGE => Blasting,
        _ => return None,
    })
}

pub fn basic_cooking_kind(raw: &[u8]) -> Option<crafting::CookingKind> {
    use crafting::CookingKind::*;
    Some(match single_item_id(raw)?.strip_prefix(NS)? {
        "smelting_upgrade" => Smelting,
        "smoking_upgrade" => Smoking,
        "blasting_upgrade" => Blasting,
        _ => return None,
    })
}

pub fn auto_cooking_kind(raw: &[u8]) -> Option<crafting::CookingKind> {
    use crafting::CookingKind::*;
    Some(match single_item_id(raw)?.strip_prefix(NS)? {
        "auto_smelting_upgrade" => Smelting,
        "auto_smoking_upgrade" => Smoking,
        "auto_blasting_upgrade" => Blasting,
        _ => return None,
    })
}

pub fn slot_cooking_kind(raw: &[u8]) -> Option<crafting::CookingKind> {
    basic_cooking_kind(raw).or_else(|| auto_cooking_kind(raw))
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CookingConfig {
    smelting_speed_multiplier: f64,
    fuel_efficiency_multiplier: f64,
    input_filter_slots: usize,
    input_filter_slots_in_row: usize,
    fuel_filter_slots: usize,
    fuel_filter_slots_in_row: usize,
}

impl Default for CookingConfig {
    fn default() -> Self {
        Self {
            smelting_speed_multiplier: 1.0,
            fuel_efficiency_multiplier: 1.0,
            input_filter_slots: 8,
            input_filter_slots_in_row: 4,
            fuel_filter_slots: 4,
            fuel_filter_slots_in_row: 4,
        }
    }
}

impl CookingConfig {
    fn valid(self) -> bool {
        (0.25..=4.0).contains(&self.smelting_speed_multiplier)
            && (0.25..=4.0).contains(&self.fuel_efficiency_multiplier)
            && (1..=20).contains(&self.input_filter_slots)
            && (1..=20).contains(&self.fuel_filter_slots)
            && (1..=6).contains(&self.input_filter_slots_in_row)
            && (1..=6).contains(&self.fuel_filter_slots_in_row)
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CookingConfigs {
    smelting_upgrade: CookingConfig,
    smoking_upgrade: CookingConfig,
    blasting_upgrade: CookingConfig,
    auto_smelting_upgrade: CookingConfig,
    auto_smoking_upgrade: CookingConfig,
    auto_blasting_upgrade: CookingConfig,
}

impl CookingConfigs {
    fn for_upgrade(&self, kind: crafting::CookingKind, automatic: bool) -> CookingConfig {
        use crafting::CookingKind::*;
        let config = match (kind, automatic) {
            (Smelting, false) => self.smelting_upgrade,
            (Smoking, false) => self.smoking_upgrade,
            (Blasting, false) => self.blasting_upgrade,
            (Smelting, true) => self.auto_smelting_upgrade,
            (Smoking, true) => self.auto_smoking_upgrade,
            (Blasting, true) => self.auto_blasting_upgrade,
        };
        if config.valid() {
            config
        } else {
            CookingConfig::default()
        }
    }
}

static COOKING_CONFIG: OnceLock<CookingConfigs> = OnceLock::new();
static COMPACTING_SHAPES: OnceLock<CompactingShapes> = OnceLock::new();

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CompactingShapes {
    additional_compacting_shapes: Vec<String>,
    additional_compacting_shape_overrides: Vec<String>,
}

impl Default for CompactingShapes {
    fn default() -> Self {
        Self {
            additional_compacting_shapes: vec!["111/101/111".into()],
            additional_compacting_shape_overrides: vec![],
        }
    }
}

impl CompactingShapes {
    fn shapes(&self, item: &str) -> impl Iterator<Item = &str> {
        self.additional_compacting_shape_overrides
            .iter()
            .filter_map(move |entry| {
                let (id, shape) = entry.split_once('=')?;
                (id == item).then_some(shape)
            })
            .chain(self.additional_compacting_shapes.iter().map(String::as_str))
    }
}

fn shape_grid(shape: &str, advanced: bool, one: &[u8]) -> Option<(u8, u32, Vec<Vec<u8>>)> {
    let rows: Vec<_> = shape.split('/').collect();
    let width = rows.first()?.len();
    let side = width.max(rows.len());
    if width == 0 || side > if advanced { 3 } else { 2 } {
        return None;
    }
    let mut grid = vec![Vec::new(); side * side];
    let mut count = 0;
    for (row, cells) in rows.iter().enumerate() {
        if cells.len() != width {
            return None;
        }
        for (column, cell) in cells.bytes().enumerate() {
            match cell {
                b'1' => {
                    grid[row * side + column] = one.to_vec();
                    count += 1;
                }
                b'0' => {}
                _ => return None,
            }
        }
    }
    (count > 1).then_some((side as u8, count, grid))
}

pub(super) fn configure() {
    COMPACTING_SHAPES.get_or_init(|| {
        std::fs::read(moddedmc_api::data_dir().join("compacting.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    });
    COOKING_CONFIG.get_or_init(|| {
        match std::fs::read(moddedmc_api::data_dir().join("cooking.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                moddedmc_api::warn("Backpacks: invalid cooking.json; using release defaults");
                CookingConfigs::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => CookingConfigs::default(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read cooking.json; using release defaults");
                CookingConfigs::default()
            }
        }
    });
}

fn cooking_config(kind: crafting::CookingKind, automatic: bool) -> CookingConfig {
    COOKING_CONFIG
        .get()
        .map_or_else(CookingConfig::default, |configs| {
            configs.for_upgrade(kind, automatic)
        })
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct AutoCooking {
    pub input: filters::Filter,
    pub fuel: filters::Filter,
    cooldown: [u32; 3],
}

impl Default for AutoCooking {
    fn default() -> Self {
        Self {
            input: filters::Filter::cooking(8),
            fuel: filters::Filter::cooking(4),
            cooldown: [0; 3],
        }
    }
}

impl AutoCooking {
    fn resize_filters(&mut self, config: CookingConfig) -> Option<()> {
        for (filter, count) in [
            (&mut self.input, config.input_filter_slots),
            (&mut self.fuel, config.fuel_filter_slots),
        ] {
            if filter.templates.len() > 20
                || filter.targets.len() > 20
                || filter
                    .templates
                    .iter()
                    .flatten()
                    .any(|raw| single_item_id(raw).is_none())
            {
                return None;
            }
            filter.templates.resize(count, None);
            filter.targets.resize(count, 0);
        }
        Some(())
    }

    pub fn reset_cooldowns(&mut self) {
        self.cooldown = [0; 3];
    }
}

pub(super) const COOK_INPUT_GHOST: u64 = 650;
pub(super) const COOK_FUEL_GHOST: u64 = 670;

pub(super) fn cooking_filter_layout(
    kind: crafting::CookingKind,
    auto: &AutoCooking,
) -> (Vec<u8>, Vec<u8>) {
    let config = cooking_config(kind, true);
    auto_filter_layout(
        auto.input.templates.len(),
        config.input_filter_slots_in_row,
        auto.fuel.templates.len(),
        config.fuel_filter_slots_in_row,
    )
}

fn auto_filter_layout(
    input: usize,
    input_width: usize,
    fuel: usize,
    fuel_width: usize,
) -> (Vec<u8>, Vec<u8>) {
    let positions = |count: usize, width: usize, row: usize, column: usize| {
        (0..count)
            .map(|index| ((row + index / width) * 9 + column + index % width) as u8)
            .collect::<Vec<_>>()
    };
    // Prefer independent rows at the configured widths. Widen only when the
    // stock menu cannot fit both groups below the three physical slots.
    for extra in 0..=16 {
        for a in input_width..=9 {
            for b in fuel_width..=9 {
                if a - input_width + b - fuel_width != extra {
                    continue;
                }
                let input_rows = input.div_ceil(a);
                let fuel_rows = fuel.div_ceil(b);
                if input_rows + fuel_rows <= 4 {
                    return (
                        positions(input, a, 1, 0),
                        positions(fuel, b, 1 + input_rows, 0),
                    );
                }
                if a + b <= 9 && input_rows.max(fuel_rows) <= 4 {
                    return (positions(input, a, 1, 0), positions(fuel, b, 1, a));
                }
            }
        }
    }
    // At the largest capacities use all free storage cells; the two filter
    // groups remain ordered and their controls occupy the separate bottom row.
    (
        (3..3 + input as u8).collect(),
        (3 + input as u8..3 + (input + fuel) as u8).collect(),
    )
}

pub fn cooking_tab(kind: crafting::CookingKind) -> (u8, &'static str, &'static str) {
    use crafting::CookingKind::*;
    match kind {
        Smelting => (SMELTING_PAGE, "Smelting", "minecraft:furnace"),
        Smoking => (SMOKING_PAGE, "Smoking", "minecraft:smoker"),
        Blasting => (BLASTING_PAGE, "Blasting", "minecraft:blast_furnace"),
    }
}

/// The basic upgrade owns its three slots and its timers, so removing or
/// moving the upgrade preserves the contents without touching bag storage.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Smelting {
    pub slots: [Stack; 3],
    burn: u32,
    progress: u32,
    recipe: String,
    experience: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic: Option<AutoCooking>,
}

impl Smelting {
    pub(super) fn screen_status(&self) -> String {
        if self.progress != 0 {
            format!("Cooking ({} s elapsed)", self.progress.div_ceil(20))
        } else if self.burn != 0 {
            "Fuel burning".to_owned()
        } else {
            String::new()
        }
    }

    pub fn decode(raw: &[u8]) -> Option<Self> {
        slot_cooking_kind(raw)?;
        let mut state = match tank::field(raw, SMELTING_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|&v| v as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            _ => return None,
        };
        if let Some(kind) = auto_cooking_kind(raw) {
            let auto = state.automatic.get_or_insert_with(AutoCooking::default);
            auto.resize_filters(cooking_config(kind, true))?;
        } else {
            state.automatic = None;
        }
        (state.experience.is_finite()
            && state.experience >= 0.0
            && state
                .slots
                .iter()
                .flatten()
                .all(|raw| safe_stack(raw) && amount(raw).is_some()))
        .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        tank::set_field(
            raw,
            SMELTING_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }

    pub fn in_bag(bag: &Bag) -> Option<(usize, Self)> {
        bag.upgrades
            .iter()
            .enumerate()
            .find_map(|(i, raw)| Some((i, Self::decode(raw.as_deref()?)?)))
    }

    pub fn on_page(bag: &Bag, page: u8) -> Option<(usize, Self)> {
        let kind = cooking_page_kind(page)?;
        let (index, state) = Self::in_bag(bag)?;
        (slot_cooking_kind(bag.upgrades[index].as_deref()?) == Some(kind)).then_some((index, state))
    }

    pub fn replace_slots(
        &mut self,
        world: World<'_>,
        kind: crafting::CookingKind,
        before: &[Stack],
        slots: &[Stack],
    ) -> Option<u32> {
        let craft = crafting::require().ok()?;
        let native = stacks::require().ok()?;
        let auto = self.automatic.clone();
        self.replace_with(
            before,
            slots,
            |raw| {
                craft.cooking_recipe(world, kind, raw).is_some()
                    && auto
                        .as_ref()
                        .is_none_or(|a| cooking_filter(&a.input, raw, false, &native))
            },
            |raw| {
                craft.cooking_fuel(kind, raw).is_some()
                    && auto
                        .as_ref()
                        .is_none_or(|a| cooking_filter(&a.fuel, raw, true, &native))
            },
        )
    }

    fn replace_with(
        &mut self,
        before: &[Stack],
        slots: &[Stack],
        input: impl Fn(&[u8]) -> bool,
        fuel: impl Fn(&[u8]) -> bool,
    ) -> Option<u32> {
        if before.len() != 3
            || slots.len() != 3
            || before
                .iter()
                .zip(&self.slots)
                .any(|(a, b)| !same_stack(a, b))
        {
            return None;
        }
        for (i, (old, new)) in before.iter().zip(slots).enumerate() {
            if same_stack(old, new) {
                continue;
            }
            if let Some(raw) = new {
                if !safe_stack(raw) || amount(raw).is_none() {
                    return None;
                }
                // CookingComponentItemHandler accepts an existing resource
                // even when the current input/fuel filter rejects it.
                let existing_allowed = old.as_deref().is_some_and(|old| {
                    same_item(old, raw) && (i < 2 || amount(raw) <= amount(old))
                });
                if !existing_allowed
                    && !match i {
                        0 => input(raw),
                        1 => fuel(raw),
                        _ => false,
                    }
                {
                    return None;
                }
            }
        }
        let mut xp = 0;
        if !same_stack(&before[2], &slots[2]) {
            // Match vanilla's fractional XP rounding when a player takes output.
            use std::hash::{BuildHasher, RandomState};
            let random = RandomState::new().hash_one(0u8) >> 11;
            let fraction = random as f64 / (1u64 << 53) as f64;
            xp = self.experience.floor() as u32;
            if fraction < f64::from(self.experience.fract()) {
                xp = xp.saturating_add(1);
            }
            self.experience = (self.experience - xp as f32).max(0.0);
        }
        self.slots.clone_from_slice(slots);
        Some(xp)
    }

    fn advance(
        &mut self,
        ticks: u32,
        recipe: impl Fn(&[u8]) -> Option<crafting::CookingRecipe>,
        fuel: impl Fn(&[u8]) -> Option<(u32, Vec<u8>)>,
        max: impl Fn(&[u8]) -> Option<u32>,
        matches: impl Fn(&[u8], &[u8]) -> bool,
    ) {
        for _ in 0..ticks {
            let matching = self.slots[0].as_deref().and_then(&recipe);
            let Some(recipe) = matching else {
                self.burn = self.burn.saturating_sub(1);
                self.progress = 0;
                self.recipe.clear();
                continue;
            };
            if self.recipe != recipe.id {
                self.recipe.clone_from(&recipe.id);
                self.progress = 0;
            }
            let mut output = self.slots[2].clone();
            let fits = insert_matching(
                std::slice::from_mut(&mut output),
                &recipe.result,
                &matches,
                &max,
            )
            .is_some();
            if self.burn == 0
                && fits
                && let Some(raw) = self.slots[1].as_deref()
                && let Some((burn, remainder)) = fuel(raw)
                && burn > 0
            {
                self.burn = burn;
                self.slots[1] = if remainder.is_empty() {
                    amount(raw)
                        .filter(|&n| n > 1)
                        .and_then(|n| with_amount(raw, n - 1))
                } else {
                    Some(remainder)
                };
            }
            if self.burn > 0 {
                self.burn -= 1;
                if fits {
                    self.progress += 1;
                    if self.progress >= recipe.ticks {
                        let input = self.slots[0].take().expect("recipe has input");
                        if item_id(&input).as_deref() == Some("minecraft:wet_sponge")
                            && self.slots[1].as_deref().and_then(item_id).as_deref()
                                == Some("minecraft:bucket")
                        {
                            self.slots[1] = marker("minecraft:water_bucket");
                        }
                        self.slots[0] = amount(&input)
                            .filter(|&n| n > 1)
                            .and_then(|n| with_amount(&input, n - 1));
                        self.slots[2] = output;
                        self.experience += recipe.experience;
                        self.progress = 0;
                    }
                }
            } else {
                self.progress = self.progress.saturating_sub(2);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn advance_kind(
        &mut self,
        kind: crafting::CookingKind,
        ticks: u32,
        config: CookingConfig,
        recipe: impl Fn(crafting::CookingKind, &[u8]) -> Option<crafting::CookingRecipe>,
        fuel: impl Fn(crafting::CookingKind, &[u8]) -> Option<(u32, Vec<u8>)>,
        max: impl Fn(&[u8]) -> Option<u32>,
        matches: impl Fn(&[u8], &[u8]) -> bool,
    ) {
        self.advance(
            ticks,
            |raw| {
                let mut recipe = recipe(kind, raw)?;
                // Java CookingLogic applies the wrapper's 0.5 modifier to
                // the smoking/blasting recipe's own duration.
                let modifier = if kind == crafting::CookingKind::Smelting {
                    1.0
                } else {
                    0.5
                };
                recipe.ticks =
                    (f64::from(recipe.ticks) * modifier / config.smelting_speed_multiplier) as u32;
                Some(recipe)
            },
            // Native fuel lookup already applies the fast-cooking modifier.
            |raw| {
                let (burn, remainder) = fuel(kind, raw)?;
                let burn = (f64::from(burn) * config.fuel_efficiency_multiplier
                    / config.smelting_speed_multiplier) as u32;
                Some((burn, remainder))
            },
            max,
            matches,
        );
    }
}

fn cooking_filter(
    filter: &filters::Filter,
    raw: &[u8],
    empty_allow: bool,
    native: &impl filters::Native,
) -> bool {
    if empty_allow && filter.allow && filter.templates.iter().all(Option::is_none) {
        return true;
    }
    filter.matches(raw, &[], &settings::Settings::default(), native) == Some(true)
}

fn pull_cooking_slot(
    inventories: &mut [(u64, Bag)],
    owner: u64,
    slot: &mut Stack,
    valid: impl Fn(&[u8]) -> bool,
    max: &impl Fn(&[u8]) -> Option<u32>,
    native: &impl filters::Native,
) -> bool {
    let Some(template) = slot.clone().or_else(|| {
        inventories
            .iter()
            .flat_map(|(_, bag)| bag.items.iter().flatten())
            .find(|raw| valid(raw))
            .cloned()
    }) else {
        return false;
    };
    if !valid(&template) {
        return false;
    }
    let Some(limit) = max(&template) else {
        return false;
    };
    let initial = slot.as_deref().and_then(amount).unwrap_or(0);
    let mut remaining = limit.saturating_sub(initial);
    for (id, bag) in inventories.iter_mut() {
        if remaining == 0 {
            break;
        }
        if !filters::processing_allowed(bag, *id != owner, &template, false, native) {
            continue;
        }
        let mut trial = bag.clone();
        if let Some(moved) = transfers::extract(&mut trial, &template, remaining, native)
            && moved > 0
        {
            remaining -= moved;
            *bag = trial;
        }
    }
    let count = limit.saturating_sub(remaining);
    if count <= initial {
        return false;
    }
    *slot = with_amount(&template, count);
    true
}

fn push_cooking_slot(
    inventories: &mut [(u64, Bag)],
    owner: u64,
    slot: &mut Stack,
    max: &impl Fn(&[u8]) -> Option<u32>,
    native: &impl filters::Native,
) -> bool {
    let Some(raw) = slot.as_deref() else {
        return false;
    };
    if !storage_allows(raw) {
        return false;
    }
    let Some(count) = amount(raw) else {
        return false;
    };
    let Some(limit) = max(raw) else { return false };
    let mut remaining = count;
    for (id, bag) in inventories.iter_mut() {
        if remaining == 0 {
            break;
        }
        if !filters::processing_allowed(bag, *id != owner, raw, true, native) {
            continue;
        }
        let mut trial = bag.clone();
        if let Some(left) = transfers::insert(&mut trial, raw, remaining, limit, native)
            && left < remaining
        {
            schedule_insert_compaction(&mut trial, &bag.items);
            remaining = left;
            *bag = trial;
        }
    }
    if remaining == count {
        return false;
    }
    *slot = if remaining == 0 {
        None
    } else {
        with_amount(raw, remaining)
    };
    true
}

impl Smelting {
    #[allow(clippy::too_many_arguments)]
    fn advance_auto(
        &mut self,
        inventories: &mut [(u64, Bag)],
        owner: u64,
        ticks: u32,
        kind: crafting::CookingKind,
        config: CookingConfig,
        recipe: impl Fn(crafting::CookingKind, &[u8]) -> Option<crafting::CookingRecipe>,
        fuel: impl Fn(crafting::CookingKind, &[u8]) -> Option<(u32, Vec<u8>)>,
        max: impl Fn(&[u8]) -> Option<u32>,
        native: &impl filters::Native,
    ) -> (bool, bool) {
        let Some(mut auto) = self.automatic.take() else {
            return (false, false);
        };
        let mut pushed = false;
        let mut moved = false;
        for _ in 0..ticks {
            if auto.cooldown[0] > 0 {
                auto.cooldown[0] -= 1;
            } else {
                if push_cooking_slot(inventories, owner, &mut self.slots[2], &max, native) {
                    pushed = true;
                    moved = true;
                } else {
                    auto.cooldown[0] = 60;
                }
                if self.slots[1]
                    .as_deref()
                    .is_some_and(|raw| fuel(kind, raw).is_none())
                {
                    moved |=
                        push_cooking_slot(inventories, owner, &mut self.slots[1], &max, native);
                }
            }
            for (i, filter) in [(1, &auto.fuel), (0, &auto.input)] {
                let cooldown = &mut auto.cooldown[i + 1];
                if *cooldown > 0 {
                    *cooldown -= 1;
                } else if !pull_cooking_slot(
                    inventories,
                    owner,
                    &mut self.slots[i],
                    |raw| {
                        safe_stack(raw)
                            && cooking_filter(filter, raw, i == 1, native)
                            && if i == 1 {
                                fuel(kind, raw).is_some()
                            } else {
                                recipe(kind, raw).is_some()
                            }
                    },
                    &max,
                    native,
                ) {
                    *cooldown = 60;
                } else {
                    moved = true;
                }
            }
            self.advance_kind(kind, 1, config, &recipe, &fuel, &max, |a, b| {
                native.components(a, b, true, true) == Some(true)
            });
        }
        self.automatic = Some(auto);
        (pushed, moved)
    }
}

pub fn smelting_tick(world: World<'_>, bag: &mut Bag, ticks: u32) -> bool {
    if !bag
        .upgrades
        .iter()
        .flatten()
        .any(|raw| slot_cooking_kind(raw).is_some())
    {
        return false;
    }
    let mut inventories = [(0, bag.clone())];
    if !smelting_tick_inventory(world, &mut inventories, 0, ticks, true, true) {
        return false;
    }
    let [(_, trial)] = inventories;
    *bag = trial;
    true
}

/// The caller publishes the validated inventories and cooking state together.
/// A child-installed upgrade still uses its own bag.
pub(super) fn smelting_tick_ordered(
    world: World<'_>,
    store: &mut Store,
    owner: u64,
    allowed: &[u64],
    ticks: u32,
) -> bool {
    if !store.bags.get(&owner).is_some_and(|bag| {
        bag.upgrades
            .iter()
            .flatten()
            .any(|raw| slot_cooking_kind(raw).is_some())
    }) {
        return false;
    }
    let use_items = inception::inventories_enabled();
    let use_tanks = inception::upgrades_enabled();
    let order = inception::ordered(store, owner, allowed, use_items || use_tanks);
    if order.as_slice() == [owner] {
        return store
            .bags
            .get_mut(&owner)
            .is_some_and(|bag| smelting_tick(world, bag, ticks));
    }
    let Some(mut inventories) = order
        .into_iter()
        .map(|id| Some((id, store.bags.get(&id)?.clone())))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if !smelting_tick_inventory(world, &mut inventories, owner, ticks, use_items, use_tanks) {
        return false;
    }
    for (id, bag) in inventories {
        store.bags.insert(id, bag);
    }
    true
}

// Fluid handlers follow the contained-upgrade switch, independently of the
// item inventory switch. Retain fractional XP and every unaccepted millibucket.
fn push_cooking_xp(
    inventories: &mut [(u64, Bag)],
    owner: u64,
    use_tanks: bool,
    experience: &mut f32,
) {
    let offered = (*experience * 20.0) as u32;
    let mut remaining = offered;
    for (id, bag) in inventories {
        if remaining == 0 {
            break;
        }
        if *id != owner && !use_tanks {
            continue;
        }
        if let Some(accepted) = tank::transfer_bag(bag, xp::FLUID, remaining, true) {
            remaining -= accepted;
        }
    }
    *experience = (*experience - (offered - remaining) as f32 / 20.0).max(0.0);
}

fn smelting_tick_inventory(
    world: World<'_>,
    inventories: &mut [(u64, Bag)],
    owner: u64,
    ticks: u32,
    use_items: bool,
    use_tanks: bool,
) -> bool {
    let Some(owner_index) = inventories.iter().position(|(id, _)| *id == owner) else {
        return false;
    };
    let bag = &inventories[owner_index].1;
    let Some((index, mut state)) = Smelting::in_bag(bag) else {
        return false;
    };
    let (Ok(craft), Ok(stacks)) = (crafting::require(), stacks::require()) else {
        return false;
    };
    let before = state.clone();
    let Some(kind) = bag.upgrades[index].as_deref().and_then(slot_cooking_kind) else {
        return false;
    };
    let config = cooking_config(kind, state.automatic.is_some());
    let recipe = |kind, raw: &[u8]| craft.cooking_recipe(world, kind, raw);
    let fuel = |kind, raw: &[u8]| craft.cooking_fuel(kind, raw);
    let max = |raw: &[u8]| {
        with_amount(raw, 1)
            .and_then(|raw| stacks.info(&raw))
            .map(|i| i.max_count)
    };
    let mut moved = false;
    if state.automatic.is_some() {
        if bag.cooking.busy() || bag.infinity() != 0 {
            return false;
        }
        let (pushed, changed) = state.advance_auto(
            if use_items {
                &mut *inventories
            } else {
                &mut inventories[owner_index..=owner_index]
            },
            owner,
            ticks,
            kind,
            config,
            recipe,
            fuel,
            max,
            &stacks,
        );
        moved = changed;
        if pushed {
            push_cooking_xp(inventories, owner, use_tanks, &mut state.experience);
        }
    } else {
        state.advance_kind(
            kind,
            ticks,
            config,
            |kind, raw| craft.cooking_recipe(world, kind, raw),
            |kind, raw| craft.cooking_fuel(kind, raw),
            |raw| stacks.info(raw).map(|i| i.max_count),
            |a, b| stacks.matches_components(a, b, true, true) == Some(true),
        );
    }
    if state == before && !moved {
        return false;
    }
    let trial = &mut inventories[owner_index].1;
    let Some(raw) = trial.upgrades[index]
        .as_deref()
        .and_then(|raw| state.encode(raw))
    else {
        return false;
    };
    trial.upgrades[index] = Some(raw);
    true
}
const ANVIL_ID: &str = "sophisticatedbackpacks:anvil_upgrade";
const ANVIL_DATA: &str = "sophisticatedbackpacks:anvil";

pub fn anvil_index(page: u8) -> Option<usize> {
    page.checked_sub(ANVIL_FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Anvil {
    pub slots: [Stack; 2],
    pub name: Option<String>,
    #[serde(default = "anvil_shift_default")]
    pub shift_into_storage: bool,
}

const fn anvil_shift_default() -> bool {
    true
}

impl Default for Anvil {
    fn default() -> Self {
        Self {
            slots: [None, None],
            name: None,
            shift_into_storage: true,
        }
    }
}

impl Anvil {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some(ANVIL_ID) {
            return None;
        }
        let state = match tank::field(raw, ANVIL_DATA)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|&v| v as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            _ => return None,
        };
        (state
            .slots
            .iter()
            .flatten()
            .all(|raw| safe_stack(raw) && amount(raw).is_some())
            && state.name.as_deref().is_none_or(valid_anvil_name)
            && (state.slots[0].is_some() || state.name.is_none()))
        .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        tank::set_field(
            raw,
            ANVIL_DATA,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }

    pub fn replace_inputs(&mut self, before: &[Stack], slots: &[Stack]) -> bool {
        if before.len() != 2
            || slots.len() != 2
            || before
                .iter()
                .zip(&self.slots)
                .any(|(a, b)| !same_stack(a, b))
            || slots
                .iter()
                .flatten()
                .any(|raw| !safe_stack(raw) || amount(raw).is_none())
        {
            return false;
        }
        if slots[0].is_none() || self.slots[0].is_none() {
            self.name = None;
        }
        self.slots.clone_from_slice(slots);
        true
    }

    pub fn preview(&self, player: moddedmc_api::Player<'_>) -> Option<crafting::AnvilResult> {
        crafting::require().ok()?.anvil_result(
            player,
            self.slots[0].as_deref()?,
            self.slots[1].as_deref().unwrap_or_default(),
            self.name.as_deref(),
        )
    }

    fn apply_inputs(&self, result: &crafting::AnvilResult) -> Option<Self> {
        if result.base_count == 0 || result.levels <= 0 {
            return None;
        }
        let mut next = self.clone();
        debit(&mut next.slots[0], u32::from(result.base_count))?;
        if result.addition_count != 0 {
            debit(&mut next.slots[1], u32::from(result.addition_count))?;
        }
        if next.slots[0].is_none() {
            next.name = None;
        }
        Some(next)
    }

    #[cfg(test)]
    fn apply(
        &self,
        result: &crafting::AnvilResult,
        items: &[Stack],
        max: impl Fn(&[u8]) -> Option<u32>,
        base: u32,
    ) -> Option<(Self, Vec<Stack>)> {
        let next = self.apply_inputs(result)?;
        let mut items = items.to_vec();
        if !storage_allows(&result.result) {
            return None;
        }
        insert(&mut items, &result.result, |raw| {
            Some(stack_effects::limit(&item_id(raw)?, max(raw)?, base))
        })?;
        Some((next, items))
    }
}

pub fn valid_anvil_name(name: &str) -> bool {
    name.encode_utf16().count() <= 50 && name.chars().all(|c| c >= ' ' && c != '\u{7f}')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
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
            return cooking_upgrade(bag).is_some() && Smelting::in_bag(bag).is_none();
        }
        bag.upgrades.iter().flatten().any(|raw| {
            let id = single_item_id(raw);
            matches!(
                (self, id.as_deref().and_then(|id| id.strip_prefix(NS))),
                (Self::Craft, Some("crafting_upgrade"))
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
            Operation::Craft,
            48,
            CRAFT,
            "minecraft:crafting_table",
            "Open the crafting upgrade grid",
        ),
        (
            Operation::Stonecut,
            50,
            STONECUT,
            "minecraft:stonecutter",
            "Open the stonecutter upgrade",
        ),
        (
            Operation::Smith,
            52,
            SMITH,
            "minecraft:smithing_table",
            "Open the smithing upgrade",
        ),
        (
            Operation::VoidFilter,
            47,
            VOID_FILTER,
            "minecraft:lava_bucket",
            "Set first void filter from slot 1; empty clears",
        ),
        (
            Operation::Anvil,
            51,
            ANVIL,
            "minecraft:anvil",
            "Open anvil upgrade",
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

pub(super) fn with_amount(raw: &[u8], count: u32) -> Option<Vec<u8>> {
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

/// Import the old bag-level template only when the upgrade has no settings.
/// A configured upgrade always wins over the obsolete archive field.
pub(super) fn migrate_void_filter(bag: &mut Bag) {
    let Some(template) = bag.void_filter.take() else {
        return;
    };
    if !safe_stack(&template) {
        return;
    }
    if let Some(upgrade) = bag.upgrades.iter_mut().flatten().find(|upgrade| {
        filters::kind(upgrade).is_some_and(|(kind, _, _)| kind == filters::Kind::Void)
    }) && !filters::Filter::has_saved_settings(upgrade)
        && let Some(mut filter) = filters::Filter::read(upgrade)
    {
        filter.set_template(0, Some(&template));
        if let Some(saved) = filter.write(upgrade) {
            *upgrade = saved;
        }
    }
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

/// The overflow lookup uses item identity and the same upgrade's selected
/// component and damage flags, regardless of its primary filter match mode.
pub(super) fn slot_overflow_matches(bag: &Bag, raw: &[u8], native: &impl filters::Native) -> bool {
    safe_stack(raw)
        && bag.upgrades.iter().flatten().any(|upgrade| {
            filters::kind(upgrade).is_some_and(|(kind, _, _)| kind == filters::Kind::Void)
                && filters::Filter::read(upgrade).is_some_and(|filter| {
                    filter.enabled
                        && filter.void_mode == filters::VoidMode::SlotOverflow
                        && filter.matches(raw, &bag.items, &bag.settings, native) == Some(true)
                        && bag.items.iter().flatten().any(|existing| {
                            item_id(existing) == item_id(raw)
                                && ((!filter.components && !filter.durability)
                                    || native.components(
                                        existing,
                                        raw,
                                        filter.components,
                                        filter.durability,
                                    ) == Some(true))
                        })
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

/// Only queued GUI changes may delete stacks already in storage.
pub fn filtered_void(bag: &mut Bag) -> bool {
    stacks::require()
        .ok()
        .is_some_and(|native| drain_gui_void(bag, &native))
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

pub(super) fn insert(
    slots: &mut [Stack],
    raw: &[u8],
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<()> {
    insert_matching(slots, raw, same_item, max)
}

fn storage_allows(raw: &[u8]) -> bool {
    item_id(raw).is_some_and(|id| storage_config::allows(&id, raw))
}

fn insert_matching(
    slots: &mut [Stack],
    raw: &[u8],
    matches: impl Fn(&[u8], &[u8]) -> bool,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<()> {
    (insert_matching_remaining(slots, raw, matches, max)? == 0).then_some(())
}

fn insert_matching_remaining(
    slots: &mut [Stack],
    raw: &[u8],
    matches: impl Fn(&[u8], &[u8]) -> bool,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<u32> {
    if !safe_stack(raw) {
        return None;
    }
    let limit = max(raw)?;
    if limit == 0 {
        return None;
    }
    let mut remaining = amount(raw)?;
    let id = item_id(raw)?;
    for slot in slots.iter_mut().filter(|slot| {
        slot.as_deref()
            .is_some_and(|s| item_id(s).as_ref() == Some(&id) && matches(s, raw))
    }) {
        let existing = slot.as_deref()?;
        let current = amount(existing)?;
        let moved = remaining.min(limit.saturating_sub(current));
        if moved > 0 {
            *slot = Some(with_amount(existing, current + moved)?);
            remaining -= moved;
        }
        if remaining == 0 {
            return Some(0);
        }
    }
    for slot in slots.iter_mut().filter(|slot| slot.is_none()) {
        let moved = remaining.min(limit);
        *slot = Some(with_amount(raw, moved)?);
        remaining -= moved;
        if remaining == 0 {
            return Some(0);
        }
    }
    Some(remaining)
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
        self.apply_matching(items, same_item, max)
    }

    fn apply_matching(
        self,
        items: &[Stack],
        matches: impl Fn(&[u8], &[u8]) -> bool,
        max: impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<Vec<Stack>> {
        let mut next = items.to_vec();
        for (slot, count) in self.debits {
            if !safe_stack(next.get(slot)?.as_deref()?) {
                return None;
            }
            debit(next.get_mut(slot)?, count)?;
        }
        for output in self.outputs {
            if !storage_allows(&output) {
                return None;
            }
            insert_matching(&mut next, &output, &matches, &max)?;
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

fn compacting_definition(
    input: &[u8],
    advanced: bool,
    allow_non_reversible: bool,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
) -> Option<(u32, crafting::RecipeMatch)> {
    compacting_definition_with_shapes(
        input,
        advanced,
        allow_non_reversible,
        matches,
        COMPACTING_SHAPES.get_or_init(CompactingShapes::default),
    )
}

fn compacting_definition_with_shapes(
    input: &[u8],
    advanced: bool,
    allow_non_reversible: bool,
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
    shapes: &CompactingShapes,
) -> Option<(u32, crafting::RecipeMatch)> {
    if !safe_stack(input) {
        return None;
    }
    let one = with_amount(input, 1)?;
    let id = item_id(input)?;
    // Java chooses a definition independently of available ingredients or space:
    // full shapes precede configured item-specific and general reversible shapes.
    let vanilla = ["111/111/111", "11/11"]
        .into_iter()
        .map(|shape| (shape, false));
    let configured = shapes.shapes(&id).map(|shape| (shape, true));
    for (shape, custom) in vanilla.chain(configured) {
        let Some((side, count, grid)) = shape_grid(shape, advanced, &one) else {
            continue;
        };
        let reversible = |recipe: &crafting::RecipeMatch| {
            with_amount(&recipe.result, 1).is_some_and(|result| {
                matches(1, &[result]).iter().any(|inverse| {
                    ordinary_recipe(inverse)
                        && same_item(&inverse.result, input)
                        && amount(&inverse.result) == Some(count)
                })
            })
        };
        let mut recipes = matches(side, &grid).into_iter().filter(ordinary_recipe);
        let Some(first) = recipes.next() else {
            continue;
        };
        let recipe = if reversible(&first) {
            first
        } else {
            recipes.find(reversible).unwrap_or(first)
        };
        if same_item(&recipe.result, input)
            || (!reversible(&recipe) && (!allow_non_reversible || custom))
            || (!custom && compacting_loop(input, with_amount(&recipe.result, 1)?, matches))
        {
            continue;
        }
        return Some((count, recipe));
    }
    None
}

fn compacting_resource_matches(native: &impl filters::Native, a: &[u8], b: &[u8]) -> bool {
    item_id(a).is_some_and(|id| item_id(b) == Some(id))
        && (same_item(a, b) || native.components(a, b, true, true) == Some(true))
}

fn compact_plan(
    items: &[Stack],
    slot: usize,
    count: u32,
    recipe: crafting::RecipeMatch,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
    matches: impl Fn(&[u8], &[u8]) -> bool,
) -> Option<Plan> {
    let input = items.get(slot)?.as_deref()?;
    let one = with_amount(input, 1)?;
    let mut left = count;
    let mut debits = Vec::new();
    for (slot, stack) in items.iter().enumerate() {
        if let Some(raw) = stack.as_deref().filter(|raw| matches(raw, input)) {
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
    matches: &impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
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
                .into_iter()
                .find(ordinary_recipe)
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
    matches: impl Fn(u8, &[Vec<u8>]) -> Vec<crafting::RecipeMatch>,
    remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> Option<Vec<Stack>> {
    let input = bag.items.get(slot)?.as_deref()?;
    // Core InventoryHandler.java:110 calls every insert response; a failed
    // transaction in CompactingUpgradeWrapper.java:93–134 must not block
    // the next installed upgrade.
    policies.iter().find_map(|(advanced, filter)| {
        if filter.matches(input, &bag.items, &bag.settings, native) != Some(true) {
            return None;
        }
        let (count, recipe) =
            compacting_definition(input, *advanced, filter.compact_non_reversible, &matches)?;
        compact_plan(&bag.items, slot, count, recipe, &remainder, |a, b| {
            compacting_resource_matches(native, a, b)
        })?
        .apply_matching(
            &bag.items,
            |a, b| compacting_resource_matches(native, a, b),
            &max,
        )
    })
}

fn compacting_recipes(
    craft: crafting::Crafting,
    world: World<'_>,
    side: u8,
    grid: &[Vec<u8>],
) -> Vec<crafting::RecipeMatch> {
    craft
        .enumerate_recipes(world, side, side, grid, crafting::MAX_CRAFTING_CHOICES)
        .map(|choices| choices.matches)
        .unwrap_or_else(|| {
            craft
                .match_recipe(world, side, side, grid)
                .into_iter()
                .collect()
        })
}

pub(super) fn can_compact(
    world: World<'_>,
    raw: &[u8],
    advanced: bool,
    non_reversible: bool,
) -> bool {
    crafting::require().ok().is_some_and(|craft| {
        compacting_definition(raw, advanced, non_reversible, &|side, grid| {
            compacting_recipes(craft, world, side, grid)
        })
        .is_some()
    })
}

fn queue_compact(bag: &mut Bag, slot: usize, gui: bool) {
    bag.pending_compact
        .entry(slot)
        .and_modify(|old| *old &= gui)
        .or_insert(gui);
}

fn grew(old: &Stack, new: &Stack) -> bool {
    new.as_deref().is_some_and(|new| {
        old.as_deref()
            .is_none_or(|old| !same_item(old, new) || amount(new) > amount(old))
    })
}

pub(super) fn schedule_insert_compaction(bag: &mut Bag, before: &[Stack]) {
    if compacting_filters(bag, false).is_empty() {
        return;
    }
    for i in 0..bag.items.len().min(before.len()) {
        if grew(&before[i], &bag.items[i]) {
            queue_compact(bag, i, false);
        }
    }
}

pub(super) fn schedule_gui_compaction(
    world: World<'_>,
    bag: &mut Bag,
    page: u8,
    before: &[Stack],
    after: &[Stack],
) {
    if compacting_filters(bag, false).is_empty() {
        return;
    }
    let start = usize::from(if page == PAGE { 0 } else { page }) * PAGE_SIZE;
    if !compacting_filters(bag, true).is_empty() {
        for (i, (old, new)) in before.iter().zip(after).enumerate() {
            if !same_stack(old, new) {
                queue_compact(bag, start + i, true);
            }
        }
    }
    let mut previous = bag.items.clone();
    if let Some(slots) = previous.get_mut(start..start + before.len()) {
        slots.clone_from_slice(before);
        schedule_extraction_compaction(world, bag, &previous);
    }
}

fn extracted_compacting_output(before: &[Stack], after: &[Stack], output: &[u8]) -> bool {
    let Some(output_id) = item_id(output) else {
        return false;
    };
    before.iter().zip(after).any(|(old, new)| {
        grew(new, old) && old.as_deref().and_then(item_id).as_ref() == Some(&output_id)
    })
}

// A full source slot that could not insert its output is retried when that
// output is extracted, even when ordinary GUI compaction is disabled.
pub(super) fn schedule_extraction_compaction(world: World<'_>, bag: &mut Bag, before: &[Stack]) {
    let policies = compacting_filters(bag, false);
    if policies.is_empty()
        || !before
            .iter()
            .zip(&bag.items)
            .any(|(old, new)| grew(new, old))
    {
        return;
    }
    let (Ok(craft), Ok(native)) = (crafting::require(), stacks::require()) else {
        return;
    };
    let lookup = |side, grid: &[Vec<u8>]| compacting_recipes(craft, world, side, grid);
    let base = stack_effects::base_limit(&bag.upgrades);
    let max = |raw: &[u8]| {
        Some(stack_effects::limit(
            &item_id(raw)?,
            native.info(raw)?.max_count,
            base,
        ))
    };
    for slot in 0..bag.items.len() {
        let Some(raw) = bag.items[slot].as_deref() else {
            continue;
        };
        if amount(raw) < max(raw) || max(raw).is_none() {
            continue;
        }
        let retry = policies.iter().any(|(advanced, filter)| {
            if filter.matches(raw, &bag.items, &bag.settings, &native) != Some(true) {
                return false;
            }
            compacting_definition(raw, *advanced, filter.compact_non_reversible, &lookup)
                .is_some_and(|(count, recipe)| {
                    extracted_compacting_output(before, &bag.items, &recipe.result)
                        && compact_plan(
                            before,
                            slot,
                            count,
                            recipe,
                            |raw| craft.remainder(raw),
                            |a, b| compacting_resource_matches(&native, a, b),
                        )
                        .is_some_and(|plan| {
                            plan.apply_matching(
                                before,
                                |a, b| compacting_resource_matches(&native, a, b),
                                max,
                            )
                            .is_none()
                        })
                })
        });
        if retry {
            queue_compact(bag, slot, false);
        }
    }
}

/// Drain only slots queued by inventory changes, including new outputs.
/// Unrelated pre-existing contents are never scanned for compaction on open.
pub fn automatic_compaction(world: World<'_>, bag: &mut Bag) -> bool {
    if bag.pending_compact.is_empty() {
        return false;
    }
    let (Ok(craft), Ok(stacks)) = (crafting::require(), stacks::require()) else {
        return false;
    };
    let lookup = |side, grid: &[Vec<u8>]| compacting_recipes(craft, world, side, grid);
    let remainder = |raw: &[u8]| craft.remainder(raw);
    let base = stack_effects::base_limit(&bag.upgrades);
    let max = |raw: &[u8]| {
        Some(stack_effects::limit(
            &item_id(raw)?,
            stacks.info(raw)?.max_count,
            base,
        ))
    };
    let mut changed = false;
    for _ in 0..64 {
        let Some((slot, gui)) = bag.pending_compact.pop_first() else {
            break;
        };
        changed = true;
        if bag.infinity() != 0 {
            continue;
        }
        let policies = compacting_filters(bag, gui);
        let Some(next) = compact_for_slot(bag, slot, &policies, &stacks, lookup, remainder, max)
        else {
            continue;
        };
        let before = std::mem::replace(&mut bag.items, next);
        schedule_insert_compaction(bag, &before);
        // Repeat the original definition until there are insufficient items.
        if bag
            .items
            .get(slot)
            .and_then(Option::as_deref)
            .is_some_and(|raw| {
                before[slot]
                    .as_deref()
                    .is_some_and(|old| compacting_resource_matches(&stacks, raw, old))
            })
        {
            queue_compact(bag, slot, gui);
        } else if let Some(raw) = before[slot].as_deref()
            && let Some(other) = bag.items.iter().position(|item| {
                item.as_deref()
                    .is_some_and(|item| compacting_resource_matches(&stacks, item, raw))
            })
        {
            queue_compact(bag, other, gui);
        }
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

pub(super) fn cooking_upgrade(bag: &Bag) -> Option<(crafting::CookingKind, bool)> {
    use crafting::CookingKind::{Blasting, Smelting, Smoking};
    bag.upgrades.iter().flatten().find_map(|raw| {
        Some(match single_item_id(raw)?.strip_prefix(NS)? {
            "smelting_upgrade" => (Smelting, false),
            "auto_smelting_upgrade" => (Smelting, true),
            "smoking_upgrade" => (Smoking, false),
            "auto_smoking_upgrade" => (Smoking, true),
            "blasting_upgrade" => (Blasting, false),
            "auto_blasting_upgrade" => (Blasting, true),
            _ => return None,
        })
    })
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
    )
}

fn start_cooking_with(
    bag: &mut Bag,
    automatic: bool,
    recipe: impl Fn(crafting::CookingKind, &[u8]) -> Option<crafting::CookingRecipe>,
    fuel_lookup: impl Fn(crafting::CookingKind, &[u8]) -> Option<(u32, Vec<u8>)>,
    max: impl Fn(&[u8]) -> Option<u32>,
) -> bool {
    let Some((kind, auto)) = cooking_upgrade(bag) else {
        return false;
    };
    if bag.cooking.busy() || bag.infinity() != 0 || automatic && !auto {
        return false;
    }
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
pub fn cooking_tick(_world: World<'_>, bag: &mut Bag, ticks: u32) -> (bool, u32) {
    if bag.cooking.job.is_none() {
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
    let excess = ticks.saturating_sub(old);
    let mut items = bag.items.clone();
    if !storage_allows(&job.result) || insert(&mut items, &job.result, max).is_none() {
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

pub(super) fn execute_anvil(
    player: moddedmc_api::Player<'_>,
    bag: &mut Bag,
    output: &mut RecipeOutput<'_>,
    index: usize,
    expected: &Stack,
    preview: &crafting::AnvilResult,
    admin: bool,
) -> Result<(), &'static str> {
    let raw = bag
        .upgrades
        .get(index)
        .filter(|raw| same_stack(raw, expected))
        .and_then(Option::as_deref)
        .ok_or("Anvil upgrade changed. Reopen the backpack.")?;
    let state = Anvil::decode(raw).ok_or("Anvil upgrade is unavailable.")?;
    let result = state
        .preview(player)
        .filter(|result| {
            result.levels == preview.levels
                && result.base_count == preview.base_count
                && result.addition_count == preview.addition_count
                && same_stack(&Some(result.result.clone()), &Some(preview.result.clone()))
        })
        .ok_or("Anvil result changed. Reopen the backpack.")?;
    let replacement = state
        .apply_inputs(&result)
        .and_then(|next| next.encode(raw))
        .ok_or("Anvil input or rename changed.")?;
    let stacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let storage = RecipeStorage::for_bag(bag, admin);
    output
        .insert(storage, &mut bag.items, &result.result, stacks)
        .ok_or("Anvil result does not fit in its destination.")?;
    bag.upgrades[index] = Some(replacement);
    Ok(())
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
        let template = match bag.items.first().and_then(Option::as_deref) {
            None => None,
            Some(raw) if safe_stack(raw) => with_amount(raw, 1),
            Some(_) => return Err("This item cannot be used as a void filter."),
        };
        let upgrade = bag
            .upgrades
            .iter_mut()
            .flatten()
            .find(|upgrade| {
                filters::kind(upgrade).is_some_and(|(kind, _, _)| kind == filters::Kind::Void)
            })
            .ok_or("Void upgrade unavailable.")?;
        let mut filter = filters::Filter::read(upgrade).ok_or("Invalid void filter.")?;
        if !filter.set_template(0, template.as_deref()) {
            return Err("Invalid or duplicate void filter.");
        }
        *upgrade = filter.write(upgrade).ok_or("Could not save void filter.")?;
        bag.void_filter = None;
        return Ok(());
    }
    let craft = crafting::require().map_err(|_| "Native recipe service unavailable.")?;
    let stacks: ItemStacks = stacks::require().map_err(|_| "Native stack service unavailable.")?;
    let max = |raw: &[u8]| stacks.info(raw).map(|i| i.max_count);
    let remainder = |raw: &[u8]| craft.remainder(raw);
    let plan = match op {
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
        Operation::Smith => return Err("Open the dedicated smithing upgrade tab."),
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
    fn stack(id: &str, count: u32) -> Vec<u8> {
        with_amount(marker(id).as_deref().unwrap(), count).unwrap()
    }
    #[test]
    fn shift_result_spans_both_destinations_or_changes_neither() {
        let result = stack("minecraft:diamond", 3);
        let mut bag = [Some(stack("minecraft:diamond", 63))];
        let mut player = [Some(stack("minecraft:diamond", 62))];
        let original_bag = bag.clone();
        let original_player = player.clone();
        let cannot_fit = stack("minecraft:diamond", 4);
        assert!(
            split_shift_result(
                64.into(),
                &mut bag,
                &mut player,
                &cannot_fit,
                true,
                same_item,
                |_| Some(64)
            )
            .is_none()
        );
        assert_eq!(bag, original_bag);
        assert_eq!(player, original_player);
        assert_eq!(
            split_shift_result(
                64.into(),
                &mut bag,
                &mut player,
                &result,
                false,
                same_item,
                |_| Some(64)
            ),
            Some(())
        );
        assert_eq!(amount(bag[0].as_deref().unwrap()), Some(64));
        assert_eq!(amount(player[0].as_deref().unwrap()), Some(64));
    }

    #[test]
    fn crafting_grid_persists_and_consumes_only_one_per_slot() {
        let raw = stack("sophisticatedbackpacks:crafting_upgrade", 1);
        let mut grid = CraftGrid::decode(&raw).unwrap();
        let mut input = grid.slots.clone();
        input[0] = Some(stack("minecraft:milk_bucket", 1));
        input[4] = Some(stack("minecraft:sugar", 2));
        assert!(grid.replace_inputs(
            &[None, None, None, None, None, None, None, None, None],
            &input
        ));
        assert!(!grid.replace_inputs(
            &[None, None, None, None, None, None, None, None, None],
            &input
        ));
        let saved = grid.encode(&raw).unwrap();
        assert_eq!(CraftGrid::decode(&saved), Some(grid.clone()));
        let choice = Choice {
            result: stack("minecraft:cake", 1),
            id: None,
            serializer: "minecraft:crafting_shaped".into(),
        };
        let remainder = |raw: &[u8]| {
            (item_id(raw).as_deref() == Some("minecraft:milk_bucket"))
                .then(|| stack("minecraft:bucket", 1))
        };
        assert!(
            grid.apply(
                &choice,
                &[Some(stack("minecraft:stone", 64))],
                remainder,
                |_| Some(64)
            )
            .is_none()
        );
        let (next, items) = grid
            .apply(&choice, &[None], remainder, |_| Some(64))
            .unwrap();
        assert_eq!(
            item_id(next.slots[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:bucket")
        );
        assert_eq!(amount(next.slots[4].as_deref().unwrap()), Some(1));
        assert_eq!(
            item_id(items[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:cake")
        );
        assert_eq!(grid.slots, input);
    }
    #[test]
    fn crafting_storage_output_respects_stack_upgrades_and_downgrades() {
        let mut grid = CraftGrid::default();
        grid.slots[0] = Some(stack("minecraft:oak_planks", 1));
        let choice = Choice {
            result: stack("minecraft:oak_slab", 6),
            id: None,
            serializer: "minecraft:crafting_shaped".into(),
        };
        let storage = [Some(stack("minecraft:oak_slab", 64))];
        let (next, items) = grid
            .apply_with_refill(
                &choice,
                &storage,
                |_| None,
                |_| Some(64),
                128u32,
                |_, _| Some(false),
            )
            .unwrap();
        assert!(next.slots[0].is_none());
        assert_eq!(
            items[0].as_deref().and_then(stack_fields),
            stack_fields(&stack("minecraft:oak_slab", 70))
        );
        let storage = [Some(stack("minecraft:oak_slab", 4))];
        assert!(
            grid.apply_with_refill(
                &choice,
                &storage,
                |_| None,
                |_| Some(64),
                8u32,
                |_, _| { Some(false) }
            )
            .is_none()
        );
        assert_eq!(amount(grid.slots[0].as_deref().unwrap()), Some(1));
        assert_eq!(amount(storage[0].as_deref().unwrap()), Some(4));
    }
    #[test]
    fn crafting_refill_uses_exact_storage_once_per_cell_and_skips_remainders() {
        let upgrade = stack("sophisticatedbackpacks:crafting_upgrade", 1);
        let mut grid = CraftGrid::decode(&upgrade).unwrap();
        assert!(!grid.refill);
        grid.slots[0] = Some(stack("minecraft:sugar", 2));
        grid.slots[1] = Some(stack("minecraft:sugar", 1));
        grid.slots[2] = Some(stack("minecraft:milk_bucket", 1));
        let choice = Choice {
            result: stack("minecraft:cake", 1),
            id: None,
            serializer: "minecraft:crafting_shaped".into(),
        };
        let remainder = |raw: &[u8]| {
            (item_id(raw).as_deref() == Some("minecraft:milk_bucket"))
                .then(|| stack("minecraft:bucket", 1))
        };
        let mut variant = stack_fields(&stack("minecraft:sugar", 1)).unwrap();
        variant.insert(
            "components".into(),
            Value::Compound(std::collections::HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String("variant".into()),
            )])),
        );
        let variant = fastnbt::to_bytes(&variant).unwrap();
        let storage = vec![
            Some(variant.clone()),
            Some(stack("minecraft:sugar", 1)),
            Some(stack("minecraft:milk_bucket", 1)),
            None,
        ];
        let (normal, _) = grid
            .apply(&choice, &storage, remainder, |_| Some(64))
            .unwrap();
        assert_eq!(amount(normal.slots[0].as_deref().unwrap()), Some(1));
        assert!(normal.slots[1].is_none());
        grid.refill = true;
        assert_eq!(
            CraftGrid::decode(&grid.encode(&upgrade).unwrap()),
            Some(grid.clone())
        );
        let (next, items) = grid
            .apply(&choice, &storage, remainder, |_| Some(64))
            .unwrap();
        assert_eq!(next.slots[0], grid.slots[0]);
        assert!(next.slots[1].is_none());
        assert!(same_stack(
            &next.slots[2],
            &Some(stack("minecraft:bucket", 1))
        ));
        assert_eq!(items[0], Some(variant));
        assert_eq!(items[2], storage[2]);
        assert!(same_stack(&items[1], &Some(stack("minecraft:cake", 1))));
        // A matching source with two items cannot make room for the output.
        let full = [Some(stack("minecraft:sugar", 3))];
        assert!(
            grid.apply(&choice, &full, remainder, |_| Some(64))
                .is_none()
        );
    }
    #[test]
    fn crafting_refill_uses_player_only_after_storage_and_debits_each_cell_once() {
        let mut grid = CraftGrid {
            refill: true,
            ..CraftGrid::default()
        };
        for slot in &mut grid.slots[..3] {
            *slot = Some(stack("minecraft:oak_planks", 1));
        }
        let choice = Choice {
            result: stack("minecraft:oak_slab", 6),
            id: None,
            serializer: "minecraft:crafting_shaped".into(),
        };
        let storage = vec![Some(stack("minecraft:oak_planks", 1)), None];
        let mut player_items = vec![
            Some(stack("minecraft:birch_planks", 2)),
            Some(stack("minecraft:oak_planks", 1)),
        ];
        let mut priority_storage = storage.clone();
        assert_eq!(
            refill_grid_ingredient(
                &mut priority_storage,
                &mut player_items,
                grid.slots[0].as_deref().unwrap(),
                &same_item
            ),
            Some(true)
        );
        assert!(priority_storage[0].is_none());
        assert_eq!(amount(player_items[1].as_deref().unwrap()), Some(1));
        let (next, items) = grid
            .apply_with_refill(
                &choice,
                &storage,
                |_| None,
                |_| Some(64),
                64u32,
                |items, raw| refill_grid_ingredient(items, &mut player_items, raw, &same_item),
            )
            .unwrap();
        for i in 0..2 {
            assert_eq!(
                next.slots[i].as_deref().and_then(stack_fields),
                grid.slots[i].as_deref().and_then(stack_fields)
            );
        }
        assert!(next.slots[2].is_none());
        assert_eq!(
            items[0].as_deref().and_then(stack_fields),
            stack_fields(&choice.result)
        );
        assert!(items[1].is_none());
        assert_eq!(
            player_items[0].as_deref().and_then(stack_fields),
            stack_fields(&stack("minecraft:birch_planks", 2))
        );
        assert!(player_items[1].is_none());
    }
    #[test]
    fn crafting_refill_matches_effective_components_in_storage_and_player() {
        let mut grid = CraftGrid {
            refill: true,
            ..Default::default()
        };
        for slot in &mut grid.slots[..3] {
            *slot = Some(stack("minecraft:oak_planks", 1));
        }
        let mut fields = stack_fields(&stack("minecraft:oak_planks", 1)).unwrap();
        fields.insert("components".into(), Value::Compound(Default::default()));
        let equivalent = fastnbt::to_bytes(&fields).unwrap();
        assert!(!same_item(&equivalent, grid.slots[0].as_deref().unwrap()));
        let other = stack("minecraft:birch_planks", 1);
        let named = icon("minecraft:oak_planks", "Different components").unwrap();
        let storage = [
            Some(other.clone()),
            Some(named.clone()),
            Some(equivalent.clone()),
            None,
        ];
        let mut player = [Some(equivalent)];
        let choice = Choice {
            result: stack("minecraft:oak_slab", 6),
            id: None,
            serializer: "minecraft:crafting_shaped".into(),
        };
        let (next, items) = grid
            .apply_with_refill(
                &choice,
                &storage,
                |_| None,
                |_| Some(64),
                64u32,
                |items, raw| {
                    refill_grid_ingredient(items, &mut player, raw, &|candidate, _| {
                        item_id(candidate).as_deref() == Some("minecraft:birch_planks")
                            || stack_fields(candidate).unwrap().get("components")
                                == Some(&Value::Compound(Default::default()))
                    })
                },
            )
            .unwrap();
        for i in 0..2 {
            assert_eq!(
                next.slots[i].as_deref().and_then(stack_fields),
                grid.slots[i].as_deref().and_then(stack_fields)
            );
        }
        assert!(next.slots[2].is_none());
        assert_eq!(
            items[0].as_deref().and_then(stack_fields),
            stack_fields(&other)
        );
        assert_eq!(
            items[1].as_deref().and_then(stack_fields),
            stack_fields(&named)
        );
        assert_eq!(
            items[2].as_deref().and_then(stack_fields),
            stack_fields(&choice.result)
        );
        assert!(items[3].is_none());
        assert!(player[0].is_none());
    }
    #[test]
    fn crafting_selection_survives_recipe_order_changes_and_falls_back() {
        let upgrade = stack("sophisticatedbackpacks:crafting_upgrade", 1);
        let mut grid = CraftGrid::decode(&upgrade).unwrap();
        grid.slots[0] = Some(stack("minecraft:oak_planks", 1));
        let first = Choice {
            result: stack("minecraft:stick", 1),
            id: Some("test:first".into()),
            serializer: "minecraft:crafting_shapeless".into(),
        };
        let second = Choice {
            result: stack("minecraft:oak_button", 1),
            id: Some("test:second".into()),
            serializer: "minecraft:crafting_shapeless".into(),
        };
        let choices = [first.clone(), second.clone()];
        assert_eq!(grid.selected_index(&choices), 0);
        assert!(grid.select_next(&choices));
        let mut grid = CraftGrid::decode(&grid.encode(&upgrade).unwrap()).unwrap();
        assert_eq!(grid.selected_index(&choices), 1);
        assert_eq!(grid.selected_index(&[second.clone(), first.clone()]), 0);
        let (next, items) = grid
            .apply(
                &choices[grid.selected_index(&choices)],
                &[None],
                |_| None,
                |_| Some(64),
            )
            .unwrap();
        assert!(next.slots[0].is_none());
        // NBT field order is not stable across re-encoding; compare decoded fields.
        assert_eq!(
            items[0].as_deref().and_then(crate::stack_fields),
            crate::stack_fields(&second.result)
        );
        assert_eq!(grid.selected_index(std::slice::from_ref(&first)), 0);
        assert!(!grid.select_next(&[first]));
        assert!(grid.select_next(&choices));
        assert_eq!(grid.selected_index(&choices), 0);
    }
    #[test]
    fn smithing_inputs_persist_and_result_consumes_one_of_each_atomically() {
        let raw = stack("sophisticatedbackpacks:smithing_upgrade", 1);
        let mut smith = Smithing::decode(&raw).unwrap();
        let inputs = [
            Some(stack("minecraft:netherite_upgrade_smithing_template", 2)),
            Some(stack("minecraft:diamond_sword", 1)),
            Some(stack("minecraft:netherite_ingot", 3)),
        ];
        assert!(
            smith
                .preview_with(|_, _, _| panic!("empty input"))
                .is_none()
        );
        assert!(smith.replace_inputs(&[None, None, None], &inputs, |_, _| true));
        assert!(!smith.replace_inputs(&[None, None, None], &inputs, |_, _| true));
        let saved = smith.encode(&raw).unwrap();
        assert_eq!(Smithing::decode(&saved), Some(smith.clone()));
        assert!(Smithing::decode(&stack("sophisticatedbackpacks:crafting_upgrade", 1)).is_none());
        let preview = smith
            .preview_with(|template, base, addition| {
                assert_eq!(
                    item_id(template).as_deref(),
                    Some("minecraft:netherite_upgrade_smithing_template")
                );
                assert_eq!(item_id(base).as_deref(), Some("minecraft:diamond_sword"));
                assert_eq!(
                    item_id(addition).as_deref(),
                    Some("minecraft:netherite_ingot")
                );
                assert!(
                    [template, base, addition]
                        .iter()
                        .all(|raw| amount(raw) == Some(1))
                );
                Some(stack("minecraft:netherite_sword", 1))
            })
            .unwrap();
        let full = [Some(stack("minecraft:dirt", 64))];
        assert!(smith.take(&preview, &full, |_| Some(64), 64).is_none());
        assert_eq!(smith.slots, inputs);
        let (next, items) = smith.take(&preview, &[None], |_| Some(1), 64).unwrap();
        assert_eq!(amount(next.slots[0].as_deref().unwrap()), Some(1));
        assert!(next.slots[1].is_none());
        assert_eq!(amount(next.slots[2].as_deref().unwrap()), Some(2));
        assert!(same_stack(&items[0], &Some(preview.result.clone())));
        assert!(
            next.preview_with(|_, _, _| panic!("missing base"))
                .is_none()
        );
        assert!(next.take(&preview, &[None], |_| Some(1), 64).is_none());
        assert_eq!(Smithing::decode(&next.encode(&raw).unwrap()), Some(next));
    }

    #[test]
    fn smithing_menu_only_admits_the_matching_input_role() {
        use crafting::SmithingRole::{Addition, Base, Template};

        for (slot, role) in [(0, Template), (1, Base), (2, Addition)] {
            let admitted: Vec<_> = (0..4)
                .filter(|&candidate| Smithing::menu_accepts(candidate, |found| found == role))
                .collect();
            assert_eq!(admitted, [slot]);
        }
        assert!(!Smithing::menu_accepts(3, |_| true));
    }

    #[test]
    fn smithing_admission_checks_roles_and_allows_legacy_extraction() {
        use crafting::SmithingRole::{Addition, Base, Template};
        let mut state = Smithing::default();
        let inputs = [
            Some(stack("minecraft:netherite_upgrade_smithing_template", 2)),
            Some(stack("minecraft:diamond_sword", 1)),
            Some(stack("minecraft:netherite_ingot", 3)),
        ];
        let accepts = |role, raw: &[u8]| {
            item_id(raw).as_deref()
                == Some(match role {
                    Template => "minecraft:netherite_upgrade_smithing_template",
                    Base => "minecraft:diamond_sword",
                    Addition => "minecraft:netherite_ingot",
                })
        };
        let mut swapped = inputs.clone();
        swapped.swap(0, 2);
        assert!(!state.replace_inputs(&[None, None, None], &swapped, accepts));
        assert_eq!(state.slots, [None, None, None]);
        assert!(state.replace_inputs(&[None, None, None], &inputs, accepts));
        let mut increased = inputs.clone();
        increased[0] = Some(stack("minecraft:netherite_upgrade_smithing_template", 3));
        assert!(!state.replace_inputs(&inputs, &increased, |_, _| false));
        assert_eq!(state.slots, inputs);
        let mut reduced = inputs.clone();
        reduced[0] = Some(stack("minecraft:netherite_upgrade_smithing_template", 1));
        reduced[1] = None;
        assert!(state.replace_inputs(&inputs, &reduced, |_, _| false));
        assert_eq!(state.slots, reduced);
    }

    #[test]
    fn smithing_output_respects_upgraded_and_downgraded_storage_limits() {
        let smith = Smithing {
            slots: [
                Some(stack("minecraft:netherite_upgrade_smithing_template", 1)),
                Some(stack("minecraft:diamond_sword", 1)),
                Some(stack("minecraft:netherite_ingot", 1)),
            ],
        };
        let preview = Choice {
            result: stack("minecraft:netherite_ingot", 1),
            id: None,
            serializer: "minecraft:smithing".into(),
        };
        let storage = [Some(stack("minecraft:netherite_ingot", 64))];
        let (next, items) = smith.take(&preview, &storage, |_| Some(64), 128).unwrap();
        assert!(next.slots.iter().all(Option::is_none));
        assert_eq!(amount(items[0].as_deref().unwrap()), Some(65));
        let storage = [Some(stack("minecraft:netherite_ingot", 8))];
        assert!(smith.take(&preview, &storage, |_| Some(64), 8).is_none());
        assert!(smith.slots.iter().all(Option::is_some));
        assert_eq!(amount(storage[0].as_deref().unwrap()), Some(8));
    }

    #[test]
    fn stonecutter_selection_and_input_persist_and_take_is_atomic() {
        let raw = stack("sophisticatedbackpacks:stonecutter_upgrade", 1);
        let mut state = Stonecutter::decode(&raw).unwrap();
        let input = Some(stack("minecraft:stone", 2));
        assert!(state.replace_input(&None, &input));
        assert!(!state.replace_input(&None, &None));
        let choices = vec![
            Choice {
                result: stack("minecraft:stone_slab", 2),
                id: None,
                serializer: "minecraft:stonecutting".into(),
            },
            Choice {
                result: stack("minecraft:stone_bricks", 1),
                id: None,
                serializer: "minecraft:stonecutting".into(),
            },
        ];
        assert!(state.preview(&choices).is_none());
        state.select(&choices[0], &choices).unwrap();
        let saved = state.encode(&raw).unwrap();
        assert_eq!(Stonecutter::decode(&saved), Some(state.clone()));
        assert_eq!(
            state.preview(&[choices[1].clone(), choices[0].clone()]),
            Some(&choices[0])
        );
        assert!(state.preview(&choices[1..]).is_none());
        assert!(
            state
                .take(&choices, &[Some(stack("minecraft:dirt", 64))], |_| Some(64))
                .is_none()
        );
        assert_eq!(state.input, input);
        let (next, items) = state.take(&choices, &[None], |_| Some(64)).unwrap();
        assert_eq!(amount(next.input.as_deref().unwrap()), Some(1));
        assert!(same_stack(&items[0], &Some(choices[0].result.clone())));
        let (mut next, items) = next.take(&choices, &items, |_| Some(64)).unwrap();
        assert!(next.input.is_none());
        assert!(next.preview(&choices).is_none());
        assert_eq!(amount(items[0].as_deref().unwrap()), Some(4));
        assert!(next.replace_input(&None, &Some(stack("minecraft:granite", 1))));
        assert!(next.preview(&choices).is_none());
        assert!(next.replace_input(&next.input.clone(), &input));
        assert_eq!(next.preview(&choices), Some(&choices[0]));
    }

    #[test]
    fn stonecutter_selection_survives_input_component_changes() {
        let mut state = Stonecutter {
            input: Some(stack("minecraft:stone", 1)),
            ..Default::default()
        };
        let choice = Choice {
            result: stack("minecraft:stone_slab", 2),
            id: None,
            serializer: "minecraft:stonecutting".into(),
        };
        let choices = [choice.clone()];
        state.select(&choice, &choices).unwrap();
        let named = icon("minecraft:stone", "Named stone");
        assert!(state.replace_input(&state.input.clone(), &named));
        assert_eq!(state.preview(&choices), Some(&choice));
        assert!(state.preview(&[]).is_none());
        let (next, items) = state.take(&choices, &[None], |_| Some(64)).unwrap();
        assert!(next.input.is_none());
        assert_eq!(
            stack_fields(items[0].as_deref().unwrap()),
            stack_fields(&choice.result)
        );
    }

    #[test]
    fn stonecutter_refill_is_opt_in_exact_and_atomic() {
        let raw = stack("sophisticatedbackpacks:stonecutter_upgrade", 1);
        let mut state = Stonecutter::decode(&raw).unwrap();
        state.input = Some(stack("minecraft:stone", 1));
        assert!(!state.refill);
        let choice = Choice {
            result: stack("minecraft:stone_slab", 2),
            id: None,
            serializer: "minecraft:stonecutting".into(),
        };
        let choices = [choice.clone()];
        state.select(&choice, &choices).unwrap();
        let storage = [
            Some(stack("minecraft:granite", 1)),
            Some(stack("minecraft:stone", 3)),
            None,
        ];
        let (disabled, _) = state.take(&choices, &storage, |_| Some(64)).unwrap();
        assert!(disabled.input.is_none());
        state.refill = true;
        assert!(state.take(&choices, &storage[..2], |_| Some(64)).is_none());
        let (next, items) = state.take(&choices, &storage, |_| Some(64)).unwrap();
        assert!(same_stack(&next.input, &state.input));
        assert!(same_stack(&items[0], &storage[0]));
        assert!(same_stack(&items[1], &Some(stack("minecraft:stone", 2))));
        assert!(same_stack(&items[2], &Some(choice.result.clone())));
        assert_eq!(next.preview(&choices), Some(&choice));
        let (next, items) = next.take(&choices, &items, |_| Some(64)).unwrap();
        assert!(same_stack(&next.input, &state.input));
        assert!(same_stack(&items[1], &Some(stack("minecraft:stone", 1))));
        let (next, items) = next.take(&choices, &items, |_| Some(64)).unwrap();
        assert!(items[1].is_none());
        let (next, _) = next.take(&choices, &items, |_| Some(64)).unwrap();
        assert!(next.input.is_none());
        assert_eq!(Stonecutter::decode(&next.encode(&raw).unwrap()), Some(next));
        state.input = Some(stack("minecraft:stone", 2));
        let named = icon("minecraft:stone", "Different components");
        let (next, items) = state
            .take(&choices, &[named.clone(), None], |_| Some(64))
            .unwrap();
        assert!(same_stack(&next.input, &Some(stack("minecraft:stone", 1))));
        assert!(same_stack(&items[0], &named));
    }

    #[test]
    fn stonecutter_refill_compares_effective_components_and_item_id() {
        let mut state = Stonecutter {
            input: Some(stack("minecraft:stone", 1)),
            refill: true,
            ..Default::default()
        };
        let choices = [Choice {
            result: stack("minecraft:stone_slab", 2),
            id: None,
            serializer: "minecraft:stonecutting".into(),
        }];
        state.select(&choices[0], &choices).unwrap();
        let mut fields = stack_fields(&stack("minecraft:stone", 2)).unwrap();
        fields.insert("components".into(), Value::Compound(Default::default()));
        let equivalent = fastnbt::to_bytes(&fields).unwrap();
        assert!(!same_item(&equivalent, state.input.as_deref().unwrap()));
        let other = stack("minecraft:granite", 2);
        let named = icon("minecraft:stone", "Different components").unwrap();
        let storage = [
            Some(other.clone()),
            Some(named.clone()),
            Some(equivalent),
            None,
        ];
        let (next, items) = state
            .take_with_match(
                &choices,
                &storage,
                |raw, _| {
                    item_id(raw).as_deref() == Some("minecraft:granite")
                        || stack_fields(raw).unwrap().get("components")
                            == Some(&Value::Compound(Default::default()))
                },
                |_| Some(64),
                64u32,
            )
            .unwrap();
        assert!(same_stack(&next.input, &state.input));
        assert_eq!(
            stack_fields(items[0].as_deref().unwrap()),
            stack_fields(&other)
        );
        assert_eq!(
            stack_fields(items[1].as_deref().unwrap()),
            stack_fields(&named)
        );
        assert_eq!(amount(items[2].as_deref().unwrap()), Some(1));
        assert_eq!(
            stack_fields(items[3].as_deref().unwrap()),
            stack_fields(&choices[0].result)
        );
    }

    #[test]
    fn recipe_refill_preserves_infinity_seeds_and_requires_permission_and_empty_output() {
        let seed = Some(stack("minecraft:stone", 1));
        let choice = Choice {
            result: stack("minecraft:stone_slab", 2),
            id: None,
            serializer: "minecraft:stonecutting".into(),
        };
        let mut grid = CraftGrid {
            refill: true,
            ..CraftGrid::default()
        };
        grid.slots[0] = seed.clone();
        let mut stone = Stonecutter {
            input: seed.clone(),
            refill: true,
            ..Default::default()
        };
        stone
            .select(&choice, std::slice::from_ref(&choice))
            .unwrap();
        let items = [seed.clone(), Some(choice.result.clone()), None];
        for (infinity, admin) in [(1, false), (2, true), (2, false)] {
            let storage = RecipeStorage {
                base: 64,
                infinity,
                admin,
            };
            let craft = grid.apply_with_refill(
                &choice,
                &items,
                |_| None,
                |_| Some(64),
                storage,
                |items, raw| storage.take(items, raw, &same_item),
            );
            let cut = stone.take_with_match(
                std::slice::from_ref(&choice),
                &items,
                same_item,
                |_| Some(64),
                storage,
            );
            if infinity == 2 && !admin {
                assert!(craft.is_none());
                assert!(cut.is_none());
                continue;
            }
            let (next, crafted) = craft.unwrap();
            let (next_stone, cut) = cut.unwrap();
            assert!(same_stack(&next.slots[0], &seed));
            assert!(same_stack(&next_stone.input, &seed));
            for result in [crafted, cut] {
                assert!(
                    result[..2]
                        .iter()
                        .zip(&items[..2])
                        .all(|(a, b)| same_stack(a, b))
                );
                assert!(same_stack(&result[2], &Some(choice.result.clone())));
            }
            assert!(
                stone
                    .take_with_match(
                        std::slice::from_ref(&choice),
                        &items[..2],
                        same_item,
                        |_| Some(64),
                        storage,
                    )
                    .is_none()
            );
        }
    }

    #[test]
    fn stonecutter_output_respects_upgraded_and_downgraded_storage_limits() {
        let mut state = Stonecutter {
            input: Some(stack("minecraft:stone", 1)),
            ..Default::default()
        };
        let choices = [Choice {
            result: stack("minecraft:stone_slab", 2),
            id: None,
            serializer: "minecraft:stonecutting".into(),
        }];
        state.select(&choices[0], &choices).unwrap();
        let storage = [Some(stack("minecraft:stone_slab", 64))];
        let (next, items) = state
            .take_with_match(&choices, &storage, same_item, |_| Some(64), 128u32)
            .unwrap();
        assert!(next.input.is_none());
        assert_eq!(amount(items[0].as_deref().unwrap()), Some(66));

        let storage = [Some(stack("minecraft:stone_slab", 7))];
        assert!(
            state
                .take_with_match(&choices, &storage, same_item, |_| Some(64), 8u32)
                .is_none()
        );
        assert_eq!(amount(state.input.as_deref().unwrap()), Some(1));
        assert_eq!(amount(storage[0].as_deref().unwrap()), Some(7));
    }

    #[test]
    fn stonecutter_output_merges_effective_components_in_full_storage() {
        let mut state = Stonecutter {
            input: Some(stack("minecraft:stone", 1)),
            ..Default::default()
        };
        let choices = [Choice {
            result: stack("minecraft:stone_slab", 2),
            id: None,
            serializer: "minecraft:stonecutting".into(),
        }];
        state.select(&choices[0], &choices).unwrap();
        let mut fields = stack_fields(&stack("minecraft:stone_slab", 62)).unwrap();
        fields.insert("components".into(), Value::Compound(Default::default()));
        let equivalent = fastnbt::to_bytes(&fields).unwrap();
        assert!(!same_item(&equivalent, &choices[0].result));
        let named = icon("minecraft:stone_slab", "Different components").unwrap();
        let other = stack("minecraft:granite_slab", 62);
        let storage = [Some(named.clone()), Some(other.clone()), Some(equivalent)];
        let matches = |raw: &[u8], _: &[u8]| {
            stack_fields(raw).unwrap().get("components")
                == Some(&Value::Compound(Default::default()))
                || item_id(raw).as_deref() == Some("minecraft:granite_slab")
        };
        let (next, items) = state
            .take_with_match(&choices, &storage, matches, |_| Some(64), 64u32)
            .unwrap();
        assert!(next.input.is_none());
        assert_eq!(
            stack_fields(items[0].as_deref().unwrap()),
            stack_fields(&named)
        );
        assert_eq!(
            stack_fields(items[1].as_deref().unwrap()),
            stack_fields(&other)
        );
        fields.insert("count".into(), Value::Int(64));
        assert_eq!(stack_fields(items[2].as_deref().unwrap()), Some(fields));
        assert!(
            state
                .take_with_match(&choices, &items, matches, |_| Some(64), 64u32)
                .is_none()
        );
        assert_eq!(amount(state.input.as_deref().unwrap()), Some(1));
    }

    #[test]
    fn smelting_uses_separate_slots_and_burns_through_idle_time() {
        let upgrade = stack("sophisticatedbackpacks:smelting_upgrade", 1);
        let mut state = Smelting::decode(&upgrade).unwrap();
        let inputs = [
            Some(stack("minecraft:raw_iron", 2)),
            Some(stack("minecraft:coal", 1)),
            None,
        ];
        assert_eq!(
            state.replace_with(&[None, None, None], &inputs, |_| true, |_| true),
            Some(0)
        );
        let recipe = |_: &[u8]| {
            Some(crafting::CookingRecipe {
                id: "minecraft:iron_ingot".into(),
                result: stack("minecraft:iron_ingot", 1),
                ticks: 200,
                experience: 1.0,
            })
        };
        let fuel = |_: &[u8]| Some((1600, Vec::new()));
        state.advance(199, recipe, fuel, |_| Some(64), same_item);
        assert_eq!(state.progress, 199);
        assert_eq!(state.burn, 1401);
        assert_eq!(state.slots[0], inputs[0]);
        assert!(state.slots[1].is_none() && state.slots[2].is_none());
        let raw = state.encode(&upgrade).unwrap();
        let mut state = Smelting::decode(&raw).unwrap();
        state.advance(201, recipe, fuel, |_| Some(64), same_item);
        assert!(state.slots[0].is_none());
        assert_eq!(state.slots[2].as_deref().and_then(amount), Some(2));
        assert_eq!(state.experience, 2.0);
        state.advance(20, recipe, fuel, |_| Some(64), same_item);
        assert_eq!(state.burn, 1180);
        let before = state.slots.clone();
        let mut wrong = before.clone();
        wrong[2] = Some(stack("minecraft:iron_ingot", 3));
        assert_eq!(
            state.replace_with(&before, &wrong, |_| true, |_| true),
            None
        );
        assert_eq!(
            state.replace_with(&before, &[None, None, None], |_| true, |_| true),
            Some(2)
        );
        assert_eq!(state.experience, 0.0);
    }

    #[test]
    fn configured_cooking_speed_and_fuel_efficiency_are_variant_specific() {
        use crafting::CookingKind::*;
        let configs: CookingConfigs = serde_json::from_str(
            r#"{"smokingUpgrade":{"smeltingSpeedMultiplier":2.0,"fuelEfficiencyMultiplier":1.5},"autoSmokingUpgrade":{"smeltingSpeedMultiplier":0.1}}"#,
        )
        .unwrap();
        let config = configs.for_upgrade(Smoking, false);
        assert_eq!(
            configs.for_upgrade(Smoking, true).smelting_speed_multiplier,
            1.0
        );
        assert_eq!(
            configs
                .for_upgrade(Smelting, false)
                .fuel_efficiency_multiplier,
            1.0
        );
        let mut state = self::Smelting {
            slots: [
                Some(stack("minecraft:raw_iron", 1)),
                Some(stack("minecraft:coal", 1)),
                None,
            ],
            ..Default::default()
        };
        let recipe = |_, _: &[u8]| {
            Some(crafting::CookingRecipe {
                id: "test:iron".into(),
                result: stack("minecraft:iron_ingot", 1),
                ticks: 100,
                experience: 1.0,
            })
        };
        let fuel = |_, _: &[u8]| Some((800, Vec::new()));
        state.advance_kind(Smoking, 24, config, recipe, fuel, |_| Some(64), same_item);
        assert_eq!(state.progress, 24);
        assert_eq!(state.burn, 576);
        assert!(state.slots[2].is_none());
        state.advance_kind(Smoking, 1, config, recipe, fuel, |_| Some(64), same_item);
        assert_eq!(state.burn, 575);
        assert_eq!(state.slots[2].as_deref().and_then(amount), Some(1));
    }

    #[test]
    fn automatic_cooking_config_resizes_filters_and_fits_every_template() {
        let configs: CookingConfigs = serde_json::from_str(
            r#"{"autoSmokingUpgrade":{"inputFilterSlots":20,"inputFilterSlotsInRow":1,"fuelFilterSlots":20,"fuelFilterSlotsInRow":2}}"#,
        )
        .unwrap();
        let config = configs.for_upgrade(crafting::CookingKind::Smoking, true);
        let mut auto = AutoCooking::default();
        let coal = stack("minecraft:coal", 1);
        assert!(auto.fuel.set_template(0, Some(&coal)));
        auto.resize_filters(config).unwrap();
        assert_eq!(auto.input.templates.len(), 20);
        assert_eq!(auto.fuel.templates.len(), 20);
        assert!(
            auto.fuel
                .set_template(19, Some(&stack("minecraft:charcoal", 1)))
        );
        auto.resize_filters(CookingConfig::default()).unwrap();
        assert_eq!(auto.fuel.templates.len(), 4);
        assert_eq!(
            auto.fuel.templates[0]
                .as_deref()
                .and_then(item_id)
                .as_deref(),
            Some("minecraft:coal")
        );
        for input in 1..=20 {
            for fuel in 1..=20 {
                for width in 1..=6 {
                    for fuel_width in 1..=6 {
                        let (a, b) = auto_filter_layout(input, width, fuel, fuel_width);
                        assert_eq!(a.len(), input);
                        assert_eq!(b.len(), fuel);
                        let mut used = [false; 45];
                        for slot in a.into_iter().chain(b) {
                            assert!((3..45).contains(&slot));
                            assert!(!used[usize::from(slot)]);
                            used[usize::from(slot)] = true;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn cooking_slot_filters_allow_existing_resource_topups_only_in_input_and_fuel() {
        let mut state = Smelting {
            slots: [
                Some(stack("minecraft:raw_iron", 1)),
                Some(stack("minecraft:coal", 1)),
                Some(stack("minecraft:iron_ingot", 1)),
            ],
            ..Default::default()
        };
        let before = state.slots.clone();
        let mut after = before.clone();
        after[0] = Some(stack("minecraft:raw_iron", 2));
        after[1] = Some(stack("minecraft:coal", 2));
        assert_eq!(
            state.replace_with(&before, &after, |_| false, |_| false),
            Some(0)
        );
        let before = state.slots.clone();
        let mut rejected = before.clone();
        rejected[0] = Some(stack("minecraft:raw_gold", 2));
        assert_eq!(
            state.replace_with(&before, &rejected, |_| false, |_| false),
            None
        );
        rejected = before.clone();
        rejected[1] = Some(stack("minecraft:charcoal", 2));
        assert_eq!(
            state.replace_with(&before, &rejected, |_| false, |_| false),
            None
        );
        rejected = before.clone();
        rejected[2] = Some(stack("minecraft:iron_ingot", 2));
        assert_eq!(
            state.replace_with(&before, &rejected, |_| true, |_| true),
            None
        );
        assert_eq!(state.slots, before);
    }

    struct CookingNative<F>(F);
    impl<F: Fn(&[u8], &[u8]) -> bool> filters::Native for CookingNative<F> {
        fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
            Some((self.0)(a, b))
        }
        fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
            Some(false)
        }
    }

    fn cooking_test_bag(items: Vec<Stack>) -> Bag {
        let mut bag = Bag::new(0);
        bag.items = items;
        bag
    }

    #[test]
    fn automatic_cooking_filters_pull_and_push_for_all_variants() {
        use crafting::CookingKind::*;
        for (name, kind) in [
            ("auto_smelting_upgrade", Smelting),
            ("auto_smoking_upgrade", Smoking),
            ("auto_blasting_upgrade", Blasting),
        ] {
            let upgrade = stack(&format!("{NS}{name}"), 1);
            let mut state = self::Smelting::decode(&upgrade).unwrap();
            let ore = stack("minecraft:raw_iron", 3);
            let coal = stack("minecraft:coal", 2);
            let stick = stack("minecraft:stick", 3);
            let mut inventories = [(
                0,
                cooking_test_bag(vec![
                    Some(ore.clone()),
                    Some(stick.clone()),
                    Some(coal.clone()),
                    None,
                ]),
            )];
            let recipe = |k, raw: &[u8]| {
                (k == kind && item_id(raw).as_deref() == Some("minecraft:raw_iron")).then(|| {
                    crafting::CookingRecipe {
                        id: "test:iron".into(),
                        result: stack("minecraft:iron_ingot", 1),
                        ticks: 4,
                        experience: 1.0,
                    }
                })
            };
            let fuel = |k, raw: &[u8]| {
                (k == kind
                    && matches!(
                        item_id(raw).as_deref(),
                        Some("minecraft:coal" | "minecraft:stick")
                    ))
                .then_some((40, vec![]))
            };
            state.advance_auto(
                &mut inventories,
                0,
                1,
                kind,
                CookingConfig::default(),
                recipe,
                fuel,
                |_| Some(64),
                &CookingNative(same_item),
            );
            assert!(state.slots[0].is_none(), "empty input allowlist must block");
            assert_eq!(
                state.slots[1].as_deref().and_then(amount),
                Some(3),
                "empty fuel allowlist permits fuel"
            );
            // Return the initial fuel, then configure both filters.
            assert!(push_cooking_slot(
                &mut inventories,
                0,
                &mut state.slots[1],
                &|_| Some(64),
                &CookingNative(same_item)
            ));
            let auto = state.automatic.as_mut().unwrap();
            assert!(auto.input.set_template(0, Some(&ore)));
            assert!(auto.fuel.set_template(0, Some(&coal)));
            auto.reset_cooldowns();
            state.advance_auto(
                &mut inventories,
                0,
                100,
                kind,
                CookingConfig::default(),
                recipe,
                fuel,
                |_| Some(64),
                &CookingNative(same_item),
            );
            assert!(state.slots[0].is_none());
            assert!(state.slots[2].is_none());
            assert_eq!(state.experience, 3.0);
            assert_eq!(
                inventories[0]
                    .1
                    .items
                    .iter()
                    .flatten()
                    .filter(|raw| item_id(raw).as_deref() == Some("minecraft:iron_ingot"))
                    .map(|raw| amount(raw).unwrap())
                    .sum::<u32>(),
                3
            );
            assert!(
                inventories[0]
                    .1
                    .items
                    .iter()
                    .any(|raw| same_stack(raw, &Some(stick.clone())))
            );
            let saved = state.encode(&upgrade).unwrap();
            assert_eq!(self::Smelting::decode(&saved), Some(state));
        }
    }

    #[test]
    fn automatic_cooking_xp_routes_tanks_independently_of_item_storage() {
        let mut child = Bag::new(0);
        let mut root = Bag::new(2);
        let mut incompatible = tank::Tank::default();
        incompatible.insert("minecraft:water", 1, 1000);
        let raw = marker(tank::ID).unwrap();
        root.upgrades[0] = Some(raw.clone());
        child.upgrades[0] = incompatible.encode(&raw);
        let mut next = Bag::new(0);
        let capacity = tank::capacity(&next, &next.upgrades);
        let mut almost_full = tank::Tank::default();
        almost_full.insert(xp::FLUID, capacity - 2, capacity);
        next.upgrades[0] = almost_full.encode(&raw);
        let mut inventories = [(2, child), (3, next), (1, root)];
        let balance = |bag: &Bag| {
            tank::Tank::decode(bag.upgrades[0].as_deref().unwrap())
                .unwrap()
                .amount
        };
        let mut experience = 0.375;
        push_cooking_xp(&mut inventories, 1, true, &mut experience);
        assert_eq!(balance(&inventories[0].1), 1);
        assert_eq!(balance(&inventories[1].1), capacity);
        assert_eq!(balance(&inventories[2].1), 5);
        assert!((experience - 0.025).abs() < 0.00001);
        inventories[1].1.upgrades[0] = Some(raw);
        experience = 1.0;
        push_cooking_xp(&mut inventories, 1, false, &mut experience);
        assert_eq!(balance(&inventories[1].1), 0);
        assert_eq!(balance(&inventories[2].1), 25);
        assert_eq!(experience, 0.0);
    }

    #[test]
    fn automatic_cooking_routes_children_in_order_and_respects_directional_io() {
        let ore = stack("minecraft:raw_iron", 3);
        let ingot = stack("minecraft:iron_ingot", 3);
        let io = marker("sophisticatedbackpacks:advanced_filter_upgrade").unwrap();
        let mut filter = filters::Filter::read(&io).unwrap();
        assert!(filter.set_template(0, Some(&ore)));
        assert!(filter.set_template(1, Some(&ingot)));
        let mut rejected = cooking_test_bag(vec![Some(ore.clone()), None]);
        rejected.upgrades[0] = filter.write(&io);
        let mut parent = cooking_test_bag(vec![Some(ore.clone()), None]);
        parent.upgrades[0] = filter.write(&io);
        let child = cooking_test_bag(vec![Some(stack("minecraft:raw_iron", 2))]);
        let mut inventories = [(2, rejected), (3, child), (1, parent)];
        let native = CookingNative(same_item);
        let mut input = None;
        assert!(pull_cooking_slot(
            &mut inventories,
            1,
            &mut input,
            |_| true,
            &|_| Some(4),
            &native,
        ));
        assert_eq!(input.as_deref().and_then(amount), Some(4));
        assert!(same_stack(&inventories[0].1.items[0], &Some(ore)));
        assert!(inventories[1].1.items[0].is_none());
        assert_eq!(
            inventories[2].1.items[0].as_deref().and_then(amount),
            Some(1)
        );
        inventories[1].1.items[0] = Some(stack("minecraft:iron_ingot", 63));
        let mut output = Some(ingot);
        assert!(push_cooking_slot(
            &mut inventories,
            1,
            &mut output,
            &|_| Some(64),
            &native
        ));
        assert!(output.is_none());
        assert!(inventories[0].1.items[1].is_none());
        assert_eq!(
            inventories[1].1.items[0].as_deref().and_then(amount),
            Some(64)
        );
        assert_eq!(
            inventories[2].1.items[1].as_deref().and_then(amount),
            Some(2)
        );
    }

    #[test]
    fn automatic_cooking_pull_matches_effective_item_resources() {
        let plain = stack("minecraft:raw_iron", 2);
        let mut fields = stack_fields(&plain).unwrap();
        fields.insert("components".into(), Value::Compound(Default::default()));
        let equivalent = fastnbt::to_bytes(&fields).unwrap();
        assert!(!same_item(&plain, &equivalent));
        let named = icon("minecraft:raw_iron", "Different components");
        let other = Some(stack("minecraft:raw_gold", 2));
        let mut inventories = [(
            0,
            cooking_test_bag(vec![
                other.clone(),
                named.clone(),
                Some(equivalent),
                Some(plain),
            ]),
        )];
        let mut input = Some(stack("minecraft:raw_iron", 1));
        assert!(pull_cooking_slot(
            &mut inventories,
            0,
            &mut input,
            |_| true,
            &|_| Some(4),
            &CookingNative(|raw: &[u8], template: &[u8]| {
                same_item(raw, template)
                    || item_id(raw).as_deref() == Some("minecraft:raw_gold")
                    || stack_fields(raw).unwrap().get("components")
                        == Some(&Value::Compound(Default::default()))
            }),
        ));
        let items = &inventories[0].1.items;
        assert_eq!(amount(input.as_deref().unwrap()), Some(4));
        assert!(same_stack(&items[0], &other));
        assert!(same_stack(&items[1], &named));
        assert!(items[2].is_none());
        assert_eq!(amount(items[3].as_deref().unwrap()), Some(1));
    }

    #[test]
    fn automatic_output_partially_fits_and_preserves_remainder() {
        let mut inventories = [(
            0,
            cooking_test_bag(vec![
                Some(stack("minecraft:iron_ingot", 63)),
                Some(stack("minecraft:stone", 64)),
            ]),
        )];
        let mut output = Some(stack("minecraft:iron_ingot", 3));
        assert!(push_cooking_slot(
            &mut inventories,
            0,
            &mut output,
            &|_| Some(64),
            &CookingNative(same_item)
        ));
        assert_eq!(
            inventories[0].1.items[0].as_deref().and_then(amount),
            Some(64)
        );
        assert_eq!(output.as_deref().and_then(amount), Some(2));
        assert!(!push_cooking_slot(
            &mut inventories,
            0,
            &mut output,
            &|_| Some(64),
            &CookingNative(same_item)
        ));
        inventories[0].1.items[1] = None;
        assert!(push_cooking_slot(
            &mut inventories,
            0,
            &mut output,
            &|_| Some(64),
            &CookingNative(same_item)
        ));
        assert!(output.is_none());
        assert_eq!(
            inventories[0].1.items[1].as_deref().and_then(amount),
            Some(2)
        );
    }

    #[test]
    fn automatic_cooking_push_matches_effective_resources_without_rewriting_destination() {
        let mut fields = stack_fields(&stack("minecraft:iron_ingot", 63)).unwrap();
        fields.insert("components".into(), Value::Compound(Default::default()));
        let equivalent = fastnbt::to_bytes(&fields).unwrap();
        let named = icon("minecraft:iron_ingot", "Different components");
        let other = Some(stack("minecraft:gold_ingot", 63));
        let mut inventories = [(
            0,
            cooking_test_bag(vec![other.clone(), named.clone(), Some(equivalent.clone())]),
        )];
        let mut output = Some(stack("minecraft:iron_ingot", 3));
        assert!(push_cooking_slot(
            &mut inventories,
            0,
            &mut output,
            &|_| Some(64),
            &CookingNative(|candidate: &[u8], _: &[u8]| {
                item_id(candidate).as_deref() == Some("minecraft:gold_ingot")
                    || stack_fields(candidate).unwrap().get("components")
                        == Some(&Value::Compound(Default::default()))
            }),
        ));
        let items = &inventories[0].1.items;
        assert!(same_stack(&items[0], &other));
        assert!(same_stack(&items[1], &named));
        assert_eq!(
            items[2].as_deref().and_then(stack_fields),
            with_amount(&equivalent, 64)
                .as_deref()
                .and_then(stack_fields)
        );
        assert_eq!(output.as_deref().and_then(amount), Some(2));
    }

    #[test]
    fn smelting_output_uses_effective_components_and_retains_destination_patch() {
        let plain = stack("minecraft:iron_ingot", 1);
        let mut fields = stack_fields(&plain).unwrap();
        fields.insert("components".into(), Value::Compound(Default::default()));
        let equivalent = fastnbt::to_bytes(&fields).unwrap();
        assert!(!same_item(&plain, &equivalent));
        let named = icon("minecraft:iron_ingot", "Different components");
        let mut state = Smelting {
            slots: [
                Some(stack("minecraft:raw_iron", 2)),
                Some(stack("minecraft:coal", 1)),
                named.clone(),
            ],
            ..Default::default()
        };
        let recipe = |_: &[u8]| {
            Some(crafting::CookingRecipe {
                id: "minecraft:iron_ingot".into(),
                result: plain.clone(),
                ticks: 1,
                experience: 1.0,
            })
        };
        let fuel = |_: &[u8]| Some((20, Vec::new()));
        let matches = |a: &[u8], b: &[u8]| {
            same_item(a, b)
                || stack_fields(a).unwrap().get("components")
                    == Some(&Value::Compound(Default::default()))
        };
        state.advance(1, recipe, fuel, |_| Some(64), matches);
        assert_eq!(state.slots[2], named);
        assert_eq!(state.burn, 0);
        assert_eq!(state.slots[0].as_deref().and_then(amount), Some(2));
        state.slots[2] = Some(equivalent.clone());
        state.advance(1, recipe, fuel, |_| Some(64), matches);
        assert_eq!(
            state.slots[2].as_deref().and_then(stack_fields),
            with_amount(&equivalent, 2)
                .as_deref()
                .and_then(stack_fields)
        );
        assert_eq!(state.slots[0].as_deref().and_then(amount), Some(1));
        assert_eq!(state.experience, 1.0);
    }

    #[test]
    fn smelting_short_fuel_cools_down_and_full_output_does_not_consume_fuel() {
        let mut state = Smelting {
            slots: [
                Some(stack("minecraft:raw_iron", 1)),
                Some(stack("minecraft:stick", 2)),
                Some(stack("minecraft:iron_ingot", 64)),
            ],
            ..Default::default()
        };
        let recipe = |_: &[u8]| {
            Some(crafting::CookingRecipe {
                id: "minecraft:iron_ingot".into(),
                result: stack("minecraft:iron_ingot", 1),
                ticks: 200,
                experience: 0.7,
            })
        };
        let fuel = |_: &[u8]| Some((100, Vec::new()));
        state.advance(20, recipe, fuel, |_| Some(64), same_item);
        assert_eq!(state.slots[1].as_deref().and_then(amount), Some(2));
        assert_eq!(state.burn, 0);
        state.slots[2] = None;
        state.advance(200, recipe, fuel, |_| Some(64), same_item);
        assert_eq!(state.slots[2].as_deref().and_then(amount), Some(1));
        assert!(state.slots[0].is_none() && state.slots[1].is_none());
        state.slots[0] = Some(stack("minecraft:raw_iron", 1));
        state.slots[1] = Some(stack("minecraft:stick", 1));
        state.advance(110, recipe, fuel, |_| Some(64), same_item);
        assert_eq!(state.progress, 80);
        assert_eq!(state.slots[0].as_deref().and_then(amount), Some(1));
    }

    #[test]
    fn basic_fast_cooking_uses_variant_recipes_and_persists_slots_timers_and_xp() {
        use crafting::CookingKind::{Blasting, Smoking};
        for (name, kind, input, output, other_page) in [
            (
                "smoking_upgrade",
                Smoking,
                "minecraft:beef",
                "minecraft:cooked_beef",
                BLASTING_PAGE,
            ),
            (
                "blasting_upgrade",
                Blasting,
                "minecraft:raw_iron",
                "minecraft:iron_ingot",
                SMOKING_PAGE,
            ),
        ] {
            let upgrade = stack(&format!("{NS}{name}"), 1);
            let (page, _, _) = cooking_tab(kind);
            assert_eq!(cooking_page_kind(page), Some(kind));
            let mut bag = Bag::new(0);
            bag.upgrades[0] = Some(upgrade.clone());
            assert!(Smelting::on_page(&bag, other_page).is_none());
            assert!(!Operation::Cook.enabled(&bag));
            let (_, mut state) = Smelting::on_page(&bag, page).unwrap();
            let slots = [
                Some(stack(input, 2)),
                Some(stack("minecraft:coal", 1)),
                None,
            ];
            assert_eq!(
                state.replace_with(
                    &[None, None, None],
                    &slots,
                    |raw| item_id(raw).as_deref() == Some(input),
                    |_| true
                ),
                Some(0)
            );
            let recipe = |requested, raw: &[u8]| {
                assert_eq!(requested, kind);
                (item_id(raw).as_deref() == Some(input)).then(|| crafting::CookingRecipe {
                    id: format!("test:{name}"),
                    result: stack(output, 1),
                    ticks: 100,
                    experience: 1.0,
                })
            };
            let fuel = |requested, _: &[u8]| {
                assert_eq!(requested, kind);
                Some((800, Vec::new()))
            };
            state.advance_kind(
                kind,
                49,
                CookingConfig::default(),
                recipe,
                fuel,
                |_| Some(64),
                same_item,
            );
            assert_eq!(state.progress, 49);
            assert_eq!(state.burn, 751);
            assert!(state.slots[2].is_none());
            bag.upgrades[0] = state.encode(&upgrade);
            let (_, mut state) = Smelting::on_page(&bag, page).unwrap();
            state.advance_kind(
                kind,
                51,
                CookingConfig::default(),
                recipe,
                fuel,
                |_| Some(64),
                same_item,
            );
            assert_eq!(state.burn, 700);
            assert!(same_stack(&state.slots[2], &Some(stack(output, 2))));
            assert!(state.slots[0].is_none());
            let before = state.slots.clone();
            assert_eq!(
                state.replace_with(&before, &[None, None, None], |_| false, |_| false),
                Some(2)
            );
            assert_eq!(state.experience, 0.0);
        }
        for name in ["auto_smoking_upgrade", "auto_blasting_upgrade"] {
            assert!(
                Smelting::decode(&stack(&format!("{NS}{name}"), 1))
                    .unwrap()
                    .automatic
                    .is_some()
            );
        }
    }
    fn compact_at(
        items: &[Stack],
        slot: usize,
        side: u8,
        allow_non_reversible: bool,
        matches: impl Fn(u8, &[Vec<u8>]) -> Option<crafting::RecipeMatch>,
        remainder: impl Fn(&[u8]) -> Option<Vec<u8>>,
    ) -> Option<Plan> {
        let (count, recipe) = compacting_definition(
            items.get(slot)?.as_deref()?,
            side == 3,
            allow_non_reversible,
            &|side, grid| matches(side, grid).into_iter().collect(),
        )?;
        compact_plan(items, slot, count, recipe, remainder, same_item)
    }
    #[test]
    fn anvil_inputs_and_name_are_persistent_on_the_upgrade() {
        let upgrade = stack(ANVIL_ID, 1);
        let mut state = Anvil::decode(&upgrade).unwrap();
        let inputs = [
            Some(stack("minecraft:iron_pickaxe", 1)),
            Some(stack("minecraft:iron_ingot", 3)),
        ];
        assert!(state.replace_inputs(&[None, None], &inputs));
        state.name = Some("Mining pick".into());
        let encoded = state.encode(&upgrade).unwrap();
        assert_eq!(Anvil::decode(&encoded), Some(state.clone()));
        assert!(!state.replace_inputs(&[None, None], &[None, None]));
        assert_eq!(state.slots, inputs);
        assert!(state.replace_inputs(&inputs, &[None, inputs[1].clone()]));
        assert_eq!(state.name, None);
        assert!(!valid_anvil_name(&"a".repeat(51)));
        assert!(!valid_anvil_name("bad\nname"));
        assert!(valid_anvil_name(""));
        assert!(valid_anvil_name(&"a".repeat(50)));
    }

    #[test]
    fn anvil_debits_exact_materials_and_requires_output_space() {
        let state = Anvil {
            slots: [
                Some(stack("minecraft:iron_pickaxe", 1)),
                Some(stack("minecraft:iron_ingot", 3)),
            ],
            name: Some("Mining pick".into()),
            ..Anvil::default()
        };
        let result = crafting::AnvilResult {
            result: stack("minecraft:iron_pickaxe", 1),
            levels: 4,
            base_count: 1,
            addition_count: 2,
        };
        let max = |_: &[u8]| Some(1);
        let (next, items) = state.apply(&result, &[None], max, 64).unwrap();
        assert!(next.slots[0].is_none());
        assert_eq!(amount(next.slots[1].as_deref().unwrap()), Some(1));
        assert_eq!(next.name, None);
        assert!(same_stack(&items[0], &Some(result.result.clone())));
        assert!(
            state
                .apply(&result, &[Some(stack("minecraft:stone", 1))], max, 64)
                .is_none()
        );
        let invalid = crafting::AnvilResult {
            addition_count: 4,
            ..result.clone()
        };
        assert!(state.apply(&invalid, &[None], max, 64).is_none());
        let rename_only = crafting::AnvilResult {
            addition_count: 0,
            levels: 1,
            ..result
        };
        let (next, _) = state.apply(&rename_only, &[None], max, 64).unwrap();
        assert!(same_stack(&state.slots[1], &next.slots[1]));
        assert_eq!(amount(state.slots[1].as_deref().unwrap()), Some(3));
    }

    #[test]
    fn anvil_output_respects_upgraded_and_downgraded_storage_limits() {
        let state = Anvil {
            slots: [Some(stack("minecraft:stone", 1)), None],
            name: Some("Named stone".into()),
            ..Anvil::default()
        };
        let result = crafting::AnvilResult {
            result: stack("minecraft:stone", 1),
            levels: 1,
            base_count: 1,
            addition_count: 0,
        };
        let storage = [Some(stack("minecraft:stone", 64))];
        let (next, items) = state.apply(&result, &storage, |_| Some(64), 128).unwrap();
        assert!(next.slots[0].is_none());
        assert_eq!(next.name, None);
        assert_eq!(amount(items[0].as_deref().unwrap()), Some(65));

        let storage = [Some(stack("minecraft:stone", 8))];
        assert!(state.apply(&result, &storage, |_| Some(64), 8).is_none());
        assert_eq!(amount(state.slots[0].as_deref().unwrap()), Some(1));
        assert_eq!(state.name.as_deref(), Some("Named stone"));
        assert_eq!(amount(storage[0].as_deref().unwrap()), Some(8));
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
        assert!(!start_cooking_with(&mut bag, true, lookup, fuel, |_| Some(
            64
        )));
        assert!(start_cooking_with(&mut bag, false, lookup, fuel, |_| Some(
            64
        )));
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
            |_| Some(64)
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
    fn legacy_void_filter_cannot_override_configured_overflow_mode() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker("sophisticatedbackpacks:void_upgrade");
        bag.items[0] = Some(stack("minecraft:cobblestone", 64));
        bag.items[1] = Some(stack("minecraft:diamond", 1));
        assert!(!filtered_void(&mut bag));
        bag.void_filter = marker("minecraft:cobblestone");
        let upgrade = bag.upgrades[0].as_deref().unwrap();
        let mut filter = filters::Filter::read(upgrade).unwrap();
        filter.void_mode = filters::VoidMode::StorageOverflow;
        bag.upgrades[0] = filter.write(upgrade);
        migrate_void_filter(&mut bag);
        assert!(bag.void_filter.is_none());
        assert_eq!(
            filters::Filter::read(bag.upgrades[0].as_deref().unwrap()),
            Some(filter)
        );
        assert!(!filtered_void(&mut bag));
        assert!(bag.items[0].is_some());
        assert_eq!(
            item_id(bag.items[1].as_deref().unwrap()).as_deref(),
            Some("minecraft:diamond")
        );
    }

    #[test]
    fn legacy_void_template_migrates_without_sweeping_existing_contents() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker("sophisticatedbackpacks:void_upgrade");
        bag.void_filter = marker("minecraft:cobblestone");
        bag.items[0] = Some(stack("minecraft:cobblestone", 64));
        migrate_void_filter(&mut bag);
        let filter = filters::Filter::read(bag.upgrades[0].as_deref().unwrap()).unwrap();
        assert!(same_stack(
            &filter.templates[0],
            &marker("minecraft:cobblestone")
        ));
        assert!(bag.void_filter.is_none());
        assert!(!filtered_void(&mut bag));
        assert!(bag.items[0].is_some());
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
                match (side, item_id(&grid[0]).as_deref()) {
                    (3, Some("minecraft:gold_ingot")) => Some(recipe("minecraft:gold_block", 1)),
                    (1, Some("minecraft:gold_block")) => Some(recipe("minecraft:gold_ingot", 9)),
                    _ => None,
                }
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
        let lookup = |side, _: &[Vec<u8>]| {
            (side == 2)
                .then(|| recipe("minecraft:clay", 1))
                .into_iter()
                .collect()
        };
        assert!(
            compact_for_slot(&bag, 0, &policies, &Native, lookup, |_| None, |_| Some(64)).is_some()
        );
        bag.items[0] = Some(stack("minecraft:stone", 4));
        assert!(
            compact_for_slot(&bag, 0, &policies, &Native, lookup, |_| None, |_| Some(64)).is_none()
        );
    }

    #[test]
    fn advanced_prefers_three_by_three_even_when_only_four_items_exist() {
        let input = stack("minecraft:gold_ingot", 4);
        let items = vec![Some(input.clone()), None];
        let lookup = |side, grid: &[Vec<u8>]| match (side, item_id(&grid[0]).as_deref()) {
            (3, Some("minecraft:gold_ingot")) => vec![recipe("minecraft:gold_block", 1)],
            (2, Some("minecraft:gold_ingot")) => vec![recipe("minecraft:raw_gold_block", 1)],
            (1, Some("minecraft:gold_block")) => vec![recipe("minecraft:gold_ingot", 9)],
            (1, Some("minecraft:raw_gold_block")) => vec![recipe("minecraft:gold_ingot", 4)],
            _ => vec![],
        };
        let (count, result) = compacting_definition(&input, true, false, &lookup).unwrap();
        assert_eq!(count, 9);
        assert!(compact_plan(&items, 0, count, result, |_| None, same_item).is_none());
        assert_eq!(
            compacting_definition(&input, false, false, &lookup)
                .unwrap()
                .0,
            4
        );
    }

    #[test]
    fn hollow_shape_requires_advanced_and_exact_inverse_even_with_opt_in() {
        let input = stack("minecraft:coal", 8);
        let lookup = |side, grid: &[Vec<u8>]| match (side, item_id(&grid[0]).as_deref()) {
            (3, Some("minecraft:coal")) if grid[4].is_empty() => {
                vec![recipe("minecraft:coal_block", 1)]
            }
            (1, Some("minecraft:coal_block")) => vec![recipe("minecraft:coal", 8)],
            _ => vec![],
        };
        assert_eq!(
            compacting_definition(&input, true, false, &lookup)
                .unwrap()
                .0,
            8
        );
        assert!(compacting_definition(&input, false, true, &lookup).is_none());
        let no_inverse = |side, grid: &[Vec<u8>]| {
            if side == 1 {
                vec![]
            } else {
                lookup(side, grid)
            }
        };
        assert!(compacting_definition(&input, true, true, &no_inverse).is_none());
    }

    #[test]
    fn configured_compacting_shapes_prioritize_item_overrides_and_require_exact_inverse() {
        let input = stack("minecraft:coal", 6);
        let shapes: CompactingShapes = serde_json::from_str(
            r#"{"additionalCompactingShapes":["11/10"],"additionalCompactingShapeOverrides":["minecraft:coal=11","minecraft:coal=111/10"]}"#,
        )
        .unwrap();
        let lookup = |side, grid: &[Vec<u8>]| match (side, item_id(&grid[0]).as_deref()) {
            (2, Some("minecraft:coal")) if grid[2].is_empty() && grid[3].is_empty() => {
                vec![recipe("minecraft:coal_block", 1)]
            }
            (2, Some("minecraft:coal")) if grid[3].is_empty() => {
                vec![recipe("minecraft:charcoal", 1)]
            }
            (1, Some("minecraft:coal_block")) => vec![recipe("minecraft:coal", 2)],
            (1, Some("minecraft:charcoal")) => vec![recipe("minecraft:coal", 3)],
            _ => vec![],
        };
        assert_eq!(
            compacting_definition_with_shapes(&input, false, false, &lookup, &shapes)
                .unwrap()
                .0,
            2
        );
        let wrong_inverse = |side, grid: &[Vec<u8>]| {
            if side == 1 && item_id(&grid[0]).as_deref() == Some("minecraft:coal_block") {
                vec![recipe("minecraft:coal", 3)]
            } else {
                lookup(side, grid)
            }
        };
        assert_eq!(
            compacting_definition_with_shapes(&input, false, true, &wrong_inverse, &shapes)
                .unwrap()
                .0,
            3
        );
        assert!(shape_grid("111/10", true, &input).is_none());
    }

    #[test]
    fn recipe_conflicts_prefer_reversible_result_and_any_matching_inverse() {
        let input = stack("minecraft:iron_ingot", 9);
        let lookup = |side, grid: &[Vec<u8>]| match (side, item_id(&grid[0]).as_deref()) {
            (3, Some("minecraft:iron_ingot")) => vec![
                recipe("minecraft:brick", 1),
                recipe("minecraft:iron_block", 1),
            ],
            (1, Some("minecraft:iron_block")) => vec![
                recipe("minecraft:iron_ingot", 1),
                recipe("minecraft:iron_ingot", 9),
            ],
            _ => vec![],
        };
        let (_, result) = compacting_definition(&input, true, true, &lookup).unwrap();
        assert_eq!(
            item_id(&result.result).as_deref(),
            Some("minecraft:iron_block")
        );
    }

    #[test]
    fn blocked_compaction_allows_later_upgrade_to_use_the_same_input() {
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
        bag.items = vec![Some(stack("minecraft:clay_ball", 9))];
        let raw = stack("sophisticatedbackpacks:compacting_upgrade", 1);
        let mut filter = filters::Filter::read(&raw).unwrap();
        filter.compact_non_reversible = true;
        let policies = [(false, filter.clone()), (true, filter)];
        let lookup = |side, grid: &[Vec<u8>]| {
            if item_id(&grid[0]).as_deref() != Some("minecraft:clay_ball") {
                return vec![];
            }
            match side {
                2 => vec![recipe("minecraft:clay", 1)],
                3 => vec![recipe("minecraft:brick", 1)],
                _ => vec![],
            }
        };
        let attempt = |policies: &[(bool, filters::Filter)]| {
            compact_for_slot(&bag, 0, policies, &Native, lookup, |_| None, |_| Some(64))
        };
        assert!(attempt(&policies[..1]).is_none());
        let next = attempt(&policies).unwrap();
        assert!(same_stack(&next[0], &Some(stack("minecraft:brick", 1))));
        assert!(same_stack(
            &bag.items[0],
            &Some(stack("minecraft:clay_ball", 9))
        ));
    }

    #[test]
    fn compaction_combines_effective_resource_variants_without_debiting_other_items() {
        struct Native;
        impl filters::Native for Native {
            fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
                let components = |raw: &[u8]| {
                    stack_fields(raw)
                        .and_then(|mut fields| fields.remove("components"))
                        .unwrap_or_else(|| Value::Compound(Default::default()))
                };
                Some(components(a) == components(b))
            }
            fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
                Some(false)
            }
        }
        let input = stack("minecraft:gold_ingot", 5);
        let mut fields = stack_fields(&stack("minecraft:gold_ingot", 7)).unwrap();
        fields.insert("components".into(), Value::Compound(Default::default()));
        let equivalent = fastnbt::to_bytes(&fields).unwrap();
        assert!(!same_item(&input, &equivalent));
        let named = icon("minecraft:gold_ingot", "Different components").unwrap();
        let other = stack("minecraft:iron_ingot", 9);
        let items = vec![
            Some(named.clone()),
            Some(other.clone()),
            Some(input),
            Some(equivalent),
            None,
        ];
        let result = compact_plan(
            &items,
            2,
            9,
            recipe("minecraft:gold_block", 1),
            |_| None,
            |a, b| compacting_resource_matches(&Native, a, b),
        )
        .unwrap()
        .apply(&items, |_| Some(64))
        .unwrap();
        assert!(same_stack(&result[0], &Some(named)));
        assert!(same_stack(&result[1], &Some(other)));
        assert_eq!(
            item_id(result[2].as_deref().unwrap()).as_deref(),
            Some("minecraft:gold_block")
        );
        assert_eq!(amount(result[3].as_deref().unwrap()), Some(3));
        assert_eq!(
            stack_fields(result[3].as_deref().unwrap())
                .unwrap()
                .get("components"),
            Some(&Value::Compound(Default::default()))
        );
        assert!(result[4].is_none());
    }

    #[test]
    fn compaction_merges_effective_output_into_partial_stack_in_full_storage() {
        struct Native;
        impl filters::Native for Native {
            fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
                let components = |raw: &[u8]| {
                    stack_fields(raw)
                        .and_then(|mut fields| fields.remove("components"))
                        .unwrap_or_else(|| Value::Compound(Default::default()))
                };
                Some(components(a) == components(b))
            }
            fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
                Some(false)
            }
        }
        let mut bag = Bag::new(0);
        let named = icon("minecraft:gold_block", "Different components").unwrap();
        let mut fields = stack_fields(&stack("minecraft:gold_block", 63)).unwrap();
        fields.insert("components".into(), Value::Compound(Default::default()));
        let partial = fastnbt::to_bytes(&fields).unwrap();
        assert!(!same_item(&partial, &stack("minecraft:gold_block", 1)));
        bag.items = vec![
            Some(stack("minecraft:gold_ingot", 10)),
            Some(named.clone()),
            Some(partial),
        ];
        let upgrade = stack("sophisticatedbackpacks:advanced_compacting_upgrade", 1);
        let policies = [(true, filters::Filter::read(&upgrade).unwrap())];
        let lookup = |side, grid: &[Vec<u8>]| match (side, item_id(&grid[0]).as_deref()) {
            (3, Some("minecraft:gold_ingot")) => vec![recipe("minecraft:gold_block", 1)],
            (1, Some("minecraft:gold_block")) => vec![recipe("minecraft:gold_ingot", 9)],
            _ => vec![],
        };
        let result =
            compact_for_slot(&bag, 0, &policies, &Native, lookup, |_| None, |_| Some(64)).unwrap();
        assert_eq!(amount(result[0].as_deref().unwrap()), Some(1));
        assert!(same_stack(&result[1], &Some(named)));
        fields.insert("count".into(), Value::Int(64));
        assert_eq!(stack_fields(result[2].as_deref().unwrap()), Some(fields));
    }

    #[test]
    fn insertion_queues_only_growing_slots_not_unrelated_storage() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = Some(stack("sophisticatedbackpacks:compacting_upgrade", 1));
        bag.items[0] = Some(stack("minecraft:gold_ingot", 9));
        bag.items[1] = Some(stack("minecraft:iron_ingot", 3));
        bag.items[2] = Some(stack("minecraft:coal", 9));
        let before = bag.items.clone();
        bag.items[1] = Some(stack("minecraft:iron_ingot", 9));
        bag.items[2] = Some(stack("minecraft:coal", 8));
        schedule_insert_compaction(&mut bag, &before);
        assert_eq!(bag.pending_compact, [(1, false)].into_iter().collect());
    }

    #[test]
    fn extraction_of_component_variant_retries_blocked_compaction() {
        let before = vec![
            Some(stack("minecraft:gold_ingot", 64)),
            icon("minecraft:gold_block", "Named block"),
        ];
        let output = stack("minecraft:gold_block", 1);
        let mut after = before.clone();
        after[1] = None;
        assert!(!same_item(before[1].as_deref().unwrap(), &output));
        assert!(!extracted_compacting_output(&before, &before, &output));
        assert!(!extracted_compacting_output(
            &before,
            &after,
            &stack("minecraft:iron_block", 1)
        ));
        assert!(extracted_compacting_output(&before, &after, &output));
        let plan = || {
            compact_plan(
                &before,
                0,
                9,
                recipe("minecraft:gold_block", 1),
                |_| None,
                same_item,
            )
            .unwrap()
        };
        assert!(plan().apply(&before, |_| Some(64)).is_none());
        let result = plan().apply(&after, |_| Some(64)).unwrap();
        assert_eq!(amount(result[0].as_deref().unwrap()), Some(55));
        assert!(same_stack(&result[1], &Some(output)));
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
