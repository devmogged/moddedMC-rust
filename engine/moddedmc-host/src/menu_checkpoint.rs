//! Exact, bounded player images for native menu transaction recovery.

use moddedmc_api::abi::{MAX_STACK_BYTES, Str};
use pumpkin_core::{
    data::player_server::PAID_CRAFTING_RECOVERY,
    entity::{EntityBase, experience_orb::ExperienceOrbEntity, player::Player},
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::data_component_impl::{BundleContentsImpl, ContainerImpl, EquipmentSlot};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::{
    native_menu::{MenuTransfer, PlayerSnapshot},
    wide_stack::WideStack,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub mod transfer;

const MAGIC: &[u8; 4] = b"MMC2";
const HEADER: usize = 4 + 16 + 8 + 1;
const DIGEST: usize = 32;
const SLOTS: usize = 41;
const EQUIPMENT: [(&str, i8); 5] = [
    ("feet", 100),
    ("legs", 101),
    ("chest", 102),
    ("head", 103),
    ("offhand", -106),
];
const CURSOR: &str = "moddedmc:menu_cursor";
const REVISION: &str = "moddedmc:menu_checkpoint";
const PROOF: &str = "moddedmc:menu_checkpoint_proof";
const MAX_PAID_GRID: usize = 9;
const MAX_IMAGE: usize = HEADER + (SLOTS + 1 + MAX_PAID_GRID) * (4 + MAX_STACK_BYTES) + 1 + DIGEST;

#[derive(Clone)]
pub struct Image {
    pub player: Uuid,
    pub revision: i64,
    pub selected: u8,
    pub slots: Vec<ItemStack>,
    pub cursor: ItemStack,
    pub paid_grid: Vec<ItemStack>,
}

fn same_stack(a: &ItemStack, b: &ItemStack) -> bool {
    crate::player_transactions::same(a, b)
}

pub fn owner_cargo_matches(stack: &ItemStack, slots: &[ItemStack]) -> bool {
    if slots.is_empty() || slots.len() > 54 {
        return false;
    }
    let mut seen = 0u64;
    if let Some(contents) = stack.get_data_component::<ContainerImpl>() {
        for (slot, stack) in &contents.items {
            let slot = usize::from(*slot);
            let Some(actual) = slots.get(slot) else {
                return false;
            };
            if seen & (1 << slot) != 0
                || stack.is_empty()
                || stack.item_count > stack.get_max_stack_size()
                || !same_stack(actual, stack)
            {
                return false;
            }
            seen |= 1 << slot;
        }
    }
    slots
        .iter()
        .enumerate()
        .all(|(slot, stack)| stack.is_empty() == (seen & (1 << slot) == 0))
}

/// The real active owner's ordered live preimages, never a synthetic cargo
/// archive. The ordered grid is checked in its live screen, while the
/// existing paid-grid NBT recovery field retains occupied ingredients cold.
pub struct WornCargoBefore<'a> {
    pub owner: &'a str,
    pub tag_generation: u64,
    pub active_view: Option<&'a pumpkin_inventory::screen_handler::SharedScreenHandler>,
    pub recipe_revision: Option<u64>,
    pub expected_owner: &'a ItemStack,
    pub player: &'a PlayerSnapshot,
    pub grid: &'a [ItemStack],
    pub cargo: &'a [ItemStack],
    pub cursor: &'a ItemStack,
}

pub struct WornCargoAfter<'a> {
    pub player: &'a mut PlayerSnapshot,
    pub grid: &'a [ItemStack],
    pub cargo: &'a [ItemStack],
    pub cursor: &'a ItemStack,
    pub effects: &'a [pumpkin_inventory::screen_handler::SlotClickEffect],
    pub crafts: &'a pumpkin_inventory::screen_handler::CraftReceipts,
}

pub struct WornCargoPrepared {
    pub before: Vec<u8>,
    pub after: Option<(Vec<u8>, NbtCompound)>,
    pub drops: Vec<DropPlan>,
    pub exited: bool,
}

fn same_ordered_stacks(left: &[ItemStack], right: &[ItemStack]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| same_stack(a, b))
}

fn worn_cargo_conserved(
    before: &WornCargoBefore<'_>,
    after: &WornCargoAfter<'_>,
    receipts: &[pumpkin_inventory::screen_handler::CraftReceipt],
    drops: &[&ItemStack],
) -> bool {
    // Owner component has not yet been rewritten. Balance actual ordinary
    // slots, cursor, real grid, cargo and dropped items, with only a trusted
    // native ResultSlot recipe receipt permitted to transform item identities.
    let left = before
        .player
        .main()
        .iter()
        .chain(before.player.equipment().equipment.values())
        .chain(before.grid)
        .chain(before.cargo)
        .chain(std::iter::once(before.cursor))
        .chain(receipts.iter().flat_map(|receipt| &receipt.produced));
    let right = after
        .player
        .main()
        .iter()
        .chain(after.player.equipment().equipment.values())
        .chain(after.grid)
        .chain(after.cargo)
        .chain(std::iter::once(after.cursor))
        .chain(drops.iter().copied())
        .chain(receipts.iter().flat_map(|receipt| &receipt.consumed));
    same_items(left, right)
}

fn prepare_worn_owner(
    before: &WornCargoBefore<'_>,
    player: &mut PlayerSnapshot,
    grid: &[ItemStack],
    cargo: &[ItemStack],
    receipts_empty: bool,
) -> Option<(bool, bool)> {
    let old = before.expected_owner;
    let cargo_changed = !same_ordered_stacks(before.cargo, cargo);
    let exited = !same_stack(old, &player.equipment().get(&EquipmentSlot::CHEST));
    if exited {
        // An actual ordinary chest removal may exit, retaining the original
        // full owner image in the already-paid physical player/cursor/drop.
        // It cannot simultaneously edit cargo or leave an unpaid live grid.
        if cargo_changed || !receipts_empty || grid.iter().any(|stack| !stack.is_empty()) {
            return None;
        }
    } else if cargo_changed {
        let mut replacement = old.clone();
        replacement.set_data_component(ContainerImpl {
            items: cargo
                .iter()
                .enumerate()
                .filter(|(_, stack)| !stack.is_empty())
                .map(|(index, stack)| (index as u8, stack.clone()))
                .collect(),
        });
        if !owner_cargo_matches(&replacement, cargo)
            || !player.replace_owner_slot(38, old, replacement)
        {
            return None;
        }
    }
    Some((cargo_changed, exited))
}

