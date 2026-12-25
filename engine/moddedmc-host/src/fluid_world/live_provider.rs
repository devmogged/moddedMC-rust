//! One exact typed transfer between an opted-in physical provider and the
//! paying mod's content cells. No legacy callback is granted another tick.
use std::ffi::c_void;

use moddedmc_api::{
    abi,
    services::fluid_handlers::{
        LinkedPlanTable, LiveFluidCallback, LivePlanTable, PLAN_VERSION, RetainedPlanTable,
    },
};
use pumpkin_core::world::{BlockCellSnapshot, World};

use crate::{
    block_output, content,
    menu_checkpoint::transfer::{
        Edit, Target,
        block::{
            ContentEntitySettlement, decode_participant, settle_content_entities_with_archive,
        },
    },
};

pub static TABLE: abi::MixedFluidTransferV6 = live_table(size_of::<abi::MixedFluidTransferV6>());

pub static RETAINED: abi::MixedFluidTransferV7 = abi::MixedFluidTransferV7 {
    base: live_table(size_of::<abi::MixedFluidTransferV7>()),
    quote_retained: quote::<true>,
    compare_retained: compare::<true>,
};

const fn live_table(size: usize) -> abi::MixedFluidTransferV6 {
    abi::MixedFluidTransferV6 {
        base: abi::MixedFluidTransferV5 {
            base: super::source_placement(size),
            place_machine_source: super::place_source::<true>,
        },
        quote_live: quote::<false>,
        compare_live: compare::<false>,
    }
}

const REFUSED: abi::LiveFluidQuote = abi::LiveFluidQuote {
    status: abi::LIVE_FLUID_REFUSED,
    provider_cells: 0,
    amount: 0,
};
const UNSUPPORTED: abi::LiveFluidQuote = abi::LiveFluidQuote {
    status: abi::LIVE_FLUID_UNSUPPORTED,
    ..REFUSED
};

struct Offer<'w, 'f> {
    world: &'w World,
    request: &'w abi::FluidProviderEdit,
    before: BlockCellSnapshot,
    owner: &'static str,
    purpose: Purpose<'f>,
    allow_archive: bool,
    used: bool,
    result: abi::LiveFluidQuote,
}

enum Purpose<'a> {
    Quote,
    Machine(Vec<ContentEntitySettlement>),
    Linked {
        owner_cells: usize,
        settle: &'a mut dyn FnMut(ProviderGroup) -> bool,
    },
}

pub struct ProviderGroup {
    pub owner: &'static str,
    pub cells: Vec<ContentEntitySettlement>,
    pub archive: Option<Edit>,
}

fn valid_request(edit: &abi::FluidProviderEdit) -> bool {
    if edit.face >= 6
        || edit.amount == 0
        || edit.incarnation == 0
        || edit.expected.ptr.is_null()
        || !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&edit.expected.len)
        || edit.fluid.ptr.is_null()
        || !(1..=1024).contains(&edit.fluid.len)
        || edit.components.len > abi::MAX_STACK_BYTES
        || (edit.components.len != 0 && edit.components.ptr.is_null())
    {
        return false;
    }
    // SAFETY: the ABI caller lends these checked, bounded input spans.
    let (fluid, components) = unsafe { (edit.fluid.str(), edit.components.bytes()) };
    fluid
        .split_once(':')
        .is_some_and(|(namespace, id)| !namespace.is_empty() && !id.is_empty())
        && (components.is_empty() || content::read_nbt(components).is_some())
}

fn table(owner: &str) -> Option<&'static LivePlanTable> {
    let raw = crate::services::lookup(&format!("{owner}:fluid_transfer_plan"), PLAN_VERSION);
    // SAFETY: the registered owner service has a process-lifetime readable size header.
    if raw.is_null() || unsafe { raw.cast::<usize>().read() } < size_of::<LivePlanTable>() {
        return None;
    }
    // SAFETY: the registered owner-scoped layout was checked above.
    unsafe { raw.cast::<LivePlanTable>().as_ref() }
}

fn retained_callback(owner: &str) -> Option<LiveFluidCallback> {
    let raw = crate::services::lookup(&format!("{owner}:fluid_retained_plan"), PLAN_VERSION);
    // SAFETY: the owner-published process-lifetime table has a readable size header.
    if raw.is_null() || unsafe { raw.cast::<usize>().read() } < size_of::<RetainedPlanTable>() {
        return None;
    }
    // SAFETY: the named service opted into this checked layout.
    Some(unsafe { (*raw.cast::<RetainedPlanTable>()).retained })
}

fn linked_callback(owner: &str) -> Option<LiveFluidCallback> {
    let raw = crate::services::lookup(&format!("{owner}:fluid_transfer_plan"), PLAN_VERSION);
    // SAFETY: a registered owner table has a readable process-lifetime size header.
    if raw.is_null() || unsafe { raw.cast::<usize>().read() } < size_of::<LinkedPlanTable>() {
        return None;
    }
    // SAFETY: the explicit linked suffix exists and has the registered fluid-plan layout.
    Some(unsafe { (*raw.cast::<LinkedPlanTable>()).linked })
}

