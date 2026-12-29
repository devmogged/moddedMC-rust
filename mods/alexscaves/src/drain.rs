//! Released DrainBlock reservoir operation; only an armed native block tick does work.
use std::{
    collections::{HashSet, VecDeque},
    ops::Range,
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, SOUND_BLOCKS, UPDATE_ALL},
    block_ticks::{self, ScheduledBlock},
    content::{Content, World, WorldExtension},
    effects, fluid_world,
    fluid_world::{FluidCell, FluidWorld},
    stacks, tags, worldgen_lookup,
};

use crate::{CONTENT, cave_eggs::center, neodymium::relative};

const DRAIN: &str = "alexscaves:drain";
const BREAKS: &str = "alexscaves:drain_breaks";
const CLOSED: &str = "alexscaves:drain[open=false]";
const OPEN: &str = "alexscaves:drain[open=true]";
const DELAY: u32 = 20;
const MAX_REMOVED: usize = 64;
const HIGHEST_DEPTH: u8 = 5;
const INLET_DEPTH: u8 = 10;
const FILL_DEPTH: u8 = 20;
const DOWN: usize = 0;
const UP: usize = 1;
const HORIZONTAL: [usize; 4] = [2, 5, 3, 4]; // north, east, south, west
const FIND: [usize; 5] = [UP, 5, 2, 4, 3];
const FILL: [usize; 5] = [DOWN, 5, 2, 4, 3];

// The 1.20.1 Blocks registry constructs these as SlabBlock or its copper
// subclass. Do not infer SimpleWaterloggedBlock from an arbitrary property.
const RELEASED_VANILLA_SLABS: &[&str] = &[
    "minecraft:acacia_slab",
    "minecraft:andesite_slab",
    "minecraft:bamboo_mosaic_slab",
    "minecraft:bamboo_slab",
    "minecraft:birch_slab",
    "minecraft:blackstone_slab",
    "minecraft:brick_slab",
    "minecraft:cherry_slab",
    "minecraft:cobbled_deepslate_slab",
    "minecraft:cobblestone_slab",
    "minecraft:crimson_slab",
    "minecraft:cut_copper_slab",
    "minecraft:cut_red_sandstone_slab",
    "minecraft:cut_sandstone_slab",
    "minecraft:dark_oak_slab",
    "minecraft:dark_prismarine_slab",
    "minecraft:deepslate_brick_slab",
    "minecraft:deepslate_tile_slab",
    "minecraft:diorite_slab",
    "minecraft:end_stone_brick_slab",
    "minecraft:exposed_cut_copper_slab",
    "minecraft:granite_slab",
    "minecraft:jungle_slab",
    "minecraft:mangrove_slab",
    "minecraft:mossy_cobblestone_slab",
    "minecraft:mossy_stone_brick_slab",
    "minecraft:mud_brick_slab",
    "minecraft:nether_brick_slab",
    "minecraft:oak_slab",
    "minecraft:oxidized_cut_copper_slab",
    "minecraft:petrified_oak_slab",
    "minecraft:polished_andesite_slab",
    "minecraft:polished_blackstone_brick_slab",
    "minecraft:polished_blackstone_slab",
    "minecraft:polished_deepslate_slab",
    "minecraft:polished_diorite_slab",
    "minecraft:polished_granite_slab",
    "minecraft:prismarine_brick_slab",
    "minecraft:prismarine_slab",
    "minecraft:purpur_slab",
    "minecraft:quartz_slab",
    "minecraft:red_nether_brick_slab",
    "minecraft:red_sandstone_slab",
    "minecraft:sandstone_slab",
    "minecraft:smooth_quartz_slab",
    "minecraft:smooth_red_sandstone_slab",
    "minecraft:smooth_sandstone_slab",
    "minecraft:smooth_stone_slab",
    "minecraft:spruce_slab",
    "minecraft:stone_brick_slab",
    "minecraft:stone_slab",
    "minecraft:warped_slab",
    "minecraft:waxed_cut_copper_slab",
    "minecraft:waxed_exposed_cut_copper_slab",
    "minecraft:waxed_oxidized_cut_copper_slab",
    "minecraft:waxed_weathered_cut_copper_slab",
    "minecraft:weathered_cut_copper_slab",
];

