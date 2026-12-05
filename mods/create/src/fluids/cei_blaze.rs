//! Fabric CEI 2.5.4 enchanter and forger: bottom/unsided combined storage.
//! Ordinary insertion only; both segments permit extraction (CDP Fabric 1.11.9).
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{Content, EntitySnapshot, World},
};

use super::{
    flow_runtime::EndpointKind, network::FluidHandler, pipe_connection::FluidStack,
    tank::TankInventory,
};

const IDS: [&str; 3] = [
    "create_enchantment_industry:blaze_enchanter",
    "create_enchantment_industry:blaze_forger",
    "create_enchantment_industry:classic_blaze_enchanter",
];
const XP: &str = "create_enchantment_industry:experience";
const CAPACITY: u32 = 4000;
type Tag = HashMap<String, Value>;
static CLASSIC_STATES: OnceLock<HashSet<u32>> = OnceLock::new();

pub(super) fn states(content: Content) -> impl Iterator<Item = (u32, EndpointKind)> {
    let states: Vec<_> = IDS
        .into_iter()
        .flat_map(|block| {
            ["north", "east", "south", "west"]
                .into_iter()
                .flat_map(move |face| {
                    ["smouldering", "fading", "kindled", "seething"]
                        .into_iter()
                        .enumerate()
                        .filter_map(move |(heat, name)| {
                            content
                                .state(&format!("{block}[blaze={name},facing={face}]"))
                                .map(|id| (id, EndpointKind::CeiBlaze(heat as u8)))
                        })
                })
        })
        .collect();
    let classic: HashSet<_> = ["north", "east", "south", "west"]
        .into_iter()
        .flat_map(|face| {
            ["smouldering", "fading", "kindled", "seething"]
                .into_iter()
                .filter_map(move |heat| {
                    content.state(&format!(
                        "create_enchantment_industry:classic_blaze_enchanter[blaze={heat},facing={face}]"
                    ))
                })
        })
        .collect();
    let _ = CLASSIC_STATES.set(classic);
    states.into_iter()
}

pub(super) fn capacity(state: u32) -> u32 {
    if CLASSIC_STATES
        .get()
        .is_some_and(|states| states.contains(&state))
    {
        super::cei_classic_capacity::get()
    } else {
        CAPACITY
    }
}

fn read(data: &Tag, capacity: u32) -> Option<[TankInventory; 2]> {
    let mut tanks = [
        TankInventory::new(capacity, 1).ok()?,
        TankInventory::new(capacity, 1).ok()?,
    ];
    if let Some(value) = data.get("Tanks") {
        let Value::List(segments) = value else {
            return None;
        };
        if segments.len() != 2 {
            return None;
        }
        for (tank, segment) in tanks.iter_mut().zip(segments) {
            let Value::Compound(segment) = segment else {
                return None;
            };
            let content = segment.get("TankContent")?;
            let Value::Compound(fields) = content else {
                return None;
            };
            if let Some(Value::Compound(fluid)) = fields.get("Fluid")
                && !matches!(fluid.get("amount"), Some(Value::Int(n)) if (1..=capacity as i32).contains(n))
            {
                return None;
            }
            tank.read_content_nbt(content).ok()?;
            if tank.fluid().is_some_and(|f| f.id != XP) {
                return None;
            }
        }
    }
    Some(tanks)
}
fn store(data: &mut Tag, tanks: &[TankInventory; 2]) -> Option<()> {
    let Value::List(segments) = data.entry("Tanks".into()).or_insert_with(|| {
        Value::List(vec![
            Value::Compound(Tag::new()),
            Value::Compound(Tag::new()),
        ])
    }) else {
        return None;
    };
    if segments.len() != 2 {
        return None;
    }
    for (segment, tank) in segments.iter_mut().zip(tanks) {
        let Value::Compound(fields) = segment else {
            return None;
        };
        fields.insert("TankContent".into(), tank.content_nbt());
    }
    Some(())
}

fn creative_slot(data: &Tag, heat: u8) -> Option<usize> {
    if !matches!(data.get("isCreative"), Some(Value::Byte(1))) {
        return None;
    }
    match heat {
        2 => Some(0),
        3 if matches!(data.get("CreativeNormal"), Some(Value::Byte(1))) => Some(0),
        3 => Some(1),
        _ => None,
    }
}