pub unsafe extern "C" fn supports(raw: abi::WorldRef, at: abi::Pos, face: u8) -> bool {
    // SAFETY: The caller borrows this world for read-only capability discovery.
    let Some(world) = (unsafe { content::world(raw) }) else {
        return false;
    };
    face < 6
        && !world.level.cancel_token.is_cancelled()
        && world
            .get_block_state_id_if_loaded(&content::block_pos(at))
            .and_then(|state| content::block_owner(state.to_block()))
            .and_then(linked_callback)
            .is_some()
}

pub unsafe extern "C" fn quote_linked(
    raw: abi::WorldRef,
    edit: *const abi::FluidProviderEdit,
) -> abi::LiveFluidQuote {
    // SAFETY: both descriptors are borrowed until return.
    let (Some(world), Some(edit)) = (unsafe { content::world(raw) }, unsafe { edit.as_ref() })
    else {
        return REFUSED;
    };
    linked_proposal(raw, world, edit, Purpose::Quote)
}

pub fn settle_linked(
    raw: abi::WorldRef,
    world: &World,
    edit: &abi::FluidProviderEdit,
    owner_cells: usize,
    settle: impl FnOnce(ProviderGroup) -> bool,
) -> bool {
    let mut settle = Some(settle);
    linked_proposal(
        raw,
        world,
        edit,
        Purpose::Linked {
            owner_cells,
            settle: &mut |group| settle.take().is_some_and(|settle| settle(group)),
        },
    )
    .status
        == abi::LIVE_FLUID_ADMITTED
}

fn linked_proposal(
    raw: abi::WorldRef,
    world: &World,
    edit: &abi::FluidProviderEdit,
    purpose: Purpose<'_>,
) -> abi::LiveFluidQuote {
    if !valid_request(edit) || world.level.cancel_token.is_cancelled() {
        return REFUSED;
    }
    let Some(state) = world.get_block_state_id_if_loaded(&content::block_pos(edit.position)) else {
        return REFUSED;
    };
    if state.as_u32() != edit.state {
        return REFUSED;
    }
    let Some(owner) = content::block_owner(state.to_block()) else {
        return UNSUPPORTED;
    };
    let Some(callback) = linked_callback(owner) else {
        return UNSUPPORTED;
    };
    // The explicitly opted-in callback gets no tick identity or authority.
    invoke(raw, world, edit, owner, callback, purpose, true)
}

fn propose<const RETAINED: bool>(
    raw: abi::WorldRef,
    world: &World,
    edit: &abi::FluidProviderEdit,
    consumer: Option<&[abi::ContentEntityEdit]>,
) -> abi::LiveFluidQuote {
    if !valid_request(edit)
        || (RETAINED && !edit.insert)
        || !content::in_world_tick(raw)
        || world.level.cancel_token.is_cancelled()
    {
        return REFUSED;
    }
    let pos = content::block_pos(edit.position);
    let Some(state) = world.get_block_state_id_if_loaded(&pos) else {
        return REFUSED;
    };
    if state.as_u32() != edit.state {
        return REFUSED;
    }
    let block = state.to_block();
    let Some(owner) = content::block_owner(block) else {
        return UNSUPPORTED;
    };
    let callback = if RETAINED {
        retained_callback(owner)
    } else {
        table(owner).map(|ordinary| ordinary.live)
    };
    let Some(callback) = callback else {
        return UNSUPPORTED;
    };
    if !content::cross_mod_automation(raw, block.id) {
        return REFUSED;
    }
    let purpose = if let Some(consumer) = consumer {
        let Some(cells) = consumer
            .iter()
            .map(decode_participant)
            .collect::<Option<Vec<_>>>()
        else {
            return REFUSED;
        };
        if cells
            .iter()
            .any(|cell| !content::owns_block_in_tick(raw, cell.expected.state))
            || !cells.iter().any(changed)
        {
            return REFUSED;
        }
        Purpose::Machine(cells)
    } else {
        Purpose::Quote
    };
    invoke(raw, world, edit, owner, callback, purpose, !RETAINED)
}

fn invoke(
    raw: abi::WorldRef,
    world: &World,
    edit: &abi::FluidProviderEdit,
    owner: &'static str,
    callback: LiveFluidCallback,
    purpose: Purpose<'_>,
    allow_archive: bool,
) -> abi::LiveFluidQuote {
    let Some((state, identity, nbt)) =
        world.content_entity_snapshot(&content::block_pos(edit.position))
    else {
        return REFUSED;
    };
    // SAFETY: both admission paths validated the immutable expected span.
    let expected = block_output::optional_entity(edit.expected).flatten();
    if state.as_u32() != edit.state
        || identity != edit.incarnation
        || expected.as_ref() != Some(&nbt)
    {
        return REFUSED;
    }
    let simulate = matches!(purpose, Purpose::Quote);
    let mut offer = Offer {
        world,
        request: edit,
        before: BlockCellSnapshot {
            state,
            incarnation: identity,
            entity: Some(nbt),
        },
        owner,
        purpose,
        allow_archive,
        used: false,
        result: REFUSED,
    };
    // SAFETY: the registered provider borrows the request and one-shot offer only during this call.
    unsafe { callback(raw, edit, simulate, submit, (&raw mut offer).cast()) };
    offer.result
}