/// Validate a native worn-cargo trial and derive the exact physical item
/// component replacement, never accepting a caller-supplied replacement NBT.
pub fn prepare_worn_cargo(
    player: &Player,
    save: &pumpkin_inventory::native_menu::MenuSave<'_>,
    before: &WornCargoBefore<'_>,
    after: &mut WornCargoAfter<'_>,
) -> Option<WornCargoPrepared> {
    use pumpkin_inventory::screen_handler::SlotClickEffect;
    let old = before.expected_owner;
    if player.is_creative()
        || player.is_spectator()
        || old.is_empty()
        || old.item_count != 1
        || old
            .item
            .identifier()
            .split_once(':')
            .map(|(namespace, _)| namespace)
            != Some(before.owner)
        || !same_stack(old, &before.player.equipment().get(&EquipmentSlot::CHEST))
        || before.cargo.len() != 27
        || after.cargo.len() != 27
        || before.grid.len() != 4
        || after.grid.len() != 4
        || !owner_cargo_matches(old, before.cargo)
        || before.player.selected() != after.player.selected()
        || metadata(&save.nbt)? != save.predecessor
    {
        return None;
    }
    let receipts = after.crafts.checked()?;
    let drops: Vec<_> = after
        .effects
        .iter()
        .filter_map(|effect| match effect {
            SlotClickEffect::Drop(stack, _) => Some(stack),
            SlotClickEffect::Equipment(..) | SlotClickEffect::ItemAction(_) => None,
        })
        .collect();
    if drops.len() > moddedmc_api::abi::MAX_BLOCK_BREAK_DROPS
        || !worn_cargo_conserved(before, after, receipts, &drops)
    {
        return None;
    }
    let (cargo_changed, exited) = prepare_worn_owner(
        before,
        after.player,
        after.grid,
        after.cargo,
        receipts.is_empty(),
    )?;
    let compact_grid = |grid: &[ItemStack]| {
        grid.iter()
            .filter(|stack| !stack.is_empty())
            .cloned()
            .collect::<Vec<_>>()
    };
    let previous = Image::capture(
        player.gameprofile.id,
        save.predecessor.0,
        before.player,
        before.cursor,
        compact_grid(before.grid),
    );
    if !previous.matches_nbt(&save.nbt) {
        return None;
    }
    let before_bytes = previous.encode()?;
    let changed = exited
        || cargo_changed
        || !before.player.same_state(after.player)
        || !same_stack(before.cursor, after.cursor)
        || !same_ordered_stacks(before.grid, after.grid)
        || !drops.is_empty()
        || !receipts.is_empty();
    if !changed {
        return Some(WornCargoPrepared {
            before: before_bytes,
            after: None,
            drops: Vec::new(),
            exited,
        });
    }
    let next = Image::capture(
        player.gameprofile.id,
        save.predecessor.0.checked_add(1)?,
        after.player,
        after.cursor,
        compact_grid(after.grid),
    );
    let mut nbt = save.nbt.clone();
    next.write_nbt(&mut nbt)?;
    let drops = drops
        .iter()
        .enumerate()
        .map(|(index, stack)| DropPlan::capture(player, next.revision, index, stack, false))
        .collect::<Option<Vec<_>>>()?;
    Some(WornCargoPrepared {
        before: before_bytes,
        after: Some((next.encode()?, nbt)),
        drops,
        exited,
    })
}

#[cfg(test)]
#[test]
fn worn_cargo_requires_a_paid_native_debit_before_owner_replacement() -> Result<(), &'static str> {
    use pumpkin_data::item::Item;
    use pumpkin_inventory::{
        entity_equipment::EntityEquipment, inventory::Inventory,
        player::player_inventory::PlayerInventory, screen_handler::CraftReceipts,
    };
    use std::sync::{Arc, Mutex};
    let gear = [
        (36, EquipmentSlot::FEET),
        (37, EquipmentSlot::LEGS),
        (38, EquipmentSlot::CHEST),
        (39, EquipmentSlot::HEAD),
        (40, EquipmentSlot::OFF_HAND),
    ]
    .into_iter()
    .collect();
    let inventory =
        PlayerInventory::new(Arc::new(Mutex::new(EntityEquipment::new())), Arc::new(gear));
    let mut old = ItemStack::new(1, &Item::SHULKER_BOX);
    let stone = ItemStack::new(3, &Item::STONE);
    old.set_data_component(ContainerImpl {
        items: vec![(2, stone.clone())],
    });
    inventory
        .entity_equipment
        .lock()
        .map_err(|_| "test equipment lock")?
        .put(&EquipmentSlot::CHEST, old.clone());
    let original = PlayerSnapshot::capture(&inventory);
    let mut cargo = vec![ItemStack::EMPTY.clone(); 27];
    cargo[2] = stone.clone();
    let empty_grid = vec![ItemStack::EMPTY.clone(); 4];
    let before = WornCargoBefore {
        owner: "minecraft",
        tag_generation: 1,
        active_view: None,
        recipe_revision: Some(1),
        expected_owner: &old,
        player: &original,
        grid: &empty_grid,
        cargo: &cargo,
        cursor: ItemStack::EMPTY,
    };
    inventory.set_stack(0, stone.copy_with_count(2));
    let mut trial_player = PlayerSnapshot::capture(&inventory);
    let mut remaining = cargo.clone();
    remaining[2] = stone.copy_with_count(1);
    assert!(owner_cargo_matches(&old, &cargo));
    assert!(!owner_cargo_matches(&old, &remaining));
    let mut duplicate = old.clone();
    duplicate.set_data_component(ContainerImpl {
        items: vec![(2, stone.clone()), (2, stone)],
    });
    assert!(!owner_cargo_matches(&duplicate, &cargo));
    let crafts = CraftReceipts::default();
    let checked = crafts.checked().ok_or("valid empty craft receipts")?;
    let mut after = WornCargoAfter {
        player: &mut trial_player,
        grid: &empty_grid,
        cargo: &remaining,
        cursor: ItemStack::EMPTY,
        effects: &[],
        crafts: &crafts,
    };
    assert!(worn_cargo_conserved(&before, &after, checked, &[]));
    after.cargo = &cargo;
    assert!(!worn_cargo_conserved(&before, &after, checked, &[]));
    Ok(())
}

/// The archive callback must see a conservation-checked trial, including the
/// overflow that Corpse retains in its archive instead of spawning in the world.
pub fn conserved(transfer: &MenuTransfer<'_>) -> bool {
    let before = transfer
        .before_container
        .iter()
        .chain(transfer.before_player.main())
        .chain(transfer.before_player.equipment().equipment.values())
        .chain(std::iter::once(transfer.before_cursor));
    let after = transfer
        .after_container
        .iter()
        .chain(transfer.after_player.main())
        .chain(transfer.after_player.equipment().equipment.values())
        .chain(std::iter::once(transfer.after_cursor))
        .chain(transfer.overflow)
        .chain(transfer.drops);
    same_items(before, after)
}

fn same_items<'a>(
    before: impl Iterator<Item = &'a ItemStack>,
    after: impl Iterator<Item = &'a ItemStack>,
) -> bool {
    same_weighted_items(
        before.map(|stack| (stack, 1)),
        after.map(|stack| (stack, 1)),
    )
}

