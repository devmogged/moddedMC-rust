//! The Nuclear Furnace's two-by-two-by-two footprint from 2.0.2.

mod criticality;
mod failure;
pub(crate) mod processing;
mod recipes;

pub(crate) use processing::{on_changes, use_block};
pub(crate) use recipes::Book;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{BlockUpdate, NeighborShape, World, WorldExtension},
    entities::{self, Entity},
    interaction::{self, InteractionExtension},
    loaded_volume,
};

pub(crate) const CORE: &str = crate::release_machine_owners::NUCLEAR_FURNACE[0];
const COMPONENT: &str = "alexscaves:nuclear_furnace_component";
const CUBE_SIZE: usize = 8;
const FACINGS: [&str; 4] = ["north", "east", "south", "west"];

struct States {
    air: u32,
    inactive: u32,
    active: u32,
    cores: [u32; FACINGS.len()],
}

static STATES: OnceLock<Option<States>> = OnceLock::new();

pub(crate) fn require(content: moddedmc_api::content::Content) -> Result<(), InterfaceUnavailable> {
    entities::require()?;
    interaction::require()?.require_extension(InteractionExtension::PlayerPlaced)?;
    loaded_volume::require_cell_replace()?;
    content.require_extension(WorldExtension::Signal)?;
    failure::require(content)?;
    processing::require(content)
}

pub(crate) fn register(
    content: moddedmc_api::content::Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_player_placed(registry, placed)?;
    recipes::publish_guide(registry)?;
    processing::register(content, registry)
}

fn states() -> Option<&'static States> {
    STATES
        .get_or_init(|| {
            let content = crate::CONTENT.get()?;
            let [Some(north), Some(east), Some(south), Some(west)] =
                FACINGS.map(|facing| content.state(&format!("{CORE}[facing={facing}]")))
            else {
                return None;
            };
            Some(States {
                air: content.state("minecraft:air")?,
                inactive: content.state(&format!("{COMPONENT}[active=false]"))?,
                active: content.state(&format!("{COMPONENT}[active=true]"))?,
                cores: [north, east, south, west],
            })
        })
        .as_ref()
}

pub(super) fn is_core(state: u32) -> bool {
    states().is_some_and(|states| states.cores.contains(&state))
}

pub(super) fn is_critical(world: World<'_>, pos: Pos) -> bool {
    #[derive(serde::Deserialize)]
    struct Waste {
        #[serde(rename = "Waste", default)]
        amount: i32,
    }
    world.entity_snapshot(pos).is_some_and(|snapshot| {
        is_core(snapshot.state)
            && fastnbt::from_bytes::<Waste>(&snapshot.nbt)
                .is_ok_and(|waste| criticality::level(waste.amount) >= 2)
    })
}

fn placed(world: World<'_>, player: Entity<'_>, at: Pos, state: u32) {
    let Some(states) = states().filter(|s| state == s.inactive) else {
        return;
    };
    let Some(view) = player.view() else { return };
    let corner = find_unbuilt_corner(world, at, states.inactive);
    let positions = footprint(corner, 1);
    if read(world, &positions) != [states.inactive; CUBE_SIZE] {
        return;
    }

    let facing = (view.yaw / 90.0 + 0.5).floor() as i32;
    let core = states.cores[facing.rem_euclid(FACINGS.len() as i32) as usize];
    let updates = positions.map(|position| BlockUpdate {
        position,
        state: if position == corner {
            core
        } else {
            states.active
        },
        flags: abi::UPDATE_CLIENTS | abi::UPDATE_KNOWN_SHAPE,
    });
    if world.write(&updates) != CUBE_SIZE {
        if let Ok(cells) = loaded_volume::require_cell_replace() {
            for update in &updates {
                cells.replace_state(world, update.position, update.state, states.inactive);
            }
        }
        return;
    }
    for position in positions {
        world.update_neighbors(position);
    }
}

fn find_unbuilt_corner(world: World<'_>, mut pos: Pos, inactive: u32) -> Pos {
    // The release starts the Y and Z loops at -1, allowing two scans along each.
    for (offset, length) in [([-1, 0, 0], 1), ([0, -1, 0], 2), ([0, 0, -1], 2)] {
        for _ in 0..length {
            let next = shift(pos, offset);
            if read(world, &[next])[0] != inactive {
                break;
            }
            pos = next;
        }
    }
    pos
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let intact = structurally_survives(world, pos, state)?;
    // The host checks survival before dispatching the shape callback. Keep only
    // the actual critical preimage until its scheduled failure can settle the
    // whole machine and its contents. A hypothetical active placement must
    // still satisfy the ordinary structural predicate.
    Some(intact || existing_critical_core(world, pos, state).is_some())
}

fn structurally_survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let states = states()?;
    if states.cores.contains(&state) {
        return Some(complete(world, pos, states));
    }
    if state != states.active {
        return (state == states.inactive).then_some(true);
    }
    let (corner, unloaded) = adjacent_core(world, pos, states);
    Some(corner.map_or_else(|| unloaded, |corner| complete(world, corner, states)))
}

fn adjacent_core(world: World<'_>, pos: Pos, states: &States) -> (Option<Pos>, bool) {
    let positions = footprint(pos, -1);
    let candidates = read(world, &positions);
    let corner = candidates.iter().position(|s| states.cores.contains(s));
    (
        corner.map(|index| positions[index]),
        candidates.contains(&abi::UNLOADED_STATE),
    )
}

fn core_at(world: World<'_>, pos: Pos, state: u32) -> Option<Pos> {
    let states = states()?;
    if states.cores.contains(&state) {
        Some(pos)
    } else if state == states.active {
        adjacent_core(world, pos, states).0
    } else {
        None
    }
}

fn existing_critical_core(world: World<'_>, pos: Pos, state: u32) -> Option<Pos> {
    if read(world, &[pos])[0] != state {
        return None;
    }
    core_at(world, pos, state).filter(|core| is_critical(world, *core))
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) -> Option<u32> {
    if structurally_survives(update.world, update.position, update.state)? {
        return None;
    }
    if let Some(core) = existing_critical_core(update.world, update.position, update.state) {
        // The native shape callback is not a mutation checkpoint. Explicitly
        // retain the current preimage and let its scheduled tick settle the loss.
        processing::schedule(update.world, core);
        return Some(update.state);
    }
    Some(states()?.air)
}

fn complete(world: World<'_>, corner: Pos, states: &States) -> bool {
    read(world, &footprint(corner, 1))[1..]
        .iter()
        .all(|&state| state == states.active || state == abi::UNLOADED_STATE)
}

fn footprint(origin: Pos, sign: i32) -> [Pos; CUBE_SIZE] {
    std::array::from_fn(|i| {
        shift(
            origin,
            [
                (i & 1) as i32 * sign,
                ((i >> 1) & 1) as i32 * sign,
                ((i >> 2) & 1) as i32 * sign,
            ],
        )
    })
}

fn shift(pos: Pos, [x, y, z]: [i32; 3]) -> Pos {
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

fn read<const N: usize>(world: World<'_>, positions: &[Pos; N]) -> [u32; N] {
    let mut states = [abi::UNLOADED_STATE; N];
    world.read(positions, &mut states);
    states
}
