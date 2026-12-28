use super::{
    Bag, Choice, Deserialize, MAX_UPGRADES, RecipeOutput, RecipeStorage, RefillSources, Serialize,
    Stack, Value, World, amount, crafting, debit, item_id, same_item, same_stack, single_item_id,
    stacks, station_recipe_stack, tank, with_amount,
};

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
            .is_none_or(|raw| station_recipe_stack(raw) && amount(raw).is_some())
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
                .is_some_and(|raw| !station_recipe_stack(raw) || amount(raw).is_none())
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
            .filter(|raw| station_recipe_stack(raw) && amount(raw).is_some())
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
        let storage = RecipeStorage::for_workshop(bag, admin);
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
            .all(|raw| station_recipe_stack(raw) && amount(raw).is_some())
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
                .any(|raw| !station_recipe_stack(raw) || amount(raw).is_none())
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
        (station_recipe_stack(&result) && amount(&result).is_some()).then_some(Choice {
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
            RecipeStorage::for_workshop(bag, false),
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
