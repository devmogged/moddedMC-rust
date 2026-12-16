//! Released stationary FE capabilities, routed via Create's shared service.
//! Leaf callbacks own physical stores; connectors compose sided receivers.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError,
    content::{self, Content, EntitySnapshot, World},
    services::stationary_energy::{
        self, BOTH, EXTRACT, RECEIVE, Sink, StationaryEnergy, StoreQuote, settlement,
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
        if !declared
            || (!matches!(
                id,
                "create_new_age:electrical_connector" | "create_new_age:carbon_brushes"
            ) && !settlement::declare::<StoredEnergy>(id))
        {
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

/// Direct capabilities and two-owner settlement share the same capacity and NBT rules.
pub(crate) enum Write<'a> {
    Simulate,
    Direct,
    Exact(i64, settlement::Decision<'a>),
}

impl Write<'_> {
    pub(crate) fn apply(
        self,
        world: World<'_>,
        pos: Pos,
        before: &EntitySnapshot,
        accepted: i64,
        encode: impl FnOnce() -> Option<Vec<u8>>,
    ) -> i64 {
        if accepted <= 0 {
            return 0;
        }
        let committed = match self {
            Self::Simulate => return accepted,
            Self::Direct => encode().is_some_and(|bytes| world.compare_entity(pos, before, &bytes)),
            Self::Exact(required, decision) => {
                accepted == required
                    && encode().is_some_and(|bytes| decision.commit_port(before, &bytes))
            }
        };
        if committed { accepted } else { 0 }
    }
}

struct StoredEnergy;
impl settlement::Provider for StoredEnergy {
    fn plan(world: World<'_>, request: settlement::Request, decision: settlement::Decision<'_>) {
        if request.store.pos != request.port || request.store.slot != 0 {
            return;
        }
        if let Some((content, kind)) = leaf(world, request.port) {
            stored(
                content,
                kind,
                world,
                request.port,
                request.amount,
                request.receive,
                Write::Exact(request.amount, decision),
            );
        }
    }
}

fn stored(
    content: Content,
    kind: Leaf,
    world: World<'_>,
    pos: Pos,
    amount: i64,
    receive: bool,
    write: Write<'_>,
) -> i64 {
    match (kind, receive) {
        (Leaf::Motor, true) => crate::motors::receive_energy(content, world, pos, amount, write),
        (Leaf::Light, true) => crate::wiring::receive_light_energy(world, pos, amount, write),
        (Leaf::Energiser, _) => {
            crate::energising::transfer_energy(content, world, pos, amount, receive, write)
        }
        _ => 0,
    }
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
    let reserved =
        crate::energising::transfer_energy(content, world, pos, amount, false, Write::Direct);
    if reserved <= 0 {
        return 0;
    }
    let accepted = sink.accept(reserved);
    let refund = reserved - accepted;
    if refund > 0
        && (!world
            .entity_snapshot(pos)
            .is_some_and(|s| s.incarnation == before.incarnation)
            || crate::energising::transfer_energy(content, world, pos, refund, true, Write::Direct)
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
        (Leaf::Brush, false) => {
            crate::machines::extract_brush(content, world, pos, amount, simulate)
        }
        (Leaf::Connector, true) => crate::wiring::receive_connector(world, pos, amount, simulate),
        _ => stored(
            content,
            leaf,
            world,
            pos,
            amount,
            receive,
            if simulate {
                Write::Simulate
            } else {
                Write::Direct
            },
        ),
    }
}

pub(crate) fn service() -> Option<StationaryEnergy> {
    SERVICE.get().copied()
}
