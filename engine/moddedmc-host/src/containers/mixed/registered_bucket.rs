//! Exact registered network payer for a real linked fluid result.

use std::cell::Cell;

use moddedmc_api::abi::{self, PlayerRef, Str, WorldRef};
use pumpkin_core::world::World;
use pumpkin_data::{BlockDirection, item::Item, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound};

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

    fn plain_row(&self, image: &NbtCompound) -> Option<NbtCompound> {
        let saved = Nbt::from(image.clone()).write_canonical();
        let (_, rows) = snapshot_rows(
            self.cell.expected.state.as_u32(),
            self.face,
            Str::new(&saved),
            self.view,
        )?;
        let row = rows.get(&self.slot)?;
        plain_snapshot_bucket(row).then(|| content::read_nbt(row)).flatten()
    }

    fn plan_image(&self, before: &NbtCompound) -> Option<NbtCompound> {
        self.plain_row(before)?;
        let saved = Nbt::from(before.clone()).write_canonical();
        let mut plan = PlannedExtraction::default();
        let sink = abi::Sink {
            ctx: (&raw mut plan).cast(),
            put: collect_extract_plan,
        };
        if !quote_item_extract(
            self.cell.expected.state.as_u32(),
            self.face,
            self.slot,
            1,
            Str::new(&saved),
            self.extract,
            &sink,
        ) || plan.entity.invalid
        {
            return None;
        }
        let stack = read_exact_stack(Str::new(plan.stack.as_ref()?))?;
        let after = content::read_nbt(plan.entity.bytes.as_ref()?)?;
        (stack.item_count == 1 && plain_bucket(&stack) && after != *before).then_some(after)
    }

    /// Called only after the actual result gesture and the player/route gates
    /// are admitted. The next fenced content commit compares this same image.
    pub(super) fn plan(mut self) -> Option<ContentEntitySettlement> {
        self.cell.replacement = self.plan_image(self.cell.expected.entity.as_ref()?)?;
        Some(self.cell)
    }

    /// Consume the original selected plain slot on the fluid-staged image.
    /// Only the combined replacement is journaled against the original cell.
    pub(super) fn plan_after(
        mut self,
        staged: ContentEntitySettlement,
    ) -> Option<ContentEntitySettlement> {
        let before = self.cell.expected.entity.as_ref()?;
        if staged.position != self.cell.position
            || staged.expected != self.cell.expected
            || staged.replacement == *before
        {
            return None;
        }
        if self.plain_row(before)? != self.plain_row(&staged.replacement)? {
            return None;
        }
        let after = self.plan_image(&staged.replacement)?;
        if after == *before {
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

#[cfg(test)]
mod tests {
    use super::*;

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

    // Synthetic owner contract for the pure quote, not a fabricated world or game.
    unsafe extern "C" fn joint_test_view(_: u32, _: u8, image: Str, sink: abi::Sink) -> i32 {
        // SAFETY: the existing quote lends a canonical NBT image for the call.
        let Some(image) = content::read_nbt(unsafe { image.bytes() }) else {
            return -1;
        };
        if let Some(count) = image.get_int("Blank").and_then(|value| u8::try_from(value).ok())
            && count != 0
            && let Some(stack) = ItemStack::new(count, &Item::BUCKET).to_nbt()
        {
            let bytes = Nbt::from(stack).write_canonical();
            // SAFETY: the sink and this exact slot image are borrowed synchronously.
            unsafe { (sink.put)(sink.ctx, 0, Str::new(&bytes)) };
        }
        1
    }

    unsafe extern "C" fn joint_test_extract(
        _: u32,
        _: u8,
        slot: u32,
        image: Str,
        sink: abi::Sink,
    ) -> bool {
        // SAFETY: the existing quote lends a canonical NBT image for the call.
        let Some(mut image) = content::read_nbt(unsafe { image.bytes() }) else {
            return false;
        };
        if slot != 0 || image.get_int("Water") != Some(0) || image.get_int("Blank") != Some(1) {
            return false;
        }
        image.put_int("Blank", 0);
        let after = Nbt::from(image).write_canonical();
        let Some(stack) = ItemStack::new(1, &Item::BUCKET).to_nbt() else {
            return false;
        };
        let stack = Nbt::from(stack).write_canonical();
        // SAFETY: each exact pure afterimage is live through the synchronous sink.
        unsafe {
            (sink.put)(sink.ctx, 0, Str::new(&after));
            (sink.put)(sink.ctx, 1, Str::new(&stack));
        }
        true
    }

    #[test]
    fn joint_registered_debit_uses_original_slot_and_staged_fluid_image() -> Result<(), &'static str> {
        let mut before = NbtCompound::new();
        before.put_int("Water", 500);
        before.put_int("Blank", 1);
        before.put_int("Unrelated", 769);
        let cell = ContentEntitySettlement {
            position: pumpkin_util::math::position::BlockPos::new(1, 80, 2),
            expected: pumpkin_core::world::BlockCellSnapshot {
                state: pumpkin_data::Block::STONE.default_state.id,
                incarnation: 77,
                entity: Some(before.clone()),
            },
            replacement: before.clone(),
        };
        let face = BlockDirection::from_index(2).ok_or("fixture face")?;
        let payer = || RegisteredPayer {
            owner: "fixture",
            cell: cell.clone(),
            face,
            slot: 0,
            view: joint_test_view,
            extract: joint_test_extract,
        };
        assert!(payer().plan().is_none());
        assert!(payer().plan_after(cell.clone()).is_none());
        let mut stage = cell.clone();
        stage.replacement.put_int("Water", 0);
        let mut stale = stage.clone();
        stale.expected.incarnation += 1;
        assert!(payer().plan_after(stale).is_none());
        let mut missing = stage.clone();
        missing.replacement.put_int("Blank", 0);
        assert!(payer().plan_after(missing).is_none());
        let mut changed_count = stage.clone();
        changed_count.replacement.put_int("Blank", 2);
        assert!(payer().plan_after(changed_count).is_none());
        let mut wrong_original = cell.clone();
        let mut wrong_image = before.clone();
        wrong_image.put_int("Blank", 0);
        wrong_original.expected.entity = Some(wrong_image);
        let mut wrong_stage = stage.clone();
        wrong_stage.expected = wrong_original.expected.clone();
        let mut wrong_payer = payer();
        wrong_payer.cell = wrong_original;
        assert!(wrong_payer.plan_after(wrong_stage).is_none());
        let paid = payer().plan_after(stage).ok_or("joint debit")?;
        assert_eq!(paid.expected, cell.expected);
        assert_eq!(paid.replacement.get_int("Blank"), Some(0));
        assert_eq!(paid.replacement.get_int("Water"), Some(0));
        assert_eq!(paid.replacement.get_int("Unrelated"), Some(769));
        Ok(())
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
