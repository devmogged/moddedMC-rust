//! Refined Storage's stored-cell identity for blocks too large to carry inline.
use super::{Compound, PORTABLE, STORAGE_BLOCK_KEY, Tier, block_drop_stack, decode_block};
use crate::{RUNTIME, Runtime, Stack};
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{MAX_SAVED_DATA_BYTES, UNLOADED_STATE},
    block_output::{self, BlockOutputs, BreakDecision, PlayerBreak},
    content::{EntitySnapshot, World},
    entities::Entity,
    interaction::{UseOnBlock, UseResult},
    player_transactions::{self, ArchivePlacementTransfers, ArchiveTransfers, SlotEdit},
    saved_data,
};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

const TICKET: &str = "refinedstorage:storage_block_archive";
const MAX_PENDING: usize = 32;
const PLACE_TTL: u64 = 4;

struct Host {
    key: saved_data::Key,
    outputs: BlockOutputs,
    transfers: ArchiveTransfers,
    placement: ArchivePlacementTransfers,
}

static HOST: OnceLock<Host> = OnceLock::new();

#[derive(Default)]
struct Archive {
    last: i64,
    cells: Compound,
}

struct Place {
    player_id: i32,
    dimension: String,
    at: Pos,
    previous: u32,
    item: Stack,
    ticket: i64,
    tick: u64,
}

static PENDING: Mutex<Vec<Place>> = Mutex::new(Vec::new());
static HAS_PENDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let (Ok(saved), Ok(outputs), Ok(transfers), Ok(placement)) = (
        saved_data::require(),
        block_output::require(),
        player_transactions::require_archive_transfers(),
        player_transactions::require_archive_placement_transfers(),
    ) else {
        // An older Host can still move ordinary, inline Storage Blocks.
        return Ok(());
    };
    let key = saved.register(reg, "oversized_storage_blocks")?;
    outputs.on_player_break(reg, break_block)?;
    HOST.set(Host {
        key,
        outputs,
        transfers,
        placement,
    })
    .map_err(|_| RegistrationError::DuplicateId)
}

fn read(host: &Host, world: World<'_>) -> Option<(Option<Vec<u8>>, Archive)> {
    let before = host.transfers.read(world, host.key)?;
    let archive = match &before {
        Some(bytes) => {
            let mut data: Compound = fastnbt::from_bytes(bytes).ok()?;
            let (Value::Long(last), Value::Compound(cells)) =
                (data.remove("last")?, data.remove("cells")?)
            else {
                return None;
            };
            Archive { last, cells }
        }
        None => Archive::default(),
    };
    Some((before, archive))
}

fn encode(archive: Archive) -> Option<Vec<u8>> {
    let bytes = fastnbt::to_bytes(&Compound::from([
        ("last".into(), Value::Long(archive.last)),
        ("cells".into(), Value::Compound(archive.cells)),
    ]))
    .ok()?;
    (bytes.len() <= MAX_SAVED_DATA_BYTES).then_some(bytes)
}

fn cell_record(saved: &EntitySnapshot, block: &str, tier: Tier) -> Option<Compound> {
    let fields: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
    if !matches!(fields.get("id"), Some(Value::String(id)) if id == block) {
        return None;
    }
    decode_block(&fields, tier)?;
    match fields.get(STORAGE_BLOCK_KEY)? {
        Value::Compound(record) => Some(record.clone()),
        _ => None,
    }
}

pub(super) fn can_carry(saved: &EntitySnapshot, block: &str, tier: Tier) -> bool {
    HOST.get().is_some() && cell_record(saved, block, tier).is_some()
}

