//! ChainsConnectBlocksModule uses the chain's axis to connect piston loads.

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    block_physics::{BlockPhysics, PistonConnection},
};

use crate::{CONTENT, module_enabled};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    const fn from_face(face: u8) -> Option<Self> {
        match face {
            0 | 1 => Some(Self::Y),
            2 | 3 => Some(Self::Z),
            4 | 5 => Some(Self::X),
            _ => None,
        }
    }
}

static ENABLED: OnceLock<bool> = OnceLock::new();
static STATES: OnceLock<[(Axis, [Option<u32>; 2]); 3]> = OnceLock::new();

pub fn require(physics: BlockPhysics) -> Result<(), InterfaceUnavailable> {
    let enabled = module_enabled("chains-connect-blocks.json");
    if enabled {
        physics.require_piston_connection_policy()?;
    }
    let _ = ENABLED.set(enabled);
    Ok(())
}

pub fn register(
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if ENABLED.get() == Some(&true) {
        physics.on_piston_connection_policy(registry, connection_policy)?;
    }
    Ok(())
}

fn connection_policy(from: u32, to: u32, face: u8) -> PistonConnection {
    let (Some(content), Some(face_axis)) = (CONTENT.get(), Axis::from_face(face)) else {
        return PistonConnection::Default;
    };

    let states = STATES.get_or_init(|| {
        [(Axis::X, "x"), (Axis::Y, "y"), (Axis::Z, "z")].map(|(axis, name)| {
            let states = [false, true].map(|wet| {
                content.state(&format!(
                    "minecraft:iron_chain[axis={name},waterlogged={wet}]"
                ))
            });
            (axis, states)
        })
    });
    let chain_axis = |state| {
        states
            .iter()
            .find_map(|(axis, ids)| ids.contains(&Some(state)).then_some(*axis))
    };
    connection(chain_axis(from), chain_axis(to), face_axis)
}

fn connection(from: Option<Axis>, to: Option<Axis>, face_axis: Axis) -> PistonConnection {
    match (from, to) {
        (None, None) => PistonConnection::Default,
        _ if from.is_none_or(|axis| axis == face_axis)
            && to.is_none_or(|axis| axis == face_axis) =>
        {
            PistonConnection::Connect
        }
        _ => PistonConnection::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_links_match_both_ends_of_the_face() {
        assert_eq!(
            connection(None, Some(Axis::Y), Axis::Y),
            PistonConnection::Connect
        );
        assert_eq!(
            connection(Some(Axis::Y), None, Axis::Y),
            PistonConnection::Connect
        );
        assert_eq!(
            connection(Some(Axis::Y), Some(Axis::Y), Axis::Y),
            PistonConnection::Connect
        );
        assert_eq!(
            connection(Some(Axis::Y), Some(Axis::Z), Axis::Z),
            PistonConnection::Deny
        );
        assert_eq!(
            connection(None, Some(Axis::Y), Axis::X),
            PistonConnection::Deny
        );
        assert_eq!(connection(None, None, Axis::X), PistonConnection::Default);
    }
}