#[derive(Clone, Copy)]
enum ReleasedPickup {
    Slab,
    Liquid,
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::BlockDrops)?;
    content.require_extension(WorldExtension::Signal)?;
    block_ticks::require()?.require_neighbor()?;
    fluid_world::require()?;
    stacks::require()?;
    tags::require()?;
    worldgen_lookup::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Drain>(registry, DRAIN)
}

struct Drain;

impl ScheduledBlock for Drain {
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(update_power);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        update_power(world, pos, state);
        let Some(content) = CONTENT.get().copied() else {
            return;
        };
        if content.state(OPEN) != Some(state) {
            return;
        }
        let (Ok(fluids), Ok(ticks)) = (fluid_world::require(), block_ticks::require()) else {
            return;
        };
        let Some(air) = content.state("minecraft:air") else {
            return;
        };
        let Some((bottom, top)) = worldgen_lookup::require()
            .ok()
            .and_then(|lookup| lookup.height_bounds(world))
        else {
            return;
        };
        let drain = Reservoir {
            world,
            content,
            fluids,
            air,
            build_y: bottom..top,
        };
        if drain.transfer(pos) {
            ticks.schedule(world, pos, DELAY);
        }
    }
}

fn update_power(world: World<'_>, pos: Pos, state: u32) {
    let (Some(content), Ok(ticks)) = (CONTENT.get(), block_ticks::require()) else {
        return;
    };
    let powered = world.has_neighbor_signal(pos);
    if let Some(next) = content.state(if powered { OPEN } else { CLOSED })
        && world.compare_state(pos, state, next)
    {
        world.update_neighbors(relative(pos, DOWN));
        ticks.schedule(world, pos, DELAY);
    }
}

struct Reservoir<'a> {
    world: World<'a>,
    content: Content,
    fluids: FluidWorld,
    air: u32,
    build_y: Range<i32>,
}