fn same_weighted_items<'a>(
    before: impl Iterator<Item = (&'a ItemStack, i64)>,
    after: impl Iterator<Item = (&'a ItemStack, i64)>,
) -> bool {
    // Bundle clicks move contents into/out of the bundle component itself.
    // Count the unchanged bundle shell and each exact nested stack separately.
    // All other components remain part of the item identity.
    fn add(
        counts: &mut Vec<(ItemStack, i64)>,
        stack: &ItemStack,
        multiplier: i64,
        depth: usize,
    ) -> Option<()> {
        if stack.is_empty() {
            return Some(());
        }
        if depth > 16 {
            return None;
        }
        let count = multiplier.checked_mul(i64::from(stack.item_count))?;
        let mut identity = stack.copy_with_count(1);
        if let Some(bundle) = stack.get_data_component::<BundleContentsImpl>() {
            for nested in &bundle.items {
                add(counts, nested, count, depth + 1)?;
            }
            identity.set_data_component(BundleContentsImpl::EMPTY);
        }
        if let Some((_, total)) = counts
            .iter_mut()
            .find(|(other, _)| same_stack(&identity, other))
        {
            *total = total.checked_add(count)?;
        } else {
            counts.push((identity, count));
        }
        Some(())
    }
    let mut counts = Vec::new();
    for (sign, stacks) in [(1, before.collect::<Vec<_>>()), (-1, after.collect())] {
        for (stack, multiplier) in stacks {
            if add(&mut counts, stack, sign * multiplier, 0).is_none() {
                return false;
            }
        }
    }
    counts.iter().all(|(_, count)| *count == 0)
}

fn paid_grid_from_nbt(nbt: &NbtCompound) -> Option<Vec<ItemStack>> {
    if nbt.get(PAID_CRAFTING_RECOVERY).is_none() {
        return Some(Vec::new());
    }
    let list = nbt.get_list(PAID_CRAFTING_RECOVERY)?;
    if !(1..=MAX_PAID_GRID).contains(&list.len()) {
        return None;
    }
    list.iter()
        .map(|tag| {
            let compound = tag.extract_compound()?;
            let stack = crate::stacks::read_stack(Str::new(
                &Nbt::from(compound.clone()).write_canonical(),
            ))?;
            (!stack.is_empty() && exact_stack_nbt(compound, &stack)).then_some(stack)
        })
        .collect()
}

fn write_stack(bytes: &mut Vec<u8>, stack: &ItemStack) -> Option<()> {
    if stack.is_empty() {
        bytes.extend_from_slice(&0u32.to_le_bytes());
        return Some(());
    }
    let nbt = Nbt::from(stack.to_nbt()?).write_canonical();
    if nbt.len() > MAX_STACK_BYTES
        || stack.item_count > stack.get_max_stack_size()
        || !crate::stacks::read_stack(Str::new(&nbt))
            .is_some_and(|restored| same_stack(stack, &restored))
    {
        return None;
    }
    bytes.extend_from_slice(&u32::try_from(nbt.len()).ok()?.to_le_bytes());
    bytes.extend_from_slice(&nbt);
    Some(())
}

fn read_stack(bytes: &[u8]) -> Option<(ItemStack, &[u8])> {
    let (length, tail) = bytes.split_at_checked(4)?;
    let length = usize::try_from(u32::from_le_bytes(length.try_into().ok()?)).ok()?;
    if length > MAX_STACK_BYTES {
        return None;
    }
    let (nbt, tail) = tail.split_at_checked(length)?;
    let stack = if nbt.is_empty() {
        ItemStack::EMPTY.clone()
    } else {
        let stack = crate::stacks::read_stack(Str::new(nbt))?;
        if stack.is_empty()
            || stack.item_count > stack.get_max_stack_size()
            || Nbt::from(stack.to_nbt()?).write_canonical().as_ref() != nbt
        {
            return None;
        }
        stack
    };
    Some((stack, tail))
}

impl Image {
    /// Decode the inventory projection of a player file, rejecting unknown or
    /// lossy stack encodings and inconsistent duplicated equipment slots.
    pub fn from_nbt(player: Uuid, nbt: &NbtCompound) -> Option<Self> {
        let mut slots = vec![ItemStack::EMPTY.clone(); SLOTS];
        let mut seen = [false; SLOTS];
        let parse = |tag: &NbtCompound| {
            crate::stacks::read_stack(Str::new(&Nbt::from(tag.clone()).write_canonical()))
        };
        for entry in nbt.get_list("Inventory")? {
            let mut item = entry.extract_compound()?.clone();
            let slot = match item.get_byte("Slot")? {
                s @ 0..=35 => s as usize,
                s => 36 + EQUIPMENT.iter().position(|(_, index)| *index == s)?,
            };
            if std::mem::replace(&mut seen[slot], true) {
                return None;
            }
            item.child_tags.remove("Slot");
            slots[slot] = parse(&item)?;
        }
        let cursor = if nbt.get(CURSOR).is_some() {
            parse(nbt.get_compound(CURSOR)?)?
        } else {
            ItemStack::EMPTY.clone()
        };
        let image = Self {
            player,
            revision: metadata(nbt)?.0,
            selected: u8::try_from(nbt.get_int("SelectedItemSlot")?).ok()?,
            slots,
            cursor,
            paid_grid: paid_grid_from_nbt(nbt)?,
        };
        image.encode()?;
        image.matches_nbt(nbt).then_some(image)
    }

    fn capture(
        player: Uuid,
        revision: i64,
        snapshot: &PlayerSnapshot,
        cursor: &ItemStack,
        paid_grid: Vec<ItemStack>,
    ) -> Self {
        let mut slots = snapshot.main().to_vec();
        for slot in [
            EquipmentSlot::FEET,
            EquipmentSlot::LEGS,
            EquipmentSlot::CHEST,
            EquipmentSlot::HEAD,
            EquipmentSlot::OFF_HAND,
        ] {
            slots.push(snapshot.equipment().get(&slot));
        }
        Self {
            player,
            revision,
            selected: snapshot.selected(),
            slots,
            cursor: cursor.clone(),
            paid_grid,
        }
    }
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.revision < 0 || self.selected >= 9 || self.slots.len() != SLOTS {
            return None;
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(self.player.as_bytes());
        bytes.extend_from_slice(&self.revision.to_le_bytes());
        bytes.push(self.selected);
        for stack in self.slots.iter().chain(std::iter::once(&self.cursor)) {
            write_stack(&mut bytes, stack)?;
        }
        // Keep existing empty-grid images byte-for-byte backward compatible.
        if !self.paid_grid.is_empty() {
            if self.paid_grid.len() > MAX_PAID_GRID {
                return None;
            }
            bytes.push(u8::try_from(self.paid_grid.len()).ok()?);
            for stack in &self.paid_grid {
                if stack.is_empty() {
                    return None;
                }
                write_stack(&mut bytes, stack)?;
            }
        }
        let digest = Sha256::digest(&bytes);
        bytes.extend_from_slice(&digest);
        Some(bytes)
    }

    pub fn decode(player: Uuid, bytes: &[u8]) -> Option<Self> {
        if !(HEADER + (SLOTS + 1) * 4 + DIGEST..=MAX_IMAGE).contains(&bytes.len()) {
            return None;
        }
        let (payload, digest) = bytes.split_at(bytes.len() - DIGEST);
        if payload.get(..4)? != MAGIC
            || payload.get(4..20)? != player.as_bytes()
            || &Sha256::digest(payload)[..] != digest
        {
            return None;
        }
        let revision = i64::from_le_bytes(payload.get(20..28)?.try_into().ok()?);
        let selected = *payload.get(28)?;
        if revision < 0 || selected >= 9 {
            return None;
        }
        let mut remaining = payload.get(HEADER..)?;
        let mut slots = Vec::with_capacity(SLOTS + 1);
        for _ in 0..=SLOTS {
            let (stack, tail) = read_stack(remaining)?;
            slots.push(stack);
            remaining = tail;
        }
        let cursor = slots.pop()?;
        let mut paid_grid = Vec::new();
        if let Some((&count, tail)) = remaining.split_first() {
            if !(1..=MAX_PAID_GRID).contains(&usize::from(count)) {
                return None;
            }
            remaining = tail;
            for _ in 0..count {
                let (stack, tail) = read_stack(remaining)?;
                if stack.is_empty() {
                    return None;
                }
                paid_grid.push(stack);
                remaining = tail;
            }
        }
        remaining.is_empty().then_some(Self {
            player,
            revision,
            selected,
            slots,
            cursor,
            paid_grid,
        })
    }

    /// Compare the actual player file, including both equipment representations.
    pub fn matches_nbt(&self, nbt: &NbtCompound) -> bool {
        if nbt.get_int("SelectedItemSlot") != Some(i32::from(self.selected)) {
            return false;
        }
        let (Some(items), Some(equipment)) =
            (nbt.get_list("Inventory"), nbt.get_compound("equipment"))
        else {
            return false;
        };
        let mut seen = [false; SLOTS];
        for tag in items {
            let Some(item) = tag.extract_compound() else {
                return false;
            };
            let slot = match item.get_byte("Slot") {
                Some(s @ 0..=35) => s as usize,
                Some(s) => match EQUIPMENT.iter().position(|(_, index)| *index == s) {
                    Some(index) => 36 + index,
                    None => return false,
                },
                None => return false,
            };
            let mut stack_nbt = item.clone();
            stack_nbt.child_tags.remove("Slot");
            if std::mem::replace(&mut seen[slot], true)
                || !exact_stack_nbt(&stack_nbt, &self.slots[slot])
            {
                return false;
            }
        }
        if self
            .slots
            .iter()
            .zip(seen)
            .any(|(stack, present)| stack.is_empty() == present)
        {
            return false;
        }
        for (index, (name, _)) in EQUIPMENT.iter().enumerate() {
            if !matches_stack_tag(equipment, name, &self.slots[36 + index]) {
                return false;
            }
        }
        if equipment.child_tags.len()
            != self.slots[36..]
                .iter()
                .filter(|stack| !stack.is_empty())
                .count()
        {
            return false;
        }
        matches_stack_tag(nbt, CURSOR, &self.cursor)
            && paid_grid_from_nbt(nbt).is_some_and(|loaded| {
                loaded.len() == self.paid_grid.len()
                    && loaded
                        .iter()
                        .zip(&self.paid_grid)
                        .all(|(left, right)| same_stack(left, right))
            })
    }

    /// Replace the entire inventory and cursor, leaving non-inventory NBT intact.
    pub fn write_nbt(&self, nbt: &mut NbtCompound) -> Option<()> {
        let proof = self.encode()?;
        let mut items = Vec::new();
        let mut equipment = NbtCompound::new();
        for (slot, stack) in self.slots.iter().enumerate() {
            if stack.is_empty() {
                continue;
            }
            let mut item = stack.to_nbt()?;
            let index = if slot < 36 {
                i8::try_from(slot).ok()?
            } else {
                let (name, index) = EQUIPMENT[slot - 36];
                equipment.put_compound(name, item.clone());
                index
            };
            item.put_byte("Slot", index);
            items.push(NbtTag::Compound(item));
        }
        nbt.put_int("SelectedItemSlot", i32::from(self.selected));
        nbt.put("Inventory", NbtTag::List(items));
        nbt.put_compound("equipment", equipment);
        if self.cursor.is_empty() {
            nbt.child_tags.remove(CURSOR);
        } else {
            nbt.put_compound(CURSOR, self.cursor.to_nbt()?);
        }
        if self.paid_grid.is_empty() {
            nbt.child_tags.remove(PAID_CRAFTING_RECOVERY);
        } else {
            nbt.put(
                PAID_CRAFTING_RECOVERY,
                NbtTag::List(
                    self.paid_grid
                        .iter()
                        .map(|stack| stack.to_nbt().map(NbtTag::Compound))
                        .collect::<Option<Vec<_>>>()?,
                ),
            );
        }
        nbt.put_long(REVISION, self.revision);
        nbt.put(
            PROOF,
            NbtTag::ByteArray(
                proof[proof.len() - DIGEST..]
                    .iter()
                    .map(|&byte| byte as i8)
                    .collect::<Vec<_>>()
                    .into(),
            ),
        );
        Some(())
    }
}

#[cfg(test)]
#[test]
fn paid_craft_images_round_trip_exact_return_stacks() -> Result<(), &'static str> {
    use pumpkin_data::item::Item;

    let id = Uuid::new_v4();
    let mut image = Image {
        player: id,
        revision: 1,
        selected: 2,
        slots: vec![ItemStack::EMPTY.clone(); SLOTS],
        cursor: ItemStack::new(1, &Item::PAPER),
        paid_grid: Vec::new(),
    };
    let old = image.encode().ok_or("ordinary inventory image")?;
    assert!(
        Image::decode(id, &old)
            .ok_or("existing format")?
            .paid_grid
            .is_empty()
    );
    image.paid_grid = vec![
        ItemStack::new(2, &Item::STICK),
        ItemStack::new(1, &Item::CHEST),
    ];
    let encoded = image.encode().ok_or("native crafting recovery image")?;
    let saved = Image::decode(id, &encoded).ok_or("recover exact intermediate grid")?;
    assert_eq!(saved.encode().as_deref(), Some(encoded.as_slice()));
    let mut nbt = NbtCompound::new();
    saved
        .write_nbt(&mut nbt)
        .ok_or("persist physical returns")?;
    assert!(saved.matches_nbt(&nbt));
    nbt.child_tags.remove(PAID_CRAFTING_RECOVERY);
    assert!(!saved.matches_nbt(&nbt));
    assert_eq!(
        Image::from_nbt(id, &nbt).and_then(|record| record.encode()),
        Some(old)
    );

    image.paid_grid = vec![ItemStack::new(1, &Item::STICK); MAX_PAID_GRID + 1];
    assert!(image.encode().is_none());
    Ok(())
}

