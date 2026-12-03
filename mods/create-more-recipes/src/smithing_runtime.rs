//! Live CMR smithing press. Create owns belt stacks and kinetic network;
//! the press proposes complete machine NBT and exact smithing results.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox, State, World,
    },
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

use crate::smithing_press::{CYCLE, SmithingPress, SmithingSave};

const ID: &str = "cmr:smithing_press";
const FACINGS: [&str; 4] = ["north", "east", "south", "west"];
type Tag = HashMap<String, Value>;
type PendingDrops = HashMap<usize, Vec<(Pos, Vec<u8>)>>;
static CONTENT: OnceLock<Content> = OnceLock::new();
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static TRANSPORT: OnceLock<TransportV2> = OnceLock::new();
static ITEM_IO: OnceLock<ItemInput> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();
static STATES: OnceLock<[Option<u32>; 4]> = OnceLock::new();
static LOADED: Mutex<Option<HashMap<usize, HashMap<Pos, Loaded>>>> = Mutex::new(None);
static DROPS: Mutex<Option<PendingDrops>> = Mutex::new(None);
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
    let _ = ITEM_IO.set(io);
    let _ = CRAFTING.set(moddedmc_api::crafting::require()?);
    Ok(())
}

fn selector(face: usize) -> String {
    format!("{ID}[facing={}]", FACINGS[face])
}

fn state(face: usize) -> Option<u32> {
    CONTENT.get()?.state(&selector(face))
}