impl Reservoir<'_> {
    fn transfer(&self, pos: Pos) -> bool {
        let inlet = relative(pos, UP);
        let mut outlet = relative(pos, DOWN);
        if !self.cell(inlet).is_some_and(|cell| cell.fluid.is_some())
            || !self
                .cell(outlet)
                .is_some_and(|cell| self.is_air(&cell) || cell.fluid.is_some())
        {
            return false;
        }

        let mut top = inlet;
        while self
            .cell(relative(top, UP))
            .is_some_and(|cell| cell.fluid.is_some())
        {
            top = relative(top, UP);
        }
        top = self.highest(top);
        let Some(cell) = self.cell(top) else {
            return true;
        };
        let Some(family) = cell.fluid.as_deref() else {
            return true;
        };
        let Some(output) = self.output_state(family, &cell) else {
            return true;
        };

        let units = self.drain(top, &cell);
        if units == 0 {
            return true;
        }
        self.cue(pos, "alexscaves:drain_start");

        // Find the bottom of the contiguous air/liquid shaft before trying
        // horizontal cells. If that level is full, ascend only under the grate.
        while self
            .cell(relative(outlet, DOWN))
            .is_some_and(|cell| self.is_air(&cell) || cell.fluid.is_some())
        {
            outlet = relative(outlet, DOWN);
        }
        let mut placed = 0;
        while placed < units && outlet.y < pos.y {
            if let Some((destination, old)) =
                self.first_outlet(outlet, family, 0, &mut HashSet::new())
            {
                if !self.write(destination, old, output) {
                    break;
                }
                self.fluids
                    .schedule_default_tick(self.world, destination, family);
                placed += 1;
            } else {
                outlet = relative(outlet, UP);
            }
        }
        if placed > 0 {
            self.cue(pos, "alexscaves:drain_stop");
        }
        true
    }

    fn cell(&self, position: Pos) -> Option<FluidCell> {
        self.build_y
            .contains(&position.y)
            .then(|| self.fluids.inspect(self.world, position))
            .flatten()
    }

    fn highest(&self, top: Pos) -> Pos {
        let mut highest = top;
        let mut visited = HashSet::from([top]);
        let mut queue = VecDeque::from([(top, 0)]);
        while let Some((position, depth)) = queue.pop_front() {
            if position.y > highest.y {
                highest = position;
            }
            if depth == HIGHEST_DEPTH {
                continue;
            }
            for face in FIND {
                let next = relative(position, face);
                if visited.insert(next)
                    && self
                        .cell(next)
                        .is_some_and(|cell| cell.fluid.is_some() && !cell.has_waterlogged_property)
                {
                    queue.push_back((next, depth + 1));
                }
            }
        }
        highest
    }

    fn drain(&self, top: Pos, root: &FluidCell) -> usize {
        let mut units = match root.fluid.as_deref() {
            // The release schedules an outlet write of exactly this flowing
            // state, even when the root's BucketPickup refuses to remove it.
            // It never promotes that flowing level to a bucketable source.
            Some(_) if root.liquid_block && !root.source => 1,
            Some(family) => usize::from(self.remove(top, root, Some(family)) == Some(true)),
            None => 0,
        };
        // The original root is handled separately. Its family selects the
        // outlet block, not the inlet walk: the first actual wet neighbour
        // fixes that family for the remaining breadth-first work.
        let mut family = None;
        let mut removed = 0;
        let mut visited = HashSet::from([top]);
        let mut queue = VecDeque::from([(top, 0)]);
        let mut initial = true;
        while let Some((position, depth)) = queue.pop_front() {
            // The first root was handled above. A failed ordinary liquid
            // pickup remains wet when dequeued again, so the released root
            // branch counts it as well. A dry slab does not have fluid here.
            if !initial
                && let Some(cell) = self.cell(position)
                && cell.fluid.is_some()
                && let Some(pickup) = self.released_vanilla_pickup(&cell)
            {
                units +=
                    usize::from(self.count_released_pickup(position, &cell, pickup) == Some(true));
            }
            initial = false;

            for face in HORIZONTAL {
                let next = relative(position, face);
                let Some(cell) = self.cell(next) else {
                    visited.insert(next);
                    continue;
                };
                let pickup = self.released_vanilla_pickup(&cell);
                // The original ordinary pickup branches can revisit an
                // unchanged cell. Keep the bounded legacy walk for all
                // other (not class-proven) carriers.
                if pickup.is_none() && !visited.insert(next) {
                    continue;
                }
                if let (Some(fluid), Some(family)) = (cell.fluid.as_deref(), family.as_deref())
                    && fluid != family
                {
                    continue;
                }
                let counted = match pickup {
                    Some(pickup) => self.count_released_pickup(next, &cell, pickup),
                    None => self.remove(next, &cell, family.as_deref()),
                };
                if let Some(source) = counted {
                    if family.is_none() {
                        family = cell.fluid;
                    }
                    units += usize::from(source);
                    removed += 1;
                    if depth < INLET_DEPTH {
                        queue.push_back((next, depth + 1));
                    }
                }
            }
            // It finishes all four neighbours of the current dequeued cell
            // and stops only after strictly more than 64 neighbour changes.
            if removed > MAX_REMOVED {
                break;
            }
        }
        units
    }

    fn released_vanilla_pickup(&self, cell: &FluidCell) -> Option<ReleasedPickup> {
        let description = self.content.describe_state(cell.state)?;
        let id = description.split('[').next()?;
        if cell.has_waterlogged_property
            && RELEASED_VANILLA_SLABS.binary_search(&id).is_ok()
            && ((!cell.waterlogged && cell.fluid.is_none())
                || (cell.waterlogged
                    && cell.source
                    && cell.fluid.as_deref() == Some("minecraft:water")))
        {
            Some(ReleasedPickup::Slab)
        } else if cell.liquid_block
            && matches!(
                (id, cell.fluid.as_deref()),
                ("minecraft:water", Some("minecraft:water"))
                    | ("minecraft:lava", Some("minecraft:lava"))
            )
        {
            Some(ReleasedPickup::Liquid)
        } else {
            None
        }
    }

    fn count_released_pickup(
        &self,
        pos: Pos,
        cell: &FluidCell,
        pickup: ReleasedPickup,
    ) -> Option<bool> {
        match pickup {
            // SimpleWaterloggedBlock always increments the neighbour count
            // and sets waterlogged=false. An already dry slab is unchanged.
            ReleasedPickup::Slab if !cell.waterlogged => Some(true),
            // LiquidBlock implements BucketPickup. Nonzero LEVEL refuses
            // pickup without changing the cell; Drain still counts it.
            ReleasedPickup::Liquid if !cell.source => Some(true),
            _ => self.remove(pos, cell, cell.fluid.as_deref()).map(|_| true),
        }
    }

    /// Work on the actual wet/replaceable cells of existing other carriers.
    /// Do not apply Java pickup semantics without an exact class mapping.
    fn remove(&self, pos: Pos, cell: &FluidCell, family: Option<&str>) -> Option<bool> {
        if let (Some(fluid), Some(family)) = (cell.fluid.as_deref(), family)
            && fluid != family
        {
            return None;
        }
        let state = self.content.describe_state(cell.state)?;
        let id = state.split('[').next()?;
        let breaks = tags::require().ok()?.contains("block", BREAKS, id);
        let (replacement, loot) = if cell.has_waterlogged_property && cell.waterlogged {
            (
                self.content
                    .state(&state.replace("waterlogged=true", "waterlogged=false"))?,
                None,
            )
        } else if breaks {
            // The host also marks submerged kelp and seagrass as liquid.
            // The release tag still harvests the plant instead of discarding it.
            (self.air, Some(self.world.block_drops(pos, None)?))
        } else if cell.liquid_block {
            (self.air, None)
        } else {
            return None;
        };
        if !self.write(pos, cell.state, replacement) {
            return None;
        }
        if let (Some(loot), Ok(ground)) = (loot, stacks::require()) {
            for stack in loot {
                ground.spawn(self.world, center(pos), [0.0; 3], &stack);
            }
        }
        Some(cell.source)
    }

    fn first_outlet(
        &self,
        pos: Pos,
        family: &str,
        depth: u8,
        visited: &mut HashSet<Pos>,
    ) -> Option<(Pos, u32)> {
        if depth == FILL_DEPTH || !visited.insert(pos) {
            return None;
        }
        let here = self.cell(pos)?;
        if self.can_fill(&here) {
            return Some((pos, here.state));
        }
        for face in FILL {
            let next = relative(pos, face);
            if let Some(cell) = self.cell(next) {
                if self.can_fill(&cell) {
                    return Some((next, cell.state));
                }
                if cell.fluid.as_deref() == Some(family)
                    && let Some(found) = self.first_outlet(next, family, depth + 1, visited)
                {
                    return Some(found);
                }
            }
            visited.insert(next);
        }
        None
    }

    fn is_air(&self, cell: &FluidCell) -> bool {
        self.air == cell.state
            || self.content.describe_state(cell.state).is_some_and(|id| {
                matches!(id.as_str(), "minecraft:cave_air" | "minecraft:void_air")
            })
    }

    fn can_fill(&self, cell: &FluidCell) -> bool {
        self.is_air(cell) || (cell.fluid.is_some() && !cell.source)
    }

    fn output_state(&self, family: &str, cell: &FluidCell) -> Option<u32> {
        // Embedded fluid leaves its carrier behind or harvests a tagged
        // plant. Neither a waterlogged slab nor kelp is itself the output.
        let block = if matches!(family, "minecraft:water" | "minecraft:lava") {
            family.to_owned()
        } else {
            fluid_world::require_native()
                .ok()?
                .definition(family)?
                .block
        };
        let description = self.content.describe_state(cell.state)?;
        if description.split('[').next() == Some(block.as_str()) {
            Some(cell.state)
        } else {
            self.content.state(&format!("{block}[level=0]"))
        }
    }

    fn write(&self, position: Pos, expected: u32, state: u32) -> bool {
        self.world.compare_transition(
            BlockUpdate {
                position,
                state,
                flags: UPDATE_ALL,
            },
            expected,
            None,
        )
    }

    fn cue(&self, pos: Pos, sound: &str) {
        if let Ok(fx) = effects::require() {
            fx.play_sound(
                self.world,
                center(pos),
                sound,
                SOUND_BLOCKS,
                1.5,
                0.8 + self.world.random_float().unwrap_or(0.5) * 0.4,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RELEASED_VANILLA_SLABS;

    #[test]
    fn released_slab_class_table_is_sorted_and_explicit() {
        assert_eq!(RELEASED_VANILLA_SLABS.len(), 57);
        assert!(
            RELEASED_VANILLA_SLABS
                .windows(2)
                .all(|pair| pair[0] < pair[1])
        );
        assert!(
            RELEASED_VANILLA_SLABS
                .binary_search(&"minecraft:oak_slab")
                .is_ok()
        );
        assert!(
            RELEASED_VANILLA_SLABS
                .binary_search(&"minecraft:cut_copper_slab")
                .is_ok()
        );
        assert!(
            RELEASED_VANILLA_SLABS
                .binary_search(&"minecraft:oak_fence")
                .is_err()
        );
        assert!(
            RELEASED_VANILLA_SLABS
                .binary_search(&"alexscaves:pewen_slab")
                .is_err()
        );
    }
}