fn matches_stack_tag(nbt: &NbtCompound, key: &str, expected: &ItemStack) -> bool {
    if nbt.get(key).is_none() {
        return expected.is_empty();
    }
    nbt.get_compound(key)
        .is_some_and(|stack| exact_stack_nbt(stack, expected))
}

fn exact_stack_nbt(nbt: &NbtCompound, expected: &ItemStack) -> bool {
    !expected.is_empty()
        && expected.to_nbt().is_some_and(|expected| {
            Nbt::from(expected).write_canonical() == Nbt::from(nbt.clone()).write_canonical()
        })
}

pub fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub fn metadata(nbt: &NbtCompound) -> Option<(i64, [u8; 32])> {
    match (nbt.get(REVISION), nbt.get(PROOF)) {
        (None, None) => Some((0, [0; 32])),
        (Some(NbtTag::Long(revision)), Some(NbtTag::ByteArray(proof))) if *revision > 0 => Some((
            *revision,
            <[i8; 32]>::try_from(proof.as_ref()).ok()?.map(|b| b as u8),
        )),
        _ => None,
    }
}

pub struct Pending {
    pub player: Uuid,
    pub before_order: u64,
    pub order: u64,
    pub predecessor: (i64, [u8; 32]),
    pub before: bytes::Bytes,
    pub after: bytes::Bytes,
    pub nbt: NbtCompound,
    pub before_nbt: Option<NbtCompound>,
    pub trial: Trial,
    pub drops: Vec<DropPlan>,
}

