//! Exact, bounded player images for native menu transaction recovery.

use moddedmc_api::abi::{MAX_STACK_BYTES, Str};
use pumpkin_core::entity::player::Player;
use pumpkin_data::data_component_impl::EquipmentSlot;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::native_menu::{MenuTransfer, PlayerSnapshot};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use sha2::{Digest, Sha256};
use uuid::Uuid;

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
const MAX_IMAGE: usize = HEADER + (SLOTS + 1) * (4 + MAX_STACK_BYTES) + DIGEST;

pub struct Image {
    pub player: Uuid,
    pub revision: i64,
    pub selected: u8,
    pub slots: Vec<ItemStack>,
    pub cursor: ItemStack,
}

fn same_stack(a: &ItemStack, b: &ItemStack) -> bool {
    (a.is_empty() && b.is_empty()) || (!a.is_empty() && !b.is_empty() && a.are_equal(b))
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
    let mut counts: Vec<(&ItemStack, i32)> = Vec::new();
    for (sign, stacks) in [(1, before.collect::<Vec<_>>()), (-1, after.collect())] {
        for stack in stacks {
            if stack.is_empty() {
                continue;
            }
            if let Some((_, count)) = counts
                .iter_mut()
                .find(|(other, _)| stack.are_items_and_components_equal(other))
            {
                *count += sign * i32::from(stack.item_count);
            } else {
                counts.push((stack, sign * i32::from(stack.item_count)));
            }
        }
    }
    counts.iter().all(|(_, count)| *count == 0)
}

