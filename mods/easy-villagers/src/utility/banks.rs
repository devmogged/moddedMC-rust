//! Managed views of the machine input and output banks.
use fastnbt::Value;
use moddedmc_api::inventory_menu::{
    Access, Action, Control, ManagedChange, ManagedSlots, Validity,
};

use super::{
    Bank, BlockUseResult, EntitySnapshot, Kind, Machine, Pos, RUNTIME, STATION_MENU, UseBlock,
    World, capsule, food_value, from_state, is_weakness, same_viewer_stack, stack_id,
};
use crate::{station, trading};

const SLOTS: usize = 18;
const INPUT: std::ops::Range<usize> = 0..4;
const OUTPUT: std::ops::Range<usize> = 9..13;
const PREVIOUS: u8 = 13;
const NEXT: u8 = 17;
const SCREEN_STATE: usize = 8;
const QUOTE: std::ops::Range<usize> = 14..17;

type Slots = [Option<Vec<u8>>; SLOTS];

#[derive(Clone, Copy)]
struct View {
    position: Pos,
    state: u32,
    incarnation: u64,
}

impl View {
    fn encode(self) -> [u8; 24] {
        let mut bytes = [0; 24];
        bytes[..4].copy_from_slice(&self.position.x.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.position.y.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.position.z.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.state.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.incarnation.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; 24] = bytes.try_into().ok()?;
        Some(Self {
            position: Pos {
                x: i32::from_le_bytes(bytes[..4].try_into().ok()?),
                y: i32::from_le_bytes(bytes[4..8].try_into().ok()?),
                z: i32::from_le_bytes(bytes[8..12].try_into().ok()?),
            },
            state: u32::from_le_bytes(bytes[12..16].try_into().ok()?),
            incarnation: u64::from_le_bytes(bytes[16..24].try_into().ok()?),
        })
    }

    fn snapshot(self, world: World<'_>) -> Option<EntitySnapshot> {
        world.entity_snapshot(self.position).filter(|snapshot| {
            snapshot.state == self.state && snapshot.incarnation == self.incarnation
        })
    }
}

pub(super) fn is_context(context: &[u8]) -> bool {
    context.len() == 24
}

#[derive(Clone, Copy)]
enum StationKind {
    AutoTrader,
    Utility(Kind),
}

impl StationKind {
    fn read(state: u32) -> Option<Self> {
        if RUNTIME.get()?.content.state(station::BLOCK) == Some(state) {
            return Some(Self::AutoTrader);
        }
        match from_state(state)? {
            Kind::Trader | Kind::InventoryViewer => None,
            other => Some(Self::Utility(other)),
        }
    }

    fn inputs(self) -> bool {
        !matches!(self, Self::Utility(Kind::Farmer | Kind::IronFarm))
    }

    fn access(self) -> [Access; SLOTS] {
        std::array::from_fn(|slot| Access {
            take: OUTPUT.contains(&slot) || self.inputs() && INPUT.contains(&slot),
            insert: self.inputs() && INPUT.contains(&slot),
        })
    }

    fn title(self) -> &'static str {
        match self {
            Self::AutoTrader if cfg!(feature = "original-screen-art") => {
                "moddedmc:screen/easy_villagers:auto_trader"
            }
            Self::AutoTrader => "Auto Trader",
            Self::Utility(kind) if cfg!(feature = "original-screen-art") => match kind {
                Kind::Breeder => "moddedmc:screen/easy_villagers:breeder",
                Kind::Converter => "moddedmc:screen/easy_villagers:converter",
                Kind::Incubator => "moddedmc:screen/easy_villagers:incubator",
                Kind::Farmer | Kind::IronFarm => "moddedmc:screen/easy_villagers:output",
                _ => kind.title(),
            },
            Self::Utility(kind) => kind.title(),
        }
    }

    fn accepts(self, stack: &[u8]) -> bool {
        let Some(id) = stack_id(stack) else {
            return false;
        };
        match self {
            Self::AutoTrader => trading::valid_commodity_stack(stack),
            Self::Utility(Kind::Breeder) => food_value(stack) > 0,
            Self::Utility(Kind::Incubator) => {
                id == capsule::ITEM
                    && capsule::decode_item(stack)
                        .is_ok_and(|villager| super::age(&villager).is_some_and(|age| age < 0))
            }
            Self::Utility(Kind::Converter) => {
                id == "minecraft:golden_apple"
                    || is_weakness(stack)
                    || id == capsule::ITEM && capsule::decode_item(stack).is_ok()
            }
            Self::Utility(_) => false,
        }
    }
}

enum Station {
    AutoTrader(station::Station),
    Utility(Machine),
}

impl Station {
    fn read(kind: StationKind, nbt: &[u8]) -> Option<Self> {
        match kind {
            StationKind::AutoTrader => Some(Self::AutoTrader(station::Station::read(nbt)?)),
            StationKind::Utility(kind) => Some(Self::Utility(Machine::read(kind, nbt)?)),
        }
    }