/// The item entity's identity and full native record are decided before
/// either the archive or the player inventory changes.
#[derive(Clone)]
pub struct DropPlan {
    pub dimension: String,
    pub record: NbtCompound,
}

pub fn dimension_key(world: &World) -> Option<String> {
    let folder = &world.level.level_folder;
    let relative = folder.dim_folder.strip_prefix(&folder.root_folder).ok()?;
    relative
        .components()
        .map(|part| match part {
            std::path::Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join("/"))
}

fn drop_id(player: Uuid, revision: i64, index: usize) -> Uuid {
    let mut hasher = Sha256::new();
    hasher.update(b"moddedmc:menu-drop-v1");
    hasher.update(player.as_bytes());
    hasher.update(revision.to_le_bytes());
    hasher.update((index as u64).to_le_bytes());
    let hash = hasher.finalize();
    let mut id = [0; 16];
    id.copy_from_slice(&hash[..16]);
    id[6] = (id[6] & 0x0f) | 0x80;
    id[8] = (id[8] & 0x3f) | 0x80;
    Uuid::from_bytes(id)
}

impl DropPlan {
    fn capture(
        player: &Player,
        revision: i64,
        index: usize,
        stack: &ItemStack,
        ground: bool,
    ) -> Option<Self> {
        let world = player.world();
        // A plugin cancellation cannot safely be replayed after the source
        // transaction commits, and plugin callbacks may re-enter inventories.
        // Keep this path fail-closed when such an external participant exists.
        if world.server.upgrade()?.plugin_manager.has_handlers::<pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent>() {
            return None;
        }
        let id = drop_id(player.gameprofile.id, revision, index);
        let entity = if ground {
            use pumpkin_core::entity::{Entity, item::ItemEntity};
            use pumpkin_core::plugin::api::events::entity::item_spawn::ItemSpawnEvent;
            use pumpkin_data::entity::EntityType;
            if world
                .server
                .upgrade()?
                .plugin_manager
                .has_handlers::<ItemSpawnEvent>()
            {
                return None;
            }
            let at = player.living_entity.entity.block_pos.load().0.to_f64();
            let item = ItemEntity::new(
                Entity::from_uuid(id, world.clone(), at, &EntityType::ITEM),
                stack.clone(),
            );
            item.set_pickup_delay(0);
            item
        } else {
            player.prepare_drop_entity(id, stack.clone())
        };
        let mut record = NbtCompound::new();
        entity.write_nbt(&mut record);
        record.put_bool(DURABLE_ENTITY_MARKER, true);
        let plan = Self {
            dimension: dimension_key(&world)?,
            record,
        };
        plan.validates(id, Some(stack)).then_some(plan)
    }

    fn is_experience(&self) -> bool {
        ExperienceOrbEntity::is_durable_record(&self.record)
    }

    pub fn id(&self) -> Option<Uuid> {
        self.record.get_uuid("UUID")
    }

    fn validates(&self, id: Uuid, expected: Option<&ItemStack>) -> bool {
        if self.dimension.len() > 512
            || (!self.dimension.is_empty() && self.dimension.split('/').any(|part| {
                part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':'])
            }))
            || self.id() != Some(id)
            || self.record.get_bool(DURABLE_ENTITY_MARKER) != Some(true)
            || self.record.get_list("Pos").is_none_or(|pos| {
                pos.len() != 3 || pos.iter().enumerate().any(|(axis, tag)| !matches!(tag, NbtTag::Double(v) if v.is_finite() && v.abs() <= if axis == 1 { 20_000_000.0 } else { 30_000_000.0 }))
            })
            || self.record.get("Passengers").is_some()
        {
            return false;
        }
        if self.record.get_string("id") == Some("minecraft:falling_block") {
            return expected.is_none()
                && pumpkin_core::entity::falling::FallingEntity::is_journaled_content_record(
                    &self.record,
                )
                && self
                    .record
                    .get_compound("TileEntityData")
                    .is_some_and(|data| {
                        Nbt::from(data.clone()).write_canonical().len()
                            <= moddedmc_api::abi::MAX_BLOCK_ENTITY_BYTES
                    });
        }
        if self.record.get_string("id") == Some("minecraft:interaction") {
            if pumpkin_core::entity::interaction::InteractionEntity::is_queued_consumption_record(
                &self.record,
            ) {
                return expected.is_none();
            }
            let Some(actor) = self
                .record
                .get_compound("data")
                .and_then(|data| data.get_compound("moddedmc"))
            else {
                return false;
            };
            return expected.is_none()
                && actor
                    .get_string("native_actor")
                    .is_some_and(|owner| !owner.is_empty())
                && matches!(actor.get("native_actor_physics"), Some(NbtTag::Byte(0 | 1)))
                && matches!(actor.get("native_actor_data"), Some(NbtTag::ByteArray(bytes)) if !bytes.is_empty() && bytes.len() <= moddedmc_api::abi::MAX_ENTITY_DATA_BYTES)
                && self
                    .record
                    .get_float("width")
                    .is_some_and(|width| (0.001..=16.0).contains(&width))
                && self
                    .record
                    .get_float("height")
                    .is_some_and(|height| (0.001..=16.0).contains(&height));
        }
        if matches!(
            self.record.get_string("id"),
            Some("minecraft:minecart" | "minecraft:chest_minecart" | "minecraft:furnace_minecart")
        ) {
            return expected.is_none()
                && pumpkin_core::entity::vehicle::minecart::mounted::matches_record(
                    &self.record,
                    None,
                );
        }
        if self.is_experience()
            || pumpkin_core::world::is_durable_controlled_projectile(&self.record)
            || pumpkin_core::world::is_durable_native_projectile(&self.record)
            || pumpkin_core::entity::projectile::firework_rocket::FireworkRocketEntity::is_durable_machine_record(&self.record)
            || pumpkin_core::entity::projectile::mounted_payload::is_durable_mounted_record(&self.record)
            || pumpkin_core::world::is_durable_owned_marker_record(&self.record)
        {
            return expected.is_none();
        }
        if self.record.get_string("id") == Some("minecraft:splash_potion") {
            return expected.is_none()
                && pumpkin_core::entity::projectile::splash_potion::SplashPotionEntity::is_fixed_impact_record(
                    &self.record,
                );
        }
        if self.record.get_string("id") != Some("minecraft:item") {
            return expected.is_none() && self.living_record();
        }
        let Some(item) = self.record.get_compound("Item") else {
            return false;
        };
        let bytes = Nbt::from(item.clone()).write_canonical();
        bytes.len() <= MAX_STACK_BYTES
            && crate::stacks::read_stack(Str::new(&bytes)).is_some_and(|stack| {
                !stack.is_empty()
                    && stack.item_count <= stack.get_max_stack_size()
                    && expected.is_none_or(|expected| same_stack(&stack, expected))
                    && stack
                        .to_nbt()
                        .is_some_and(|nbt| Nbt::from(nbt).write_canonical() == bytes)
            })
    }

    fn living_record(&self) -> bool {
        use pumpkin_data::entity::EntityType;
        self.record
            .get_string("id")
            .and_then(|id| EntityType::from_name(id.strip_prefix("minecraft:")?))
            .is_some_and(|ty| ty.saveable && ty != &EntityType::PLAYER && !ty.attributes.is_empty())
            && self
                .record
                .get_float("Health")
                .is_some_and(|health| health.is_finite() && health > 0.0)
    }

    fn compound(&self) -> NbtCompound {
        let mut nbt = NbtCompound::new();
        nbt.put_string("dimension", self.dimension.clone());
        nbt.put_compound("entity", self.record.clone());
        nbt
    }

    fn from_compound(nbt: &NbtCompound) -> Option<Self> {
        if nbt.child_tags.len() != 2 {
            return None;
        }
        Some(Self {
            dimension: nbt.get_string("dimension")?.to_owned(),
            record: nbt.get_compound("entity")?.clone(),
        })
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut bytes = Nbt::from(self.compound()).write_canonical().to_vec();
        bytes.extend_from_slice(&digest(&bytes));
        (bytes.len() <= moddedmc_api::abi::MAX_SAVED_DATA_BYTES).then_some(bytes)
    }

    pub fn decode(id: Uuid, encoded: &[u8]) -> Option<Self> {
        if encoded.len() > moddedmc_api::abi::MAX_SAVED_DATA_BYTES {
            return None;
        }
        let (payload, checksum) = encoded.split_at_checked(encoded.len().checked_sub(32)?)?;
        if digest(payload).as_slice() != checksum {
            return None;
        }
        let mut cursor = std::io::Cursor::new(payload);
        let nbt = Nbt::read(&mut pumpkin_nbt::deserializer::NbtReadHelperJava::new(
            &mut cursor,
        ))
        .ok()?
        .root_tag;
        if cursor.position() != payload.len() as u64 {
            return None;
        }
        let plan = Self::from_compound(&nbt)?;
        plan.validates(id, None).then_some(plan)
    }
}

