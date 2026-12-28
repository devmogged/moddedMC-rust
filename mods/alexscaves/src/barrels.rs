//! Native shared inventories for the abyssal barrels and the one-row Gingerbarrel.
pub(crate) mod ginger;

use std::collections::BTreeMap;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, Pos, container_loot,
    content::{Content, EntitySnapshot, NativeBlockDrop, World, WorldExtension},
    interaction::{BlockUseResult, UseBlock},
    inventory_menu::{self, Access, ManagedChange, ManagedSlots, Validity},
};
use serde::{Deserialize, Serialize};

use crate::release_layouts::{GINGERBARREL_SLOTS, METAL_BARREL_SLOTS};

type Nbt = BTreeMap<String, Value>;
const METAL_SLOTS: u8 = METAL_BARREL_SLOTS as u8;
const GINGER_SLOTS: u8 = GINGERBARREL_SLOTS as u8;
// The shared access array and route mask must fit both released logical banks.
const _: () =
    assert!(GINGERBARREL_SLOTS <= METAL_BARREL_SLOTS && METAL_BARREL_SLOTS < u64::BITS as usize);
const ACCESS: [Access; METAL_BARREL_SLOTS] = [Access {
    take: true,
    insert: true,
}; METAL_BARREL_SLOTS];

#[derive(Clone, Copy)]
struct Barrel {
    id: &'static str,
    title: &'static str,
    slots: u8,
}

fn barrel(state: u32) -> Option<Barrel> {
    let state = crate::CONTENT.get()?.describe_state(state)?;
    let (id, _) = state.split_once('[')?;
    let (id, title, slots) = match id {
        "alexscaves:metal_barrel" => ("alexscaves:metal_barrel", "Metal Barrel", METAL_SLOTS),
        "alexscaves:rusty_barrel" => ("alexscaves:rusty_barrel", "Rusty Barrel", METAL_SLOTS),
        "alexscaves:gingerbarrel" => ("alexscaves:gingerbarrel", "Gingerbarrel", GINGER_SLOTS),
        _ => return None,
    };
    Some(Barrel { id, title, slots })
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::ContentEntityTransaction)?;
    container_loot::require().map(|_| ())
}

#[derive(Deserialize, Serialize)]
struct View {
    barrel_at: [i32; 3],
    slots: u8,
}

impl View {
    fn at(&self) -> Pos {
        let [x, y, z] = self.barrel_at;
        Pos { x, y, z }
    }

    fn read(context: &[u8]) -> Option<Self> {
        let view: Self = fastnbt::from_bytes(context).ok()?;
        matches!(view.slots, GINGER_SLOTS | METAL_SLOTS).then_some(view)
    }

    fn snapshot(&self, world: World<'_>, incarnation: u64) -> Option<EntitySnapshot> {
        let snapshot = world.entity_snapshot(self.at())?;
        (snapshot.incarnation == incarnation && barrel(snapshot.state)?.slots == self.slots)
            .then_some(snapshot)
    }
}

struct Inventory {
    nbt: Nbt,
    slots: Vec<Option<Nbt>>,
}

impl Inventory {
    fn load(bytes: &[u8], count: u8) -> Option<Self> {
        let mut nbt: Nbt = fastnbt::from_bytes(bytes).ok()?;
        let mut slots = vec![None; usize::from(count)];
        if let Some(value) = nbt.remove("Items") {
            let Value::List(items) = value else {
                return None;
            };
            for item in items {
                let Value::Compound(mut item) = item else {
                    return None;
                };
                let Some(Value::Byte(slot)) = item.remove("Slot") else {
                    return None;
                };
                let at = slots.get_mut(usize::try_from(slot).ok()?)?;
                if at.is_some() {
                    return None;
                }
                *at = Some(crate::workstations::normalize_stack(
                    item.into_iter().collect(),
                ));
            }
        }
        Some(Self { nbt, slots })
    }

    fn bytes(&self) -> Option<Vec<u8>> {
        let mut nbt = self.nbt.clone();
        let items = self.slots.iter().zip(0i8..).filter_map(|(item, slot)| {
            let mut item = item.as_ref()?.clone();
            item.insert("Slot".into(), Value::Byte(slot));
            Some(Value::Compound(item.into_iter().collect()))
        });
        nbt.insert("Items".into(), Value::List(items.collect()));
        fastnbt::to_bytes(&nbt).ok()
    }

    fn menu(&self) -> Option<Vec<Option<Vec<u8>>>> {
        self.slots
            .iter()
            .map(|slot| slot.as_ref().map(fastnbt::to_bytes).transpose())
            .collect::<Result<_, _>>()
            .ok()
    }
}

fn read_slot(stack: Option<&[u8]>) -> Option<Option<Nbt>> {
    stack
        .map(|bytes| fastnbt::from_bytes(bytes).map(crate::workstations::normalize_stack))
        .transpose()
        .ok()
}

