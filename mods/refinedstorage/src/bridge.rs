//! Network Card and Transmitter persistence from released v3.2.1.
use crate::{
    Runtime, Stack, blocks, decorated,
    network::Role,
    player_storage,
    settings::{self, Compound, Settings},
    storage_policy::Redstone,
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{self, ContentEvent, World},
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock, UseItem, UseOnBlock, UseResult},
    inventory_menu::{Action, Control},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

pub const CARD: &str = "refinedstorage:network_card";
pub const RECEIVER: &str = "refinedstorage:network_receiver";
pub const TRANSMITTER: &str = "refinedstorage:network_transmitter";
const LOCATION: &str = "refinedstorage_network_location";
const KEY: &str = "refinedstorage_network_transmitter";
const EJECT: u64 = 1850;
const REDSTONE: u64 = 1851;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Inactive,
    Error,
    Active,
}

impl Status {
    pub const ALL: [Self; 3] = [Self::Inactive, Self::Error, Self::Active];

    pub fn name(self) -> &'static str {
        match self {
            Self::Inactive => "inactive",
            Self::Error => "error",
            Self::Active => "active",
        }
    }
}

/// Loaded transmitter sites only. The card, current block and redstone are
/// re-read from the authoritative world on every graph query, never cached.
static SITES: LazyLock<Mutex<HashMap<String, HashSet<Pos>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn index(api: Runtime, dimension: &str, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(mut all) = SITES.lock() else { return };
    let sites = if let Some(existing) = all.get_mut(dimension) {
        existing
    } else {
        all.entry(dimension.to_owned()).or_default()
    };
    for event in events {
        sites.remove(&event.position);
        if event.reason != content::UNLOADED
            && event.reason != content::MOVED_STATE_CHANGED
            && blocks::node(api.content, event.state)
                .is_some_and(|node| node.role == Role::NetworkTransmitter)
        {
            sites.insert(event.position);
        }
    }
}

pub fn links(api: Runtime, world: World<'_>) -> Vec<(Pos, Pos)> {
    let Some(dimension) = world.dimension_id() else {
        return Vec::new();
    };
    let sites = SITES
        .lock()
        .ok()
        .and_then(|all| all.get(dimension).cloned())
        .unwrap_or_default();
    let mut links: Vec<_> = sites
        .into_iter()
        .filter_map(|site| {
            if !crate::current_block(api, world, site, Role::NetworkTransmitter) {
                return None;
            }
            let state = settings::load::<Transmitter>(world, site)?;
            if !state.redstone.active(world.has_neighbor_signal(site)) {
                return None;
            }
            let target = state.target()?;
            if target.dimension != dimension
                || !crate::current_block(api, world, target.position, Role::NetworkReceiver)
            {
                return None;
            }
            Some((site, target.position))
        })
        .collect();
    links.sort_by_key(|(a, b)| (a.x, a.y, a.z, b.x, b.y, b.z));
    links
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub dimension: String,
    pub position: Pos,
}

impl Location {
    fn decode(item: &Stack) -> Option<Self> {
        if item.id != CARD || item.count != 1 {
            return None;
        }
        let Value::Compound(components) = item.key.get("components")? else {
            return None;
        };
        let Value::Compound(data) = components.get("minecraft:custom_data")? else {
            return None;
        };
        let Value::Compound(location) = data.get(LOCATION)? else {
            return None;
        };
        let (
            Some(Value::String(dimension)),
            Some(Value::Int(x)),
            Some(Value::Int(y)),
            Some(Value::Int(z)),
        ) = (
            location.get("dimension"),
            location.get("x"),
            location.get("y"),
            location.get("z"),
        )
        else {
            return None;
        };
        if !dimension.contains(':') || dimension.len() > 256 {
            return None;
        }
        Some(Self {
            dimension: dimension.clone(),
            position: Pos {
                x: *x,
                y: *y,
                z: *z,
            },
        })
    }