/// The opaque mod archive value is fenced by its host-owned key and digest.
/// Preserve the native slots and the exact overflow decision as independent
/// evidence in the journal, so recovery can recheck item conservation without
/// calling any mod or reconstructing a menu.
#[derive(Clone)]
pub struct Trial {
    before: Vec<ItemStack>,
    after: Vec<ItemStack>,
    wide: Option<(Vec<WideStack>, Vec<WideStack>)>,
    overflow: Vec<ItemStack>,
    drops: Vec<ItemStack>,
    creative: bool,
    converted: Option<usize>,
}

impl Trial {
    fn capture(
        transfer: &MenuTransfer<'_>,
        creative: bool,
        wide: Option<(&[WideStack], &[WideStack])>,
        converted: Option<usize>,
    ) -> Self {
        Self {
            before: if wide.is_none() {
                transfer.before_container.to_vec()
            } else {
                Vec::new()
            },
            after: if wide.is_none() {
                transfer.after_container.to_vec()
            } else {
                Vec::new()
            },
            wide: wide.map(|(before, after)| (before.to_vec(), after.to_vec())),
            overflow: transfer.overflow.to_vec(),
            drops: transfer.drops.to_vec(),
            creative,
            converted,
        }
    }

    fn conserved(&self, before: &Image, after: &Image) -> bool {
        if let Some(index) = self.converted {
            let Some((old, new)) = &self.wide else {
                return false;
            };
            let (Some(source), Some(target)) = (old.get(index), new.get(index)) else {
                return false;
            };
            // A mod-authorized conversion is the only permitted nonconserving
            // survival operation: one installed item becomes one different
            // item, one cursor token is consumed, every other slot is unchanged.
            let mut cursor = before.cursor.clone();
            if cursor.is_empty() {
                return false;
            }
            if !self.creative {
                cursor.decrement(1);
            }
            return old.len() == new.len()
                && self.before.is_empty()
                && self.after.is_empty()
                && self.overflow.is_empty()
                && self.drops.is_empty()
                && source.count() == 1
                && target.count() == 1
                && !source.same(target)
                && old
                    .iter()
                    .zip(new)
                    .enumerate()
                    .all(|(i, (a, b))| i == index || a.same(b))
                && before.selected == after.selected
                && before.slots.len() == after.slots.len()
                && before
                    .slots
                    .iter()
                    .zip(&after.slots)
                    .all(|(a, b)| same_stack(a, b))
                && same_stack(&cursor, &after.cursor);
        }
        if let Some((old, new)) = &self.wide {
            return old.len() == new.len()
                && self.before.is_empty()
                && self.after.is_empty()
                && (self.creative
                    || same_weighted_items(
                        before
                            .slots
                            .iter()
                            .chain(std::iter::once(&before.cursor))
                            .map(|stack| (stack, 1))
                            .chain(
                                old.iter()
                                    .map(|stack| (stack.template(), i64::from(stack.count()))),
                            ),
                        after
                            .slots
                            .iter()
                            .chain(std::iter::once(&after.cursor))
                            .chain(&self.overflow)
                            .chain(&self.drops)
                            .map(|stack| (stack, 1))
                            .chain(
                                new.iter()
                                    .map(|stack| (stack.template(), i64::from(stack.count()))),
                            ),
                    ));
        }
        self.before.len() == self.after.len()
            && (self.creative
                || same_items(
                    before
                        .slots
                        .iter()
                        .chain(std::iter::once(&before.cursor))
                        .chain(&self.before),
                    after
                        .slots
                        .iter()
                        .chain(std::iter::once(&after.cursor))
                        .chain(&self.after)
                        .chain(&self.overflow)
                        .chain(&self.drops),
                ))
    }

    fn container_changed(&self) -> bool {
        !self.overflow.is_empty()
            || if let Some((before, after)) = &self.wide {
                before.len() != after.len() || !before.iter().zip(after).all(|(a, b)| a.same(b))
            } else {
                self.before.len() != self.after.len()
                    || !self
                        .before
                        .iter()
                        .zip(&self.after)
                        .all(|(a, b)| same_stack(a, b))
            }
    }

