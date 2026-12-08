//! Create 6.0.10's tank attachments, captureMultiblock and controller translation.

use std::collections::HashMap;

use fastnbt::{IntArray, Value};
use moddedmc_api::{Pos, content::World};

use super::{
    cei_lantern,
    network::FluidHandler,
    pipe_connection::FluidStack,
    smart_tank,
    tank::TankInventory,
    tank_connectivity::singles,
    tank_runtime::{
        self, controller_from_tag, controller_tag, from_tag, is_tank_id, member_tag, parts,
    },
};
use crate::{
    CONTENT,
    contraption::{Blocks, StructureBlockInfo, StructureTransform},
    kinetics::{FACES, offset},
    portable_interface::FluidPort,
};

type Tag = HashMap<String, Value>;
type Placements = HashMap<Pos, (u32, Vec<u8>)>;

fn coords(pos: Pos) -> [i32; 3] {
    [pos.x, pos.y, pos.z]
}

pub(crate) fn attachments(
    world: World<'_>,
    position: Pos,
) -> Option<impl Iterator<Item = Pos> + '_> {
    let owner = tank_runtime::controller(world, position)?;
    Some(
        FACES
            .into_iter()
            .map(move |step| offset(position, step))
            .filter(move |&part| tank_runtime::controller(world, part) == Some(owner)),
    )
}

pub(crate) fn capture(world: World<'_>, position: Pos, anchor: Pos) -> Option<Tag> {
    let mut tag = tank_runtime::read_tag(world, position)?;
    for field in ["x", "y", "z", "LastKnownPos", "Boiler"] {
        tag.remove(field);
    }
    shift_controller(&mut tag, [-anchor.x, -anchor.y, -anchor.z]);
    Some(tag)
}

pub(crate) fn shift_controller(tag: &mut Tag, step: [i32; 3]) {
    if let Some(Value::IntArray(array)) = tag.get_mut("Controller")
        && let &[x, y, z] = array.as_ref()
    {
        let local = [x, y, z];
        *array = IntArray::new(
            (0..3)
                .map(|axis| local[axis].saturating_add(step[axis]))
                .collect(),
        );
    }
}

fn tanks(blocks: &Blocks) -> impl Iterator<Item = &StructureBlockInfo> {
    blocks.block_list.iter().filter(|block| {
        blocks
            .palette
            .get(block.palette_index())
            .is_some_and(|entry| is_tank_id(&entry.name))
    })
}

pub(crate) fn first_fluid(blocks: &Blocks) -> Option<FluidStack> {
    // Train.tickOccupiedObservers repeatedly simulates the same one-millibucket drain.
    find_fluid(blocks, FluidPort::Standard, |_| true)
}

pub(super) fn find_fluid(
    blocks: &Blocks,
    port: FluidPort,
    accepts: impl Fn(&FluidStack) -> bool,
) -> Option<FluidStack> {
    blocks.block_list.iter().find_map(|block| {
        let tank = mounted_inventory(blocks, block, port)?;
        tank.fluid().filter(|fluid| accepts(fluid)).cloned()
    })
}

pub(super) fn mounted_inventory(
    blocks: &Blocks,
    block: &StructureBlockInfo,
    port: FluidPort,
) -> Option<TankInventory> {
    let name = blocks.palette.get(block.palette_index())?.name.as_str();
    let tag = block.nbt.as_ref()?;
    if !port.accepts(name) || tag.contains_key("Controller") {
        return None;
    }
    if name == cei_lantern::ID {
        cei_lantern::from_tag(tag)
    } else if is_tank_id(name) {
        from_tag(tag)
    } else {
        None
    }
}

pub(super) fn store_inventory(tag: &mut Tag, tank: &TankInventory) {
    if tank.family() == cei_lantern::ID {
        // Only a valid segment or an empty tag can produce this inventory.
        smart_tank::store(tag, tank);
    } else {
        tag.extend(tank.write_controller_nbt());
    }
}

/// Follow the mounted wrapper's first-fluid drain order within one carriage.
pub(crate) fn burn_fuel(
    blocks: &mut Blocks,
    family: &str,
    amount: u32,
    fuel_ticks: impl FnOnce(&str) -> u32,
) -> u32 {
    let mut tanks: Vec<_> = blocks
        .block_list
        .iter_mut()
        .filter_map(|block| {
            let entry = blocks.palette.get(block.palette_index())?;
            if entry.name != family {
                return None;
            }
            let tag = block.nbt.as_mut()?;
            if tag.contains_key("Controller") {
                return None;
            }
            let tank = from_tag(tag)?;
            (tank.family() == family).then_some((tag, tank))
        })
        .collect();
    let Some(mut request) = tanks.iter().find_map(|(_, tank)| tank.fluid()).cloned() else {
        return 0;
    };
    request.amount = amount;
    let stored = tanks
        .iter()
        .filter_map(|(_, tank)| tank.fluid())
        .filter(|fluid| fluid.same_fluid_same_components(&request))
        .fold(0u32, |total, fluid| total.saturating_add(fluid.amount));
    if stored < amount {
        return 0;
    }
    let ticks = fuel_ticks(&request.id);
    if ticks == 0 {
        return 0;
    }
    for (tag, tank) in &mut tanks {
        if let Some(drained) = tank.drain(&request, false) {
            request.amount -= drained.amount;
            tag.extend(tank.write_controller_nbt());
            if request.amount == 0 {
                break;
            }
        }
    }
    ticks
}

