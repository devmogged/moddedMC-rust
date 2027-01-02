use std::{collections::HashMap, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, LOADED, NEIGHBOR_CHANGED},
    block_physics,
    content::{
        Block, Content, ContentEvent, NeighborShape, Placement, State, World, WorldExtension,
        placement,
    },
    effects::{self, Effects},
    fluid_world::{self, FluidWorld},
    interaction::{BlockUseResult, UseBlock},
    native_entity::{self, Leashes},
    tags::{self, Tags},
};
use rand::Rng;

use crate::{
    HORIZONTAL_FACINGS as FACINGS,
    crops::{at, offset},
    horizontal_index,
};

pub(super) const FENCE: &str = "farmersdelight:rope_fence";
pub(super) const GATE: &str = "farmersdelight:rope_fence_gate";
const WATER: &str = "minecraft:water";
const WET: u8 = 1 << 4;
const IN_WALL: u8 = 1 << 2;
const OPEN: u8 = 1 << 3;
const POWERED: u8 = 1 << 4;
const SIDES: [(i32, i32, u8); 4] = [(0, -1, 2), (1, 0, 5), (0, 1, 3), (-1, 0, 4)];

struct Host {
    tags: Tags,
    fluids: FluidWorld,
    effects: Effects,
    leashes: Leashes,
}
static HOST: OnceLock<Host> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Variant {
    Fence(u8),
    Gate(u8),
}

impl Variant {
    fn properties(self) -> String {
        match self {
            Self::Fence(bits) => format!(
                "east={},north={},south={},waterlogged={},west={}",
                bits & 2 != 0,
                bits & 1 != 0,
                bits & 4 != 0,
                bits & WET != 0,
                bits & 8 != 0
            ),
            Self::Gate(bits) => format!(
                "facing={},in_wall={},open={},powered={}",
                FACINGS[usize::from(bits & 3)],
                bits & IN_WALL != 0,
                bits & OPEN != 0,
                bits & POWERED != 0
            ),
        }
    }

    fn selector(self) -> String {
        let id = match self {
            Self::Fence(_) => FENCE,
            Self::Gate(_) => GATE,
        };
        format!("{id}[{}]", self.properties())
    }

    fn model(self) -> String {
        match self {
            Self::Fence(bits) => format!("farmersdelight:block/rope_fence_{:x}", bits & 15),
            Self::Gate(bits) => {
                let wall = if bits & IN_WALL == 0 { "" } else { "_wall" };
                let open = if bits & OPEN == 0 { "" } else { "_open" };
                format!("farmersdelight:block/rope_fence_gate{wall}{open}")
            }
        }
    }

    fn shape(self, outline: bool) -> Vec<CollisionBox> {
        let height = if outline { 16 } else { 24 };
        let bounds = |min: [i16; 3], max: [i16; 3]| CollisionBox {
            min: min.map(|n| f64::from(n) / 16.0),
            max: max.map(|n| f64::from(n) / 16.0),
        };
        match self {
            Self::Fence(bits) => {
                let sides = [
                    bounds([7, 0, 0], [9, height, 7]),
                    bounds([9, 0, 7], [16, height, 9]),
                    bounds([7, 0, 9], [9, height, 16]),
                    bounds([0, 0, 7], [7, height, 9]),
                ];
                let mut shape = vec![bounds([7, 0, 7], [9, height, 9])];
                shape.extend(
                    sides
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, side)| (bits & (1 << i) != 0).then_some(side)),
                );
                shape
            }
            Self::Gate(bits) => {
                if !outline && bits & OPEN != 0 {
                    return Vec::new();
                }
                let height = if outline { 14 } else { 24 };
                if bits & 1 == 0 {
                    vec![bounds([0, 0, 7], [16, height, 9])]
                } else {
                    vec![bounds([7, 0, 0], [9, height, 16])]
                }
            }
        }
    }

    fn state(self) -> Option<u32> {
        STATES.get()?.by_variant.get(&self).copied()
    }
}

struct States {
    by_variant: HashMap<Variant, u32>,
    by_id: HashMap<u32, Variant>,
}
static STATES: OnceLock<States> = OnceLock::new();

fn variant(state: u32) -> Option<Variant> {
    let content = crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            let by_variant: HashMap<_, _> = (0..32)
                .flat_map(|bits| [Variant::Fence(bits), Variant::Gate(bits)])
                .filter_map(|variant| Some((variant, content.state(&variant.selector())?)))
                .collect();
            let by_id = by_variant.iter().map(|(&v, &id)| (id, v)).collect();
            States { by_variant, by_id }
        })
        .by_id
        .get(&state)
        .copied()
}

pub(super) fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    block_physics::require()?.require_connection_overrides()?;
    content.require_neighbor_shape()?;
    content.require_state_shapes()?;
    content.require_extension(WorldExtension::NeighborSignal)?;
    let effects = effects::require()?;
    effects.require_game_events()?;
    let leashes = native_entity::require_leashes()?;
    leashes.require_fence_actions()?;
    let _ = HOST.set(Host {
        tags: tags::require()?,
        fluids: fluid_world::require()?,
        effects,
        leashes,
    });
    Ok(())
}