    fn encode(&self) -> Option<NbtCompound> {
        fn stacks(values: &[ItemStack], empty_allowed: bool) -> Option<NbtTag> {
            if values.len() > 54 {
                return None;
            }
            let mut list = Vec::with_capacity(values.len());
            for stack in values {
                let bytes = if stack.is_empty() {
                    if !empty_allowed {
                        return None;
                    }
                    Vec::new()
                } else {
                    let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
                    if bytes.len() > MAX_STACK_BYTES
                        || stack.item_count > stack.get_max_stack_size()
                        || !crate::stacks::read_stack(Str::new(&bytes))
                            .is_some_and(|decoded| same_stack(stack, &decoded))
                    {
                        return None;
                    }
                    bytes.to_vec()
                };
                list.push(NbtTag::ByteArray(
                    bytes
                        .into_iter()
                        .map(|b| b as i8)
                        .collect::<Vec<_>>()
                        .into(),
                ));
            }
            Some(NbtTag::List(list))
        }
        let mut nbt = NbtCompound::new();
        nbt.put("before", stacks(&self.before, true)?);
        nbt.put("after", stacks(&self.after, true)?);
        nbt.put("overflow", stacks(&self.overflow, false)?);
        nbt.put("drops", stacks(&self.drops, false)?);
        nbt.put_byte("creative", i8::from(self.creative));
        if let Some(slot) = self.converted {
            nbt.put_int("converted", i32::try_from(slot).ok()?);
        }
        if let Some((before, after)) = &self.wide {
            fn wide_slots(values: &[WideStack]) -> Option<NbtTag> {
                if values.len() > 54 {
                    return None;
                }
                let mut list = Vec::with_capacity(values.len());
                for stack in values {
                    let bytes = if stack.is_empty() {
                        Vec::new()
                    } else {
                        let bytes = Nbt::from(stack.to_nbt()?).write_canonical();
                        if bytes.len() > MAX_STACK_BYTES
                            || !read_wide(&bytes).is_some_and(|decoded| stack.same(&decoded))
                        {
                            return None;
                        }
                        bytes.to_vec()
                    };
                    list.push(NbtTag::ByteArray(
                        bytes
                            .into_iter()
                            .map(|b| b as i8)
                            .collect::<Vec<_>>()
                            .into(),
                    ));
                }
                Some(NbtTag::List(list))
            }
            nbt.put("wide_before", wide_slots(before)?);
            nbt.put("wide_after", wide_slots(after)?);
        }
        Some(nbt)
    }

    fn decode(nbt: &NbtCompound) -> Option<Self> {
        fn stacks(nbt: &NbtCompound, key: &str, empty_allowed: bool) -> Option<Vec<ItemStack>> {
            let list = nbt.get_list(key)?;
            if list.len() > 54 {
                return None;
            }
            list.iter()
                .map(|tag| {
                    let NbtTag::ByteArray(bytes) = tag else {
                        return None;
                    };
                    if bytes.is_empty() {
                        return empty_allowed.then(|| ItemStack::EMPTY.clone());
                    }
                    if bytes.len() > MAX_STACK_BYTES {
                        return None;
                    }
                    let bytes: Vec<u8> = bytes.iter().map(|b| *b as u8).collect();
                    let stack = crate::stacks::read_stack(Str::new(&bytes))?;
                    if stack.is_empty()
                        || stack.item_count > stack.get_max_stack_size()
                        || Nbt::from(stack.to_nbt()?).write_canonical().as_ref() != bytes
                    {
                        return None;
                    }
                    Some(stack)
                })
                .collect()
        }
        fn wide_slots(nbt: &NbtCompound, key: &str) -> Option<Vec<WideStack>> {
            let list = nbt.get_list(key)?;
            if list.len() > 54 {
                return None;
            }
            list.iter()
                .map(|tag| {
                    let NbtTag::ByteArray(bytes) = tag else {
                        return None;
                    };
                    if bytes.is_empty() {
                        return Some(WideStack::empty());
                    }
                    if bytes.len() > MAX_STACK_BYTES {
                        return None;
                    }
                    let bytes: Vec<u8> = bytes.iter().map(|b| *b as u8).collect();
                    let stack = read_wide(&bytes)?;
                    (Nbt::from(stack.to_nbt()?).write_canonical().as_ref() == bytes)
                        .then_some(stack)
                })
                .collect()
        }
        let wide = if nbt.get("wide_before").is_some() || nbt.get("wide_after").is_some() {
            Some((
                wide_slots(nbt, "wide_before")?,
                wide_slots(nbt, "wide_after")?,
            ))
        } else {
            None
        };
        let converted = if nbt.get("converted").is_some() {
            Some(usize::try_from(nbt.get_int("converted")?).ok()?)
        } else {
            None
        };
        if nbt.child_tags.len()
            != 5 + 2 * usize::from(wide.is_some()) + usize::from(converted.is_some())
        {
            return None;
        }
        let creative = match nbt.get_byte("creative")? {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(Self {
            before: stacks(nbt, "before", true)?,
            after: stacks(nbt, "after", true)?,
            wide,
            overflow: stacks(nbt, "overflow", false)?,
            drops: stacks(nbt, "drops", false)?,
            creative,
            converted,
        })
    }
}

pub fn read_wide(bytes: &[u8]) -> Option<WideStack> {
    if bytes.len() > MAX_STACK_BYTES {
        return None;
    }
    let mut cursor = std::io::Cursor::new(bytes);
    let nbt = Nbt::read(&mut pumpkin_nbt::deserializer::NbtReadHelperJava::new(
        &mut cursor,
    ))
    .ok()?;
    if cursor.position() != bytes.len() as u64 {
        return None;
    }
    WideStack::from_nbt(&nbt.root_tag)
}

impl Pending {
    pub fn add_experience(&mut self, world: &World, amount: u32) -> Option<()> {
        self.drops.extend(self.plan_experience(world, amount)?);
        Some(())
    }

    /// A cell-backed payout uses one actual native extraction, not input edits,
    /// a converted token, displaced outputs or a presentation-only callback.
    pub fn plan_result_experience(&self, world: &World, amount: u32) -> Option<Vec<DropPlan>> {
        let trial = &self.trial;
        if trial.wide.is_some()
            || trial.converted.is_some()
            || !trial.overflow.is_empty()
            || !trial.drops.is_empty()
        {
            return None;
        }
        let mut changes = trial
            .before
            .iter()
            .zip(&trial.after)
            .filter(|(a, b)| !same_stack(a, b));
        let (before, after) = changes.next()?;
        if changes.next().is_some()
            || before.is_empty()
            || before.item_count <= after.item_count
            || (!after.is_empty() && !before.are_items_and_components_equal(after))
        {
            return None;
        }
        self.plan_experience(world, amount)
    }

    pub fn plan_experience(&self, world: &World, amount: u32) -> Option<Vec<DropPlan>> {
        if amount == 0 || !self.trial.container_changed() {
            return None;
        }
        let player = world.get_player_by_uuid(self.player)?;
        let world = player.world();
        if world.server.upgrade()?.plugin_manager.has_handlers::<pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent>() {
            return None;
        }
        let revision = self.predecessor.0.checked_add(1)?;
        let mut index = self.drops.len();
        let dimension = dimension_key(&world)?;
        let position = player.living_entity.entity.pos.load();
        let records = ExperienceOrbEntity::durable_award(&world, position, amount, || {
            let id = drop_id(self.player, revision, index);
            index += 1;
            id
        });
        Some(
            records
                .into_iter()
                .map(|record| DropPlan {
                    dimension: dimension.clone(),
                    record,
                })
                .collect(),
        )
    }

    pub fn prepare(player: &Player, transfer: &MenuTransfer<'_>) -> Option<Self> {
        Self::prepare_with_conversion(player, transfer, None, None, false)
    }