fn break_block(event: PlayerBreak<'_>) -> BreakDecision {
    let (Some(host), Some(api)) = (HOST.get(), RUNTIME.get().copied()) else {
        return BreakDecision::Pass;
    };
    let Some((block, _)) = crate::blocks::kind(api.content, event.state) else {
        return BreakDecision::Pass;
    };
    let Some(tier) = Tier::from_block(block.id) else {
        return BreakDecision::Pass;
    };
    let Some(saved) = event
        .world
        .entity_snapshot(event.position)
        .filter(|saved| saved.state == event.state)
    else {
        return BreakDecision::Denied;
    };
    let Some(item) = Stack::of(block.id) else {
        return BreakDecision::Denied;
    };
    if block_drop_stack(api, block.id, &item.raw, &saved.nbt).is_some() {
        return BreakDecision::Pass;
    }
    if !event.allowed || !event.drop_block || api.mobs.game_mode(event.player) != Some(0) {
        return BreakDecision::Denied;
    }
    carry(host, api, event, block.id, tier, &saved, &item).unwrap_or(BreakDecision::Denied)
}

fn carry(
    host: &Host,
    api: Runtime,
    event: PlayerBreak<'_>,
    block: &str,
    tier: Tier,
    saved: &EntitySnapshot,
    plain: &Stack,
) -> Option<BreakDecision> {
    let record = cell_record(saved, block, tier)?;
    let (before, mut archive) = read(host, event.world)?;
    let next = archive.last.checked_add(1).filter(|id| *id > 0)?;
    if archive
        .cells
        .insert(next.to_string(), Value::Compound(record))
        .is_some()
    {
        return None;
    }
    archive.last = next;
    let replacement = encode(archive)?;
    let drop = with_ticket(plain, next)?;
    let cell = block_output::CellEdit {
        position: event.position,
        state: saved.state,
        incarnation: saved.incarnation,
        expected: Some(&saved.nbt),
        replacement_state: api.content.state("minecraft:air")?,
        replacement: None,
    };
    host.outputs
        .break_drops_archive(
            event.world,
            cell,
            &[&drop],
            block_output::ArchiveEdit {
                key: host.key,
                expected: before.as_deref(),
                replacement: &replacement,
            },
        )
        .then_some(BreakDecision::Committed)
}

fn ticket(fields: &Compound) -> Option<Option<i64>> {
    let Value::Compound(components) = fields.get("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
        return None;
    };
    match custom.get(TICKET)? {
        Value::Long(id) if *id > 0 && !custom.contains_key(PORTABLE) => Some(Some(*id)),
        _ => Some(None),
    }
}

fn with_ticket(item: &Stack, id: i64) -> Option<Vec<u8>> {
    let mut fields = item.key.clone();
    fields.insert("count".into(), Value::Int(1));
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    custom.insert(TICKET.into(), Value::Long(id));
    fastnbt::to_bytes(&fields).ok()
}

pub(super) fn upgrade_ticket(fields: &Compound, target: &Stack) -> Option<Option<Vec<u8>>> {
    let marker = ticket(fields)?;
    Some(
        marker
            .filter(|_| fields.get("count") == Some(&Value::Int(1)))
            .and_then(|id| with_ticket(target, id)),
    )
}

fn replaceable(world: World<'_>, at: Pos) -> bool {
    world
        .block_movement_properties(at)
        .is_some_and(|p| p.replaceable && !p.has_block_entity)
}

pub(crate) fn use_on(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if Tier::from_block(ctx.item).is_none() {
        return UseResult::Pass;
    }
    let Some(item) = ctx.stack.read().and_then(|raw| Stack::parse(&raw)) else {
        return UseResult::Pass;
    };
    let Some(marker) = ticket(&item.key) else {
        return UseResult::Pass;
    };
    let request = || {
        HOST.get()?;
        let actor = ctx.player?;
        let player = actor.as_player()?;
        let dimension = ctx.world.dimension_id()?;
        let at = if replaceable(ctx.world, ctx.position) {
            ctx.position
        } else {
            crate::network::neighbor(ctx.position, ctx.face)?
        };
        if ctx.creative
            || item.count != 1
            || !replaceable(ctx.world, at)
            || !crate::within_reach(&player, dimension, at)
        {
            return None;
        }
        let mut state = [UNLOADED_STATE];
        if !ctx.world.read(&[at], &mut state) || state[0] == UNLOADED_STATE {
            return None;
        }
        Some(Place {
            player_id: actor.id(),
            dimension: dimension.into(),
            at,
            previous: state[0],
            item,
            ticket: marker?,
            tick: moddedmc_api::tick_count(),
        })
    };
    let Some(request) = request() else {
        return UseResult::Fail;
    };
    let Ok(mut pending) = PENDING.try_lock() else {
        return UseResult::Fail;
    };
    if pending.len() == MAX_PENDING || pending.iter().any(|p| p.player_id == request.player_id) {
        return UseResult::Fail;
    }
    pending.push(request);
    HAS_PENDING.store(true, Ordering::Release);
    // Ordinary Item.useOn can borrow the hand. The serial tick can instead
    // commit the live held slot, restored cell and archive debit together.
    UseResult::Consume
}

