//! The stationary Portable Fluid Interface borrows its contraption's mounted tanks.

use std::collections::{HashMap, HashSet, hash_map::Entry};

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
};

use crate::{
    bearing::BearingData,
    contraption::Blocks,
    kinetics::{Be, Kinetics},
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

    /// The same authoritative collected dock map as the pipe flow, but no
    /// aliases, train body, extra family, or second port for this hand path.
    fn ordinary_hatch_owner(&self, port: Pos) -> Option<Pos> {
        let owner = self.owner(port)?;
        let &(body, family) = self.owners.get(&owner)?;
        if owner != port
            || family != FluidPort::Standard
            || self.ports.values().filter(|&&p| p == owner).count() != 1
            || self.owners.values().filter(|&&(i, _)| i == body).count() != 1
        {
            return None;
        }
        let Controller::Actuator(controller) = self.bodies.get(body)?.controller else {
            return None;
        };
        Some(controller)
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

/// Completely detached image of one ordinary standard tank on a dock-stalled
/// native Mechanical Bearing. The outer hand transaction also guards the
/// unchanged Hatch and stationary port.
pub(super) struct HatchPlan {
    pub(super) controller: Pos,
    pub(super) expected: EntitySnapshot,
    pub(super) data: BearingData,
    pub(super) tank: TankInventory,
    tank_index: usize,
    saved: HashMap<String, Value>,
}

pub(super) fn prepare_hatch(
    world: World<'_>,
    kinetics: &mut Kinetics,
    port: Pos,
    port_state: u32,
    allow_registered_dye: impl Fn(&str) -> bool,
) -> Option<HatchPlan> {
    if !crate::portable_interface::connected_standard_fluid(port_state)
        || kinetics.train_runtime.pending_native_dock_at(world, port)
    {
        return None;
    }
    let controller = {
        let docks = DockedFluids::collect(world, &mut kinetics.bes, &mut kinetics.train_runtime);
        docks.ordinary_hatch_owner(port)?
    };
    if kinetics.portable_interfaces.controller(port) != Some(Controller::Actuator(controller)) {
        return None;
    }
    let crate::bearing::HatchBody {
        expected,
        mut data,
        saved,
    } = crate::bearing::prepare_hatch_body(
        world,
        kinetics,
        controller,
        port,
        crate::bearing::HatchDock::Fluid,
    )?;
    let (tank_index, tank) = ordinary_hatch_tank(data.mounted_blocks()?, allow_registered_dye)?;
    Some(HatchPlan {
        controller,
        expected,
        data,
        tank,
        tank_index,
        saved,
    })
}

fn ordinary_hatch_tank(
    blocks: &Blocks,
    allow_registered_dye: impl Fn(&str) -> bool,
) -> Option<(usize, TankInventory)> {
    // This ordinary body is one native tank and its one standard collar.
    // Other carried providers or actor blocks retain their existing pipe route.
    if blocks.block_list.len() != 2 {
        return None;
    }
    let (index, block) = blocks.block_list.iter().enumerate().find(|(_, block)| {
        blocks
            .palette
            .get(block.palette_index())
            .is_some_and(|entry| entry.name == super::tank_runtime::ID)
    })?;
    let other = blocks.block_list.get(1 - index)?;
    if blocks.palette.get(other.palette_index())?.name != crate::portable_interface::FLUID {
        return None;
    }
    let tag = block.nbt.as_ref()?;
    let tank = mounted_tank::mounted_inventory(blocks, block, FluidPort::Standard)?;
    canonical_hatch_tank(tag, &tank, allow_registered_dye).then_some((index, tank))
}

fn canonical_hatch_tank(
    tag: &HashMap<String, Value>,
    tank: &TankInventory,
    allow_registered_dye: impl Fn(&str) -> bool,
) -> bool {
    tank.family() == super::tank_runtime::ID
        && !tank.is_creative()
        && tank.width() == 1
        && tank.height() == 1
        && tank.amount() <= tank.capacity()
        && !tag.contains_key("Controller")
        && matches!(tag.get("id"), Some(Value::String(id)) if id == super::tank_runtime::ID)
        && tank.fluid().is_none_or(|fluid| {
            fluid.components.is_none()
                && (matches!(fluid.id.as_str(), "minecraft:water" | "minecraft:lava")
                    || allow_registered_dye(&fluid.id))
        })
        && tank
            .write_controller_nbt()
            .iter()
            .all(|(key, value)| tag.get(key) == Some(value))
}

impl HatchPlan {
    pub(super) fn complete(&mut self, port: Pos, next: &TankInventory) -> Option<Vec<u8>> {
        let body = self.data.mounted_blocks()?;
        let tag = body.block_list.get_mut(self.tank_index)?.nbt.as_mut()?;
        // The detached old shape and all unrelated stored tank fields stay.
        mounted_tank::store_inventory(tag, next);
        for dock in body.docks.values_mut() {
            dock.keep_native_alive(port);
        }
        crate::bearing::complete_hatch_image(&self.data, &mut self.saved)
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
mod hatch_tests {
    use super::*;

    #[test]
    fn complete_bearing_preimage_keeps_exact_owner_and_other_saved_fields() {
        let pos = Pos { x: 4, y: 5, z: 6 };
        let current = HashMap::from([
            ("Speed".into(), Value::Float(1.)),
            (
                "Bearing".into(),
                fastnbt::nbt!({"Running": 1_i8, "Angle": 0_f32}),
            ),
        ]);
        let mut saved = current.clone();
        saved.insert(
            "id".into(),
            Value::String("create:mechanical_bearing".into()),
        );
        saved.insert("x".into(), Value::Int(pos.x));
        saved.insert("y".into(), Value::Int(pos.y));
        saved.insert("z".into(), Value::Int(pos.z));
        assert!(crate::bearing::complete_hatch_preimage(
            &saved, &current, pos
        ));
        saved.insert("Other".into(), Value::Byte(1));
        assert!(!crate::bearing::complete_hatch_preimage(
            &saved, &current, pos
        ));
        saved.remove("Other");
        saved.insert("Speed".into(), Value::Float(0.));
        assert!(!crate::bearing::complete_hatch_preimage(
            &saved, &current, pos
        ));
    }

    #[test]
    fn ordinary_mounted_tank_refuses_noncanonical_or_unrelated_images() {
        let mut tank = TankInventory::new(8_000, 32).unwrap();
        let mut tag = tank.write_controller_nbt();
        tag.insert(
            "id".into(),
            Value::String(super::super::tank_runtime::ID.into()),
        );
        assert!(canonical_hatch_tank(&tag, &tank, |_| false));
        let water = FluidStack {
            id: "minecraft:water".into(),
            amount: 7_500,
            components: None,
        };
        assert_eq!(tank.fill(&water, false), 7_500);
        tag.extend(tank.write_controller_nbt());
        assert!(canonical_hatch_tank(&tag, &tank, |_| false));
        tag.insert(
            "TankContent".into(),
            fastnbt::nbt!({
                "Fluid": {"id": "minecraft:water", "amount": 7500_i32, "extra": 1_i32}
            }),
        );
        assert!(!canonical_hatch_tank(&tag, &tank, |_| false));
        tag.extend(tank.write_controller_nbt());
        tag.insert(
            "Controller".into(),
            Value::IntArray(fastnbt::IntArray::new(vec![0, 0, 0])),
        );
        assert!(!canonical_hatch_tank(&tag, &tank, |_| false));
    }

    #[test]
    fn ordinary_mounted_tank_stored_dye_needs_the_explicit_source_classifier() {
        let approved = |id: &str| id == "create_dragons_plus:blue_dye";
        for (id, components, accepted) in [
            ("create_dragons_plus:blue_dye", None, true),
            ("create_dragons_plus:flowing_blue_dye", None, false),
            ("other:blue_dye", None, false),
            (
                "create_dragons_plus:blue_dye",
                Some(fastnbt::nbt!({"Marker": 7_i32})),
                false,
            ),
        ] {
            let mut tank = TankInventory::new(8_000, 32).unwrap();
            let fluid = FluidStack {
                id: id.into(),
                amount: 6_500,
                components,
            };
            assert_eq!(tank.fill(&fluid, false), 6_500);
            let mut tag = tank.write_controller_nbt();
            tag.insert(
                "id".into(),
                Value::String(super::super::tank_runtime::ID.into()),
            );
            assert!(!canonical_hatch_tank(&tag, &tank, |_| false));
            assert_eq!(canonical_hatch_tank(&tag, &tank, approved), accepted);
            tag.insert(
                "Controller".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![0, 0, 0])),
            );
            assert!(!canonical_hatch_tank(&tag, &tank, approved));
        }
    }
}