    pub(crate) fn prepare_with_conversion(
        player: &Player,
        transfer: &MenuTransfer<'_>,
        wide: Option<(&[WideStack], &[WideStack])>,
        converted: Option<usize>,
        ground: bool,
    ) -> Option<Self> {
        let save = transfer.player_save?;
        let uuid = player.gameprofile.id;
        let predecessor = save.predecessor;
        if metadata(&save.nbt)? != predecessor
            || transfer.drops.len() > 1
            || (wide.is_none() && !player.is_creative() && !conserved(transfer))
        {
            return None;
        }
        let paid_grid = paid_grid_from_nbt(&save.nbt)?;
        let before = Image::capture(
            uuid,
            predecessor.0,
            transfer.before_player,
            transfer.before_cursor,
            paid_grid.clone(),
        );
        if !before.matches_nbt(&save.nbt) {
            return None;
        }
        let after = Image::capture(
            uuid,
            predecessor.0.checked_add(1)?,
            transfer.after_player,
            transfer.after_cursor,
            paid_grid,
        );
        let trial = Trial::capture(transfer, player.is_creative(), wide, converted);
        if !trial.conserved(&before, &after) {
            return None;
        }
        let mut nbt = save.nbt.clone();
        after.write_nbt(&mut nbt)?;
        let drops = transfer
            .drops
            .iter()
            .enumerate()
            .map(|(index, stack)| DropPlan::capture(player, after.revision, index, stack, ground))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            player: uuid,
            before_order: save.before_order,
            order: save.order,
            predecessor,
            before: before.encode()?.into(),
            after: after.encode()?.into(),
            nbt,
            before_nbt: Some(save.nbt.clone()),
            trial,
            drops,
        })
    }
}

pub struct Journal {
    pub pending: Pending,
    pub participant: Option<(String, Option<[u8; 32]>, [u8; 32])>,
}

fn put_bytes(nbt: &mut NbtCompound, key: &str, bytes: &[u8]) {
    nbt.put(
        key,
        NbtTag::ByteArray(bytes.iter().map(|&b| b as i8).collect::<Vec<_>>().into()),
    );
}

fn bytes(nbt: &NbtCompound, key: &str) -> Option<Vec<u8>> {
    Some(nbt.get_byte_array(key)?.iter().map(|&b| b as u8).collect())
}

impl Journal {
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut nbt = NbtCompound::new();
        let p = &self.pending;
        put_bytes(&mut nbt, "before", &p.before);
        put_bytes(&mut nbt, "after", &p.after);
        put_bytes(&mut nbt, "predecessor", &p.predecessor.1);
        nbt.put_compound("player", p.nbt.clone());
        nbt.put_compound("trial", p.trial.encode()?);
        if !p.drops.is_empty() {
            nbt.put(
                "publication",
                NbtTag::List(
                    p.drops
                        .iter()
                        .map(|drop| NbtTag::Compound(drop.compound()))
                        .collect(),
                ),
            );
        }
        if let Some((key, before, after)) = &self.participant {
            nbt.put_string("key", key.clone());
            if let Some(before) = before {
                put_bytes(&mut nbt, "participant_before", before);
            }
            put_bytes(&mut nbt, "participant_after", after);
        }
        let mut encoded = Nbt::from(nbt).write_canonical().to_vec();
        encoded.extend_from_slice(&digest(&encoded));
        (encoded.len() <= moddedmc_api::abi::MAX_SAVED_DATA_BYTES).then_some(encoded)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "Validate the entire untrusted journal and conservation proof before constructing a recovery decision."
    )]
    pub fn decode(player: Uuid, encoded: &[u8]) -> Option<Self> {
        if encoded.len() > moddedmc_api::abi::MAX_SAVED_DATA_BYTES {
            return None;
        }
        let (payload, checksum) = encoded.split_at_checked(encoded.len().checked_sub(32)?)?;
        if digest(payload).as_slice() != checksum {
            return None;
        }
        let mut cursor = std::io::Cursor::new(payload);
        let nbt = Nbt::read(&mut pumpkin_nbt::deserializer::NbtReadHelperJava::new(
            &mut cursor,
        ))
        .ok()?
        .root_tag;
        if cursor.position() != payload.len() as u64 {
            return None;
        }
        let before = bytes(&nbt, "before")?;
        let after = bytes(&nbt, "after")?;
        let predecessor_image = Image::decode(player, &before)?;
        let after_image = Image::decode(player, &after)?;
        let trial = Trial::decode(nbt.get_compound("trial")?)?;
        if trial.drops.len() > 1 || !trial.conserved(&predecessor_image, &after_image) {
            return None;
        }
        let drops = if nbt.get("publication").is_some() {
            let list = nbt.get_list("publication")?;
            // There are eleven native denominations and at most one item drop.
            if list.is_empty()
                || list.len() < trial.drops.len()
                || list.len() > trial.drops.len() + 11
            {
                return None;
            }
            list.iter()
                .enumerate()
                .map(|(index, tag)| {
                    let plan = DropPlan::from_compound(tag.extract_compound()?)?;
                    let expected = trial.drops.get(index);
                    if expected.is_none() && !plan.is_experience() {
                        return None;
                    }
                    plan.validates(drop_id(player, after_image.revision, index), expected)
                        .then_some(plan)
                })
                .collect::<Option<Vec<_>>>()?
        } else if trial.drops.is_empty() {
            Vec::new()
        } else {
            return None;
        };
        let predecessor = (
            predecessor_image.revision,
            bytes(&nbt, "predecessor")?.try_into().ok()?,
        );
        if predecessor.0 == 0 && predecessor.1 != [0; 32] {
            return None;
        }
        let player_nbt = nbt.get_compound("player")?.clone();
        if predecessor.0.checked_add(1)? != after_image.revision
            || metadata(&player_nbt)?
                != (
                    after_image.revision,
                    after[after.len() - 32..].try_into().ok()?,
                )
            || !after_image.matches_nbt(&player_nbt)
        {
            return None;
        }
        let participant = if let Some(key) = nbt.get_string("key") {
            if !super::saved_data::valid_checkpoint_participant(key) {
                return None;
            }
            let before = if nbt.get("participant_before").is_some() {
                Some(bytes(&nbt, "participant_before")?.try_into().ok()?)
            } else {
                None
            };
            Some((
                key.to_owned(),
                before,
                bytes(&nbt, "participant_after")?.try_into().ok()?,
            ))
        } else if nbt.get("key").is_none()
            && nbt.get("participant_before").is_none()
            && nbt.get("participant_after").is_none()
        {
            None
        } else {
            return None;
        };
        let expected_tags = match &participant {
            None => 5,
            Some((_, None, _)) => 7,
            Some((_, Some(_), _)) => 8,
        };
        if (participant.is_none() && trial.container_changed())
            || (drops.len() > trial.drops.len()
                && (participant.is_none() || !trial.container_changed()))
        {
            return None;
        }
        if nbt.child_tags.len() != expected_tags + usize::from(!drops.is_empty()) {
            return None;
        }
        Some(Self {
            pending: Pending {
                player,
                before_order: 0,
                order: 0,
                predecessor,
                before: before.into(),
                after: after.into(),
                nbt: player_nbt,
                before_nbt: None,
                trial,
                drops,
            },
            participant,
        })
    }

    pub fn acknowledges(&self, nbt: &NbtCompound) -> bool {
        metadata(nbt) == metadata(&self.pending.nbt)
            && Image::decode(self.pending.player, &self.pending.after)
                .is_some_and(|image| image.matches_nbt(nbt))
    }

    pub fn matches_preimage(&self, nbt: &NbtCompound) -> bool {
        metadata(nbt) == Some(self.pending.predecessor)
            && Image::decode(self.pending.player, &self.pending.before)
                .is_some_and(|image| image.matches_nbt(nbt))
    }
}