pub(crate) fn tick(api: Runtime, world: World<'_>, now: u64) {
    if !HAS_PENDING.load(Ordering::Acquire) {
        return;
    }
    let (Some(host), Some(dimension)) = (HOST.get(), world.dimension_id()) else {
        return;
    };
    let requests = {
        let Ok(mut pending) = PENDING.try_lock() else {
            return;
        };
        pending.retain(|p| now.saturating_sub(p.tick) <= PLACE_TTL);
        let requests: Vec<_> = pending
            .extract_if(.., |p| p.dimension == dimension)
            .collect();
        HAS_PENDING.store(!pending.is_empty(), Ordering::Release);
        requests
    };
    for request in requests {
        let _ = api.entities.with_entity(world, request.player_id, |actor| {
            restore(host, api, world, actor, &request)
        });
    }
}

fn restore(
    host: &Host,
    api: Runtime,
    world: World<'_>,
    actor: Entity<'_>,
    request: &Place,
) -> Option<()> {
    let player = actor.as_player()?;
    if api.mobs.game_mode(actor)? != 0
        || !crate::within_reach(&player, &request.dimension, request.at)
        || !replaceable(world, request.at)
    {
        return None;
    }
    let mut state = [UNLOADED_STATE];
    if !world.read(&[request.at], &mut state) || state[0] != request.previous {
        return None;
    }
    let inventory = host.transfers.snapshot(actor)?;
    let mut matching = [usize::from(inventory.selected), 40]
        .into_iter()
        .filter_map(|slot| {
            let raw = inventory.slots.get(slot)?;
            let candidate = Stack::parse(raw)?;
            (candidate.count == 1 && candidate.same_item(&request.item)).then_some((slot, raw))
        });
    let (slot, hand) = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    let (before, mut archive) = read(host, world)?;
    let Value::Compound(mut record) = archive.cells.remove(&request.ticket.to_string())? else {
        return None;
    };
    let disk = super::Disk::decode(&record)?;
    let tier = Tier::from_block(&request.item.id)?;
    if tier.fluid() != disk.tier.fluid() || tier.capacity() < disk.tier.capacity() {
        return None;
    }
    // Crafting an upgrade changes the physical item, not the archived contents.
    // Apply its paid tier exactly once, when restoring that item to a cell.
    record.insert("tier".into(), Value::String(tier.name().into()));
    let saved = fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(request.item.id.clone())),
        (STORAGE_BLOCK_KEY.into(), Value::Compound(record)),
        ("x".into(), Value::Int(request.at.x)),
        ("y".into(), Value::Int(request.at.y)),
        ("z".into(), Value::Int(request.at.z)),
    ]))
    .ok()?;
    let replacement = encode(archive)?;
    host.placement
        .place(
            world,
            actor,
            player_transactions::ArchiveEdit {
                key: host.key,
                expected: before.as_deref(),
                replacement: &replacement,
                slots: &[SlotEdit {
                    slot: u32::try_from(slot).ok()?,
                    expected: hand,
                    replacement: &[],
                }],
                selected: (slot != 40).then_some(inventory.selected),
                selected_after: None,
                cursor: None,
                item: None,
            },
            player_transactions::CellEdit {
                position: request.at,
                state: request.previous,
                incarnation: 0,
                expected: None,
                replacement_state: api.content.state(&request.item.id)?,
                replacement: Some(&saved),
            },
        )
        .then_some(())
}