    fn slots(&self) -> Slots {
        let (input, output) = match self {
            Self::AutoTrader(station) => (&station.machine.input, &station.machine.output),
            Self::Utility(machine) => (&machine.input, &machine.output),
        };
        let mut slots = std::array::from_fn(|_| None);
        slots[INPUT].clone_from_slice(input);
        slots[OUTPUT].clone_from_slice(output);
        if let Self::AutoTrader(station) = self {
            if let Some((quote, exhausted)) =
                trading::automatic_preview(&station.machine.villager, station.machine.selected)
            {
                slots[QUOTE].clone_from_slice(&quote);
                if cfg!(feature = "original-screen-art") && exhausted {
                    slots[SCREEN_STATE] = screen_state("exhausted");
                }
            }
            slots[usize::from(PREVIOUS)] = button("Previous offer");
            slots[usize::from(NEXT)] = button("Next offer");
        }
        slots
    }

    fn save(self, pos: Pos, input: Bank, output: Bank) -> Option<Vec<u8>> {
        match self {
            Self::AutoTrader(mut station) => {
                station.machine.input = input;
                station.machine.output = output;
                let saved = station.write(pos)?;
                station::Station::read(&saved)?;
                Some(saved)
            }
            Self::Utility(mut machine) => {
                machine.input = input;
                machine.output = output;
                let saved = machine.write(pos)?;
                Machine::read(machine.kind, &saved)?;
                Some(saved)
            }
        }
    }
}

fn screen_state(flag: &str) -> Option<Vec<u8>> {
    let data = super::Compound::from([(
        "moddedmc:screen_state".into(),
        Value::Compound(super::Compound::from([(flag.into(), Value::Int(1))])),
    )]);
    fastnbt::to_bytes(&super::Compound::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(super::Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(data),
            )])),
        ),
    ]))
    .ok()
}

fn button(label: &str) -> Option<Vec<u8>> {
    let mut fields = super::Compound::from([
        ("id".into(), Value::String("minecraft:arrow".into())),
        ("count".into(), Value::Int(1)),
    ]);
    fields.insert(
        "components".into(),
        Value::Compound(super::Compound::from([(
            "minecraft:custom_name".into(),
            Value::String(label.into()),
        )])),
    );
    fastnbt::to_bytes(&fields).ok()
}

fn pack(pos: Pos) -> u64 {
    // Java block-position encoding uses signed 26/12/26-bit coordinates.
    (u64::from(pos.x as u32) & 0x3ff_ffff) << 38
        | (u64::from(pos.z as u32) & 0x3ff_ffff) << 12
        | (u64::from(pos.y as u32) & 0xfff)
}

fn inventory(incarnation: u64) -> Option<u64> {
    incarnation.checked_mul(4).map(|id| id | 2)
}

fn unpack(value: u64) -> Pos {
    Pos {
        x: ((value as i64) >> 38) as i32,
        y: ((value << 52) as i64 >> 52) as i32,
        z: ((value << 26) as i64 >> 38) as i32,
    }
}

pub(super) fn select_offer(event: Action<'_>) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let Some(state) = runtime.content.state(station::BLOCK) else {
        return;
    };
    // The exact loaded incarnation identifies which coordinate encodes this button.
    let Some((position, snapshot, forward)) = [(event.tag, true), (!event.tag, false)]
        .into_iter()
        .find_map(|(tag, forward)| {
            let position = unpack(tag);
            let snapshot = View {
                position,
                state,
                incarnation: event.inventory / 4,
            }
            .snapshot(event.world)?;
            reachable(&event.player, position).then_some((position, snapshot, forward))
        })
    else {
        return;
    };
    let Some(mut station) = station::Station::read(&snapshot.nbt) else {
        return;
    };
    if station.machine.select_offer(forward)
        && let Some(saved) = station.write(position)
        && event.world.compare_entity(position, &snapshot, &saved)
    {
        refresh(event.world, position, state, snapshot.incarnation);
    }
}

