//! Exact registered network payer for a real linked fluid result.

use std::cell::Cell;

use moddedmc_api::abi::{self, PlayerRef, Str, WorldRef};
use pumpkin_core::{entity::EntityBase, world::World};
use pumpkin_data::{BlockDirection, item::Item, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::{GameMode, math::position::BlockPos};

use super::{ContentEntitySettlement, MenuTarget, PlayerEnd, decode_participant, world};
use crate::{
    containers::{
        CONTENT_AUTOMATION, PlannedExtraction, collect_extract_plan, quote_item_extract,
        snapshot_rows,
    },
    content,
    menu_checkpoint::transfer::{Edit, Storage, block::with_fenced_content},
    stacks::read_exact_stack,
};

pub struct RegisteredPayer {
    pub owner: &'static str,
    cell: ContentEntitySettlement,
    face: BlockDirection,
    slot: u32,
    view: abi::ContainerSnapshotViewFn,
    extract: abi::ContainerExtractPlanFn,
}

impl RegisteredPayer {
    pub(super) fn prepare(provider: &abi::ItemCapacityWitness, slot: u32) -> Option<Self> {
        let cell = decode_participant(&abi::ContentEntityEdit {
            position: provider.position,
            state: provider.state,
            incarnation: provider.incarnation,
            expected: provider.expected,
            replacement: provider.expected,
        })?;
        let block = cell.expected.state.to_block();
        Some(Self {
            owner: content::block_owner(block)?,
            cell,
            face: BlockDirection::from_index(provider.face)?,
            slot,
            view: content::item_snapshot_view(block)?,
            extract: content::item_extract_plan(block)?,
        })
    }

    /// Called only after the actual result gesture and the player/route gates
    /// are admitted. The next fenced content commit compares this same image.
    pub(super) fn plan(mut self) -> Option<ContentEntitySettlement> {
        let before = self.cell.expected.entity.as_ref()?;
        let saved = Nbt::from(before.clone()).write_canonical();
        let expected = Str::new(&saved);
        let state = self.cell.expected.state.as_u32();
        let (_, rows) = snapshot_rows(state, self.face, expected, self.view)?;
        if !plain_snapshot_bucket(rows.get(&self.slot)?) {
            return None;
        }
        let mut plan = PlannedExtraction::default();
        let sink = abi::Sink {
            ctx: (&raw mut plan).cast(),
            put: collect_extract_plan,
        };
        if !quote_item_extract(
            state,
            self.face,
            self.slot,
            1,
            expected,
            self.extract,
            &sink,
        ) || plan.entity.invalid
        {
            return None;
        }
        let stack = read_exact_stack(Str::new(plan.stack.as_ref()?))?;
        let after = content::read_nbt(plan.entity.bytes.as_ref()?)?;
        if stack.item_count != 1 || !plain_bucket(&stack) || after == *before {
            return None;
        }
        self.cell.replacement = after;
        Some(self.cell)
    }
}

pub(super) fn settle(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    remote: &[ContentEntitySettlement],
    payer: RegisteredPayer,
    commit: impl FnOnce(Vec<Edit>, &mut dyn Storage) -> bool,
) -> bool {
    let Some(edit) = payer.plan() else {
        return false;
    };
    let mut cells = remote.to_vec();
    cells.push(edit);
    with_fenced_content(world, gate, &[], &cells, |_, _, _, _, edits, store| {
        commit(edits, store)
    })
}

// Snapshot providers can omit an empty component patch. Normalize only that
// default, and still compare the complete image so unknown fields never pay.
fn plain_snapshot_bucket(bytes: &[u8]) -> bool {
    let Some(mut image) = content::read_nbt(bytes) else {
        return false;
    };
    if !image.child_tags.contains_key("components") {
        image.put_compound("components", NbtCompound::new());
    }
    ItemStack::read_item_stack(&image)
        .is_some_and(|stack| plain_bucket(&stack) && stack.to_nbt().as_ref() == Some(&image))
}

fn plain_bucket(stack: &ItemStack) -> bool {
    !stack.is_empty() && stack.are_items_and_components_equal(&ItemStack::new(1, &Item::BUCKET))
}

fn unchanged(cell: &ContentEntitySettlement) -> bool {
    cell.expected.entity.as_ref() == Some(&cell.replacement)
}

fn decode(raw: &[abi::ContentEntityEdit]) -> Option<Vec<ContentEntitySettlement>> {
    raw.iter().map(decode_participant).collect()
}

fn valid_offer(cursor: Str, offer: &abi::LinkedRegisteredBucketEdit) -> bool {
    cursor.len == 0
        && !offer.local_guards.is_null()
        && !offer.remote_cells.is_null()
        && offer.local_count >= 2
        && offer.remote_count >= 4
        && offer.local_count.saturating_add(offer.remote_count)
            < abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        && !offer.fluid.ptr.is_null()
        && (1..=1024).contains(&offer.fluid.len)
        && offer.slot < abi::MAX_CONTAINER_PAGE_SLOTS
        && !CONTENT_AUTOMATION.with(Cell::get)
}

pub(super) unsafe extern "C" fn fill(
    raw: WorldRef,
    player: PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    offer: *const abi::LinkedRegisteredBucketEdit,
) -> bool {
    // SAFETY: both handles and the initialized offer are lent synchronously.
    let (Some(remote), Some(player), Some(offer)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { offer.as_ref() },
    ) else {
        return false;
    };
    let here = player.world();
    if !valid_offer(cursor, offer)
        || !std::ptr::eq(raw, offer.provider.world)
        || std::ptr::eq(remote, here.as_ref())
        || super::linked_world_server(remote, &here).is_none()
    {
        return false;
    }
    // SAFETY: all raw spans are loaned for this call; counts/lengths were bounded above.
    let (local, cells, fluid) = unsafe {
        (
            std::slice::from_raw_parts(offer.local_guards, offer.local_count),
            std::slice::from_raw_parts(offer.remote_cells, offer.remote_count),
            offer.fluid.str(),
        )
    };
    let output = match fluid {
        "minecraft:water" => &Item::WATER_BUCKET,
        "minecraft:lava" => &Item::LAVA_BUCKET,
        _ => return false,
    };
    let (Some(local), Some(cells), Some(payer), Some(attached)) = (
        decode(local),
        decode(cells),
        RegisteredPayer::prepare(&offer.provider, offer.slot),
        super::linked::provider_contact(offer.provider.position, offer.provider.face),
    ) else {
        return false;
    };
    if !local.iter().all(unchanged)
        || !cells.iter().any(|cell| !unchanged(cell))
        || cells.iter().filter(|cell| unchanged(cell)).count() < 3
        || !cells
            .iter()
            .any(|cell| cell.position == attached && unchanged(cell))
        || cells
            .iter()
            .any(|cell| cell.position == payer.cell.position)
    {
        return false;
    }
    crate::player_transactions::transfer_menu::<true>(
        remote,
        player,
        Some(((kind, inventory), ItemStack::EMPTY)),
        &ItemStack::new(1, output),
        &PlayerEnd::LinkedBucketResult {
            quick: offer.quick_move,
            carried: false,
        },
        MenuTarget::LinkedRegisteredBucket {
            local: &local,
            remote: &cells,
            payer,
        },
        None,
    )
}

/// The one opposite item contact is unchanged; only the distinct owned
/// fluid cell changes. No alias may be substituted for either participant.
fn local_water_contacts(
    cells: [(BlockPos, bool); 2],
    attached: BlockPos,
    payer: BlockPos,
) -> bool {
    attached != payer
        && cells[0].0 != cells[1].0
        && cells.iter().all(|(position, _)| *position != payer)
        && cells
            .iter()
            .any(|(position, changed)| *position == attached && !*changed)
        && cells.iter().filter(|(_, changed)| *changed).count() == 1
}

pub(super) unsafe extern "C" fn fill_local_water(
    raw: WorldRef,
    player: PlayerRef,
    kind: u64,
    inventory: u64,
    cursor: Str,
    offer: *const abi::LocalRegisteredCatalogueWaterEdit,
) -> bool {
    // SAFETY: both handles and the initialized fixed-size descriptor are lent
    // synchronously by the registered menu owner.
    let (Some(world), Some(player), Some(offer)) = (
        unsafe { world(raw) },
        unsafe { crate::native::player(player) },
        unsafe { offer.as_ref() },
    ) else {
        return false;
    };
    if cursor.len != 0
        || !std::ptr::eq(raw, offer.provider.world)
        || !std::ptr::eq(world, player.world().as_ref())
        || player.gamemode.load() != GameMode::Survival
        || !player.living_entity.is_alive()
        || offer.slot >= abi::MAX_CONTAINER_PAGE_SLOTS
        || CONTENT_AUTOMATION.with(Cell::get)
    {
        return false;
    }
    let (Some(cells), Some(payer), Some(attached)) = (
        decode(&offer.cells),
        RegisteredPayer::prepare(&offer.provider, offer.slot),
        super::linked::provider_contact(offer.provider.position, offer.provider.face),
    ) else {
        return false;
    };
    if !local_water_contacts(
        [
            (cells[0].position, !unchanged(&cells[0])),
            (cells[1].position, !unchanged(&cells[1])),
        ],
        attached,
        payer.cell.position,
    ) {
        return false;
    }
    crate::player_transactions::transfer_menu::<false>(
        world,
        player,
        Some(((kind, inventory), ItemStack::EMPTY)),
        &ItemStack::new(1, &Item::WATER_BUCKET),
        &PlayerEnd::Cursor,
        MenuTarget::LocalRegisteredCatalogueWater {
            owned: &cells,
            payer,
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_water_requires_one_owned_change_and_one_distinct_exact_contact() {
        let payer = BlockPos::new(1, 64, 1);
        let contact = BlockPos::new(1, 64, 0);
        let fluid = BlockPos::new(0, 64, 0);
        let other = BlockPos::new(3, 64, 3);
        assert!(local_water_contacts(
            [(fluid, true), (contact, false)],
            contact,
            payer,
        ));
        assert!(!local_water_contacts(
            [(fluid, true), (contact, false)],
            other,
            payer,
        ));
        assert!(!local_water_contacts(
            [(fluid, true), (contact, true)],
            contact,
            payer,
        ));
        assert!(!local_water_contacts(
            [(fluid, false), (contact, false)],
            contact,
            payer,
        ));
        assert!(!local_water_contacts(
            [(contact, true), (contact, false)],
            contact,
            payer,
        ));
        assert!(!local_water_contacts(
            [(payer, true), (contact, false)],
            contact,
            payer,
        ));
    }

    #[test]
    fn payer_only_accepts_the_native_plain_bucket_variant() {
        assert!(plain_bucket(&ItemStack::new(2, &Item::BUCKET)));
        assert!(!plain_bucket(ItemStack::EMPTY));
        assert!(!plain_bucket(&ItemStack::new(1, &Item::WATER_BUCKET)));

        let mut marked = ItemStack::new(2, &Item::BUCKET);
        let mut marker = pumpkin_nbt::compound::NbtCompound::new();
        marker.put_int("PaidMark", 40);
        marked.set_data_component(pumpkin_data::data_component_impl::CustomDataImpl::new(
            marker,
        ));
        assert!(!plain_bucket(&marked));
        assert!(
            marked.to_nbt().is_some_and(|image| {
                !plain_snapshot_bucket(&Nbt::from(image).write_canonical())
            })
        );
    }

    #[test]
    fn plain_provider_snapshot_may_omit_only_the_empty_component_patch() {
        assert!(
            ItemStack::new(2, &Item::BUCKET)
                .to_nbt()
                .is_some_and(|image| {
                    plain_snapshot_bucket(&Nbt::from(image).write_canonical())
                })
        );
        let mut image = NbtCompound::new();
        image.put_string("id", "minecraft:bucket".to_owned());
        image.put_int("count", 2);
        assert!(plain_snapshot_bucket(
            &Nbt::from(image.clone()).write_canonical()
        ));

        let mut unknown = image.clone();
        unknown.put_int("OwnerOnly", 40);
        assert!(!plain_snapshot_bucket(
            &Nbt::from(unknown).write_canonical()
        ));
        image.put_int("components", 7);
        assert!(!plain_snapshot_bucket(&Nbt::from(image).write_canonical()));
    }
}
