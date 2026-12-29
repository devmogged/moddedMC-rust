//! Live CMR smithing press. Create owns belt stacks and kinetic network;
//! the press proposes complete machine NBT and exact smithing results.
mod automation;
mod inventory_break;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, containers,
    content::{
        self, Block, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox, State, World,
    },
    crafting::SmithingRole,
    entities::{self, EntitiesExtension},
    interaction::{BlockUseResult, PlayerBlockAction, PlayerBlockPermission, UseBlock},
    item_input::{self, ItemInput},
    player_transactions::{self, BlockEntityEdit, SlotEdit, Transactions},
    services::{
        create_kinetics::{self, Drive, Kinetics},
        create_transport::{self, OfferV2, Proposal, ProposalV2, TransportV2},
    },
    stacks::{self, ItemStacks},
};

use crate::{
    FACES,
    smithing_press::{CYCLE, SmithingPress, SmithingSave},
};

pub(super) const ID: &str = "cmr:smithing_press";
type Tag = HashMap<String, Value>;
type PendingDrops = HashMap<usize, Vec<(Pos, Vec<u8>)>>;
static CONTENT: OnceLock<Content> = OnceLock::new();
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static TRANSPORT: OnceLock<TransportV2> = OnceLock::new();
static ITEM_IO: OnceLock<ItemInput> = OnceLock::new();
static MIXED: OnceLock<containers::MixedItemTransfer> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();
static STATES: OnceLock<[Option<u32>; 4]> = OnceLock::new();
static LOADED: Mutex<Option<HashMap<usize, HashMap<Pos, Loaded>>>> = Mutex::new(None);
static HAS_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static DROPS: Mutex<Option<PendingDrops>> = Mutex::new(None);
static HAS_DROPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CRAFTING: OnceLock<moddedmc_api::crafting::Crafting> = OnceLock::new();

#[derive(Clone, Copy)]
struct Loaded {
    face: usize,
    incarnation: u64,
    registered: bool,
    restore: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Template,
    Addition,
}

impl Slot {
    fn side(face: u8) -> Option<Self> {
        match face {
            0 | 1 => Some(Self::Template),
            2..=5 => Some(Self::Addition),
            _ => None,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Template => "Template",
            Self::Addition => "Addition",
        }
    }
}

pub(super) fn require(c: Content) -> Result<(), InterfaceUnavailable> {
    c.require_extension(content::WorldExtension::ContentEntityTransaction)?;
    c.require_extension(content::WorldExtension::Survival)?;
    c.require_replaced()?;
    moddedmc_api::block_output::require()?.require_non_player_break()?;
    let _ = CONTENT.set(c);
    let _ = KINETICS.set(create_kinetics::require()?);
    let _ = TRANSPORT.set(create_transport::require_v2()?);
    let _ = STACKS.set(stacks::require()?);
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::MayBuild)?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    entities.require_extension(EntitiesExtension::PlayerFlight)?;
    let transactions = player_transactions::require()?;
    transactions.require_equipment()?;
    let _ = TRANSACTIONS.set(transactions);
    let io = item_input::require()?;
    io.require_output()?;
    io.require_hopper_transfer()?;
    let _ = MIXED.set(containers::require_ticking_mixed_item_transfer()?);
    let _ = ITEM_IO.set(io);
    let _ = CRAFTING.set(moddedmc_api::crafting::require()?);
    Ok(())
}

fn selector(face: usize) -> String {
    format!("{ID}[facing={}]", FACES[face])
}

pub(super) fn state(face: usize) -> Option<u32> {
    CONTENT.get()?.state(&selector(face))
}

pub(super) fn face(state_id: u32) -> Option<usize> {
    STATES
        .get_or_init(|| std::array::from_fn(state))
        .iter()
        .position(|id| *id == Some(state_id))
}

pub(super) fn is_state(state_id: u32) -> bool {
    face(state_id).is_some()
}

fn drive(face: usize) -> Drive {
    if face.is_multiple_of(2) {
        Drive::consumer(2, 0b001100, 8.)
    } else {
        Drive::consumer(0, 0b110000, 8.)
    }
}

fn below(pos: Pos) -> Pos {
    Pos {
        y: pos.y - 1,
        ..pos
    }
}

