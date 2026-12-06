//! Basin SmartFluidTankBehaviour, two input tanks and two output tanks.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{Pos, content::World, interaction::UseBlock};

use super::{
    item_drain::emptying, network::FluidHandler, pipe_connection::FluidStack, smart_tank,
    spout::filled_container, tank::TankInventory,
};
use crate::processing_recipes::item_id;

const CAPACITY: u32 = 1_000;
const OUTPUT: usize = 0;
const INPUT: usize = 1;
const TANK_KEYS: [&str; 2] = ["OutputTanks", "InputTanks"];

pub struct BasinTanks([[TankInventory; 2]; 2]);

impl BasinTanks {
    /// Render input segments first, then output, as in BasinRenderer.
    pub(crate) fn rendered_fluids(&self) -> impl Iterator<Item = &FluidStack> {
        [INPUT, OUTPUT]
            .into_iter()
            .flat_map(|group| self.0[group].iter().filter_map(TankInventory::fluid))
    }

    pub fn load(data: &HashMap<String, Value>) -> Option<Self> {
        let empty = TankInventory::new(CAPACITY, 1).ok()?;
        let mut tanks = std::array::from_fn(|_| std::array::from_fn(|_| empty.clone()));
        for (group, key) in tanks.iter_mut().zip(TANK_KEYS) {
            let Some(Value::List(saved)) = data.get(key) else {
                continue;
            };
            for (tank, tag) in group.iter_mut().zip(saved) {
                let Value::Compound(tag) = tag else {
                    return None;
                };
                if let Some(content) = tag.get("TankContent") {
                    tank.read_content_nbt(content).ok()?;
                }
            }
        }
        Some(Self(tanks))
    }

    pub fn store(&self, data: &mut HashMap<String, Value>) {
        for (group, key) in self.0.iter().zip(TANK_KEYS) {
            let mut saved = match data.remove(key) {
                Some(Value::List(list)) => list,
                _ => Vec::new(),
            };
            saved.resize_with(group.len(), || Value::Compound(HashMap::new()));
            for (tank, entry) in group.iter().zip(&mut saved) {
                if let Value::Compound(tag) = entry {
                    tag.insert("TankContent".to_owned(), tank.content_nbt());
                }
            }
            data.insert(key.to_owned(), Value::List(saved));
        }
    }

    fn fill_slot(&self, fluid: &FluidStack, group: usize) -> Option<usize> {
        let tanks = &self.0[group];
        tanks
            .iter()
            .position(|tank| {
                tank.fluid()
                    .is_some_and(|stored| stored.same_fluid_same_components(fluid))
            })
            .or_else(|| tanks.iter().position(|tank| tank.amount() == 0))
    }

    fn fill(&mut self, fluid: &FluidStack, group: usize) -> u32 {
        let Some(slot) = self.fill_slot(fluid, group) else {
            return 0;
        };
        self.0[group][slot].fill(fluid, false)
    }

    pub fn insert_result(&mut self, fluid: &FluidStack) -> bool {
        self.fill(fluid, OUTPUT) == fluid.amount
    }

    /// Unsided capability: insertion is input-only and enforces variety;
    /// extraction visits the two output segments before the input segments.
    pub(super) fn exchange(&mut self, fluid: &FluidStack, drain: bool) -> u32 {
        if !drain {
            return self.fill(fluid, INPUT);
        }
        let mut request = fluid.clone();
        for tank in self.0.iter_mut().flatten() {
            if let Some(stack) = tank.drain(&request, false) {
                request.amount -= stack.amount;
                if request.amount == 0 {
                    break;
                }
            }
        }
        fluid.amount - request.amount
    }

    pub fn drain_matching(
        &mut self,
        matches: impl Fn(&FluidStack) -> bool,
        mut amount: u32,
    ) -> bool {
        for tank in self.0.iter_mut().flatten() {
            if tank.fluid().is_some_and(&matches)
                && let Some(drained) = tank.drain_any(amount, false)
            {
                amount -= drained.amount;
                if amount == 0 {
                    return true;
                }
            }
        }
        false
    }

    pub fn use_held(&mut self, item: &Value) -> Option<Option<Value>> {
        if let Some((fluid, container)) = emptying(item) {
            let slot = self.fill_slot(&fluid, INPUT)?;
            let tank = &mut self.0[INPUT][slot];
            if tank.fill(&fluid, true) == fluid.amount {
                tank.fill(&fluid, false);
                return Some(Some(container));
            }
            return None;
        }
        let id = item_id(item)?;
        if id == "minecraft:sponge" {
            let mut drained = false;
            for tank in self.0.iter_mut().flatten() {
                drained |= tank.drain_any(u32::MAX, false).is_some();
            }
            return drained.then_some(None);
        }
        for tank in self.0.iter_mut().flatten() {
            let Some((amount, filled)) = tank.fluid().and_then(|fluid| {
                super::item_fluid::fill(item, fluid).or_else(|| filled_container(id, fluid))
            }) else {
                continue;
            };
            if tank.amount() >= amount {
                tank.drain_any(amount, false);
                return Some(Some(filled));
            }
        }
        None
    }
}