    fn bind(&self, item: &Stack) -> Option<Vec<u8>> {
        if item.id != CARD || item.count != 1 {
            return None;
        }
        let mut root = item.key.clone();
        root.insert("count".into(), Value::Int(1));
        let Value::Compound(components) = root
            .entry("components".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        let Value::Compound(data) = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        data.insert(
            LOCATION.into(),
            Value::Compound(Compound::from([
                ("dimension".into(), Value::String(self.dimension.clone())),
                ("x".into(), Value::Int(self.position.x)),
                ("y".into(), Value::Int(self.position.y)),
                ("z".into(), Value::Int(self.position.z)),
            ])),
        );
        let bytes = fastnbt::to_bytes(&root).ok()?;
        (bytes.len() <= moddedmc_api::abi::MAX_STACK_BYTES).then_some(bytes)
    }
}

#[derive(Default)]
pub struct Transmitter {
    card: Option<Stack>,
    pub redstone: Redstone,
}

impl Settings for Transmitter {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(raw) = raw else {
            return None;
        };
        let redstone = match raw.get("redstone") {
            None => Redstone::Ignore,
            Some(Value::Byte(id)) => Redstone::from_id(*id)?,
            _ => return None,
        };
        let card = match raw.get("card") {
            None => None,
            Some(Value::Compound(data)) => {
                let item = Stack::parse(&fastnbt::to_bytes(data).ok()?)?;
                Location::decode(&item)?;
                Some(item)
            }
            _ => return None,
        };
        Some(Self { card, redstone })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut raw = Compound::from([("redstone".into(), Value::Byte(self.redstone.id()))]);
        if let Some(card) = &self.card {
            Location::decode(card)?;
            raw.insert(
                "card".into(),
                Value::Compound(fastnbt::from_bytes(&card.raw).ok()?),
            );
        }
        root.insert(KEY.into(), Value::Compound(raw));
        Some(())
    }
}

impl Transmitter {
    /// Configuration cards copy the redstone setting, never the paid network card.
    pub(crate) fn copy_configuration(root: &Compound, destination: &mut Compound) -> Option<()> {
        Self {
            redstone: Self::decode(root)?.redstone,
            ..Self::default()
        }
        .encode(destination)
    }

    pub fn target(&self) -> Option<Location> {
        Location::decode(self.card.as_ref()?)
    }
}

/// The released block's status depends on its own activeness and membership
/// of the bound receiver in the usable network, not simply its existence.
fn status(api: Runtime, world: World<'_>, site: Pos, config: &Transmitter) -> Status {
    if !config.redstone.active(world.has_neighbor_signal(site)) {
        return Status::Inactive;
    }
    let Ok(network) = crate::graph(api, world, site) else {
        return Status::Inactive;
    };
    if config.target().is_some_and(|location| {
        world.dimension_id() == Some(location.dimension.as_str())
            && network
                .nodes
                .get(&location.position)
                .is_some_and(|node| node.role == Role::NetworkReceiver)
    }) {
        Status::Active
    } else {
        Status::Error
    }
}

pub fn refresh(api: Runtime, world: World<'_>, site: Pos, current: u32) {
    let status = settings::load::<Transmitter>(world, site)
        .map_or(Status::Inactive, |config| status(api, world, site, &config));
    if let Some(next) = blocks::transmitter_state(api.content, status)
        && next != current
    {
        world.compare_state(site, current, next);
    }
}

pub fn use_on(ctx: &mut UseOnBlock<'_>) -> UseResult {
    let Some(api) = crate::RUNTIME.get().copied() else {
        return UseResult::Consume;
    };
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return UseResult::Consume;
    };
    let Some(node) = blocks::node(api.content, snapshot.state) else {
        return UseResult::Consume;
    };
    if node.role == Role::NetworkTransmitter {
        return UseResult::Pass;
    }
    if node.role != Role::NetworkReceiver {
        return UseResult::Consume;
    }
    let Some(player) = ctx.player.and_then(|entity| entity.as_player()) else {
        return UseResult::Consume;
    };
    if !crate::security_manager::can_open(api, ctx.world, ctx.position, node.role, &player) {
        return UseResult::Consume;
    }
    let Some(dimension) = ctx.world.dimension_id() else {
        return UseResult::Consume;
    };
    let location = Location {
        dimension: dimension.to_owned(),
        position: ctx.position,
    };
    let bytes = ctx
        .stack
        .read()
        .as_deref()
        .and_then(Stack::parse)
        .and_then(|item| location.bind(&item));
    if bytes.is_some_and(|bytes| ctx.stack.write(&bytes)) {
        ctx.action_bar(&format!(
            "Network Card bound to {}, {}, {} ({dimension})",
            ctx.position.x, ctx.position.y, ctx.position.z
        ));
    }
    UseResult::Consume
}

pub fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if !ctx.sneaking() {
        return UseResult::Pass;
    }
    if Stack::of(CARD).is_some_and(|item| ctx.stack.write(&item.raw)) {
        if let Some(player) = ctx.player.and_then(|entity| entity.as_player()) {
            player.action_bar("Network Card unbound");
        }
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

pub fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        if item.id != CARD {
            return BlockUseResult::TryEmptyHand;
        }
        let prepared = settings::prepare::<Transmitter, _>(ctx.world, ctx.position, |state| {
            Location::decode(item)?;
            if state.card.is_some() {
                return None;
            }
            state.card = Some(item.clone());
            Some(())
        });
        if prepared.is_some_and(|(before, replacement, ())| {
            player_storage::debit_held(api, ctx, item, 1, ctx.position, &before, &replacement)
        }) {
            ctx.action_bar("Network Card installed");
        } else {
            ctx.action_bar("Network Card unbound, transmitter full or inventory changed");
        }
        return BlockUseResult::Success;
    }
    let _ = crate::show(player, ctx.world, ctx.position, 0, crate::Opened::AtBlock);
    BlockUseResult::Success
}

