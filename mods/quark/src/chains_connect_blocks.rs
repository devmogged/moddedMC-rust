//! ChainsConnectBlocksModule and the paired chest connector from PistonsMoveTileEntitiesModule.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    block_physics::{BlockPhysics, PistonConnection},
};

use crate::{CONTENT, module_enabled, pistons_move_tile_entities};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    fn from_face(face: u8) -> Option<Self> {
        match face {
            0 | 1 => Some(Self::Y),
            2 | 3 => Some(Self::Z),
            4 | 5 => Some(Self::X),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Attachment {
    Chain(Axis),
    ChestHalf(u8),
    StickyBlock,
    Ordinary,
}

impl Attachment {
    fn indirect(self) -> bool {
        matches!(self, Self::Chain(_) | Self::ChestHalf(_))
    }

    fn accepts(self, other: Self, face: u8) -> bool {
        match self {
            Self::Chain(axis) => Axis::from_face(face) == Some(axis),
            Self::ChestHalf(join) => face == join || matches!(other, Self::StickyBlock),
            Self::StickyBlock | Self::Ordinary => true,
        }
    }
}

struct States {
    chains: [(Axis, [Option<u32>; 2]); 3],
    chest_halves: [(u8, [Option<u32>; 2]); 8],
    sticky: [Option<u32>; 2],
}

static CHAINS: OnceLock<bool> = OnceLock::new();
static STATES: OnceLock<States> = OnceLock::new();

pub fn require(physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    let chains = module_enabled("chains-connect-blocks.json");
    if chains || pistons_move_tile_entities::is_enabled() {
        physics.require_piston_connection_policy()?;
    }
    let _ = CHAINS.set(chains);
    Ok(())
}

pub fn register(
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if CHAINS.get() == Some(&true) || pistons_move_tile_entities::is_enabled() {
        physics.on_piston_connection_policy(registry, connection_policy)?;
    }
    Ok(())
}

fn connection_policy(from: u32, to: u32, face: u8) -> PistonConnection {
    let Some(content) = CONTENT.get() else {
        return PistonConnection::Default;
    };

    let states = STATES.get_or_init(|| States {
        chains: [(Axis::X, "x"), (Axis::Y, "y"), (Axis::Z, "z")].map(|(axis, name)| {
            let states = [false, true].map(|wet| {
                content.state(&format!(
                    "minecraft:iron_chain[axis={name},waterlogged={wet}]"
                ))
            });
            (axis, states)
        }),
        chest_halves: std::array::from_fn(|index| {
            let (facing, clockwise_face) =
                [("north", 5), ("east", 3), ("south", 4), ("west", 2)][index / 2];
            let (half, face) = if index % 2 == 0 {
                ("left", clockwise_face)
            } else {
                ("right", clockwise_face ^ 1)
            };
            let states = [false, true].map(|wet| {
                content.state(&format!(
                    "minecraft:chest[facing={facing},type={half},waterlogged={wet}]"
                ))
            });
            (face, states)
        }),
        sticky: ["minecraft:slime_block", "minecraft:honey_block"].map(|id| content.state(id)),
    });

    let classify = |id| {
        if CHAINS.get() == Some(&true)
            && let Some((axis, _)) = states
                .chains
                .iter()
                .find(|(_, ids)| ids.contains(&Some(id)))
        {
            return Attachment::Chain(*axis);
        }
        if pistons_move_tile_entities::is_enabled()
            && let Some((face, _)) = states
                .chest_halves
                .iter()
                .find(|(_, ids)| ids.contains(&Some(id)))
        {
            return Attachment::ChestHalf(*face);
        }
        if states.sticky.contains(&Some(id)) {
            Attachment::StickyBlock
        } else {
            Attachment::Ordinary
        }
    };
    connection(classify(from), classify(to), face)
}

fn connection(from: Attachment, to: Attachment, face: u8) -> PistonConnection {
    if face > 5 || (!from.indirect() && !to.indirect()) {
        return PistonConnection::Default;
    }
    if from.accepts(to, face) && to.accepts(from, face ^ 1) {
        PistonConnection::Connect
    } else {
        PistonConnection::Deny
    }
}

#[cfg(test)]
mod tests {
    use super::{Attachment::*, *};

    #[test]
    fn chain_links_match_both_ends_of_the_face() {
        assert_eq!(
            connection(Ordinary, Chain(Axis::Y), 0),
            PistonConnection::Connect
        );
        assert_eq!(
            connection(Chain(Axis::Y), Ordinary, 1),
            PistonConnection::Connect
        );
        assert_eq!(
            connection(Chain(Axis::Y), Chain(Axis::Y), 1),
            PistonConnection::Connect
        );
        assert_eq!(
            connection(Chain(Axis::Y), Chain(Axis::Z), 3),
            PistonConnection::Deny
        );
        assert_eq!(
            connection(Ordinary, Chain(Axis::Y), 5),
            PistonConnection::Deny
        );
        assert_eq!(connection(Ordinary, Ordinary, 5), PistonConnection::Default);
    }

    #[test]
    fn chest_halves_connect_on_the_paired_face_and_can_stick_to_slime_or_honey() {
        let left = ChestHalf(5);
        let right = ChestHalf(4);
        assert_eq!(connection(left, right, 5), PistonConnection::Connect);
        assert_eq!(connection(left, right, 4), PistonConnection::Deny);
        assert_eq!(connection(left, StickyBlock, 2), PistonConnection::Connect);
        assert_eq!(connection(left, Chain(Axis::Y), 5), PistonConnection::Deny);
    }
}