pub fn container_exchange(context: &mut UseBlock<'_>, result: Option<Value>) -> bool {
    let Some(result) = result else { return true };
    let Ok(bytes) = fastnbt::to_bytes(&result) else {
        return false;
    };
    if context.creative {
        true
    } else if context.stack.count() == 1 {
        context.stack.write(&bytes)
    } else if context.give(&bytes) {
        context.stack.shrink(1);
        true
    } else {
        false
    }
}

pub fn is_container(item: &Value) -> bool {
    super::item_fluid::supported(item)
        || emptying(item).is_some()
        || matches!(
            item_id(item),
            Some("minecraft:bucket" | "minecraft:glass_bottle")
        )
}

pub(super) struct BasinTransfer {
    position: Pos,
    group: usize,
    slot: usize,
}

impl BasinTransfer {
    pub(super) fn describe(world: World<'_>, position: Pos) -> Option<TankInventory> {
        let tanks = BasinTanks::load(&smart_tank::read(world, position)?)?;
        Some(
            tanks
                .0
                .iter()
                .flatten()
                .find(|tank| tank.amount() > 0)
                .unwrap_or(&tanks.0[0][0])
                .clone(),
        )
    }

    pub(super) fn source(
        world: World<'_>,
        position: Pos,
        request: &FluidStack,
    ) -> Option<(Self, TankInventory)> {
        let tanks = BasinTanks::load(&smart_tank::read(world, position)?)?;
        for (group, tanks) in tanks.0.into_iter().enumerate() {
            for (slot, tank) in tanks.into_iter().enumerate() {
                if tank
                    .fluid()
                    .is_some_and(|fluid| fluid.same_fluid_same_components(request))
                {
                    return Some((
                        Self {
                            position,
                            group,
                            slot,
                        },
                        tank,
                    ));
                }
            }
        }
        None
    }

    pub(super) fn target(
        world: World<'_>,
        position: Pos,
        fluid: &FluidStack,
    ) -> Option<(Self, TankInventory)> {
        let tanks = BasinTanks::load(&smart_tank::read(world, position)?)?;
        let slot = tanks.fill_slot(fluid, INPUT)?;
        Some((
            Self {
                position,
                group: INPUT,
                slot,
            },
            tanks.0[INPUT][slot].clone(),
        ))
    }

    pub(super) fn save(&self, world: World<'_>, tank: &TankInventory) -> bool {
        let Some(mut data) = smart_tank::read(world, self.position) else {
            return false;
        };
        let Some(mut tanks) = BasinTanks::load(&data) else {
            return false;
        };
        tanks.0[self.group][self.slot] = tank.clone();
        tanks.store(&mut data);
        smart_tank::write(world, self.position, &data)
    }
}

#[cfg(test)]
mod exchange_tests {
    use super::*;

    fn fluid(id: &str, amount: u32) -> FluidStack {
        FluidStack {
            id: id.into(),
            amount,
            components: None,
        }
    }

    #[test]
    fn unsided_exchange_respects_variety_and_drains_output_first() {
        let mut tanks = BasinTanks::load(&HashMap::new()).unwrap();
        let xp = "create_enchantment_industry:experience";
        assert!(tanks.insert_result(&fluid(xp, 40)));
        assert_eq!(tanks.exchange(&fluid("minecraft:water", 100), false), 100);
        assert_eq!(tanks.exchange(&fluid(xp, 990), false), 990);
        assert_eq!(tanks.exchange(&fluid(xp, 20), false), 10);
        assert_eq!(tanks.0[OUTPUT][0].amount(), 40);
        assert_eq!(tanks.exchange(&fluid(xp, 50), true), 50);
        assert_eq!(tanks.0[OUTPUT][0].amount(), 0);
        assert_eq!(tanks.0[INPUT][0].amount(), 100);
        assert_eq!(tanks.0[INPUT][1].amount(), 990);
        let mut data = HashMap::new();
        tanks.store(&mut data);
        let mut restored = BasinTanks::load(&data).unwrap();
        assert_eq!(restored.exchange(&fluid(xp, 2000), true), 990);
        assert_eq!(restored.0[INPUT][0].amount(), 100);
    }
}
