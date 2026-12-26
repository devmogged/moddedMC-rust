use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::ShapeBox,
    block_fire,
    block_physics::{self, PistonReaction, StatePredicates},
    content::{Block, Content, NeighborShape, Placement, State, World},
    fluid_world::{self, FluidWorld},
    interaction::{self, BlockItemPlaced, InteractionExtension, PlayerWillDestroy},
};
use serde::Deserialize;

use crate::crops::{at, offset, update};

pub(super) const IDS: [&str; 3] = [
    "farmersdelight:tatami",
    "farmersdelight:full_tatami_mat",
    "farmersdelight:half_tatami_mat",
];
const SOLID: &str = IDS[0];
const FULL: &str = IDS[1];
const HALF: &str = IDS[2];
const NAMES: [&str; 3] = ["Tatami", "Full Tatami Mat", "Half Tatami Mat"];
const BLOCKSTATES: [&str; 3] = [
    include_str!("../resources/assets/farmersdelight/blockstates/tatami.json"),
    include_str!("../resources/assets/farmersdelight/blockstates/full_tatami_mat.json"),
    include_str!("../resources/assets/farmersdelight/blockstates/half_tatami_mat.json"),
];
// The first four entries follow yaw in ninety degree steps starting at south.
const DIRECTIONS: [&str; 6] = ["south", "west", "north", "east", "down", "up"];
const OFFSETS: [[i32; 3]; 6] = [
    [0, 0, 1],
    [-1, 0, 0],
    [0, 0, -1],
    [1, 0, 0],
    [0, -1, 0],
    [0, 1, 0],
];
const OPPOSITE: [usize; 6] = [2, 3, 0, 1, 5, 4];
const PLACEMENT_FACES: [usize; 6] = [4, 5, 2, 0, 1, 3];
const MAT: &[ShapeBox] = &[ShapeBox {
    min: [0, 0, 0],
    max: [16, 2, 16],
}];
static FLUIDS: OnceLock<FluidWorld> = OnceLock::new();

#[derive(Deserialize)]
struct Blockstates {
    variants: std::collections::BTreeMap<String, Model>,
}

#[derive(Deserialize)]
struct Model {
    model: String,
    #[serde(default)]
    x: i16,
    #[serde(default)]
    y: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Variant {
    block: &'static str,
    facing: usize,
    secondary: bool,
}

struct States {
    variants: HashMap<u32, Variant>,
    empty: [Option<u32>; 3],
}
static STATES: OnceLock<States> = OnceLock::new();

#[derive(Clone, Copy)]
enum Neighbor {
    Unloaded,
    Loaded(Option<Variant>),
}

impl Variant {
    fn properties(self) -> String {
        let facing = DIRECTIONS[self.facing];
        match self.block {
            SOLID => format!("facing={facing},paired={}", self.secondary),
            FULL => format!(
                "facing={facing},part={}",
                if self.secondary { "head" } else { "foot" }
            ),
            _ => format!("facing={facing}"),
        }
    }

    fn state(self) -> Option<u32> {
        crate::CONTENT
            .get()?
            .state(&format!("{}[{}]", self.block, self.properties()))
    }

    fn at_partner(self, pos: Pos) -> Pos {
        let facing = if self.block == FULL && self.secondary {
            OPPOSITE[self.facing]
        } else {
            self.facing
        };
        let [x, y, z] = OFFSETS[facing];
        offset(pos, x, y, z)
    }

    // TatamiBlock and TatamiMatBlock only inspect the changed face. A
    // side update isn't evidence that a partner in another chunk is gone.
    fn after_neighbor(self, pos: Pos, changed: Pos, neighbor: Neighbor) -> Option<Self> {
        let Neighbor::Loaded(neighbor) = neighbor else {
            return Some(self);
        };
        if self.at_partner(pos) != changed {
            return Some(self);
        }
        match self.block {
            SOLID if self.secondary && neighbor.is_none_or(|other| other.block != SOLID) => {
                Some(Self {
                    secondary: false,
                    ..self
                })
            }
            FULL if neighbor
                .is_none_or(|other| other.block != FULL || other.secondary == self.secondary) =>
            {
                None
            }
            _ => Some(self),
        }
    }
}

fn states() -> Option<&'static States> {
    if let Some(states) = STATES.get() {
        return Some(states);
    }
    let content = crate::CONTENT.get()?;
    let air = content.state("minecraft:air")?;
    Some(STATES.get_or_init(|| {
        let mut variants = HashMap::new();
        for block in IDS {
            for facing in 0..if block == SOLID { 6 } else { 4 } {
                for secondary in [false, true]
                    .into_iter()
                    .take(if block == HALF { 1 } else { 2 })
                {
                    let variant = Variant {
                        block,
                        facing,
                        secondary,
                    };
                    if let Some(state) = variant.state() {
                        variants.insert(state, variant);
                    }
                }
            }
        }
        States {
            variants,
            empty: [
                Some(air),
                content.state("minecraft:cave_air"),
                content.state("minecraft:void_air"),
            ],
        }
    }))
}

