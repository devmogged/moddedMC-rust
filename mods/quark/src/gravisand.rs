//! Redstone activation and neighboring-block propagation for Gravisand.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::UNLOADED_STATE,
    block_ticks::{self, BlockTicks, ScheduledBlock},
    content::{Content, World, WorldExtension},
};

use crate::module_enabled;

pub(crate) const ID: &str = "quark:gravisand";
const DELAY: u32 = 2;
const NEIGHBORS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

static TICKS: OnceLock<BlockTicks> = OnceLock::new();

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    if module_enabled("gravisand.json") {
        content.require_extension(WorldExtension::FallingBlock)?;
        content.require_extension(WorldExtension::FallingBlockUpward)?;
        content.require_extension(WorldExtension::NeighborSignal)?;
        content.require_comparator_output()?;
        let ticks = block_ticks::require()?;
        ticks.require_neighbor()?;
        let _ = TICKS.set(ticks);
    }
    Ok(())
}

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Some(ticks) = TICKS.get().copied() {
        content.set_comparator_output(reg, ID, 15)?;
        ticks.register::<Gravisand>(reg, ID)?;
    }
    Ok(())
}

fn check_redstone(world: World<'_>, pos: Pos, _state: u32) {
    if let Some(ticks) = TICKS.get()
        && world.has_neighbor_signal(pos)
    {
        ticks.schedule(world, pos, DELAY);
    }
}

struct Gravisand;

impl ScheduledBlock for Gravisand {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(check_redstone);
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(check_redstone);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let Some(ticks) = TICKS.get().copied() else {
            return;
        };
        // Down takes precedence. A neighbor already queued by a jump can move unpowered.
        if world
            .fall_block(pos, state)
            .or_else(|| world.fall_block_upward(pos, state))
            .is_none()
        {
            return;
        }
        let neighbors = NEIGHBORS.map(|[dx, dy, dz]| Pos {
            x: pos.x + dx,
            y: pos.y + dy,
            z: pos.z + dz,
        });
        let mut states = [UNLOADED_STATE; NEIGHBORS.len()];
        world.read(&neighbors, &mut states);
        for (neighbor, current) in neighbors.into_iter().zip(states) {
            if current == state {
                ticks.schedule(world, neighbor, DELAY);
            }
        }
    }
}