fn face(state_id: u32) -> Option<usize> {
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
    let props = FACINGS.map(|f| format!("facing={f}"));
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
    io.register(reg, &[ID], insert)?;
    io.register_output(reg, ID, 1, extract)?;
    Ok(())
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

fn set_slot(data: &mut Tag, which: Slot, stack: Option<Tag>) {
    let items = stack
        .into_iter()
        .map(|mut item| {
            item.insert("Slot".into(), Value::Int(0));
            Value::Compound(item)
        })
        .collect();
    data.insert(
        which.key().into(),
        Value::Compound(HashMap::from([
            ("Size".into(), Value::Int(1)),
            ("Items".into(), Value::List(items)),
        ])),
    );
}

fn debit(data: &mut Tag, which: Slot) -> Option<()> {
    let mut item = slot(data, which)??;
    let n = count(&item);
    item.insert("count".into(), Value::Int(n - 1));
    set_slot(data, which, (n > 1).then_some(item));
    Some(())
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

fn load(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Tag)> {
    let old = world.entity_snapshot(pos)?;
    face(old.state)?;
    let tag = fastnbt::from_bytes(&old.nbt).ok()?;
    Some((old, tag))
}

fn save(world: World<'_>, pos: Pos, old: &EntitySnapshot, data: &Tag) -> bool {
    fastnbt::to_bytes(data).is_ok_and(|nbt| world.compare_entity(pos, old, &nbt))
}

fn insert(offer: item_input::Offer<'_>) -> u32 {
    let Some(which) = Slot::side(offer.face) else {
        return 0;
    };
    let Some((old, mut data)) = load(offer.world, offer.position) else {
        return 0;
    };
    if old.state != offer.state {
        return 0;
    }
    let Ok(incoming) = fastnbt::from_bytes::<Tag>(offer.stack) else {
        return 0;
    };
    if count(&incoming) <= 0 {
        return 0;
    }
    let Some(stacks) = STACKS.get() else {
        return 0;
    };
    let Some(info) = stacks.info(offer.stack) else {
        return 0;
    };
    let Some(existing) = slot(&data, which) else {
        return 0;
    };
    let next = match existing {
        None if info.max_count > 0 => one(incoming),
        Some(mut item)
            if one(item.clone()) == one(incoming) && count(&item) < info.max_count as i32 =>
        {
            let n = count(&item);
            item.insert("count".into(), Value::Int(n + 1));
            item
        }
        _ => return 0,
    };
    set_slot(&mut data, which, Some(next));
    u32::from(offer.simulate || save(offer.world, offer.position, &old, &data))
}

fn extract(take: item_input::Take<'_>) -> Option<Vec<u8>> {
    if take.slot != 0 {
        return None;
    }
    let which = Slot::side(take.face)?;
    let (old, mut data) = load(take.world, take.position)?;
    if old.state != take.state {
        return None;
    }
    let item = slot(&data, which)??;
    let bytes = fastnbt::to_bytes(&one(item)).ok()?;
    if let Some(expected) = take.expected {
        if fastnbt::from_bytes::<Tag>(expected).ok()? != fastnbt::from_bytes::<Tag>(&bytes).ok()? {
            return None;
        }
        debit(&mut data, which)?;
        if !save(take.world, take.position, &old, &data) {
            return None;
        }
    }
    Some(bytes)
}

fn valid_role(_world: World<'_>, which: Slot, item: &Tag) -> bool {
    // The host currently exports smithing assembly, but not ingredient-role
    // membership. Restrict manual input to known vanilla roles until that query exists.
    let Some(id) = item_id(item) else {
        return false;
    };
    match which {
        Slot::Template => id.starts_with("minecraft:") && id.ends_with("_smithing_template"),
        Slot::Addition => matches!(
            id,
            "minecraft:netherite_ingot"
                | "minecraft:iron_ingot"
                | "minecraft:copper_ingot"
                | "minecraft:gold_ingot"
                | "minecraft:lapis_lazuli"
                | "minecraft:emerald"
                | "minecraft:diamond"
                | "minecraft:redstone"
                | "minecraft:amethyst_shard"
                | "minecraft:quartz"
                | "minecraft:resin_brick"
        ),
    }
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
        if !valid_role(ctx.world, which, &item) {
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
    set_slot(&mut data, which, incoming);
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
    let mut drops = DROPS.lock().unwrap_or_else(PoisonError::into_inner);
    let pending = drops
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default();
    for which in [Slot::Template, Slot::Addition] {
        if let Some(Some(item)) = slot(&data, which)
            && let Ok(bytes) = fastnbt::to_bytes(&item)
        {
            pending.push((event.position, bytes));
        }
    }
}

fn flush_drops(world: World<'_>) {
    let Some(stacks) = STACKS.get() else {
        return;
    };
    let mut guard = DROPS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(pending) = guard.as_mut().and_then(|map| map.get_mut(&world.id())) else {
        return;
    };
    pending.retain(|(pos, bytes)| {
        let center = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
        stacks.spawn(world, center, [0., 0.1, 0.], bytes).is_none()
    });
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    flush_drops(world);
    let Some(kinetics) = KINETICS.get() else {
        return;
    };
    let mut lock = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let loaded = lock
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default();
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
        let current = world
            .entity_snapshot(pos)
            .and_then(|s| face(s.state).map(|f| (s.incarnation, f)));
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, count: i32) -> Tag {
        HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ])
    }

    #[test]
    fn actual_recipe_proposal_preserves_components_and_debits_exactly_once() {
        let mut data = Tag::new();
        let mut template = item("minecraft:netherite_upgrade_smithing_template", 2);
        template.insert(
            "components".into(),
            Value::Compound(HashMap::from([("custom".into(), Value::Int(5))])),
        );
        set_slot(&mut data, Slot::Template, Some(template.clone()));
        set_slot(
            &mut data,
            Slot::Addition,
            Some(item("minecraft:netherite_ingot", 1)),
        );
        let base = fastnbt::to_bytes(&item("minecraft:diamond_sword", 2)).unwrap();
        let output = fastnbt::to_bytes(&item("minecraft:netherite_sword", 1)).unwrap();
        let query = |t: &[u8], b: &[u8], _a: &[u8]| {
            assert_eq!(fastnbt::from_bytes::<Tag>(t).unwrap(), template);
            assert_eq!(count(&fastnbt::from_bytes::<Tag>(b).unwrap()), 1);
            Some(output.clone())
        };
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let ProposalV2::Standard(Proposal::Hold {
            entity: Some(started),
        }) = propose(&bytes, &base, 64., false, query)
        else {
            panic!("arrival must hold");
        };
        let mut data = fastnbt::from_bytes::<Tag>(&started).unwrap();
        assert_eq!(slot(&data, Slot::Template), Some(Some(template.clone())));
        let mut machine = press(&data);
        while machine.ticks < 120 {
            machine.tick(64.);
        }
        save_press(&mut data, machine);
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let ProposalV2::ConvertLocked {
            entity,
            consumed,
            outputs,
        } = propose(&bytes, &base, 64., true, query)
        else {
            panic!("stroke must convert");
        };
        assert_eq!(consumed, 1);
        assert_eq!(outputs, vec![output]);
        let next = fastnbt::from_bytes::<Tag>(&entity).unwrap();
        assert_eq!(slot(&next, Slot::Template), Some(Some(one(template))));
        assert_eq!(slot(&next, Slot::Addition), Some(None));
        assert!(matches!(
            propose(&entity, &base, 64., true, |_, _, _| panic!("second stroke")),
            ProposalV2::Standard(Proposal::Hold { entity: None })
        ));
    }

    #[test]
    fn wrong_recipe_or_zero_speed_never_debits_inventory() {
        let mut data = Tag::new();
        set_slot(&mut data, Slot::Template, Some(item("minecraft:paper", 2)));
        set_slot(
            &mut data,
            Slot::Addition,
            Some(item("minecraft:iron_ingot", 3)),
        );
        let mut machine = SmithingPress::default();
        machine.start();
        machine.ticks = 120;
        save_press(&mut data, machine);
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let base = fastnbt::to_bytes(&item("minecraft:diamond_sword", 1)).unwrap();
        assert!(matches!(
            propose(&bytes, &base, 64., true, |_, _, _| None),
            ProposalV2::Standard(Proposal::Pass)
        ));
        assert!(matches!(
            propose(&bytes, &base, 0., true, |_, _, _| panic!("stopped")),
            ProposalV2::Standard(Proposal::Pass)
        ));
        assert_eq!(
            slot(&data, Slot::Template).unwrap().map(|i| count(&i)),
            Some(2)
        );
        assert_eq!(
            slot(&data, Slot::Addition).unwrap().map(|i| count(&i)),
            Some(3)
        );
    }

    #[test]
    fn exact_side_roles_and_stress() {
        assert_eq!(Slot::side(0), Some(Slot::Template));
        assert_eq!(Slot::side(1), Some(Slot::Template));
        for side in 2..6 {
            assert_eq!(Slot::side(side), Some(Slot::Addition));
        }
        assert_eq!(Slot::side(6), None);
        assert_eq!(drive(0), Drive::consumer(2, 0b001100, 8.));
        assert_eq!(drive(1), Drive::consumer(0, 0b110000, 8.));
    }
}