fn variant(state: u32) -> Option<Variant> {
    states()?.variants.get(&state).copied()
}

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    interaction::require()?.require_extension(InteractionExtension::PlayerWillDestroy)?;
    block_physics::require()?.require_state_predicates()?;
    let _ = FLUIDS.set(fluid_world::require()?);
    Ok(())
}

pub(super) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let invalid = RegistrationError::InvalidDefinition;
    let fire = block_fire::require().map_err(|_| invalid)?;
    let physics = block_physics::require().map_err(|_| invalid)?;
    for (index, (id, display_name)) in IDS.into_iter().zip(NAMES).enumerate() {
        let models =
            serde_json::from_str::<Blockstates>(BLOCKSTATES[index]).map_err(|_| invalid)?;
        let shape = if id == SOLID { &[] } else { MAT };
        let mut states: Vec<_> = models
            .variants
            .iter()
            .map(|(properties, model)| State {
                properties,
                physical: "minecraft:white_wool",
                model: &model.model,
                rotating_model: "",
                x: model.x,
                y: model.y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape,
            })
            .collect();
        let default = match id {
            SOLID => "facing=down,paired=false",
            FULL => "facing=north,part=foot",
            _ => "facing=north",
        };
        let index = states
            .iter()
            .position(|state| state.properties == default)
            .ok_or(invalid)?;
        states.swap(0, index);
        let path = id.trim_start_matches("farmersdelight:");
        content.add_block(
            reg,
            &Block {
                id,
                display_name,
                entity: "",
                item_model: &format!("farmersdelight:item/{path}"),
                states: &states,
            },
            Some(crate::place_block),
        )?;
        fire.set(reg, id, 30, 60, true, false)?;
        if id != SOLID {
            physics.set(reg, id, 0.3, 0.3, false, "minecraft:white_wool")?;
            for state in states {
                physics.set_state_predicates(
                    reg,
                    &format!("{id}[{}]", state.properties),
                    StatePredicates {
                        piston: (id == HALF).then_some(PistonReaction::Destroy),
                        solid_render: Some(false),
                        can_occlude: Some(false),
                        ..StatePredicates::default()
                    },
                )?;
            }
        }
    }
    interaction::require()
        .map_err(|_| invalid)?
        .on_player_will_destroy(reg, creative_break)
}

fn supported(world: World<'_>, pos: Pos) -> Option<bool> {
    Some(
        !states()?
            .empty
            .contains(&Some(at(world, offset(pos, 0, -1, 0))?)),
    )
}