impl Image {
    fn capture(player: Uuid, revision: i64, snapshot: &PlayerSnapshot, cursor: &ItemStack) -> Self {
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
            if stack.is_empty() {
                bytes.extend_from_slice(&0u32.to_le_bytes());
                continue;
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
            let (length, tail) = remaining.split_at_checked(4)?;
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
            slots.push(stack);
            remaining = tail;
        }
        if !remaining.is_empty() {
            return None;
        }
        let cursor = slots.pop()?;
        Some(Self {
            player,
            revision,
            selected,
            slots,
            cursor,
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
            if std::mem::replace(&mut seen[slot], true)
                || !ItemStack::read_item_stack(item)
                    .is_some_and(|stack| !stack.is_empty() && same_stack(&stack, &self.slots[slot]))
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
        matches_stack_tag(nbt, CURSOR, &self.cursor)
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

fn matches_stack_tag(nbt: &NbtCompound, key: &str, expected: &ItemStack) -> bool {
    if nbt.get(key).is_none() {
        return expected.is_empty();
    }
    nbt.get_compound(key)
        .and_then(ItemStack::read_item_stack)
        .is_some_and(|stack| !stack.is_empty() && same_stack(&stack, expected))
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
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    pub nbt: NbtCompound,
    pub before_nbt: Option<NbtCompound>,
}

impl Pending {
    pub fn prepare(player: &Player, transfer: &MenuTransfer<'_>) -> Option<Self> {
        let save = transfer.player_save?;
        let uuid = player.gameprofile.id;
        let predecessor = save.predecessor;
        // Item entities have a separate durability lifecycle. Reject before the
        // callback rather than silently losing or duplicating a spawned entity.
        if metadata(&save.nbt)? != predecessor
            || !transfer.drops.is_empty()
            || (!player.is_creative() && !conserved(transfer))
        {
            return None;
        }
        let before = Image::capture(
            uuid,
            predecessor.0,
            transfer.before_player,
            transfer.before_cursor,
        );
        if !before.matches_nbt(&save.nbt) {
            return None;
        }
        let after = Image::capture(
            uuid,
            predecessor.0.checked_add(1)?,
            transfer.after_player,
            transfer.after_cursor,
        );
        let mut nbt = save.nbt.clone();
        after.write_nbt(&mut nbt)?;
        Some(Self {
            player: uuid,
            before_order: save.before_order,
            order: save.order,
            predecessor,
            before: before.encode()?,
            after: after.encode()?,
            nbt,
            before_nbt: Some(save.nbt.clone()),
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
        let predecessor = (
            predecessor_image.revision,
            bytes(&nbt, "predecessor")?.try_into().ok()?,
        );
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
            if key.starts_with(super::saved_data::CHECKPOINT_PREFIX) || !key.contains(':') {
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
        Some(Self {
            pending: Pending {
                player,
                before_order: 0,
                order: 0,
                predecessor,
                before,
                after,
                nbt: player_nbt,
                before_nbt: None,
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

#[cfg(test)]
pub(crate) fn fixture_journal(player: Uuid, key: &str, archive: &[u8]) -> (Journal, NbtCompound) {
    use pumpkin_data::item::Item;
    let mut before = Image {
        player,
        revision: 0,
        selected: 0,
        slots: vec![ItemStack::EMPTY.clone(); SLOTS],
        cursor: ItemStack::EMPTY.clone(),
    };
    before.slots[0] = ItemStack::new(2, &Item::GOLD_INGOT);
    let mut before_nbt = NbtCompound::new();
    before.write_nbt(&mut before_nbt).unwrap();
    before_nbt.child_tags.remove(REVISION);
    before_nbt.child_tags.remove(PROOF);
    let before_bytes = before.encode().unwrap();
    before.revision = 1;
    before.cursor = ItemStack::new(4, &Item::DIAMOND);
    let mut after_nbt = before_nbt.clone();
    before.write_nbt(&mut after_nbt).unwrap();
    let journal = Journal {
        pending: Pending {
            player,
            before_order: 0,
            order: 0,
            predecessor: (0, [0; 32]),
            before: before_bytes,
            after: before.encode().unwrap(),
            nbt: after_nbt,
            before_nbt: Some(before_nbt.clone()),
        },
        participant: Some((key.to_owned(), Some(digest(b"old")), digest(archive))),
    };
    (journal, before_nbt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    fn image(player: Uuid) -> Image {
        let mut slots = vec![ItemStack::EMPTY.clone(); SLOTS];
        slots[1] = ItemStack::new(7, &Item::DIAMOND);
        slots[40] = ItemStack::new(1, &Item::SHIELD);
        Image {
            player,
            revision: 3,
            selected: 2,
            slots,
            cursor: ItemStack::new(3, &Item::GOLD_INGOT),
        }
    }

    #[test]
    fn exact_image_survives_encoding_and_player_file_projection() {
        let player = Uuid::new_v4();
        let image = image(player);
        let bytes = image.encode().unwrap();
        let restored = Image::decode(player, &bytes).unwrap();
        assert_eq!(restored.encode().unwrap(), bytes);
        let mut nbt = NbtCompound::new();
        nbt.put_int("Score", 42);
        restored.write_nbt(&mut nbt).unwrap();
        assert!(image.matches_nbt(&nbt));
        assert_eq!(nbt.get_int("Score"), Some(42));
        assert_eq!(nbt.get_long(REVISION), Some(3));
        assert!(Image::decode(Uuid::new_v4(), &bytes).is_none());
        let mut damaged = bytes;
        damaged[HEADER] ^= 1;
        assert!(Image::decode(player, &damaged).is_none());
        assert!(Image::decode(player, &damaged[..damaged.len() - 1]).is_none());
    }

    #[test]
    fn corrupt_player_file_cannot_acknowledge_checkpoint() {
        let image = image(Uuid::new_v4());
        let mut nbt = NbtCompound::new();
        image.write_nbt(&mut nbt).unwrap();
        let mut items = nbt.get_list("Inventory").unwrap().to_vec();
        items.push(items[0].clone());
        nbt.put("Inventory", NbtTag::List(items));
        assert!(!image.matches_nbt(&nbt));
        image.write_nbt(&mut nbt).unwrap();
        nbt.put_compound("equipment", NbtCompound::new());
        assert!(!image.matches_nbt(&nbt));
        image.write_nbt(&mut nbt).unwrap();
        nbt.child_tags.remove(CURSOR);
        assert!(!image.matches_nbt(&nbt));
    }

    #[test]
    fn journal_requires_exact_player_and_component_counts() {
        let player = Uuid::new_v4();
        let (journal, before) = fixture_journal(player, "fixture:shared", b"new");
        let encoded = journal.encode().unwrap();
        let decoded = Journal::decode(player, &encoded).unwrap();
        assert!(decoded.matches_preimage(&before));
        assert!(decoded.acknowledges(&journal.pending.nbt));
        assert!(!decoded.matches_preimage(&journal.pending.nbt));
        assert!(Journal::decode(Uuid::new_v4(), &encoded).is_none());
        let mut corrupt = encoded;
        corrupt[16] ^= 1;
        assert!(Journal::decode(player, &corrupt).is_none());
        let mut stale = before;
        stale.put_int("SelectedItemSlot", 1);
        assert!(!decoded.matches_preimage(&stale));
        let diamond = ItemStack::new(4, &Item::DIAMOND);
        let split = [
            ItemStack::new(1, &Item::DIAMOND),
            ItemStack::new(3, &Item::DIAMOND),
        ];
        assert!(same_items(std::iter::once(&diamond), split.iter()));
        assert!(!same_items(std::iter::once(&diamond), split[..1].iter()));
    }
}