fn basin_below(world: World<'_>, pos: Pos) -> bool {
    let mut states = [content::UNLOADED_STATE];
    world.read(&[below(pos)], &mut states)
        && CONTENT
            .get()
            .and_then(|c| c.block_item(states[0]))
            .as_deref()
            == Some("create:basin")
}

pub(super) fn permission(ctx: &PlayerBlockPermission<'_>) -> bool {
    ctx.action != PlayerBlockAction::Place
        || !is_state(ctx.state)
        || !basin_below(ctx.world, ctx.position)
}

pub(super) fn place(ctx: Placement<'_>) -> Option<u32> {
    let kinetics = KINETICS.get()?;
    let mut preferred: Option<usize> = None;
    for (i, (dx, dz, direction)) in [(0, -1, 2), (1, 0, 5), (0, 1, 3), (-1, 0, 4)]
        .into_iter()
        .enumerate()
    {
        let neighbor = Pos {
            x: ctx.position.x + dx,
            z: ctx.position.z + dz,
            ..ctx.position
        };
        if kinetics.shaft_faces(ctx.world, neighbor) & (1 << (direction ^ 1)) == 0 {
            continue;
        }
        if preferred.is_some_and(|p| p % 2 != i % 2) {
            preferred = None;
            break;
        }
        preferred = Some(i);
    }
    state(
        preferred
            .unwrap_or_else(|| (((ctx.yaw / 90.) + 0.5).floor() as i32).rem_euclid(4) as usize),
    )
}

pub(super) fn register(c: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let props = FACES.map(|f| format!("facing={f}"));
    let states: Vec<_> = props
        .iter()
        .enumerate()
        .map(|(i, properties)| State {
            properties,
            physical: "minecraft:stone",
            model: "cmr:block/smithing_press/block",
            rotating_model: "create:block/shaft",
            x: 0,
            y: i as i16 * 90,
            orientation: if i % 2 == 0 {
                [0.70710677, 0., 0., 0.70710677]
            } else {
                [0., 0., -0.70710677, 0.70710677]
            },
            shape: &[
                ShapeBox {
                    min: [0, 0, 0],
                    max: [4, 16, 16],
                },
                ShapeBox {
                    min: [12, 0, 0],
                    max: [16, 16, 16],
                },
                ShapeBox {
                    min: [4, 0, 0],
                    max: [12, 16, 4],
                },
                ShapeBox {
                    min: [4, 0, 12],
                    max: [12, 16, 16],
                },
            ],
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Smithing Press",
            entity: ID,
            item_model: "cmr:item/smithing_press",
            states: &states,
        },
        Some(crate::placed),
    )?;
    let transport = TRANSPORT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for i in 0..4 {
        if !transport.declare_state(&selector(i), process) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    let io = ITEM_IO.get().ok_or(RegistrationError::InvalidDefinition)?;
    automation::register(reg, *io)?;
    inventory_break::register(reg)
}

fn count(stack: &Tag) -> i32 {
    match stack.get("count") {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}

fn one(mut stack: Tag) -> Tag {
    stack.insert("count".into(), Value::Int(1));
    stack
}

fn item_id(stack: &Tag) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

/// The one-slot SmartInventory uses the Java ItemStackHandler NBT layout.
/// A malformed inventory must never become a fresh empty inventory.
fn slot(data: &Tag, which: Slot) -> Option<Option<Tag>> {
    let Some(value) = data.get(which.key()) else {
        return Some(None);
    };
    let Value::Compound(inv) = value else {
        return None;
    };
    if inv.get("Size").is_some_and(|size| size != &Value::Int(1)) {
        return None;
    }
    let Some(items) = inv.get("Items") else {
        return Some(None);
    };
    let Value::List(items) = items else {
        return None;
    };
    if items.is_empty() {
        return Some(None);
    }
    let [Value::Compound(item)] = items.as_slice() else {
        return None;
    };
    let mut item = item.clone();
    if item.remove("Slot") != Some(Value::Int(0)) || count(&item) <= 0 || item_id(&item).is_none() {
        return None;
    }
    Some(Some(item))
}

fn set_slot(data: &mut Tag, which: Slot, stack: Option<Tag>) -> Option<()> {
    let items = stack
        .into_iter()
        .map(|mut item| {
            item.insert("Slot".into(), Value::Int(0));
            Value::Compound(item)
        })
        .collect();
    // Preserve extension tags owned by data packs or other integrations.
    let field = data
        .entry(which.key().into())
        .or_insert_with(|| Value::Compound(Tag::new()));
    let Value::Compound(inv) = field else {
        return None;
    };
    inv.insert("Size".into(), Value::Int(1));
    inv.insert("Items".into(), Value::List(items));
    Some(())
}

fn debit(data: &mut Tag, which: Slot) -> Option<()> {
    let mut item = slot(data, which)??;
    let n = count(&item);
    item.insert("count".into(), Value::Int(n - 1));
    set_slot(data, which, (n > 1).then_some(item))
}

// Older hand-written saves can omit the empty patch. Compare the remaining
// fields exactly, including any nonempty component patch.
fn canonical(mut item: Tag) -> Tag {
    item.entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()));
    item
}

