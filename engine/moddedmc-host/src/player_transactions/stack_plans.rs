//! Exact saved stack preimages and private inventory insertion plans.
use super::{Edit, Image, ItemStack, PlayerInventory, Str, abi};
use pumpkin_data::{
    data_component::DataComponent,
    data_component_impl::{EnchantmentsImpl, StoredEnchantmentsImpl, get_mut},
};

pub(super) fn parse_stack(data: Str) -> Option<ItemStack> {
    if data.len == 0 {
        return Some(ItemStack::EMPTY.clone());
    }
    if data.ptr.is_null() {
        return None;
    }
    let stack = crate::stacks::read_stack(data)?;
    (!stack.is_empty()).then_some(stack)
}

pub(super) fn parse_edits(edits: &[abi::PlayerSlotEdit], armor: bool) -> Option<Vec<Edit>> {
    let mut used = 0u64;
    let mut result = Vec::with_capacity(edits.len());
    for edit in edits {
        let slot = usize::try_from(edit.slot).ok()?;
        if !(slot < PlayerInventory::MAIN_SIZE
            || slot == PlayerInventory::OFF_HAND_SLOT
            || (armor && (36..=39).contains(&slot)))
            || used & (1 << slot) != 0
        {
            return None;
        }
        used |= 1 << slot;
        let expected = parse_stack(edit.expected)?;
        let replacement = parse_stack(edit.replacement)?;
        if !replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size() {
            return None;
        }
        result.push(Edit {
            slot,
            expected,
            replacement,
        });
    }
    Some(result)
}

/// Compare saved item preimages, including order-independent enchantment maps.
/// Shared with the durable inventory journal.
pub fn same(a: &ItemStack, b: &ItemStack) -> bool {
    if (a.is_empty() && b.is_empty()) || a.are_equal(b) {
        return true;
    }
    if a.item_count != b.item_count || a.item != b.item || a.patch.len() != b.patch.len() {
        return false;
    }
    // Container components deliberately do not implement native stack equality.
    // Exact transaction preimages compare their full recursive saved image.
    if a.patch
        .iter()
        .any(|(id, data)| *id == DataComponent::Container && data.is_some())
    {
        return a.to_nbt().zip(b.to_nbt()).is_some_and(|(a, b)| {
            pumpkin_nbt::Nbt::from(a).write_canonical()
                == pumpkin_nbt::Nbt::from(b).write_canonical()
        });
    }
    if !a.patch.iter().any(|(id, data)| {
        matches!(
            id,
            DataComponent::Enchantments | DataComponent::StoredEnchantments
        ) && data.is_some()
    }) {
        return false;
    }

    // Saved enchantments are NBT maps; their iteration order is not part of the preimage.
    // Normalize only explicit enchantment patches, keeping all other native equality checks.
    let mut a = a.clone();
    let mut b = b.clone();
    sort_enchantments(&mut a);
    sort_enchantments(&mut b);
    a.are_equal(&b)
}

fn sort_enchantments(stack: &mut ItemStack) {
    for (id, data) in &mut stack.patch {
        let Some(data) = data else { continue };
        let levels = match id {
            DataComponent::Enchantments => {
                &mut get_mut::<EnchantmentsImpl>(data.as_mut()).enchantment
            }
            DataComponent::StoredEnchantments => {
                &mut get_mut::<StoredEnchantmentsImpl>(data.as_mut()).enchantment
            }
            _ => continue,
        };
        levels
            .to_mut()
            .sort_unstable_by_key(|(enc, level)| (enc.id, *level));
    }
}

/// Match native occupied-slot priority (selected, offhand, then main),
/// followed by empty main slots. Work on a private copy until all items fit.
pub(super) fn give_trial(
    main: &mut [ItemStack; PlayerInventory::MAIN_SIZE],
    offhand: &mut ItemStack,
    selected: usize,
    source: &ItemStack,
) -> bool {
    give_remainder(main, offhand, selected, source) == Some(0)
}

fn give_remainder(
    main: &mut [ItemStack; PlayerInventory::MAIN_SIZE],
    offhand: &mut ItemStack,
    selected: usize,
    source: &ItemStack,
) -> Option<u8> {
    let max = source.get_max_stack_size();
    if source.is_empty() || max == 0 || selected >= 9 {
        return None;
    }
    let mut remaining = source.item_count;
    let merge = |slot: &mut ItemStack, remaining: &mut u8| {
        if !slot.is_empty() && slot.is_stackable() && slot.are_items_and_components_equal(source) {
            let amount =
                (*remaining).min(slot.get_max_stack_size().saturating_sub(slot.item_count));
            slot.increment(amount);
            *remaining -= amount;
        }
    };
    merge(&mut main[selected], &mut remaining);
    merge(offhand, &mut remaining);
    for (index, slot) in main.iter_mut().enumerate() {
        if index != selected {
            merge(slot, &mut remaining);
        }
    }
    for slot in main.iter_mut().filter(|slot| slot.is_empty()) {
        if remaining == 0 {
            break;
        }
        let amount = remaining.min(max);
        *slot = source.copy_with_count(amount);
        remaining -= amount;
    }
    Some(remaining)
}

/// Plan the same insertion against a complete checkpoint, without touching
/// either the source owner or live player inventory.
pub(super) fn give_edits(image: &Image, source: &ItemStack) -> Option<Vec<Edit>> {
    let (edits, remaining) = give_split(image, source)?;
    (remaining == 0).then_some(edits)
}

pub(super) fn give_split(image: &Image, source: &ItemStack) -> Option<(Vec<Edit>, u8)> {
    let mut remaining = 0;
    let edits = give_batch(image, [source], |_, count| {
        remaining = count;
        Some(())
    })?;
    Some((edits, remaining))
}

// Stage every insertion against the preceding one's image. A slot touched by
// several outputs still has exactly one preimage and one final replacement.
pub(super) fn give_batch<'a>(
    image: &Image,
    sources: impl IntoIterator<Item = &'a ItemStack>,
    mut spill: impl FnMut(&ItemStack, u8) -> Option<()>,
) -> Option<Vec<Edit>> {
    let main: &[ItemStack; PlayerInventory::MAIN_SIZE] = image
        .slots
        .get(..PlayerInventory::MAIN_SIZE)?
        .try_into()
        .ok()?;
    let mut main = main.clone();
    let mut offhand = image.slots.get(PlayerInventory::OFF_HAND_SLOT)?.clone();
    for source in sources {
        let remaining =
            give_remainder(&mut main, &mut offhand, usize::from(image.selected), source)?;
        if remaining != 0 {
            spill(source, remaining)?;
        }
    }
    Some(
        main.into_iter()
            .enumerate()
            .chain(std::iter::once((PlayerInventory::OFF_HAND_SLOT, offhand)))
            .filter(|(slot, replacement)| !same(&image.slots[*slot], replacement))
            .map(|(slot, replacement)| Edit {
                slot,
                expected: image.slots[slot].clone(),
                replacement,
            })
            .collect(),
    )
}
