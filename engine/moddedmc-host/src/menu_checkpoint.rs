//! Exact, bounded player images for native menu transaction recovery.

use moddedmc_api::abi::{MAX_STACK_BYTES, Str};
use pumpkin_core::{
    entity::{EntityBase, experience_orb::ExperienceOrbEntity, player::Player},
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::data_component_impl::{BundleContentsImpl, EquipmentSlot};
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
const MAX_IMAGE: usize = HEADER + (SLOTS + 1) * (4 + MAX_STACK_BYTES) + DIGEST;

pub struct Image {
    pub player: Uuid,
    pub revision: i64,
    pub selected: u8,
    pub slots: Vec<ItemStack>,
    pub cursor: ItemStack,
}

fn same_stack(a: &ItemStack, b: &ItemStack) -> bool {
    crate::player_transactions::same(a, b)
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
        };
        image.encode()?;
        image.matches_nbt(nbt).then_some(image)
    }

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
    pub before: Vec<u8>,
    pub after: Vec<u8>,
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
    fn capture(player: &Player, revision: i64, index: usize, stack: &ItemStack) -> Option<Self> {
        let world = player.world();
        // A plugin cancellation cannot safely be replayed after the source
        // transaction commits, and plugin callbacks may re-enter inventories.
        // Keep this path fail-closed when such an external participant exists.
        if world.server.upgrade()?.plugin_manager.has_handlers::<pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent>() {
            return None;
        }
        let id = drop_id(player.gameprofile.id, revision, index);
        let entity = player.prepare_drop_entity(id, stack.clone());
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
        if self.is_experience()
            || pumpkin_core::world::is_durable_controlled_projectile(&self.record)
            || pumpkin_core::world::is_durable_native_projectile(&self.record)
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
        self.drops
            .extend(records.into_iter().map(|record| DropPlan {
                dimension: dimension.clone(),
                record,
            }));
        Some(())
    }

    pub fn prepare(player: &Player, transfer: &MenuTransfer<'_>) -> Option<Self> {
        Self::prepare_with_conversion(player, transfer, None, None)
    }

    pub(crate) fn prepare_with_conversion(
        player: &Player,
        transfer: &MenuTransfer<'_>,
        wide: Option<(&[WideStack], &[WideStack])>,
        converted: Option<usize>,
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
            .map(|(index, stack)| DropPlan::capture(player, after.revision, index, stack))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            player: uuid,
            before_order: save.before_order,
            order: save.order,
            predecessor,
            before: before.encode()?,
            after: after.encode()?,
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
                before,
                after,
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

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "invalid test fixture must fail the test"
)]
pub fn fixture_journal(player: Uuid, key: &str, archive: &[u8]) -> (Journal, NbtCompound) {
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
            trial: Trial {
                before: vec![ItemStack::new(4, &Item::DIAMOND)],
                after: vec![ItemStack::EMPTY.clone()],
                wide: None,
                converted: None,
                overflow: Vec::new(),
                drops: Vec::new(),
                creative: false,
            },
            drops: Vec::new(),
        },
        participant: Some((key.to_owned(), Some(digest(b"old")), digest(archive))),
    };
    (journal, before_nbt)
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "unexpected fixture failures must fail the test"
)]
pub fn fixture_drop_journal(player: Uuid) -> (Journal, NbtCompound, Uuid) {
    use pumpkin_data::item::Item;
    let (mut journal, before) = fixture_journal(player, "fixture:shared", b"remaining");
    let mut after = Image::decode(player, &journal.pending.after).unwrap();
    let stack = ItemStack::new(4, &Item::DIAMOND);
    after.cursor = ItemStack::EMPTY.clone();
    after.write_nbt(&mut journal.pending.nbt).unwrap();
    journal.pending.after = after.encode().unwrap();
    journal.pending.trial.drops = vec![stack.clone()];
    let id = drop_id(player, after.revision, 0);
    let mut record = NbtCompound::new();
    record.put_uuid("UUID", id);
    record.put_string("id", "minecraft:item".to_owned());
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    record.put(
        "Pos",
        NbtTag::List(vec![
            NbtTag::Double(10.5),
            NbtTag::Double(100.0),
            NbtTag::Double(-20.5),
        ]),
    );
    record.put_compound("Item", stack.to_nbt().unwrap());
    journal.pending.drops = vec![DropPlan {
        dimension: "dimensions/minecraft/overworld".to_owned(),
        record,
    }];
    (journal, before, id)
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "unexpected fixture failures must fail the test"
)]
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
    fn journal_preserves_unordered_applied_and_stored_enchantments() {
        use pumpkin_data::{
            Enchantment,
            data_component_impl::{EnchantmentsImpl, StoredEnchantmentsImpl},
        };
        use std::borrow::Cow;

        let player = Uuid::new_v4();
        let mut inventory = image(player);
        for (slot, stored) in [(0, false), (2, true)] {
            let make_stack = |levels: Vec<_>| {
                let mut stack = if stored {
                    let mut stack = ItemStack::new(1, &Item::ENCHANTED_BOOK);
                    stack.set_data_component(StoredEnchantmentsImpl {
                        enchantment: Cow::Owned(levels),
                    });
                    stack
                } else {
                    let mut stack = ItemStack::new(1, &Item::DIAMOND_PICKAXE);
                    stack.set_data_component(EnchantmentsImpl {
                        enchantment: Cow::Owned(levels),
                    });
                    stack
                };
                stack.set_custom_data("test", "marker", NbtTag::Int(101));
                stack
            };
            let efficiency = &Enchantment::EFFICIENCY;
            let silk_touch = &Enchantment::SILK_TOUCH;
            let original = make_stack(vec![(efficiency, 6), (silk_touch, 1)]);
            let reordered = make_stack(vec![(silk_touch, 1), (efficiency, 6)]);
            let changed = make_stack(vec![(silk_touch, 1), (efficiency, 5)]);
            let missing = make_stack(vec![(efficiency, 6)]);
            assert!(same_stack(&original, &reordered));
            assert!(same_items(
                std::iter::once(&original),
                std::iter::once(&reordered)
            ));
            assert!(!same_stack(&original, &changed));
            assert!(!same_stack(&original, &missing));
            assert!(!same_items(
                std::iter::once(&original),
                std::iter::once(&changed)
            ));
            assert!(!same_stack(&original, &reordered.copy_with_count(2)));
            let mut wrong_marker = reordered;
            wrong_marker.set_custom_data("test", "marker", NbtTag::Int(102));
            assert!(!same_stack(&original, &wrong_marker));
            inventory.slots[slot] = original;
        }
        let bytes = inventory.encode().unwrap();
        let restored = Image::decode(player, &bytes).unwrap();
        assert_eq!(restored.encode().unwrap(), bytes);
        let mut nbt = NbtCompound::new();
        restored.write_nbt(&mut nbt).unwrap();
        assert!(inventory.matches_nbt(&nbt));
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

    #[test]
    fn valid_checksum_is_not_enough_for_a_nonconserving_trial() {
        let player = Uuid::new_v4();
        let (mut journal, _) = fixture_journal(player, "fixture:shared", b"new");
        journal.pending.trial.before[0] = ItemStack::new(3, &Item::DIAMOND);
        let encoded = journal.encode().unwrap();
        assert!(Journal::decode(player, &encoded).is_none());
        let (mut journal, _) = fixture_journal(player, "fixture:shared", b"new");
        journal
            .pending
            .trial
            .overflow
            .push(ItemStack::new(1, &Item::DIAMOND));
        let encoded = journal.encode().unwrap();
        assert!(Journal::decode(player, &encoded).is_none());
    }

    #[test]
    fn wide_journal_counts_survive_recovery_and_reject_projection_only_proof() {
        let player = Uuid::new_v4();
        let (mut journal, _) = fixture_journal(player, "fixture:wide", b"new");
        let diamond = ItemStack::new(1, &Item::DIAMOND);
        journal.pending.trial.before.clear();
        journal.pending.trial.after.clear();
        journal.pending.trial.wide = Some((
            vec![WideStack::new(&diamond, 1024).unwrap()],
            vec![WideStack::new(&diamond, 1020).unwrap()],
        ));
        let encoded = journal.encode().unwrap();
        let decoded = Journal::decode(player, &encoded).unwrap();
        let (before, after) = decoded.pending.trial.wide.unwrap();
        assert_eq!(before[0].count(), 1024);
        assert_eq!(after[0].count(), 1020);
        journal.pending.trial.wide = Some((
            vec![WideStack::new(&diamond, 1024).unwrap()],
            vec![WideStack::new(&diamond, 64).unwrap()],
        ));
        assert!(Journal::decode(player, &journal.encode().unwrap()).is_none());
    }

    #[test]
    fn world_drop_plan_binds_exact_stack_and_deterministic_identity() {
        let player = Uuid::new_v4();
        let (mut journal, _, id) = fixture_drop_journal(player);
        let encoded = journal.encode().unwrap();
        let decoded = Journal::decode(player, &encoded).unwrap();
        assert_eq!(decoded.pending.drops[0].id(), Some(id));
        let bytes = decoded.pending.drops[0].encode().unwrap();
        assert!(DropPlan::decode(id, &bytes).is_some());
        assert!(DropPlan::decode(Uuid::new_v4(), &bytes).is_none());
        journal.pending.drops[0]
            .record
            .put_uuid("UUID", Uuid::new_v4());
        assert!(Journal::decode(player, &journal.encode().unwrap()).is_none());
        let (mut journal, _, _) = fixture_drop_journal(player);
        journal.pending.drops[0]
            .record
            .put_compound("Item", ItemStack::new(3, &Item::DIAMOND).to_nbt().unwrap());
        assert!(Journal::decode(player, &journal.encode().unwrap()).is_none());
        let (mut journal, _, _) = fixture_drop_journal(player);
        journal.pending.drops[0].dimension = "../other-save".to_owned();
        assert!(Journal::decode(player, &journal.encode().unwrap()).is_none());
        let (mut journal, _, _) = fixture_drop_journal(player);
        journal.pending.drops.clear();
        assert!(Journal::decode(player, &journal.encode().unwrap()).is_none());
    }

    #[test]
    fn living_publication_preserves_uuid_name_and_health() {
        let id = Uuid::new_v4();
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", "minecraft:cow".into());
        record.put_string("CustomName", "Mabel".into());
        record.put_bool(DURABLE_ENTITY_MARKER, true);
        record.put_float("Health", 7.0);
        record.put_list(
            "Pos",
            [1.5, 64.0, 2.5].into_iter().map(NbtTag::Double).collect(),
        );
        let mut plan = DropPlan {
            dimension: String::new(),
            record,
        };
        let encoded = plan.encode().unwrap();
        assert_eq!(DropPlan::decode(id, &encoded).unwrap().record, plan.record);
        plan.record.put_float("Health", 0.0);
        assert!(DropPlan::decode(id, &plan.encode().unwrap()).is_none());
        plan.record.put_float("Health", 7.0);
        plan.record.put_list("Passengers", Vec::new());
        assert!(DropPlan::decode(id, &plan.encode().unwrap()).is_none());
    }

    #[test]
    fn experience_publication_belongs_to_the_menu_revision() {
        let player = Uuid::new_v4();
        let (mut journal, _) = fixture_journal(player, "fixture:shared", b"remaining");
        let id = drop_id(player, 1, 0);
        let mut record = NbtCompound::new();
        record.put_uuid("UUID", id);
        record.put_string("id", "minecraft:experience_orb".to_owned());
        record.put_bool(DURABLE_ENTITY_MARKER, true);
        record.put_short("Health", 5);
        record.put_short("Value", 7);
        record.put_int("Count", 2);
        record.put_list(
            "Pos",
            vec![
                NbtTag::Double(10.5),
                NbtTag::Double(100.0),
                NbtTag::Double(-20.5),
            ],
        );
        journal.pending.drops.push(DropPlan {
            dimension: "dimensions/minecraft/overworld".to_owned(),
            record,
        });
        let decoded = Journal::decode(player, &journal.encode().unwrap()).unwrap();
        assert_eq!(decoded.pending.drops[0].record.get_int("Count"), Some(2));
        journal.pending.drops[0]
            .record
            .put_uuid("UUID", Uuid::new_v4());
        assert!(Journal::decode(player, &journal.encode().unwrap()).is_none());
    }

    #[test]
    fn player_only_journal_cannot_claim_a_container_transfer() {
        let player = Uuid::new_v4();
        let (mut journal, _) = fixture_journal(player, "fixture:shared", b"new");
        journal.participant = None;
        let encoded = journal.encode().unwrap();
        assert!(Journal::decode(player, &encoded).is_none());
    }

    #[test]
    fn bundle_moves_conserve_nested_stacks_and_shell_identity() {
        let diamond = ItemStack::new(4, &Item::DIAMOND);
        let mut filled = ItemStack::new(1, &Item::BUNDLE);
        filled.set_data_component(BundleContentsImpl::new(vec![diamond.clone()]));
        let empty = ItemStack::new(1, &Item::BUNDLE);
        let before = [empty, diamond];
        assert!(same_items(before.iter(), std::iter::once(&filled)));
        assert!(!same_items(before[..1].iter(), std::iter::once(&filled)));
    }

    #[test]
    fn overflow_is_a_distinct_exact_archive_decision() {
        let player = Uuid::new_v4();
        let mut before = image(player);
        before.slots[39] = ItemStack::new(1, &Item::IRON_HELMET);
        let mut after = image(player);
        after.slots[39] = ItemStack::new(1, &Item::DIAMOND_HELMET);
        let trial = Trial {
            before: vec![ItemStack::new(1, &Item::DIAMOND_HELMET)],
            after: vec![ItemStack::EMPTY.clone()],
            wide: None,
            converted: None,
            overflow: vec![ItemStack::new(1, &Item::IRON_HELMET)],
            drops: Vec::new(),
            creative: false,
        };
        let encoded = trial.encode().unwrap();
        let mut decoded = Trial::decode(&encoded).unwrap();
        assert!(decoded.conserved(&before, &after));
        decoded.overflow.clear();
        assert!(!decoded.conserved(&before, &after));
    }

    #[test]
    fn conversion_proof_rejects_extra_slot_changes_and_missing_cursor_debit() {
        let player = Uuid::new_v4();
        let mut before = image(player);
        before.cursor = ItemStack::new(2, &Item::EMERALD);
        let mut after = image(player);
        after.cursor = ItemStack::new(1, &Item::EMERALD);
        let old = WideStack::new(&ItemStack::new(1, &Item::IRON_INGOT), 1).unwrap();
        let target = WideStack::new(&ItemStack::new(1, &Item::GOLD_INGOT), 1).unwrap();
        let trial = Trial {
            before: Vec::new(),
            after: Vec::new(),
            wide: Some((
                vec![old, WideStack::empty()],
                vec![target, WideStack::empty()],
            )),
            converted: Some(0),
            overflow: Vec::new(),
            drops: Vec::new(),
            creative: false,
        };
        let mut decoded = Trial::decode(&trial.encode().unwrap()).unwrap();
        assert!(decoded.conserved(&before, &after));
        after.cursor = before.cursor.clone();
        assert!(!decoded.conserved(&before, &after));
        after.cursor = ItemStack::new(1, &Item::EMERALD);
        decoded.wide.as_mut().unwrap().1[1] =
            WideStack::new(&ItemStack::new(1, &Item::DIAMOND), 1).unwrap();
        assert!(!decoded.conserved(&before, &after));
    }
}