pub(super) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, display_name, build) in [
        (FENCE, "Rope Fence", Variant::Fence as fn(u8) -> Variant),
        (GATE, "Rope Fence Gate", Variant::Gate),
    ] {
        let variants: Vec<_> = (0..32).map(build).collect();
        let definitions: Vec<_> = variants
            .iter()
            .map(|&variant| {
                let properties = variant.properties();
                let (physical, y) = match variant {
                    Variant::Fence(_) => (format!("minecraft:oak_fence[{properties}]"), 0),
                    // A gate template also runs vanilla redstone and hand use. Its state
                    // indices differ from ours. Use non-full oak physics and let the
                    // rope gate own both transitions, its shapes and its wall connections.
                    Variant::Gate(bits) => (
                        "minecraft:oak_trapdoor".to_owned(),
                        i16::from((bits + 2) & 3) * 90,
                    ),
                };
                (properties, physical, variant.model(), y)
            })
            .collect();
        let states: Vec<_> = definitions
            .iter()
            .map(|(properties, physical, model, y)| State {
                properties,
                model,
                physical,
                rotating_model: "",
                x: 0,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            })
            .collect();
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
        // Both blocks override the oak copy with strength(1), including blast resistance.
        physics.set(reg, id, 1.0, 1.0, false, "minecraft:oak_fence")?;
        for variant in variants {
            let selector = variant.selector();
            if let Variant::Gate(bits) = variant {
                const UP_CENTER: u8 = 1 << 7;
                let support = if bits & OPEN == 0 { UP_CENTER } else { 0 };
                placement.set_face_support(reg, &selector, support)?;
                // Wall faces are north, south, west, east. Connect across the gate.
                let sides = if bits & 1 == 0 { 0b1100 } else { 0b0011 };
                physics.set_connection_overrides(reg, &selector, 0, 0, 0b1111, sides)?;
            }
            content.set_state_shapes(
                reg,
                &selector,
                &variant.shape(false),
                &variant.shape(true),
                None,
            )?;
        }
    }
    content.on_neighbor_shape(reg, neighbor_shape)
}

fn block_tag(state: u32, tag: &str) -> bool {
    crate::CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|selector| {
            let id = selector.split('[').next().unwrap_or(&selector);
            HOST.get()
                .is_some_and(|host| host.tags.contains("block", tag, id))
        })
}

fn adjacent(pos: Pos, side: usize) -> Pos {
    let (x, z, _) = SIDES[side];
    offset(pos, x, 0, z)
}

fn connects(world: World<'_>, pos: Pos, state: u32, side: usize) -> bool {
    match variant(state) {
        Some(Variant::Fence(_)) => return true,
        Some(Variant::Gate(bits)) => return (usize::from(bits) ^ side) & 1 != 0,
        None => {}
    }
    let solid = world.face_sturdy(pos, SIDES[(side + 2) % 4].2);
    solid
        && !block_tag(state, "minecraft:leaves")
        && !block_tag(state, "minecraft:shulker_boxes")
        && crate::CONTENT
            .get()
            .and_then(|content| content.describe_state(state))
            .is_some_and(|selector| {
                !matches!(
                    selector.split('[').next().unwrap_or(&selector),
                    "minecraft:barrier"
                        | "minecraft:carved_pumpkin"
                        | "minecraft:jack_o_lantern"
                        | "minecraft:melon"
                        | "minecraft:pumpkin"
                )
            })
}

fn walls(world: World<'_>, position: Pos, facing: usize) -> [bool; 2] {
    [(facing + 1) % 4, (facing + 3) % 4].map(|index| {
        at(world, adjacent(position, index))
            .is_some_and(|state| block_tag(state, "minecraft:walls"))
    })
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let world = context.world;
    let pos = context.position;
    match variant(context.state)? {
        Variant::Fence(_) => {
            let mut bits = if world.fluid_id(pos).as_deref() == Some(WATER) {
                WET
            } else {
                0
            };
            for side in 0..4 {
                let neighbor = adjacent(pos, side);
                if at(world, neighbor).is_some_and(|state| connects(world, neighbor, state, side)) {
                    bits |= 1 << side;
                }
            }
            Variant::Fence(bits).state()
        }
        Variant::Gate(_) => {
            let facing = (horizontal_index(context.yaw) + 2) % 4;
            let mut bits = facing as u8;
            if walls(world, pos, facing).contains(&true) {
                bits |= IN_WALL;
            }
            if world.has_neighbor_signal(pos) {
                bits |= POWERED | OPEN;
            }
            Variant::Gate(bits).state()
        }
    }
}