fn describe(data: &Tag, capacity: u32) -> Option<TankInventory> {
    let tanks = read(data, capacity)?;
    Some(
        tanks
            .iter()
            .find(|tank| tank.amount() != 0)
            .unwrap_or(&tanks[0])
            .clone(),
    )
}
pub(super) fn load(world: World<'_>, pos: Pos) -> Option<TankInventory> {
    let entity = world.entity_snapshot(pos)?;
    let data = fastnbt::from_bytes(&entity.nbt).ok()?;
    describe(&data, capacity(entity.state))
}

/// An isolated transfer proposal backed by a guarded entity snapshot. A refund
/// recomputes the debit from the original two tanks instead of filling a
/// different tank (which would convert special fuel to ordinary fuel).
pub(super) struct Transfer {
    pos: Pos,
    old: EntitySnapshot,
    data: Tag,
    original: [TankInventory; 2],
    request: FluidStack,
    initial: u32,
    drain: bool,
    creative: Option<usize>,
}
impl Transfer {
    fn prepare(
        world: World<'_>,
        pos: Pos,
        heat: u8,
        request: &FluidStack,
        drain: bool,
    ) -> Option<(Self, TankInventory)> {
        let old = world.entity_snapshot(pos)?;
        if super::runtime::endpoint_kind(old.state) != Some(EndpointKind::CeiBlaze(heat)) {
            return None;
        }
        let data: Tag = fastnbt::from_bytes(&old.nbt).ok()?;
        let capacity = capacity(old.state);
        let original = read(&data, capacity)?;
        let creative = creative_slot(&data, heat);
        if request.id != XP && creative.is_none() {
            return None;
        }
        let mut proxy = if drain {
            let available = if creative.is_some() {
                i32::MAX as u32
            } else {
                original
                    .iter()
                    .filter(|tank| {
                        tank.fluid()
                            .is_some_and(|f| f.same_fluid_same_components(request))
                    })
                    .map(TankInventory::amount)
                    .sum()
            };
            let mut proxy = TankInventory::new(
                if creative.is_some() {
                    i32::MAX as u32
                } else {
                    capacity.saturating_mul(2).min(i32::MAX as u32)
                },
                1,
            )
            .ok()?;
            let mut stack = request.clone();
            stack.amount = available;
            if proxy.fill(&stack, false) == 0 {
                return None;
            }
            proxy
        } else if creative.is_some() {
            TankInventory::new(i32::MAX as u32, 1).ok()?
        } else {
            original[0].clone()
        };
        // Non-matching fluid cannot enter the ordinary tank.
        if !drain && creative.is_none() && proxy.fill(request, true) == 0 {
            return None;
        }
        let initial = proxy.amount();
        Some((
            Self {
                pos,
                old,
                data,
                original,
                request: request.clone(),
                initial,
                drain,
                creative,
            },
            proxy,
        ))
    }
    pub(super) fn source(
        world: World<'_>,
        pos: Pos,
        heat: u8,
        request: &FluidStack,
    ) -> Option<(Self, TankInventory)> {
        Self::prepare(world, pos, heat, request, true)
    }
    pub(super) fn target(
        world: World<'_>,
        pos: Pos,
        heat: u8,
        request: &FluidStack,
    ) -> Option<(Self, TankInventory)> {
        Self::prepare(world, pos, heat, request, false)
    }
    pub(super) fn save(&mut self, world: World<'_>, tank: &TankInventory) -> bool {
        let moved = if self.drain {
            self.initial.checked_sub(tank.amount())
        } else {
            tank.amount().checked_sub(self.initial)
        };
        let Some(moved) = moved else {
            return false;
        };
        let mut tanks = self.original.clone();
        let mut request = self.request.clone();
        request.amount = moved;
        if exchange_tanks(&mut tanks, &request, self.drain, self.creative) != moved {
            return false;
        }
        let mut data = self.data.clone();
        if store(&mut data, &tanks).is_none() {
            return false;
        }
        let Ok(bytes) = fastnbt::to_bytes(&data) else {
            return false;
        };
        if !world.compare_entity(self.pos, &self.old, &bytes) {
            return false;
        }
        self.old.nbt = bytes;
        self.data = data;
        true
    }
    pub(super) fn cached(&self) -> Option<TankInventory> {
        describe(&self.data, capacity(self.old.state))
    }
}

