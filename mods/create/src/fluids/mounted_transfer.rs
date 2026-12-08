//! The stationary Portable Fluid Interface borrows its contraption's mounted tanks.

use std::collections::{HashMap, HashSet, hash_map::Entry};

use moddedmc_api::{Pos, content::World};

use crate::{
    contraption::Blocks,
    kinetics::Be,
    portable_interface::{Connection, Controller, FluidPort, actuator_bodies},
    trains::TrainRuntime,
};

use super::{
    mounted_tank, network::FluidHandler, pipe_connection::FluidStack, tank::TankInventory,
};

struct Body<'a> {
    blocks: &'a mut Blocks,
    controller: Controller,
}

#[derive(Default)]
pub(super) struct DockedFluids<'a> {
    bodies: Vec<Body<'a>>,
    ports: HashMap<Pos, Pos>,
    owners: HashMap<Pos, (usize, FluidPort)>,
    pub(super) extensions: HashMap<Pos, Connection>,
    pub(super) changed: HashSet<Controller>,
}

impl<'a> DockedFluids<'a> {
    pub(super) fn collect(
        world: World<'_>,
        blocks: &'a mut rustc_hash::FxHashMap<Pos, Be>,
        trains: &'a mut TrainRuntime,
    ) -> Self {
        let Some(now) = world.game_time() else {
            return Self::default();
        };
        let mut result = Self::default();
        let mut ports = HashMap::new();
        let actuator_bodies = blocks.iter_mut().flat_map(|(&actuator, be)| {
            actuator_bodies(be).map(move |body| (Controller::Actuator(actuator), body))
        });
        let train_bodies = trains
            .dock_bodies()
            .map(|(id, body)| (Controller::Train(id), body));
        for (controller, body) in actuator_bodies.chain(train_bodies) {
            let index = result.bodies.len();
            let mut found = false;
            for dock in body.docks.values() {
                let Some((pos, extension)) = dock.native_target(world, now) else {
                    continue;
                };
                let family = dock.fluid_port();
                match ports.entry(pos) {
                    Entry::Vacant(entry) => {
                        entry.insert(Some((index, family)));
                        result.extensions.insert(
                            pos,
                            Connection {
                                controller: Some(controller),
                                extension,
                            },
                        );
                    }
                    Entry::Occupied(mut entry) if *entry.get() != Some((index, family)) => {
                        entry.insert(None);
                        result.extensions.remove(&pos);
                    }
                    _ => {}
                }
                found = true;
            }
            if found {
                result.bodies.push(Body {
                    blocks: body,
                    controller,
                });
            }
        }
        let mut canonical = HashMap::new();
        for (&pos, &index) in &ports {
            if let Some((index, Some(family))) = index {
                let owner = canonical.entry((index, family)).or_insert(pos);
                if (pos.x, pos.y, pos.z) < (owner.x, owner.y, owner.z) {
                    *owner = pos;
                }
            }
        }
        result.ports = ports
            .into_iter()
            .filter_map(|(pos, index)| {
                let (index, family) = index?;
                Some((pos, canonical[&(index, family?)]))
            })
            .collect();
        result.owners = canonical.into_iter().map(|(i, pos)| (pos, i)).collect();
        result
    }

    pub(super) fn owner(&self, pos: Pos) -> Option<Pos> {
        self.ports.get(&pos).copied()
    }

    pub(super) fn preview(&self, owner: Pos) -> Option<TankInventory> {
        self.owners.get(&owner)?;
        TankInventory::new(1, 1).ok()
    }

    pub(super) fn provided_fluid(
        &self,
        owner: Pos,
        accepts: impl Fn(&FluidStack) -> bool,
    ) -> Option<FluidStack> {
        let &(body, port) = self.owners.get(&owner)?;
        mounted_tank::find_fluid(self.bodies[body].blocks, port, accepts)
    }

    pub(super) fn prepare(
        &self,
        owner: Pos,
        port: Pos,
        fluid: &FluidStack,
        drain: bool,
    ) -> Option<(Transfer, TankInventory)> {
        let &(body, family) = self.owners.get(&owner)?;
        let blocks = &self.bodies[body].blocks;
        let tanks = inventories(blocks, family);
        let mut request = fluid.clone();
        request.amount = i32::MAX as u32;
        let mut probe = tanks.clone();
        let limit = exchange(&mut probe, &request, drain);
        let mut tank = TankInventory::new(limit, 1).ok()?;
        if drain {
            request.amount = limit;
            tank.fill(&request, false);
        }
        Some((
            Transfer {
                body,
                port,
                tanks,
                fluid: fluid.clone(),
                initial: tank.amount(),
            },
            tank,
        ))
    }
}

pub(super) struct Transfer {
    body: usize,
    port: Pos,
    tanks: Vec<(usize, TankInventory)>,
    fluid: FluidStack,
    initial: u32,
}