fn neighbor_shape(query: NeighborShape<'_>) -> Option<u32> {
    if let Some(state) = crate::crops::ropes::neighbor_shape(&query)
        .or_else(|| crate::tatami::neighbor_shape(&query))
        .or_else(|| crate::wild::neighbor_shape(&query))
    {
        return Some(state);
    }
    let side = SIDES
        .iter()
        .position(|&(_, _, face)| face == query.direction)?;
    match variant(query.state)? {
        Variant::Fence(bits) => {
            let bit = 1 << side;
            let connected = connects(
                query.world,
                query.neighbor_position,
                query.neighbor_state,
                side,
            );
            Variant::Fence(if connected { bits | bit } else { bits & !bit }).state()
        }
        Variant::Gate(bits) => {
            let facing = usize::from(bits & 3);
            if (facing ^ side) & 1 == 0 {
                return Some(query.state);
            }
            let opposite = adjacent(query.position, (side + 2) % 4);
            let in_wall = block_tag(query.neighbor_state, "minecraft:walls")
                && at(query.world, opposite)
                    .is_some_and(|state| block_tag(state, "minecraft:walls"));
            Variant::Gate(if in_wall {
                bits | IN_WALL
            } else {
                bits & !IN_WALL
            })
            .state()
        }
    }
}

fn gate_sound(world: World<'_>, pos: Pos, open: bool, player: Option<i32>) {
    let Some(host) = HOST.get() else { return };
    let center = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
    let (sound, game_event) = if open {
        (
            "farmersdelight:block.rope_fence_gate.open",
            "minecraft:block_open",
        )
    } else {
        (
            "farmersdelight:block.rope_fence_gate.close",
            "minecraft:block_close",
        )
    };
    host.effects.play_sound(
        world,
        center,
        sound,
        effects::SOUND_BLOCKS,
        1.0,
        rand::rng().random_range(0.9..1.0),
    );
    world.emit_game_event(game_event, center, player);
}

pub(super) fn use_block(args: &UseBlock<'_>) -> Option<BlockUseResult> {
    let block = variant(args.state)?;
    if args.with_item {
        return Some(BlockUseResult::TryEmptyHand);
    }
    let player = args.player?;
    let Variant::Gate(bits) = block else {
        // RopeFenceBlock.useWithoutItem delegates to the native lead transfer.
        // No held mobs: leave ordinary item use (including placement) available.
        return HOST
            .get()?
            .leashes
            .bind_fence_mobs(player, args.position, None)
            .then_some(BlockUseResult::Success);
    };
    let open = bits & OPEN == 0;
    let mut next = bits ^ OPEN;
    if open {
        let looking = (horizontal_index(player.view()?.yaw) + 2) % 4;
        if usize::from(bits & 3) == (looking + 2) % 4 {
            next = (next & !3) | looking as u8;
        }
    }
    let next = Variant::Gate(next).state()?;
    if !args.world.compare_state(args.position, args.state, next) {
        return Some(BlockUseResult::Fail);
    }
    gate_sound(args.world, args.position, open, Some(player.id()));
    Some(BlockUseResult::Success)
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Some(host) = HOST.get() else { return };
    for event in events {
        if !matches!(event.reason, LOADED | NEIGHBOR_CHANGED) {
            continue;
        }
        let Some(kind) = variant(event.state) else {
            continue;
        };
        if at(world, event.position) != Some(event.state) {
            continue;
        }
        match kind {
            Variant::Fence(bits) if bits & WET != 0 => {
                host.fluids
                    .schedule_default_tick(world, event.position, WATER);
            }
            Variant::Gate(bits) => {
                let powered = world.has_neighbor_signal(event.position);
                if powered == (bits & POWERED != 0) {
                    continue;
                }
                let next = if powered {
                    bits | POWERED | OPEN
                } else {
                    bits & !(POWERED | OPEN)
                };
                if let Some(next) = Variant::Gate(next).state()
                    && world.compare_state(event.position, event.state, next)
                    && powered != (bits & OPEN != 0)
                {
                    gate_sound(world, event.position, powered, None);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rope_gate_outline_and_collision_match_release_shapes() {
        for bits in 0..32 {
            let gate = Variant::Gate(bits);
            let (min, max_x, max_z) = if bits & 1 == 0 {
                ([0.0, 0.0, 7.0 / 16.0], 1.0, 9.0 / 16.0)
            } else {
                ([7.0 / 16.0, 0.0, 0.0], 9.0 / 16.0, 1.0)
            };
            let outline = gate.shape(true);
            assert_eq!(outline.len(), 1);
            assert_eq!(outline[0].min, min);
            assert_eq!(outline[0].max, [max_x, 14.0 / 16.0, max_z]);

            let collision = gate.shape(false);
            if bits & OPEN != 0 {
                assert!(collision.is_empty());
            } else {
                assert_eq!(collision.len(), 1);
                assert_eq!(collision[0].min, min);
                assert_eq!(collision[0].max, [max_x, 24.0 / 16.0, max_z]);
            }
        }
    }
}