fn exchange_tanks(
    tanks: &mut [TankInventory; 2],
    request: &FluidStack,
    drain: bool,
    creative: Option<usize>,
) -> u32 {
    if request.amount == 0 {
        return 0;
    }
    let mut moved = 0;
    for (index, tank) in tanks.iter_mut().enumerate() {
        let mut remainder = request.clone();
        remainder.amount -= moved;
        if remainder.amount == 0 {
            break;
        }
        if creative == Some(index) {
            return request.amount;
        }
        if drain {
            moved += tank.drain(&remainder, false).map_or(0, |f| f.amount);
        } else if index == 0 && request.id == XP {
            moved += tank.fill(&remainder, false);
        }
    }
    moved
}

pub(super) fn exchange(
    data: &mut Tag,
    heat: u8,
    request: &FluidStack,
    drain: bool,
    capacity: u32,
) -> u32 {
    let Some(mut tanks) = read(data, capacity) else {
        return 0;
    };
    let moved = exchange_tanks(&mut tanks, request, drain, creative_slot(data, heat));
    if moved > 0 && store(data, &tanks).is_none() {
        return 0;
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;
    fn xp(amount: u32) -> FluidStack {
        FluidStack {
            id: XP.into(),
            amount,
            components: None,
        }
    }
    #[test]
    fn combined_tank_insert_and_extract_order() {
        let mut data = Tag::new();
        let mut tanks = read(&data, CAPACITY).unwrap();
        tanks[0].fill(&xp(3900), false);
        tanks[1].fill(&xp(250), false);
        store(&mut data, &tanks).unwrap();
        assert_eq!(exchange(&mut data, 3, &xp(200), false, CAPACITY), 100);
        assert_eq!(
            read(&data, CAPACITY).unwrap().map(|tank| tank.amount()),
            [4000, 250]
        );
        assert_eq!(exchange(&mut data, 3, &xp(4100), true, CAPACITY), 4100);
        assert_eq!(
            read(&data, CAPACITY).unwrap().map(|tank| tank.amount()),
            [0, 150]
        );
        assert_eq!(
            exchange(
                &mut data,
                3,
                &FluidStack {
                    id: "minecraft:water".into(),
                    amount: 10,
                    components: None
                },
                false,
                CAPACITY
            ),
            0
        );
        assert_eq!(exchange(&mut data, 3, &xp(200), true, CAPACITY), 150);
        assert_eq!(
            read(&data, CAPACITY).unwrap().map(|tank| tank.amount()),
            [0, 0]
        );
    }

    #[test]
    fn nondefault_capacity_applies_to_both_classic_tanks() {
        let mut data = Tag::new();
        let mut tanks = read(&data, 6000).unwrap();
        tanks[0].fill(&xp(5900), false);
        tanks[1].fill(&xp(500), false);
        store(&mut data, &tanks).unwrap();
        assert_eq!(exchange(&mut data, 0, &xp(200), false, 6000), 100);
        assert_eq!(
            read(&data, 6000).unwrap().map(|tank| tank.amount()),
            [6000, 500]
        );
        assert!(read(&data, 4000).is_none());
    }
    #[test]
    fn creative_special_supplies_after_finite_ordinary_is_consumed() {
        let mut data = Tag::from([("isCreative".into(), Value::Byte(1))]);
        let mut tanks = read(&data, CAPACITY).unwrap();
        tanks[0].fill(&xp(100), false);
        tanks[1].fill(&xp(4000), false);
        store(&mut data, &tanks).unwrap();
        assert_eq!(exchange(&mut data, 3, &xp(9000), true, CAPACITY), 9000);
        assert_eq!(
            read(&data, CAPACITY).unwrap().map(|tank| tank.amount()),
            [0, 4000]
        );
    }

    #[test]
    fn live_creative_transition_preserves_normal_handler() {
        let mut data = Tag::from([
            ("isCreative".into(), Value::Byte(1)),
            ("CreativeNormal".into(), Value::Byte(1)),
        ]);
        let mut tanks = read(&data, CAPACITY).unwrap();
        tanks[0].fill(&xp(4000), false);
        tanks[1].fill(&xp(4000), false);
        store(&mut data, &tanks).unwrap();
        assert_eq!(exchange(&mut data, 3, &xp(9000), true, CAPACITY), 9000);
        assert_eq!(
            read(&data, CAPACITY).unwrap().map(|tank| tank.amount()),
            [4000, 4000]
        );
        data.remove("CreativeNormal");
        assert_eq!(exchange(&mut data, 3, &xp(9000), true, CAPACITY), 9000);
        assert_eq!(
            read(&data, CAPACITY).unwrap().map(|tank| tank.amount()),
            [0, 4000]
        );
    }
}