impl Transfer {
    pub(super) fn save(&self, mounted: &mut DockedFluids<'_>, tank: &TankInventory) -> bool {
        let body = &mut mounted.bodies[self.body];
        let mut tanks = self.tanks.clone();
        let mut fluid = self.fluid.clone();
        fluid.amount = self.initial.abs_diff(tank.amount());
        if exchange(&mut tanks, &fluid, tank.amount() < self.initial) != fluid.amount {
            return false;
        }
        for ((index, previous), (_, next)) in self.tanks.iter().zip(tanks) {
            if previous.amount() == next.amount() {
                continue;
            }
            let tag = body.blocks.block_list[*index].nbt.as_mut().unwrap();
            mounted_tank::store_inventory(tag, &next);
            mounted.changed.insert(body.controller);
        }
        for dock in body.blocks.docks.values_mut() {
            dock.keep_native_alive(self.port);
        }
        true
    }
}

/// CombinedTankWrapper's typed drain and matching-tank-first fill.
fn exchange(tanks: &mut [(usize, TankInventory)], fluid: &FluidStack, drain: bool) -> u32 {
    let mut requested = fluid.clone();
    if drain {
        for (_, tank) in tanks {
            if let Some(drained) = tank.drain(&requested, false) {
                requested.amount -= drained.amount;
            }
        }
    } else {
        let mut matching = false;
        'fill: for search in [true, false] {
            for (_, tank) in tanks.iter_mut() {
                if search {
                    matching |= tank
                        .fluid()
                        .is_some_and(|stored| stored.same_fluid_same_components(fluid));
                    if !matching {
                        continue;
                    }
                }
                let filled = tank.fill(&requested, false);
                requested.amount -= filled;
                if requested.amount == 0 || (matching && filled != 0) {
                    break 'fill;
                }
            }
        }
    }
    fluid.amount - requested.amount
}

pub(crate) fn insert(blocks: &mut Blocks, fluid: &FluidStack, simulate: bool) -> u32 {
    let mut tanks = inventories(blocks, FluidPort::Standard);
    if simulate {
        return exchange(&mut tanks, fluid, false);
    }
    let amounts: Vec<_> = tanks.iter().map(|(_, tank)| tank.amount()).collect();
    let accepted = exchange(&mut tanks, fluid, false);
    for ((index, tank), amount) in tanks.into_iter().zip(amounts) {
        if tank.amount() != amount
            && let Some(tag) = &mut blocks.block_list[index].nbt
        {
            mounted_tank::store_inventory(tag, &tank);
        }
    }
    accepted
}

fn inventories(blocks: &Blocks, port: FluidPort) -> Vec<(usize, TankInventory)> {
    blocks
        .block_list
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            mounted_tank::mounted_inventory(blocks, block, port).map(|tank| (index, tank))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contraption::PaletteEntry;
    use crate::fluids::tank_runtime::from_tag;

    #[test]
    fn dock_preserves_distinct_components_and_refunds_the_original_tanks() {
        let origin = Pos { x: 0, y: 0, z: 0 };
        let mut blocks = Blocks::default();
        let mut palette = HashMap::new();
        let mut potion = FluidStack {
            id: "create:potion".into(),
            amount: 200,
            components: Some(
                fastnbt::nbt!({"minecraft:potion_contents": {"potion": "minecraft:healing"}}),
            ),
        };
        let poison = FluidStack {
            components: Some(
                fastnbt::nbt!({"minecraft:potion_contents": {"potion": "minecraft:poison"}}),
            ),
            ..potion.clone()
        };
        for (x, fluid) in [None, Some(&potion), Some(&poison)].into_iter().enumerate() {
            let block = blocks.push(
                Pos {
                    x: x as i32,
                    ..origin
                },
                PaletteEntry::parse(super::super::tank_runtime::ID),
                &mut palette,
            );
            block.nbt = Some(match fluid {
                None => HashMap::new(),
                Some(fluid) => {
                    let mut tank = super::super::tank_runtime::new_tank(false).unwrap();
                    assert_eq!(tank.fill(fluid, false), 200);
                    tank.write_controller_nbt()
                }
            });
        }
        let mut docked = DockedFluids {
            bodies: vec![Body {
                blocks: &mut blocks,
                controller: Controller::Actuator(origin),
            }],
            owners: HashMap::from([(origin, (0, FluidPort::Standard))]),
            ..DockedFluids::default()
        };
        let (fill, mut tank) = docked.prepare(origin, origin, &potion, false).unwrap();
        potion.amount = 100;
        assert_eq!(tank.fill(&potion, false), 100);
        assert!(fill.save(&mut docked, &tank));
        let (drain, mut tank) = docked.prepare(origin, origin, &potion, true).unwrap();
        assert_eq!(tank.amount(), 300);
        potion.amount = 240;
        assert_eq!(tank.drain(&potion, false).unwrap().amount, 240);
        assert!(drain.save(&mut docked, &tank));
        potion.amount = 200;
        assert_eq!(tank.fill(&potion, false), 200);
        assert!(drain.save(&mut docked, &tank));
        drop(docked);
        let tanks = blocks
            .block_list
            .iter()
            .map(|block| from_tag(block.nbt.as_ref().unwrap()).unwrap());
        let contents: Vec<_> = tanks.map(|tank| tank.fluid().cloned()).collect();
        potion.amount = 260;
        assert_eq!(contents, [None, Some(potion), Some(poison)]);
    }
}
