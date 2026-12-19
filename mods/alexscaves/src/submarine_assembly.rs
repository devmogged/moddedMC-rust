//! EnigmaticEngineBlockEntity's rotating 3x3x3 release multiblock.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{BlockUpdate, UPDATE_ALL},
    block_ticks::{self, ScheduledBlock},
    content::{Content, ContentEvent, LOADED, STATE_CHANGED, World, WorldExtension},
    tags,
};

const ENGINE: &str = "alexscaves:enigmatic_engine";
const GLASS: &str = "alexscaves:depth_glass";
const COPPER: &str = "alexscaves:submarine_assembly_blocks";
const FACINGS: [([i32; 2], f32); 4] = [
    ([0, -1], 180.0),
    ([1, 0], -90.0),
    ([0, 1], 0.0),
    ([-1, 0], 90.0),
];

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CompareTransition)?;
    content.require_extension(WorldExtension::BlockEntities)?;
    content.require_extension(WorldExtension::Random)?;
    block_ticks::require()?;
    tags::require()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<Engine>(registry, ENGINE)
}

pub(crate) fn on_changes(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    let Some(engine) = content.state(ENGINE) else {
        return;
    };
    for event in events {
        if matches!(event.reason, LOADED | STATE_CHANGED) && event.state == engine {
            schedule(world, event.position, 1);
        }
    }
}

struct Engine;

impl ScheduledBlock for Engine {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(|world, pos, _| schedule(world, pos, 1));

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let Some(content) = crate::CONTENT.get() else {
            return;
        };
        if id(content, state).as_deref() != Some(ENGINE) {
            return;
        }
        if !assemble(world, pos, content)
            && let Some(random) = world.random_int(30)
        {
            // The release tests the old countdown before decrementing it.
            schedule(world, pos, 31 + random as u32);
        }
    }
}

fn schedule(world: World<'_>, pos: Pos, delay: u32) {
    if let Ok(ticks) = block_ticks::require() {
        let _ = ticks.schedule(world, pos, delay);
    }
}

fn id(content: &Content, state: u32) -> Option<String> {
    let mut description = content.describe_state(state)?;
    if let Some(index) = description.find('[') {
        description.truncate(index);
    }
    Some(description)
}

fn is_glass([x, y, z]: [i32; 3], [front_x, front_z]: [i32; 2]) -> bool {
    y >= 0 && x * front_x + z * front_z == 1
}

fn assemble(world: World<'_>, origin: Pos, content: &Content) -> bool {
    let (Some(air), Ok(tags)) = (content.state("minecraft:air"), tags::require()) else {
        return false;
    };
    let mut cells = Vec::with_capacity(27);
    for z in -1..=1 {
        for y in -1..=1 {
            for x in -1..=1 {
                let pos = Pos {
                    x: origin.x + x,
                    y: origin.y + y,
                    z: origin.z + z,
                };
                let Some(state) = world.block_state(pos) else {
                    return false;
                };
                let Some(block) = id(content, state) else {
                    return false;
                };
                cells.push(([x, y, z], pos, state, block));
            }
        }
    }
    let Some((_, yaw)) = FACINGS.into_iter().find(|(facing, _)| {
        cells.iter().all(|(offset, _, _, block)| {
            if *offset == [0; 3] {
                block == ENGINE
            } else if is_glass(*offset, *facing) {
                block == GLASS
            } else {
                tags.contains("block", COPPER, block)
            }
        })
    }) else {
        return false;
    };
    // The locked release copper and glass have no block entity to consume.
    // Refuse a datapack override that would destroy another device's inventory.
    if cells
        .iter()
        .any(|(offset, pos, _, _)| *offset != [0; 3] && world.block_entity(*pos).is_some())
    {
        return false;
    }
    let engine_nbt = world.block_entity(origin);
    let mut changed = Vec::with_capacity(cells.len());
    // Compare every original state before live editing. The engine is the last
    // cell consumed so a refusal can leave the real assembly anchor in place.
    let engine = cells.swap_remove(13);
    cells.push(engine);
    if !cells
        .iter()
        .all(|(_, pos, state, _)| world.block_state(*pos) == Some(*state))
    {
        return false;
    }
    for (_, pos, state, block) in cells {
        let current = world.block_state(pos).filter(|&current| {
            current == state || (block == GLASS && id(content, current).as_deref() == Some(GLASS))
        });
        // Removing a glass tile naturally changes its neighboring panes'
        // derived connection states. No unrelated block change is admitted.
        if !current.is_some_and(|current| transition(world, pos, current, air)) {
            restore(world, origin, air, &changed, engine_nbt.as_deref());
            return false;
        }
        changed.push((pos, state));
    }
    let at = [
        f64::from(origin.x) + 0.5,
        f64::from(origin.y) - 0.5,
        f64::from(origin.z) + 0.5,
    ];
    if crate::submarine::from_assembly(world, at, yaw) {
        return true;
    }
    restore(world, origin, air, &changed, engine_nbt.as_deref());
    false
}

fn transition(world: World<'_>, position: Pos, expected: u32, state: u32) -> bool {
    world.compare_transition(
        BlockUpdate {
            position,
            state,
            flags: UPDATE_ALL,
        },
        expected,
        None,
    )
}

fn restore(world: World<'_>, anchor: Pos, air: u32, changed: &[(Pos, u32)], engine: Option<&[u8]>) {
    for &(pos, state) in changed.iter().rev() {
        if transition(world, pos, air, state)
            && pos == anchor
            && let Some(nbt) = engine
        {
            let _ = world.restore_block_entity(pos, nbt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_valid_glass_positions_for_each_horizontal_front() {
        for (facing, _) in FACINGS {
            let mut glass = Vec::new();
            for x in -1..=1 {
                for y in -1..=1 {
                    for z in -1..=1 {
                        let cell = [x, y, z];
                        if is_glass(cell, facing) {
                            glass.push(cell);
                        }
                    }
                }
            }
            assert_eq!(glass.len(), 6);
            assert!(glass.iter().all(|p| p[1] == 0 || p[1] == 1));
            assert!(!glass.contains(&[0; 3]));
        }
    }
}
