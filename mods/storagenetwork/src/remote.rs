//! Storage Remote menus live alongside their player. Only the network lookup
//! runs in the dimension recorded on the item.
use crate::{
    Listing, Runtime,
    collector::Held,
    is_entry_point, picker,
    receiver::Address,
    stack::{Sort, Stack},
    topology::{self, Network},
};
use fastnbt::Value;
use moddedmc_api::{Player, Pos, content::World, entities::Entity};
use std::collections::HashMap;

#[derive(Clone)]
pub struct Remote {
    slot: Held,
    id: String,
    pub target: Address,
    pub listing: Listing,
    pub full_stack: Option<bool>,
}

#[derive(Clone, Copy)]
pub enum Setting {
    Sort,
    Direction,
    FullStack(bool),
}

fn custom(item: &mut Stack) -> Option<&mut HashMap<String, Value>> {
    let Value::Compound(parts) = item.key.get_mut("components")? else {
        return None;
    };
    let Value::Compound(data) = parts.get_mut("minecraft:custom_data")? else {
        return None;
    };
    Some(data)
}

pub fn hand(player: Entity<'_>, item: &Stack) -> Option<Held> {
    let selected = player.player_selected_slot()?;
    let matches = |slot| {
        player
            .player_inventory_stack(slot)
            .and_then(|raw| Stack::parse(&raw))
            .is_some_and(|stack| stack.same_item(item))
    };
    // Item.use lends the actual hand stack. A staged main hand may already
    // have been taken out of the inventory during this callback.
    let slot = if !matches(selected) && matches(40) {
        40
    } else {
        selected
    };
    Some(Held::Slot(slot as usize))
}

impl Remote {
    pub fn bound(slot: Held, item: &Stack) -> Option<Self> {
        let (dimension, pos) = picker::binding(item)?;
        let Value::Compound(parts) = item.key.get("components")? else {
            return None;
        };
        let Value::Compound(data) = parts.get("minecraft:custom_data")? else {
            return None;
        };
        let mode = match data.get("sort") {
            Some(Value::Int(0)) => Sort::Amount,
            Some(Value::Int(2)) => Sort::Mod,
            _ => Sort::Name,
        };
        let full_stack = match data.get("fullstack") {
            Some(Value::Byte(value)) => Some(*value != 0),
            _ => None,
        };
        Some(Self {
            slot,
            id: item.id.clone(),
            target: Address { dimension, pos },
            listing: Listing {
                mode,
                descending: matches!(data.get("down"), Some(Value::Byte(1))),
            },
            full_stack,
        })
    }

    fn current(&self, world: World<'_>, player: Entity<'_>) -> Option<Stack> {
        let item = self.slot.read(world, player)?;
        let (dimension, pos) = picker::binding(&item)?;
        (item.count == 1
            && item.id == self.id
            && self.target.dimension == dimension
            && self.target.pos == pos)
            .then_some(item)
    }

    pub fn present(&self, player: &Player<'_>) -> bool {
        player.with_entity_context(|world, entity| self.current(world, entity).is_some())
            == Some(true)
    }

    /// Change only the requested preference on the exact stack that opened
    /// the view. Slot edits and equipped charms use their own comparisons.
    pub fn change(&self, player: &Player<'_>, setting: Setting) -> Option<Self> {
        player.with_entity_context(|world, entity| {
            let mut item = self.current(world, entity)?;
            let current = Self::bound(self.slot, &item)?;
            let (name, value) = match setting {
                Setting::Sort => (
                    "sort",
                    Value::Int(match current.listing.mode.next() {
                        Sort::Amount => 0,
                        Sort::Name => 1,
                        Sort::Mod => 2,
                    }),
                ),
                Setting::Direction => ("down", Value::Byte(i8::from(!current.listing.descending))),
                Setting::FullStack(full) => ("fullstack", Value::Byte(i8::from(full))),
            };
            custom(&mut item)?.insert(name.into(), value);
            let replacement = item.with_count(1)?;
            if !self.slot.replace(world, entity, &item.raw, &replacement)? {
                return None;
            }
            Self::bound(self.slot, &item)
        })?
    }
}

type Identity = (u64, u32);

fn with_entry<T>(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    remote: Option<&Remote>,
    visit: impl FnOnce(World<'_>, Identity) -> Option<T>,
) -> Option<T> {
    let target = remote.map(|remote| remote.target.dimension.as_str());
    topology::with_storage(world, target, |source| {
        if !is_entry_point(api, source, site, remote.is_some()) {
            return None;
        }
        let snapshot = source.entity_snapshot(site)?;
        visit(source, (snapshot.incarnation, snapshot.state))
    })?
}

pub fn identity(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    remote: Option<&Remote>,
) -> Option<Identity> {
    with_entry(api, world, site, remote, |_, identity| Some(identity))
}

pub fn network(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    remote: Option<&Remote>,
    expected: Option<Identity>,
) -> Option<(Network, Identity)> {
    with_entry(api, world, site, remote, |source, identity| {
        if expected.is_some_and(|previous| previous != identity) {
            return None;
        }
        Some((crate::graph(api, source, site).ok()?, identity))
    })
}
