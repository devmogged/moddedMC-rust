//! Released stationary FE capabilities, routed via Create's shared service.
//! Leaf callbacks own physical stores; connectors compose sided receivers.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError,
    content::{self, Content, World},
    services::stationary_energy::{
        self, BOTH, EXTRACT, RECEIVE, Sink, StationaryEnergy, StoreQuote,
    },
};

static SERVICE: OnceLock<StationaryEnergy> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();

const ENDPOINTS: [&str; 9] = [
    "create_new_age:basic_motor",
    "create_new_age:advanced_motor",
    "create_new_age:reinforced_motor",
    "create_new_age:basic_energiser",
    "create_new_age:advanced_energiser",
    "create_new_age:reinforced_energiser",
    "create_new_age:street_light",
    "create_new_age:carbon_brushes",
    "create_new_age:electrical_connector",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaf {
    Motor,
    Energiser,
    Light,
    Brush,
    Connector,
}

impl Leaf {
    fn flags(self) -> u8 {
        match self {
            Self::Motor | Self::Light | Self::Connector => RECEIVE,
            Self::Energiser => BOTH,
            Self::Brush => EXTRACT,
        }
    }
}

fn leaf(world: World<'_>, pos: Pos) -> Option<(Content, Leaf)> {
    let &content = CONTENT.get()?;
    let mut states = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut states) {
        return None;
    }
    let state = states[0];
    let leaf = if crate::motors::is_motor(content, state) {
        Leaf::Motor
    } else if crate::energising::is_block(content, state) {
        Leaf::Energiser
    } else if crate::machines::is_brush(content, state) {
        Leaf::Brush
    } else if crate::wiring::connector_kind(state) == Some("create_new_age:street_light") {
        Leaf::Light
    } else if crate::wiring::connector_kind(state) == Some("create_new_age:electrical_connector") {
        Leaf::Connector
    } else {
        return None;
    };
    Some((content, leaf))
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SERVICE.set(stationary_energy::require_extraction()?);
    let _ = CONTENT.set(content::require()?);
    Ok(())
}

pub(crate) fn register() -> Result<(), RegistrationError> {
    let service = SERVICE.get().ok_or(RegistrationError::InvalidDefinition)?;
    for id in ENDPOINTS {
        let declared = if id == "create_new_age:electrical_connector" {
            service.declare_composite(id, access, transfer)
        } else {
            service.declare_identified(id, access, transfer, quote)
        };
        if !declared {
            return Err(RegistrationError::InvalidDefinition);
        }
        if (id.ends_with("_energiser") || id == "create_new_age:carbon_brushes")
            && !service.declare_extractor(id, extract_to)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    Ok(())
}

fn extract_to(world: World<'_>, pos: Pos, face: u8, amount: i64, sink: Sink<'_>) -> i64 {
    if face >= 6 || amount <= 0 {
        return 0;
    }
    let Some((content, kind)) = leaf(world, pos) else {
        return 0;
    };
    if kind == Leaf::Brush {
        return crate::machines::deliver_brush(content, world, pos, amount, |reserved| {
            sink.accept(reserved)
        });
    }
    if kind != Leaf::Energiser {
        return 0;
    }
    let Some(before) = world.entity_snapshot(pos) else {
        return 0;
    };
    let reserved = crate::energising::transfer_energy(content, world, pos, amount, false, false);
    if reserved <= 0 {
        return 0;
    }
    let accepted = sink.accept(reserved);
    let refund = reserved - accepted;
    if refund > 0
        && (!world
            .entity_snapshot(pos)
            .is_some_and(|s| s.incarnation == before.incarnation)
            || crate::energising::transfer_energy(content, world, pos, refund, true, false)
                != refund)
    {
        moddedmc_api::error("New Age energiser extraction refund failed");
    }
    accepted
}

fn quote(world: World<'_>, pos: Pos, face: u8, receive: bool) -> Option<StoreQuote> {
    let (_, kind) = leaf(world, pos)?;
    let required = if receive { RECEIVE } else { EXTRACT };
    if kind == Leaf::Connector || kind.flags() & required == 0 || face >= 6 {
        return None;
    }
    Some(StoreQuote {
        pos,
        slot: 0,
        available: transfer(world, pos, face, i64::MAX, receive, true),
    })
}

fn access(world: World<'_>, pos: Pos, face: u8) -> u8 {
    if face >= 6 {
        return 0;
    }
    leaf(world, pos).map_or(0, |(_, leaf)| leaf.flags())
}

fn transfer(
    world: World<'_>,
    pos: Pos,
    face: u8,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    if face >= 6 || amount <= 0 {
        return 0;
    }
    let Some((content, leaf)) = leaf(world, pos) else {
        return 0;
    };
    match (leaf, receive) {
        (Leaf::Motor, true) => crate::motors::receive_energy(content, world, pos, amount, simulate),
        (Leaf::Light, true) => crate::wiring::receive_light_energy(world, pos, amount, simulate),
        (Leaf::Energiser, _) => {
            crate::energising::transfer_energy(content, world, pos, amount, receive, simulate)
        }
        (Leaf::Brush, false) => {
            crate::machines::extract_brush(content, world, pos, amount, simulate)
        }
        (Leaf::Connector, true) => crate::wiring::receive_connector(world, pos, amount, simulate),
        _ => 0,
    }
}

pub(crate) fn service() -> Option<StationaryEnergy> {
    SERVICE.get().copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_leaf_capability_directions() {
        assert_eq!(Leaf::Motor.flags(), RECEIVE);
        assert_eq!(Leaf::Light.flags(), RECEIVE);
        assert_eq!(Leaf::Energiser.flags(), BOTH);
        assert_eq!(Leaf::Brush.flags(), EXTRACT);
        assert_eq!(Leaf::Connector.flags(), RECEIVE);
        assert_eq!(ENDPOINTS.len(), 9);
    }
}