unsafe extern "C" fn quote<const RETAINED: bool>(
    raw: abi::WorldRef,
    edit: *const abi::FluidProviderEdit,
) -> abi::LiveFluidQuote {
    // SAFETY: the caller borrows both the world and the normalized edit synchronously.
    let (Some(world), Some(edit)) = (unsafe { content::world(raw) }, unsafe { edit.as_ref() })
    else {
        return REFUSED;
    };
    propose::<RETAINED>(raw, world, edit, None)
}

unsafe extern "C" fn compare<const RETAINED: bool>(
    raw: abi::WorldRef,
    edit: *const abi::FluidProviderEdit,
    cells: *const abi::ContentEntityEdit,
    count: usize,
) -> u8 {
    if cells.is_null() || !(1..abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count) {
        return abi::LIVE_FLUID_REFUSED;
    }
    // SAFETY: the caller owns the bounded participant span and borrows all handles to return.
    let (Some(world), Some(edit), cells) = (unsafe {
        (
            content::world(raw),
            edit.as_ref(),
            std::slice::from_raw_parts(cells, count),
        )
    }) else {
        return abi::LIVE_FLUID_REFUSED;
    };
    propose::<RETAINED>(raw, world, edit, Some(cells)).status
}

fn changed(cell: &ContentEntitySettlement) -> bool {
    cell.expected.entity.as_ref() != Some(&cell.replacement)
}

fn owned_archive(raw: &abi::OutputArchiveEdit, owner: &str) -> Option<Edit> {
    if !raw.expected_present || raw.expected.len == 0 || raw.replacement.len == 0 {
        return None;
    }
    let edit = block_output::archive_edit(raw)?;
    let Target::Archive(key) = &edit.target else {
        return None;
    };
    key.split_once(':')
        .is_some_and(|(namespace, _)| namespace == owner)
        .then_some(edit)
}

unsafe extern "C" fn submit(
    context: *mut c_void,
    accepted: u32,
    cells: *const abi::ContentEntityEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: propose supplies this unique, live Offer for this synchronous decision.
    let Some(offer) = (unsafe { context.cast::<Offer<'_, '_>>().as_mut() }) else {
        return false;
    };
    if std::mem::replace(&mut offer.used, true)
        || (!offer.allow_archive && !archive.is_null())
        || cells.is_null()
        || accepted == 0
        || accepted > offer.request.amount
        || !(1..abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || match &offer.purpose {
            Purpose::Quote => false,
            Purpose::Machine(payer) => {
                payer.len() + count > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
                    || accepted != offer.request.amount
            }
            Purpose::Linked { owner_cells, .. } => {
                owner_cells + count > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
                    || accepted != offer.request.amount
            }
        }
    {
        return false;
    }
    // SAFETY: the provider lends this bounded initialized slice and optional archive until return.
    let (descriptors, archive) =
        unsafe { (std::slice::from_raw_parts(cells, count), archive.as_ref()) };
    let Some(mut group) = descriptors
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if group.iter().enumerate().any(|(index, cell)| {
        content::block_owner(cell.expected.state.to_block()) != Some(offer.owner)
            || group[..index]
                .iter()
                .any(|seen| seen.position == cell.position)
    }) || !group.iter().any(|cell| {
        cell.position == content::block_pos(offer.request.position)
            && cell.expected.state == offer.before.state
            && cell.expected.incarnation == offer.before.incarnation
            && cell.expected.entity == offer.before.entity
    }) {
        return false;
    }
    let archive = match archive {
        Some(raw) => {
            let Some(edit) = owned_archive(raw, offer.owner) else {
                return false;
            };
            Some(edit)
        }
        None if group.iter().any(changed) => None,
        None => return false,
    };
    match &mut offer.purpose {
        Purpose::Quote => {}
        Purpose::Machine(payer) => {
            group.append(payer);
            if settle_content_entities_with_archive(offer.world, &group, archive).is_err() {
                return false;
            }
        }
        Purpose::Linked { settle, .. } => {
            if !settle(ProviderGroup {
                owner: offer.owner,
                cells: group,
                archive,
            }) {
                return false;
            }
        }
    }
    offer.result = abi::LiveFluidQuote {
        status: abi::LIVE_FLUID_ADMITTED,
        provider_cells: count as u8,
        amount: accepted,
    };
    true
}