pub fn render(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<String> {
    let state = settings::load::<Transmitter>(world, site)?;
    let activeness = status(api, world, site, &state);
    let mut status = "Inactive".to_string();
    if let Some(card) = &state.card {
        let location = Location::decode(card)?;
        let pos = location.position;
        let label = format!("{}, {}, {} ({})", pos.x, pos.y, pos.z, location.dimension);
        slots[0] = decorated(card, Some(&label), &[], false);
        controls.push(Control {
            slot: 0,
            tag: EJECT,
        });
        if activeness != Status::Inactive {
            status = "Receiver unreachable".into();
            if activeness == Status::Active {
                status = format!(
                    "Transmitting - {:.1} blocks",
                    ((f64::from(pos.x) - f64::from(site.x)).powi(2)
                        + (f64::from(pos.y) - f64::from(site.y)).powi(2)
                        + (f64::from(pos.z) - f64::from(site.z)).powi(2))
                    .sqrt()
                );
            }
        }
    } else if activeness != Status::Inactive {
        status = "Missing Network Card".into();
    }
    slots[49] = Stack::of(state.redstone.icon())
        .and_then(|icon| decorated(&icon, Some(state.redstone.name()), &[], false));
    controls.push(Control {
        slot: 49,
        tag: REDSTONE,
    });
    Some(format!("Network Transmitter - {status}"))
}

pub fn menu_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    if ctx.tag == REDSTONE {
        return settings::update::<Transmitter>(ctx.world, site, |state| {
            state.redstone = state.redstone.next();
            true
        });
    }
    if ctx.tag != EJECT {
        return false;
    }
    let Some((before, replacement, card)) =
        settings::prepare::<Transmitter, _>(ctx.world, site, |state| state.card.take())
    else {
        return false;
    };
    player_storage::receive(
        api,
        &ctx.player,
        ctx.world,
        site,
        &before,
        &replacement,
        &card.raw,
    )
}

pub fn drop_card(api: Runtime, ctx: &PlayerWillDestroy<'_>) {
    let Some((before, replacement, card)) =
        settings::prepare::<Transmitter, _>(ctx.world, ctx.position, |state| state.card.take())
    else {
        return;
    };
    if !ctx
        .world
        .compare_entity(ctx.position, &before, &replacement)
    {
        return;
    }
    if api
        .stacks
        .spawn(
            ctx.world,
            [
                f64::from(ctx.position.x) + 0.5,
                f64::from(ctx.position.y) + 0.5,
                f64::from(ctx.position.z) + 0.5,
            ],
            [0.0, 0.05, 0.0],
            &card.raw,
        )
        .is_none()
    {
        moddedmc_api::error("refinedstorage: Network Card could not be dropped");
        let _ = settings::update::<Transmitter>(ctx.world, ctx.position, |state| {
            if state.card.is_some() {
                return false;
            }
            state.card = Some(card);
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn card_preserves_location_and_components_across_transmitter_save() {
        let item = Stack::of(CARD).unwrap();
        let location = Location {
            dimension: "minecraft:the_nether".into(),
            position: Pos {
                x: -100,
                y: 64,
                z: 400,
            },
        };
        let card = Stack::parse(&location.bind(&item).unwrap()).unwrap();
        assert_eq!(Location::decode(&card), Some(location.clone()));
        let mut root = Compound::new();
        let state = Transmitter {
            card: Some(card),
            redstone: Redstone::Ignore,
        };
        state.encode(&mut root).unwrap();
        assert_eq!(Transmitter::decode(&root).unwrap().target(), Some(location));
        assert!(Location::decode(&item).is_none());
    }

    #[test]
    fn configuration_card_never_copies_the_installed_network_card() {
        let location = Location {
            dimension: "minecraft:overworld".into(),
            position: Pos {
                x: 10,
                y: 64,
                z: 20,
            },
        };
        let card = Stack::parse(&location.bind(&Stack::of(CARD).unwrap()).unwrap()).unwrap();
        let mut original = Compound::new();
        Transmitter {
            card: Some(card),
            redstone: Redstone::Low,
        }
        .encode(&mut original)
        .unwrap();
        let mut copied = Compound::new();
        Transmitter::copy_configuration(&original, &mut copied).unwrap();
        let configuration = Transmitter::decode(&copied).unwrap();
        assert_eq!(configuration.redstone, Redstone::Low);
        assert!(configuration.target().is_none());
        assert_eq!(
            Transmitter::decode(&original).unwrap().target(),
            Some(location)
        );
    }
}
