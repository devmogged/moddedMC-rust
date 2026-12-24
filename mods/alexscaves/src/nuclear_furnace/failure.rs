//! The released Nuclear Furnace's separate automatic and disturbed outcomes.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{self, RegisteredCloudSpec},
    block_output::{self, CellEdit},
    content::{Content, EntitySnapshot, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, EntityChange, SET_MOTION},
    mobs::{self, Mobs, MobsExtension},
};

use super::{States, complete, criticality, footprint, is_core, processing, read, states};

const MAX_WASTE: i32 = 1_000;
const FALLOUT: &str = "alexscaves:unrefined_waste";
const FALLOUT_COUNT: usize = 10;
const CLOUD: RegisteredCloudSpec = RegisteredCloudSpec {
    color: 7_853_582,
    effect_ticks: 9_600,
    lifetime: 12_000,
    radius: 8.,
    wait: 3,
    reapply: 20,
    // Released code clears waste before it derives the effect amplifier.
    amplifier: 0,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Automatic,
    Disturbed,
}

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    block_output::require()?.require_multi_cell_break()?;
    effects::require()?.require_registered_cloud()?;
    entities::require()?.require_extension(EntitiesExtension::Movement)?;
    content.require_extension(WorldExtension::RandomDistributions)?;
    mobs::require()?.require_extension(MobsExtension::FallingBlockPreflight)
}

pub(super) const fn overfull(waste: i32) -> bool {
    waste >= MAX_WASTE
}

pub(super) fn pending(world: World<'_>, core: Pos, waste: i32) -> Option<Mode> {
    if overfull(waste) {
        Some(Mode::Automatic)
    } else if criticality::level(waste) >= 2 && !complete(world, core, states()?) {
        Some(Mode::Disturbed)
    } else {
        None
    }
}

pub(super) fn settle(world: World<'_>, core: Pos, mode: Mode) -> bool {
    settle_inner(world, core, mode).is_some()
}

fn settle_inner(world: World<'_>, core: Pos, mode: Mode) -> Option<()> {
    let states = states()?;
    let snapshot = world.entity_snapshot(core)?;
    if !is_core(snapshot.state)
        || pending(world, core, processing::saved_waste(&snapshot.nbt)?) != Some(mode)
    {
        return None;
    }
    let outputs = block_output::require().ok()?;
    let mobs = mobs::require().ok()?;
    let actors = entities::require().ok()?;
    let effects = effects::require().ok()?;
    let state = crate::CONTENT.get()?.state(FALLOUT)?;
    let exhaust = exhaust(core);
    let fallout = fallout_plan(world, mobs, state, exhaust)?;
    let cargo = processing::failure_contents(&snapshot.nbt)?;
    let cargo: Vec<_> = cargo.iter().map(Vec::as_slice).collect();
    let positions = footprint(core, 1);
    let observed = read(world, &positions);
    let shells = shell_preimages(world, &positions, &observed, states.active);
    let cells = removal_cells(positions, observed, &shells, states, &snapshot)?;
    if !outputs.break_cells(world, &cells, 0, &cargo, None) {
        return None;
    }

    // CAS removed the exact shell and queued its real contents once. Fallout
    // is new native block physics, not ten invented input block cells.
    for p in fallout {
        if let Some(id) = mobs.spawn_falling_block(world, p, state) {
            actors.with_entity(world, id, |falling| {
                falling.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: outward(exhaust, p),
                    ..EntityChange::default()
                });
            });
        }
    }
    let [x, y, z] = exhaust;
    match mode {
        Mode::Automatic => crate::nucleeper::blast::launch_furnace(world, [x, y - 1.5, z]),
        Mode::Disturbed => effects.spawn_registered_cloud(
            world,
            [x, y - 1.0, z],
            crate::radiation::IRRADIATED,
            &CLOUD,
        ),
    };
    Some(())
}