fn press(data: &Tag) -> SmithingPress {
    let flag = |key| matches!(data.get(key), Some(Value::Byte(n)) if *n != 0);
    SmithingPress::load(SmithingSave {
        running: flag("Running"),
        finished: flag("Finished"),
        ticks: match data.get("Ticks") {
            Some(Value::Int(n)) => *n,
            _ => 0,
        },
    })
}

fn save_press(data: &mut Tag, press: SmithingPress) {
    let saved = press.save();
    data.insert("Running".into(), Value::Byte(i8::from(saved.running)));
    data.insert("Finished".into(), Value::Byte(i8::from(saved.finished)));
    data.insert("Ticks".into(), Value::Int(saved.ticks));
}

fn result(
    data: &Tag,
    base: &[u8],
    query: impl FnOnce(&[u8], &[u8], &[u8]) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    let template = fastnbt::to_bytes(&slot(data, Slot::Template)??).ok()?;
    let addition = fastnbt::to_bytes(&slot(data, Slot::Addition)??).ok()?;
    let base = fastnbt::from_bytes::<Tag>(base).ok()?;
    if count(&base) <= 0 {
        return None;
    }
    let base = fastnbt::to_bytes(&one(base)).ok()?;
    let bytes = query(&template, &base, &addition)?;
    let output = fastnbt::from_bytes::<Tag>(&bytes).ok()?;
    (count(&output) > 0 && item_id(&output).is_some()).then_some(bytes)
}

fn propose(
    entity: &[u8],
    stack: &[u8],
    rpm: f32,
    held: bool,
    query: impl FnOnce(&[u8], &[u8], &[u8]) -> Option<Vec<u8>>,
) -> ProposalV2 {
    let pass = || ProposalV2::Standard(Proposal::Pass);
    let hold = || ProposalV2::Standard(Proposal::Hold { entity: None });
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(entity) else {
        return pass();
    };
    let mut machine = press(&data);
    if rpm == 0. {
        return pass();
    }
    if !held {
        if machine.running {
            return hold();
        }
        if result(&data, stack, query).is_none() {
            return pass();
        }
        machine.start();
        save_press(&mut data, machine);
        data.remove("CmrStrokeApplied");
        return match fastnbt::to_bytes(&data) {
            Ok(entity) => ProposalV2::Standard(Proposal::Hold {
                entity: Some(entity),
            }),
            Err(_) => pass(),
        };
    }
    if !machine.running {
        return pass();
    }
    if machine.ticks != CYCLE / 2 || data.contains_key("CmrStrokeApplied") {
        return hold();
    }
    let Some(output) = result(&data, stack, query) else {
        return pass();
    };
    if debit(&mut data, Slot::Template).is_none() || debit(&mut data, Slot::Addition).is_none() {
        return pass();
    }
    // Only one stroke per cycle even if Create visits multiple locked stacks.
    data.insert("CmrStrokeApplied".into(), Value::Byte(1));
    match fastnbt::to_bytes(&data) {
        Ok(entity) => ProposalV2::ConvertLocked {
            entity,
            consumed: 1,
            outputs: vec![output],
        },
        Err(_) => pass(),
    }
}

fn process(offer: OfferV2<'_>) -> ProposalV2 {
    propose(
        offer.base.entity,
        offer.base.stack,
        offer.base.rpm,
        offer.base.held,
        |template, base, addition| offer.smithing_result(template, base, addition),
    )
}

fn admit_snapshot(
    live_state: u32,
    face_of: impl Fn(u32) -> Option<usize>,
    snapshot: impl FnOnce() -> Option<EntitySnapshot>,
) -> Option<(EntitySnapshot, usize)> {
    face_of(live_state)?;
    let saved = snapshot()?;
    let facing = face_of(saved.state)?;
    Some((saved, facing))
}