struct TankGroups<'a> {
    tags: HashMap<Pos, &'a Tag>,
    controllers: Vec<(Pos, TankInventory)>,
}

impl<'a> TankGroups<'a> {
    fn read(blocks: &'a Blocks) -> Option<Self> {
        let mut tags = HashMap::new();
        let mut controllers = Vec::new();
        for block in tanks(blocks) {
            let [x, y, z] = block.local_pos();
            let position = Pos { x, y, z };
            let tag = block.nbt.as_ref()?;
            if tags.insert(position, tag).is_some() {
                return None;
            }
            if !tag.contains_key("Controller") {
                controllers.push((position, from_tag(tag)?));
            }
        }
        let mut count = 0;
        for (owner, tank) in &controllers {
            for part in parts(*owner, tank.width(), tank.height()) {
                if controller_from_tag(tags.get(&part)?, part) != Some(*owner) {
                    return None;
                }
                count += 1;
            }
        }
        // A stale or incomplete tank must leave the entire structure in the world.
        (count == tags.len()).then_some(Self { tags, controllers })
    }
}

pub(crate) fn validate(blocks: &Blocks) -> Option<()> {
    TankGroups::read(blocks).map(|_| ())
}

pub(crate) fn placements(
    blocks: &Blocks,
    transform: StructureTransform,
    tilted: bool,
    excluded: Option<Pos>,
) -> Option<Placements> {
    let TankGroups { tags, controllers } = TankGroups::read(blocks)?;
    if controllers.is_empty() {
        return Some(HashMap::new());
    }
    let &content = CONTENT.get()?;
    let mut placements = HashMap::new();
    for (owner, mut tank) in controllers {
        let mut targets = HashMap::new();
        let mut corner = transform.apply(coords(owner));
        for local in parts(owner, tank.width(), tank.height()) {
            let target = transform.apply(coords(local));
            if Some(target) == excluded {
                return None;
            }
            targets.insert(target, tags[&local]);
            corner.x = corner.x.min(target.x);
            corner.y = corner.y.min(target.y);
            corner.z = corner.z.min(target.z);
        }
        let restored = if tilted {
            // A sideways multiblock must reconnect as upright tanks. Split its fluid by capacity.
            let order = parts(owner, tank.width(), tank.height())
                .map(|local| transform.apply(coords(local)));
            singles(&mut tank, order)?
        } else {
            vec![(corner, tank)]
        };
        for (new_owner, tank) in restored {
            // On yaw rotation the old controller's data moves to the new minimum corner.
            let owner_tag = tags[&owner];
            for part in tank_runtime::part_states(new_owner, &tank, content)? {
                let tag = if part.position == new_owner {
                    controller_tag(owner_tag.clone(), &tank)
                } else {
                    member_tag((*targets.get(&part.position)?).clone(), new_owner)
                };
                let nbt = fastnbt::to_bytes(&tag).ok()?;
                placements.insert(part.position, (part.state, nbt));
            }
        }
    }
    Some(placements)
}

#[cfg(test)]
mod tests {
    use super::tank_runtime::ID;
    use super::*;
    use crate::{contraption::PaletteEntry, fluids::network::FluidHandler};

    #[test]
    fn mounted_group_requires_members_and_tracks_its_controller_across_carriage_joins() {
        let controller = Pos { x: 0, y: 0, z: 0 };
        let member = Pos { x: 0, y: 1, z: 0 };
        let mut tank = tank_runtime::new_tank(false).unwrap();
        tank.resize(1, 2).unwrap();
        let mut blocks = Blocks::default();
        let mut palette = HashMap::new();
        let entry = PaletteEntry::parse(ID);
        blocks.push(controller, entry.clone(), &mut palette).nbt =
            Some(tank.write_controller_nbt());
        assert!(validate(&blocks).is_none());
        blocks.push(member, entry, &mut palette).nbt = Some(member_tag(Tag::new(), controller));
        assert!(validate(&blocks).is_some());

        let mut combined = Blocks::default();
        let offset = Pos { x: -5, y: 0, z: 3 };
        combined.append_at(controller, offset, &blocks);
        let joined = TankGroups::read(&combined).unwrap();
        assert_eq!(joined.controllers[0].0, offset);
        assert_eq!(joined.controllers[0].1.capacity(), 16_000);
    }

    #[test]
    fn observer_probes_the_first_nonempty_fluid_in_carriage_order() {
        let mut blocks = Blocks::default();
        let mut palette = HashMap::new();
        for (x, fluid_id) in [None, Some("minecraft:lava"), Some("minecraft:water")]
            .into_iter()
            .enumerate()
        {
            let pos = Pos {
                x: x as i32,
                y: 0,
                z: 0,
            };
            let mut tank = tank_runtime::new_tank(false).unwrap();
            if let Some(fluid_id) = fluid_id {
                tank.fill(
                    &FluidStack {
                        id: fluid_id.into(),
                        amount: 1000,
                        components: None,
                    },
                    false,
                );
            }
            blocks.push(pos, PaletteEntry::parse(ID), &mut palette).nbt =
                Some(tank.write_controller_nbt());
        }
        assert_eq!(first_fluid(&blocks).unwrap().id, "minecraft:lava");
    }
}