fn shell_preimages(
    world: World<'_>,
    positions: &[Pos; super::CUBE_SIZE],
    observed: &[u32; super::CUBE_SIZE],
    active: u32,
) -> [Option<EntitySnapshot>; super::CUBE_SIZE] {
    std::array::from_fn(|index| {
        if index != 0 && observed[index] == active {
            world.entity_snapshot(positions[index])
        } else {
            None
        }
    })
}

fn removal_cells<'a>(
    positions: [Pos; super::CUBE_SIZE],
    observed: [u32; super::CUBE_SIZE],
    shells: &'a [Option<EntitySnapshot>; super::CUBE_SIZE],
    states: &States,
    snapshot: &'a EntitySnapshot,
) -> Option<Vec<CellEdit<'a>>> {
    if observed.contains(&abi::UNLOADED_STATE) || observed[0] != snapshot.state {
        return None;
    }

    let mut cells = Vec::with_capacity(positions.len());
    cells.push(CellEdit {
        position: positions[0],
        state: snapshot.state,
        incarnation: snapshot.incarnation,
        expected: Some(&snapshot.nbt),
        replacement_state: states.air,
        replacement: None,
    });
    for ((position, state), shell) in positions.into_iter().zip(observed).zip(shells).skip(1) {
        if state != states.active {
            continue;
        }
        if shell
            .as_ref()
            .is_some_and(|snapshot| snapshot.state != state)
        {
            return None;
        }
        cells.push(CellEdit {
            position,
            state,
            incarnation: shell.as_ref().map_or(0, |snapshot| snapshot.incarnation),
            expected: shell.as_ref().map(|snapshot| snapshot.nbt.as_slice()),
            replacement_state: states.air,
            replacement: None,
        });
    }
    Some(cells)
}

fn fallout_plan(
    world: World<'_>,
    mobs: Mobs,
    state: u32,
    exhaust: [f64; 3],
) -> Option<[[f64; 3]; FALLOUT_COUNT]> {
    if !mobs.can_spawn_falling_block(world, state, None)? {
        return None;
    }
    let [x, y, z] = exhaust;
    // Probe source-height cells for the whole possible horizontal footprint.
    // Offsets are [-3, 3), so +2 is the final candidate column. Probing at
    // the valid core height avoids treating above-ceiling air as an unloaded chunk.
    for dx in [-3., 2.] {
        for dz in [-3., 2.] {
            if read(world, &[Pos::from_coords([x + dx, y - 1., z + dz])])[0] == abi::UNLOADED_STATE
            {
                return None;
            }
        }
    }
    let mut plan = [[0.; 3]; FALLOUT_COUNT];
    for point in &mut plan {
        *point = [
            x + f64::from(world.random_float()? * 6. - 3.),
            y + f64::from(world.random_float()? * 3.),
            z + f64::from(world.random_float()? * 6. - 3.),
        ];
    }
    Some(plan)
}

#[allow(clippy::cast_precision_loss)]
fn exhaust(core: Pos) -> [f64; 3] {
    // The release casts each coordinate to float before adding 1.
    [core.x, core.y, core.z].map(|coordinate| f64::from(coordinate as f32 + 1.))
}

fn outward(origin: [f64; 3], point: [f64; 3]) -> [f64; 3] {
    let direction: [f64; 3] = std::array::from_fn(|axis| point[axis] - origin[axis]);
    let length = direction
        .into_iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();

    if length < 1e-4 {
        [0.; 3]
    } else {
        direction.map(|value| (value / length) * 0.75)
    }
}

#[cfg(test)]
mod tests {
    use super::{exhaust, outward, overfull};
    use moddedmc_api::Pos;

    #[test]
    fn real_failure_band_and_detached_fallout_motion_match_the_release() {
        assert!(!overfull(999));
        assert!(overfull(1_000));
        let origin = exhaust(Pos { x: -3, y: 63, z: 5 });
        assert_eq!(origin, [-2., 64., 6.]);
        assert_eq!(outward(origin, [-5., 64., 6.]), [-0.75, 0., 0.]);
        assert_eq!(outward(origin, origin), [0.; 3]);
    }
}
