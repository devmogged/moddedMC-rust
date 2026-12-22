//! Basin SmartFluidTankBehaviour, two input tanks and two output tanks.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{Pos, content::World, interaction::UseBlock};

use super::{
    item_drain::emptying, network::FluidHandler, pipe_connection::FluidStack, smart_tank,
    spout::filled_container, tank::TankInventory,
};
use crate::processing_recipes::item_id;

pub(crate) mod interop;

const CAPACITY: u32 = 1_000;
const OUTPUT: usize = 0;
const INPUT: usize = 1;
const TANK_KEYS: [&str; 2] = ["OutputTanks", "InputTanks"];

pub struct BasinTanks([[TankInventory; 2]; 2]);

impl BasinTanks {
    pub(super) fn hatch_inlet(&mut self, fluid: &FluidStack) -> Option<&mut TankInventory> {
        let slot = self.fill_slot(fluid, INPUT)?;
        Some(&mut self.0[INPUT][slot])
    }

    pub(super) fn hatch_outlets(&mut self) -> impl Iterator<Item = &mut TankInventory> {
        self.0.iter_mut().flatten()
    }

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

    /// Stage the released spillway's full-amount simulation and payment for
    /// each output segment. Both tanks' postimages must be committed together
    /// by the caller, and input tanks are never a source here.
    pub(crate) fn forward_outlet_to(&mut self, receiver: &mut BasinTanks) -> u32 {
        self.move_whole_outputs(|dose| receiver.offer_whole_input(dose))
    }

    /// Stage complete output batches for another Basin or this Basin's
    /// own released spillway queue. Never consume a refused or partial dose.
    pub(crate) fn move_whole_outputs(
        &mut self,
        mut accept: impl FnMut(&FluidStack) -> bool,
    ) -> u32 {
        let mut moved = 0;
        for source in &mut self.0[OUTPUT] {
            let Some(fluid) = source.fluid().cloned() else {
                continue;
            };
            let mut source_after = source.clone();
            let Some(drained) = source_after.drain(&fluid, false) else {
                continue;
            };
            if drained.amount == fluid.amount && accept(&drained) {
                *source = source_after;
                moved += fluid.amount;
            }
        }
        moved
    }

    /// Deposit exactly one independently admitted spillway dose.
    pub(crate) fn offer_whole_input(&mut self, fluid: &FluidStack) -> bool {
        let Some(target) = self.hatch_inlet(fluid) else {
            return false;
        };
        let mut after = target.clone();
        if after.fill(fluid, true) != fluid.amount || after.fill(fluid, false) != fluid.amount {
            return false;
        }
        *target = after;
        true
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
mod outlet_tests {
    use super::*;

    #[test]
    fn outlet_keeps_a_full_component_stack_until_receiver_can_take_all_of_it() {
        let fluid = FluidStack {
            id: "create:honey".into(),
            amount: 250,
            components: Some(Value::Compound(HashMap::from([(
                "test:mark".into(),
                Value::String("original".into()),
            )]))),
        };
        let mut source = BasinTanks::load(&HashMap::new()).unwrap();
        let mut receiver = BasinTanks::load(&HashMap::new()).unwrap();
        assert!(source.insert_result(&fluid));
        assert_eq!(
            source.fill(
                &FluidStack {
                    amount: 40,
                    ..fluid.clone()
                },
                INPUT
            ),
            40
        );
        assert_eq!(
            receiver.fill(
                &FluidStack {
                    amount: 900,
                    ..fluid.clone()
                },
                INPUT
            ),
            900
        );

        assert_eq!(source.forward_outlet_to(&mut receiver), 0);
        assert_eq!(source.0[OUTPUT][0].fluid(), Some(&fluid));
        assert_eq!(source.0[INPUT][0].amount(), 40);
        assert_eq!(receiver.0[INPUT][0].amount(), 900);

        receiver.0[INPUT][0].drain_any(150, false).unwrap();
        assert_eq!(source.forward_outlet_to(&mut receiver), 250);
        assert!(source.0[OUTPUT][0].fluid().is_none());
        assert_eq!(source.0[INPUT][0].amount(), 40);
        let result = receiver.0[INPUT][0].fluid().unwrap();
        assert_eq!(result.amount, 1000);
        assert!(result.same_fluid_same_components(&fluid));
        assert_eq!(source.forward_outlet_to(&mut receiver), 0);
    }
}
