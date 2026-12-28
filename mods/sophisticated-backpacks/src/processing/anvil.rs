use super::{
    ANVIL_FIRST_PAGE, Bag, Deserialize, HOST, MAX_UPGRADES, RecipeOutput, RecipePayout,
    RecipeStorage, Serialize, Stack, StackPolicy, Value, amount, crafting, custom_data, debit,
    item_id, processing_stack, same_stack, single_item_id, stack_fields, stacks, tank, tier,
    upgrade,
};

pub(super) const ANVIL_ID: &str = "sophisticatedbackpacks:anvil_upgrade";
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
        (state.slots.iter().enumerate().all(|(slot, stack)| {
            stack.as_deref().is_none_or(|raw| {
                processing_stack(raw, StackPolicy::anvil(slot)) && amount(raw).is_some()
            })
        }) && state.name.as_deref().is_none_or(valid_anvil_name)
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
            || slots.iter().enumerate().any(|(slot, stack)| {
                !same_stack(stack, &before[slot])
                    && stack
                        .as_deref()
                        .is_some_and(|raw| !anvil_input(slot, raw) || amount(raw).is_none())
            })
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
        let base = self.slots[0].as_deref()?;
        if !anvil_input(0, base)
            || self.slots[1]
                .as_deref()
                .is_some_and(|raw| !anvil_input(1, raw))
        {
            return None;
        }
        let result = crafting::require().ok()?.anvil_result(
            player,
            base,
            self.slots[1].as_deref().unwrap_or_default(),
            self.name.as_deref(),
        )?;
        // The release uses the actual vanilla AnvilMenu. When its base has
        // custom data, a paid result must return the same physical item and
        // verbatim tag values. Never synthesize them on a native result.
        if let Some(data) = custom_data(base).filter(|data| !data.is_empty())
            && (item_id(base) != item_id(&result.result)
                || custom_data(&result.result).as_ref() != Some(&data))
        {
            return None;
        }
        if !item_id(base)?.starts_with("minecraft:")
            && !same_anvil_equipment(base, &result.result, self.name.is_some())
        {
            return None;
        }
        Some(result)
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
}

pub fn valid_anvil_name(name: &str) -> bool {
    name.encode_utf16().count() <= 50 && name.chars().all(|c| c >= ' ' && c != '\u{7f}')
}

/// The released slots delegate to the native AnvilMenu. Inert custom data
/// stays on the base and on any unspent material. Other processing keeps its
/// stricter recipe policy.
pub(crate) fn anvil_input(slot: usize, raw: &[u8]) -> bool {
    if slot >= 2 || !processing_stack(raw, StackPolicy::anvil(slot)) {
        return false;
    }
    let Some(id) = item_id(raw) else {
        return false;
    };
    if id.starts_with("minecraft:") {
        return true;
    }
    // Ask about the registered item itself, not attributes written onto the offered stack.
    let Some(host) = HOST.get() else {
        return false;
    };
    let Some(reg) = host.stacks.registry_id(&id) else {
        return false;
    };
    if host.stacks.registry_name(reg).as_deref() != Some(&id) {
        return false;
    }
    let Ok(plain) = fastnbt::to_bytes(&fastnbt::nbt!({"id": &id, "count": 1i32})) else {
        return false;
    };
    let Some(info) = host.stacks.info(&plain) else {
        return false;
    };
    if tier(&id).is_some() || upgrade(&id) {
        return false;
    }
    // Some released repair ingredients are registered ordinary blocks. The
    // stack policy has already rejected carried inventories and private donor
    // state; the native quote, not the item/block distinction, owns matching.
    // Likewise, a genuine durable mod tool may have no vanilla tool, weapon
    // or equippable component. Check the immutable prototype rather than
    // guessing from its carrier or accepting damage added to a plain item.
    (slot == 1 && info.max_count > 1)
        || (!info.block
            && info.max_count == 1
            && amount(raw) == Some(1)
            && host
                .stacks
                .component(&plain, "minecraft:max_damage")
                .is_some())
}

// The native Anvil owns damage, enchantments, prior work and an explicit rename.
// No registered item may turn into its display carrier, pick up an ingredient's
// private data, or lose any other authored component at the payment boundary.
pub(super) fn same_anvil_equipment(base: &[u8], result: &[u8], rename: bool) -> bool {
    let stable = |raw: &[u8]| {
        let mut stack = stack_fields(raw)?;
        if stack.get("count") != Some(&Value::Int(1)) {
            return None;
        }
        if let Some(Value::Compound(components)) = stack.get_mut("components") {
            for key in [
                "minecraft:damage",
                "minecraft:enchantments",
                "minecraft:repair_cost",
            ] {
                components.remove(key);
            }
            if rename {
                components.remove("minecraft:custom_name");
            }
            if components.is_empty() {
                stack.remove("components");
            }
        }
        Some(stack)
    };
    stable(base).is_some_and(|a| stable(result).is_some_and(|b| a == b))
}

pub(crate) fn execute_anvil(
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
    let storage = RecipeStorage {
        payout: RecipePayout::Anvil,
        ..RecipeStorage::for_bag(bag, admin)
    };
    output
        .insert(storage, &mut bag.items, &result.result, stacks)
        .ok_or("Anvil result does not fit in its destination.")?;
    bag.upgrades[index] = Some(replacement);
    Ok(())
}
