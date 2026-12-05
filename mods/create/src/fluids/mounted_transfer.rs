//! The stationary Portable Fluid Interface borrows its contraption's mounted tanks.

use std::collections::{HashMap, HashSet, hash_map::Entry};

use moddedmc_api::{Pos, content::World};

use crate::{
    contraption::Blocks,
    kinetics::Be,
    portable_interface::{Connection, Controller, actuator_bodies},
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
    owners: HashMap<Pos, usize>,
    pub(super) extensions: HashMap<Pos, Connection>,
    pub(super) changed: HashSet<Controller>,
}

impl<'a> DockedFluids<'a> {
    pub(super) fn collect(
        world: World<'_>,
        blocks: &'a mut HashMap<Pos, Be>,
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
            for (pos, extension) in body
                .docks
                .values()
                .filter_map(|dock| dock.native_target(world, now))
            {
                match ports.entry(pos) {
                    Entry::Vacant(entry) => {
                        entry.insert(Some(index));
                        result.extensions.insert(
                            pos,
                            Connection {
                                controller: Some(controller),
                                extension,
                            },
                        );
                    }
                    Entry::Occupied(mut entry) if *entry.get() != Some(index) => {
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
            if let Some(index) = index {
                let owner = canonical.entry(index).or_insert(pos);
                if (pos.x, pos.y, pos.z) < (owner.x, owner.y, owner.z) {
                    *owner = pos;
                }
            }
        }
        result.ports = ports
            .into_iter()
            .filter_map(|(pos, index)| Some((pos, canonical[&index?])))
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
        mounted_tank::find_fluid(self.bodies[*self.owners.get(&owner)?].blocks, accepts)
    }

    pub(super) fn prepare(
        &self,
        owner: Pos,
        port: Pos,
        fluid: &FluidStack,
        drain: bool,
    ) -> Option<(Transfer, TankInventory)> {
        let body = *self.owners.get(&owner)?;
        let blocks = &self.bodies[body].blocks;
        let tanks = inventories(blocks, &fluid.id);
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
        let Some(changed) = store(body.blocks, &self.tanks, tanks) else {
            return false;
        };
        if changed {
            mounted.changed.insert(body.controller);
        }
        for dock in body.blocks.docks.values_mut() {
            dock.keep_native_alive(self.port);
        }
        true
    }
}

fn inventories(blocks: &Blocks, fluid: &str) -> Vec<(usize, TankInventory)> {
    blocks
        .block_list
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            let entry = blocks.palette.get(block.palette_index())?;
            let tag = block.nbt.as_ref()?;
            if !mounted_tank::accepts_fluid(&entry.name, fluid) {
                return None;
            }
            mounted_tank::read_inventory(&entry.name, tag).map(|tank| (index, tank))
        })
        .collect()
}

/// Validate all captured compounds before changing any of them.
fn store(
    blocks: &mut Blocks,
    previous: &[(usize, TankInventory)],
    next: Vec<(usize, TankInventory)>,
) -> Option<bool> {
    let mut writes = Vec::new();
    for ((index, previous), (_, next)) in previous.iter().zip(next) {
        if previous.amount() == next.amount() {
            continue;
        }
        let block = blocks.block_list.get(*index)?;
        let mut tag = block.nbt.clone()?;
        let id = &blocks.palette.get(block.palette_index())?.name;
        if !mounted_tank::store_inventory(id, &mut tag, &next) {
            return None;
        }
        writes.push((*index, tag));
    }
    let changed = !writes.is_empty();
    for (index, tag) in writes {
        blocks.block_list[index].nbt = Some(tag);
    }
    Some(changed)
}