fn replaceable(world: World<'_>, pos: Pos) -> Option<u32> {
    let cell = FLUIDS.get()?.inspect(world, pos)?;
    cell.replaceable.then_some(cell.state)
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let current = variant(context.state)?;
    let block = current.block;
    let facing = match block {
        SOLID => *PLACEMENT_FACES.get(usize::from(context.face))?,
        _ => {
            let forward = ((context.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
            if block == HALF {
                OPPOSITE[forward]
            } else {
                forward
            }
        }
    };
    let mut choice = Variant {
        block,
        facing,
        secondary: false,
    };
    let partner = choice.at_partner(context.position);
    if block == SOLID && !context.sneak {
        choice.secondary = at(context.world, partner)
            .and_then(variant)
            .is_some_and(|part| part.block == SOLID && !part.secondary);
    }
    if block == FULL {
        replaceable(context.world, partner)?;
        if supported(context.world, partner) != Some(true) {
            return None;
        }
    }
    choice.state()
}

pub(super) fn can_survive(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    (variant(state)?.block != SOLID)
        .then(|| supported(world, pos))
        .flatten()
}

pub(super) fn placed(context: &BlockItemPlaced<'_>) -> Option<()> {
    let part = variant(context.state)?;
    let pos = part.at_partner(context.position);
    if part.block == SOLID && part.secondary {
        let old = at(context.world, pos)?;
        let partner = variant(old)?;
        if partner.block != SOLID || partner.secondary {
            return None;
        }
        let next = Variant {
            facing: OPPOSITE[part.facing],
            ..part
        }
        .state()?;
        return context.world.compare_state(pos, old, next).then_some(());
    }
    if part.block == FULL && !part.secondary {
        let old = replaceable(context.world, pos)?;
        let head = Variant {
            secondary: true,
            ..part
        }
        .state()?;
        return context
            .world
            .compare_transition(update(pos, head), old, None)
            .then_some(());
    }
    None
}

fn creative_break(args: &PlayerWillDestroy<'_>) {
    if !args.creative {
        return;
    }
    let Some(part) = variant(args.state) else {
        return;
    };
    if part.block != FULL || part.secondary {
        return;
    }
    let pos = part.at_partner(args.position);
    if at(args.world, pos)
        .and_then(variant)
        .is_some_and(|other| other.block == FULL && other.secondary)
    {
        args.world.destroy(pos, false);
    }
}

pub(super) fn neighbor_shape(query: &NeighborShape<'_>) -> Option<u32> {
    // The host has already applied can_survive to both mat sizes. Return
    // air for a broken pair so the normal head-only loot rule runs once.
    let part = variant(query.state)?;
    let neighbor = if query.neighbor_state == moddedmc_api::abi::UNLOADED_STATE {
        Neighbor::Unloaded
    } else {
        Neighbor::Loaded(variant(query.neighbor_state))
    };
    match part.after_neighbor(query.position, query.neighbor_position, neighbor) {
        Some(next) if next != part => next.state(),
        Some(_) => Some(query.state),
        None => states()?.empty[0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_blocks_only_unpair_on_the_partner_face() {
        let pos = Pos {
            x: 15,
            y: 66,
            z: 15,
        };
        for facing in 0..6 {
            let part = Variant {
                block: SOLID,
                facing,
                secondary: true,
            };
            let unpaired = Variant {
                secondary: false,
                ..part
            };
            for [x, y, z] in OFFSETS {
                let changed = offset(pos, x, y, z);
                let expected = if changed == part.at_partner(pos) {
                    unpaired
                } else {
                    part
                };
                assert_eq!(
                    part.after_neighbor(pos, changed, Neighbor::Loaded(None)),
                    Some(expected)
                );
                assert_eq!(
                    part.after_neighbor(pos, changed, Neighbor::Unloaded),
                    Some(part)
                );
                assert_eq!(
                    part.after_neighbor(pos, changed, Neighbor::Loaded(Some(unpaired))),
                    Some(part)
                );
                assert_eq!(
                    unpaired.after_neighbor(pos, changed, Neighbor::Loaded(None)),
                    Some(unpaired)
                );
            }
        }
    }

    #[test]
    fn a_full_mat_checks_only_the_opposite_part_in_its_own_direction() {
        let pos = Pos {
            x: 15,
            y: 66,
            z: 15,
        };
        let east = pos.offset(1, 0, 0);
        let west = pos.offset(-1, 0, 0);
        let foot = Variant {
            block: FULL,
            facing: 3,
            secondary: false,
        };
        let head = Variant {
            secondary: true,
            ..foot
        };
        let half = Variant {
            block: HALF,
            ..foot
        };
        for (part, other, partner, side) in [(foot, head, east, west), (head, foot, west, east)] {
            assert_eq!(
                part.after_neighbor(pos, side, Neighbor::Loaded(None)),
                Some(part)
            );
            assert_eq!(
                part.after_neighbor(pos, partner, Neighbor::Unloaded),
                Some(part)
            );
            assert_eq!(
                part.after_neighbor(pos, partner, Neighbor::Loaded(Some(other))),
                Some(part)
            );
            assert_eq!(
                part.after_neighbor(pos, partner, Neighbor::Loaded(Some(part))),
                None
            );
            assert_eq!(
                part.after_neighbor(pos, partner, Neighbor::Loaded(Some(half))),
                None
            );
            assert_eq!(
                part.after_neighbor(pos, partner, Neighbor::Loaded(None)),
                None
            );
        }
        assert_eq!(
            half.after_neighbor(pos, east, Neighbor::Loaded(None)),
            Some(half)
        );
        assert_eq!(
            half.after_neighbor(pos, east, Neighbor::Unloaded),
            Some(half)
        );
    }
}