pub(super) fn open(ctx: &UseBlock<'_>, snapshot: &EntitySnapshot) -> Option<BlockUseResult> {
    let kind = StationKind::read(snapshot.state)?;
    let runtime = RUNTIME.get()?;
    let player = ctx.player?.as_player()?;
    let menu = *STATION_MENU.get()?;
    let view = View {
        position: ctx.position,
        state: snapshot.state,
        incarnation: snapshot.incarnation,
    };
    let inventory = inventory(view.incarnation)?;
    let slots = Station::read(kind, &snapshot.nbt)?.slots();
    let access = kind.access();
    // An existing projection may be stale after a hopper or station tick.
    if !runtime
        .menus
        .mutate(ctx.world, menu, inventory, &access, &slots, || {
            view.snapshot(ctx.world)
                .is_some_and(|current| current.nbt == snapshot.nbt)
        })
    {
        return Some(BlockUseResult::Fail);
    }
    let tag = pack(view.position);
    let controls = [
        Control {
            slot: PREVIOUS,
            tag: !tag,
        },
        Control { slot: NEXT, tag },
    ];
    let opened = runtime.menus.open(
        &player,
        menu,
        inventory,
        kind.title(),
        ManagedSlots {
            world: ctx.world,
            access: &access,
            controls: if matches!(kind, StationKind::AutoTrader) {
                &controls
            } else {
                &[]
            },
            context: &view.encode(),
        },
        || Some(Vec::from(slots)),
    );
    Some(if opened {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

pub(crate) fn refresh(world: World<'_>, position: Pos, state: u32, incarnation: u64) {
    let (Some(runtime), Some(&menu), Some(kind)) =
        (RUNTIME.get(), STATION_MENU.get(), StationKind::read(state))
    else {
        return;
    };
    let Some(inventory) = inventory(incarnation) else {
        return;
    };
    if !runtime.menus.is_open(world, menu, inventory) {
        return;
    }
    let view = View {
        position,
        state,
        incarnation,
    };
    let Some(snapshot) = view.snapshot(world) else {
        return;
    };
    let Some(station) = Station::read(kind, &snapshot.nbt) else {
        return;
    };
    let _ = runtime.menus.mutate(
        world,
        menu,
        inventory,
        &kind.access(),
        &station.slots(),
        || {
            view.snapshot(world)
                .is_some_and(|current| current.nbt == snapshot.nbt)
        },
    );
}

pub(super) fn valid(event: Validity<'_>) -> bool {
    let Some(view) = View::decode(event.context) else {
        return false;
    };
    inventory(view.incarnation) == Some(event.inventory)
        && reachable(&event.player, view.position)
        && view.snapshot(event.world).is_some()
}

fn reachable(player: &moddedmc_api::Player<'_>, position: Pos) -> bool {
    let eye = player.position();
    (eye.x - f64::from(position.x) - 0.5).powi(2)
        + (eye.y - f64::from(position.y) - 0.5).powi(2)
        + (eye.z - f64::from(position.z) - 0.5).powi(2)
        <= 64.0
}

pub(super) fn accepts(context: &[u8], slot: u8, bytes: &[u8]) -> bool {
    INPUT.contains(&usize::from(slot))
        && View::decode(context)
            .and_then(|view| StationKind::read(view.state))
            .is_some_and(|kind| kind.accepts(bytes))
}

pub(super) fn changed(mut event: ManagedChange<'_>) {
    let Some(view) = View::decode(event.context) else {
        return;
    };
    let world = event.change.world;
    let Some(snapshot) = view.snapshot(world) else {
        return;
    };
    let Some(kind) = StationKind::read(view.state) else {
        return;
    };
    let Some(station) = Station::read(kind, &snapshot.nbt) else {
        return;
    };
    let current = station.slots();
    let mut next: Slots = {
        let (Some(before), mut proposed) = (event.change.before_slots(), event.change.slots())
        else {
            return;
        };
        if inventory(view.incarnation) != Some(event.change.inventory)
            || event.change.overflow().len() != 0
            || before.len() != SLOTS
            || proposed.len() != SLOTS
            || !before
                .zip(&current)
                .all(|(a, b)| same_viewer_stack(a, b.as_deref()))
        {
            return;
        }
        std::array::from_fn(|_| proposed.next().flatten().map(<[u8]>::to_vec))
    };
    if !next.iter().enumerate().all(|(i, stack)| {
        INPUT.contains(&i)
            || OUTPUT.contains(&i)
            || same_viewer_stack(stack.as_deref(), current[i].as_deref())
    }) {
        return;
    }
    let input = std::array::from_fn(|i| next[INPUT.start + i].take());
    let output = std::array::from_fn(|i| next[OUTPUT.start + i].take());
    let Some(saved) = station.save(view.position, input, output) else {
        return;
    };
    let _ = event.commit_block_entity(view.position, &snapshot, &saved);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utility::make_stack;

    #[test]
    fn station_banks_keep_input_and_output_roles_separate() {
        let breeder = StationKind::Utility(Kind::Breeder);
        let farmer = StationKind::Utility(Kind::Farmer);
        let bread = make_stack("minecraft:bread", 1).unwrap();
        let stone = make_stack("minecraft:stone", 1).unwrap();
        assert!(breeder.accepts(&bread));
        assert!(!breeder.accepts(&stone));
        assert!(!farmer.accepts(&bread));
        assert!(breeder.access()[0].insert);
        assert!(!farmer.access()[0].take);
        assert!(farmer.access()[9].take);
        assert!(!breeder.access()[9].insert);
    }
}