/// The same combined storage used by a dock, with no stationary endpoint.
pub(crate) fn fill_body(blocks: &mut Blocks, fluid: &FluidStack, simulate: bool) -> u32 {
    let previous = inventories(blocks, &fluid.id);
    let mut next = previous.clone();
    let accepted = exchange(&mut next, fluid, false);
    if !simulate && accepted != 0 && store(blocks, &previous, next).is_none() {
        return 0;
    }
    accepted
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        contraption::PaletteEntry,
        fluids::tank_runtime::{ID, from_tag},
    };

    #[test]
    fn movement_actor_quotes_and_fills_shared_storage_without_losing_fluid() {
        let mut blocks = Blocks::default();
        let mut palette = HashMap::new();
        let mut xp = FluidStack {
            id: "create_enchantment_industry:experience".into(),
            amount: 1000,
            components: None,
        };
        let lantern = super::super::cei_lantern::ID;
        let cell = blocks.push(
            Pos { x: 0, y: 0, z: 0 },
            PaletteEntry::parse(lantern),
            &mut palette,
        );
        let mut tag = HashMap::from([("Marker".into(), fastnbt::Value::Int(69))]);
        let mut tank = mounted_tank::read_inventory(lantern, &tag).unwrap();
        assert_eq!(tank.fill(&xp, false), 1000);
        assert!(mounted_tank::store_inventory(lantern, &mut tag, &tank));
        cell.nbt = Some(tag);
        xp.amount = 7998;
        let mut tank = super::super::tank_runtime::new_tank().unwrap();
        assert_eq!(tank.fill(&xp, false), 7998);
        blocks
            .push(
                Pos { x: 1, y: 0, z: 0 },
                PaletteEntry::parse(ID),
                &mut palette,
            )
            .nbt = Some(tank.write_controller_nbt());
        xp.amount = 7;
        assert_eq!(fill_body(&mut blocks, &xp, true), 2);
        assert_eq!(
            from_tag(blocks.block_list[1].nbt.as_ref().unwrap())
                .unwrap()
                .amount(),
            7998
        );
        assert_eq!(fill_body(&mut blocks, &xp, false), 2);
        assert_eq!(fill_body(&mut blocks, &xp, false), 0);
        assert_eq!(
            from_tag(blocks.block_list[1].nbt.as_ref().unwrap())
                .unwrap()
                .amount(),
            8000
        );
        assert_eq!(
            blocks.block_list[0].nbt.as_ref().unwrap().get("Marker"),
            Some(&fastnbt::Value::Int(69))
        );
    }

    #[test]
    fn mounted_lantern_dock_accepts_only_experience_and_keeps_saved_fields() {
        let origin = Pos { x: 0, y: 0, z: 0 };
        let mut blocks = Blocks::default();
        let mut palette = HashMap::new();
        let lantern = super::super::cei_lantern::ID;
        let block = blocks.push(origin, PaletteEntry::parse(lantern), &mut palette);
        block.nbt = Some(HashMap::from([("Marker".into(), fastnbt::Value::Int(69))]));
        let mut docked = DockedFluids {
            bodies: vec![Body {
                blocks: &mut blocks,
                controller: Controller::Actuator(origin),
            }],
            owners: HashMap::from([(origin, 0)]),
            ..DockedFluids::default()
        };
        let mut fluid = FluidStack {
            id: "minecraft:water".into(),
            amount: 1300,
            components: None,
        };
        assert!(docked.prepare(origin, origin, &fluid, false).is_none());
        fluid.id = "create_enchantment_industry:experience".into();
        let (fill, mut tank) = docked.prepare(origin, origin, &fluid, false).unwrap();
        assert_eq!(tank.fill(&fluid, false), 1000);
        assert!(fill.save(&mut docked, &tank));
        assert_eq!(
            docked.provided_fluid(origin, |_| true).unwrap().amount,
            1000
        );
        let (drain, mut tank) = docked.prepare(origin, origin, &fluid, true).unwrap();
        fluid.amount = 375;
        assert_eq!(tank.drain(&fluid, false).unwrap().amount, 375);
        assert!(drain.save(&mut docked, &tank));
        drop(docked);
        let tag = blocks.block_list[0].nbt.as_ref().unwrap();
        assert_eq!(tag.get("Marker"), Some(&fastnbt::Value::Int(69)));
        assert_eq!(
            mounted_tank::read_inventory(lantern, tag).unwrap().amount(),
            625
        );
        assert!(!tag.contains_key("Size"));
    }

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
                PaletteEntry::parse(ID),
                &mut palette,
            );
            block.nbt = Some(match fluid {
                None => HashMap::new(),
                Some(fluid) => {
                    let mut tank = super::super::tank_runtime::new_tank().unwrap();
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
            owners: HashMap::from([(origin, 0)]),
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