fn prepare(
    world: World<'_>,
    player: Option<&Player<'_>>,
    at: Pos,
    snapshot: &EntitySnapshot,
    barrel: Barrel,
) -> Option<Inventory> {
    let mut inventory = Inventory::load(&snapshot.nbt, barrel.slots)?;
    let Some(table) = inventory.nbt.get("LootTable") else {
        return Some(inventory);
    };
    let Value::String(table) = table else {
        return None;
    };
    // A decorated or already-filled barrel must not silently overwrite its items.
    if inventory.slots.iter().any(Option::is_some) {
        return None;
    }
    let seed = match inventory.nbt.get("LootTableSeed") {
        None => 0,
        Some(Value::Long(seed)) => *seed,
        _ => return None,
    };
    let loot = container_loot::require().ok()?;
    let size = inventory.slots.len();
    let rolled = if let Some(player) = player {
        loot.generate(world, player, table, seed, at, size)?
    } else {
        loot.generate_ambient(world, table, seed, at, size)?
    };
    inventory.slots = rolled
        .iter()
        .map(|stack| read_slot(stack.as_deref()))
        .collect::<Option<_>>()?;
    inventory.nbt.remove("LootTable");
    inventory.nbt.remove("LootTableSeed");
    if world.compare_entity(at, snapshot, &inventory.bytes()?) {
        return Some(inventory);
    }
    // A peer may have opened it first. Only ever use that persisted roll.
    let peer = world.entity_snapshot(at)?;
    if peer.incarnation != snapshot.incarnation || barrel.id != self::barrel(peer.state)?.id {
        return None;
    }
    let other = Inventory::load(&peer.nbt, barrel.slots)?;
    (!other.nbt.contains_key("LootTable")).then_some(other)
}

pub(crate) fn use_block(event: &UseBlock<'_>) -> Option<BlockUseResult> {
    let barrel = barrel(event.state)?;
    let opened = (|| {
        let player = event.player?.as_player()?;
        let snapshot = event.world.entity_snapshot(event.position)?;
        let inventory = prepare(
            event.world,
            Some(&player),
            event.position,
            &snapshot,
            barrel,
        )?;
        let menu = *crate::workstations::MENU.get()?;
        let Pos { x, y, z } = event.position;
        let context = fastnbt::to_bytes(&View {
            barrel_at: [x, y, z],
            slots: barrel.slots,
        })
        .ok()?;
        Some(inventory_menu::require_managed().ok()?.open(
            &player,
            menu,
            snapshot.incarnation,
            barrel.title,
            ManagedSlots {
                world: event.world,
                access: &ACCESS[..usize::from(barrel.slots)],
                controls: &[],
                context: &context,
            },
            || inventory.menu(),
        ))
    })();
    Some(if opened == Some(true) {
        BlockUseResult::Consume
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn is_view(context: &[u8]) -> bool {
    View::read(context).is_some()
}

pub(crate) fn valid(event: Validity<'_>) -> bool {
    let Some(view) = View::read(event.context) else {
        return false;
    };
    let at = event.player.position();
    let [x, y, z] = view.barrel_at.map(|coord| f64::from(coord) + 0.5);
    (at.x - x).powi(2) + (at.y - y).powi(2) + (at.z - z).powi(2) <= 64.0
        && view.snapshot(event.world, event.inventory).is_some()
}

pub(crate) fn accepts(context: &[u8], slot: u8) -> bool {
    View::read(context).is_some_and(|view| slot < view.slots)
}

pub(crate) fn route(context: &[u8]) -> u64 {
    View::read(context).map_or(0, |view| (1 << view.slots) - 1)
}

pub(crate) fn change(mut event: ManagedChange<'_>) {
    let applied = (|| {
        let view = View::read(event.context)?;
        let snapshot = view.snapshot(event.change.world, event.change.inventory)?;
        let mut inventory = Inventory::load(&snapshot.nbt, view.slots)?;
        if inventory.nbt.contains_key("LootTable") {
            return None;
        }
        let before = event
            .change
            .before_slots()?
            .map(read_slot)
            .collect::<Option<Vec<_>>>()?;
        if before != inventory.slots {
            return None;
        }
        let after = event
            .change
            .slots()
            .map(read_slot)
            .collect::<Option<Vec<_>>>()?;
        if after.len() != before.len() {
            return None;
        }
        inventory.slots = after;
        Some(event.commit_block_entity(view.at(), &snapshot, &inventory.bytes()?))
    })();
    let _ = applied;
}

pub(crate) fn drops(drop: &NativeBlockDrop<'_>) -> Option<Vec<Vec<u8>>> {
    let barrel = barrel(drop.state)?;
    let original: Nbt = fastnbt::from_bytes(drop.stack).ok()?;
    if !matches!(original.get("id"), Some(Value::String(id)) if id == barrel.id) {
        return None;
    }
    let inventory = Inventory::load(drop.block_entity?, barrel.slots)?;
    let mut stacks = vec![drop.stack.to_vec()];
    for stack in inventory.slots.into_iter().flatten() {
        stacks.push(fastnbt::to_bytes(&stack).ok()?);
    }
    (stacks.len() > 1).then_some(stacks)
}