fn owned_snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, usize)> {
    // A queued event or cached loaded position can refer to a replaced block.
    // Do not ask the host to materialize a known foreign block entity, and
    // independently qualify the state returned with the snapshot.
    let mut live = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut live) {
        return None;
    }
    admit_snapshot(live[0], face, || world.entity_snapshot(pos))
}

fn load(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Tag)> {
    let (old, _) = owned_snapshot(world, pos)?;
    let tag = fastnbt::from_bytes(&old.nbt).ok()?;
    Some((old, tag))
}

fn save(world: World<'_>, pos: Pos, old: &EntitySnapshot, data: &Tag) -> bool {
    fastnbt::to_bytes(data).is_ok_and(|nbt| world.compare_entity(pos, old, &nbt))
}

fn valid_role(world: World<'_>, which: Slot, stack: &[u8]) -> bool {
    // Released hand swaps query the active recipe manager. The sided
    // SmartInventory itself has no role predicate, so automation stays unrestricted.
    let role = match which {
        Slot::Template => SmithingRole::Template,
        Slot::Addition => SmithingRole::Addition,
    };
    CRAFTING
        .get()
        .is_some_and(|crafting| crafting.smithing_ingredient(world, role, stack))
}

pub(super) fn use_block(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return BlockUseResult::Pass;
    };
    let hand = if ctx.main_hand {
        let Some(selected) = player.player_selected_slot() else {
            return BlockUseResult::Fail;
        };
        selected
    } else {
        40 // PlayerInventory::OFF_HAND_SLOT
    };
    let Some(which) = Slot::side(ctx.face) else {
        return BlockUseResult::Pass;
    };
    let Some((old, mut data)) = load(ctx.world, ctx.position) else {
        return BlockUseResult::Pass;
    };
    let before = player.player_inventory_stack(hand).unwrap_or_default();
    let incoming = if !before.is_empty() {
        // Normal-use callbacks have only a dummy stack: never swap a live
        // nonempty hand from such a callback.
        if !ctx.with_item {
            return BlockUseResult::Pass;
        }
        let Ok(item) = fastnbt::from_bytes::<Tag>(&before) else {
            return BlockUseResult::Fail;
        };
        if item_id(&item) == Some("create:wrench") {
            return BlockUseResult::Pass;
        }
        if !valid_role(ctx.world, which, &before) {
            return BlockUseResult::Success;
        }
        Some(item)
    } else {
        None
    };
    let Some(previous) = slot(&data, which) else {
        return BlockUseResult::Fail;
    };
    if previous.is_none() && incoming.is_none() {
        return BlockUseResult::Success;
    }
    let returned = match previous {
        Some(item) => match fastnbt::to_bytes(&item) {
            Ok(bytes) => bytes,
            Err(_) => return BlockUseResult::Fail,
        },
        None => Vec::new(),
    };
    if set_slot(&mut data, which, incoming).is_none() {
        return BlockUseResult::Fail;
    }
    let Ok(replacement) = fastnbt::to_bytes(&data) else {
        return BlockUseResult::Fail;
    };
    if TRANSACTIONS.get().is_some_and(|tx| {
        tx.compare_equipped(
            ctx.world,
            player,
            &[SlotEdit {
                slot: hand,
                expected: &before,
                replacement: &returned,
            }],
            Some(BlockEntityEdit {
                position: ctx.position,
                expected: &old,
                replacement: &replacement,
            }),
        )
    }) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    if !is_state(event.previous)
        || is_state(event.state)
        || matches!(
            event.reason,
            content::UNLOADED | content::MOVED_STATE_CHANGED
        )
    {
        return;
    }
    let Some(data) = world
        .entity(event.position)
        .and_then(|b| fastnbt::from_bytes::<Tag>(&b).ok())
    else {
        return;
    };
    // Plain replacement (for example /setblock without destroy) has no
    // destruction callback. Journaled breaks have already removed the entity.
    let Some(items) = inventory_break::contents(&data).filter(|items| !items.is_empty()) else {
        return;
    };
    let mut drops = DROPS.lock().unwrap_or_else(PoisonError::into_inner);
    let pending = drops
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default();
    pending.extend(items.into_iter().map(|bytes| (event.position, bytes)));
    HAS_DROPS.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn flush_drops(world: World<'_>) {
    if !HAS_DROPS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(stacks) = STACKS.get() else {
        return;
    };
    let mut guard = DROPS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(map) = guard.as_mut() else {
        HAS_DROPS.store(false, std::sync::atomic::Ordering::Relaxed);
        return;
    };
    if let Some(pending) = map.get_mut(&world.id()) {
        pending.retain(|(pos, bytes)| {
            let center = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
            stacks.spawn(world, center, [0., 0.1, 0.], bytes).is_none()
        });
    }
    HAS_DROPS.store(
        map.values().any(|v| !v.is_empty()),
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    flush_drops(world);
    if events.is_empty() && !HAS_LOADED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(kinetics) = KINETICS.get() else {
        return;
    };
    let mut lock = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let all = lock.get_or_insert_with(HashMap::new);
    let loaded = all.entry(world.id()).or_default();
    for event in events {
        if event.reason == content::UNLOADED {
            if loaded.remove(&event.position).is_some() {
                kinetics.unload(world, event.position);
            }
            continue;
        }
        if !matches!(
            event.reason,
            content::LOADED | content::STATE_CHANGED | content::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        let pos = event.position;
        if !loaded.contains_key(&pos) && !is_state(event.state) {
            continue;
        }
        let current = owned_snapshot(world, pos).map(|(saved, face)| (saved.incarnation, face));
        if let Some((incarnation, face)) = current {
            if loaded
                .get(&pos)
                .is_some_and(|l| l.incarnation == incarnation && l.face == face)
            {
                continue;
            }
            if loaded.remove(&pos).is_some() {
                kinetics.remove(world, pos);
            }
            loaded.insert(
                pos,
                Loaded {
                    face,
                    incarnation,
                    registered: false,
                    restore: event.reason == content::LOADED,
                },
            );
        } else if loaded.remove(&pos).is_some() {
            kinetics.remove(world, pos);
        }
    }
    loaded.retain(|&pos, entry| {
        let Some((snapshot, mut data)) = load(world, pos) else {
            kinetics.remove(world, pos);
            return false;
        };
        if snapshot.incarnation != entry.incarnation || face(snapshot.state) != Some(entry.face) {
            kinetics.remove(world, pos);
            return false;
        }
        if !entry.registered {
            entry.registered = kinetics.register(world, pos, drive(entry.face), entry.restore);
            return true;
        }
        let rpm = kinetics.read(world, pos).map_or(0., |r| r.rpm);
        let mut machine = press(&data);
        if !machine.running {
            return true;
        }
        let old = machine;
        machine.tick(rpm);
        if old != machine {
            save_press(&mut data, machine);
            if !machine.running {
                data.remove("CmrStrokeApplied");
            }
            save(world, pos, &snapshot, &data);
        }
        true
    });
    HAS_LOADED.store(
        all.values().any(|l| !l.is_empty()),
        std::sync::atomic::Ordering::Relaxed,
    );
}

#[cfg(test)]
mod custody_tests {
    use super::*;

    fn fixture_face(state: u32) -> Option<usize> {
        match state {
            42 => Some(0),
            43 => Some(1),
            _ => None,
        }
    }

    #[test]
    fn foreign_and_unloaded_states_do_not_request_a_press_snapshot() {
        for live in [900, content::UNLOADED_STATE] {
            let result = admit_snapshot(live, fixture_face, || panic!("foreign snapshot request"));
            assert!(result.is_none());
        }
    }

    #[test]
    fn a_returned_foreign_snapshot_is_refused() {
        let foreign = EntitySnapshot {
            state: 900,
            incarnation: 7,
            nbt: vec![1, 2, 3],
        };
        assert!(admit_snapshot(42, fixture_face, || Some(foreign)).is_none());
        assert!(admit_snapshot(42, fixture_face, || None).is_none());
    }

    #[test]
    fn another_owned_facing_retains_the_exact_snapshot() {
        let owned = EntitySnapshot {
            state: 43,
            incarnation: 19,
            nbt: vec![1, 2, 3],
        };
        let (actual, facing) = admit_snapshot(42, fixture_face, || Some(owned.clone())).unwrap();
        assert_eq!(facing, 1);
        assert_eq!(actual.state, owned.state);
        assert_eq!(actual.incarnation, owned.incarnation);
        assert_eq!(actual.nbt, owned.nbt);
    }
}
