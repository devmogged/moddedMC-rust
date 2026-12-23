//! Storage Remote menus live alongside their player. Only the network lookup
//! runs in the dimension recorded on the item.
use crate::{
    Listing, Runtime,
    collector::Held,
    is_entry_point, picker,
    preferences::{Owner, Setting},
    receiver::Address,
    stack::Stack,
    topology::{self, Network},
};
use fastnbt::Value;
use moddedmc_api::{Player, Pos, content::World, entities::Entity};
use std::collections::HashMap;

fn note(text: &str, color: &str) -> Value {
    fastnbt::nbt!({"text": text, "color": color, "italic": 0i8})
}

fn hint(id: &str) -> Option<&'static str> {
    Some(match id {
        "storagenetwork:inventory_remote" | "storagenetwork:crafting_remote" => {
            "Use on a Storage Network Root to link this remote."
        }
        "storagenetwork:expanded_remote" => {
            "Large inventory view. Use a low GUI scale if it does not fit."
        }
        "storagenetwork:builder_remote" => "Use on a Root to link, then tap a block to select it.",
        "storagenetwork:collector_remote" => "Send picked-up items to the linked network.",
        "storagenetwork:picker_remote" => "Use on a block to request matching items.",
        _ => return None,
    })
}

fn owned_data(item: &Stack) -> Option<&HashMap<String, Value>> {
    let Value::Compound(parts) = item.key.get("components")? else {
        return None;
    };
    let Value::Compound(data) = parts.get("minecraft:custom_data")? else {
        return None;
    };
    Some(data)
}

pub(crate) fn tooltip_lines(id: &str, item: Option<&Stack>) -> Vec<Value> {
    let Some(hint) = hint(id) else {
        return Vec::new();
    };
    let mut lines = vec![note(hint, "gray")];
    if let Some((dimension, Pos { x, y, z })) = item.and_then(picker::binding) {
        lines.push(note(&format!("[{x}, {y}, {z}, {dimension}]"), "dark_gray"));
    }
    if id == "storagenetwork:collector_remote" {
        let enabled = item
            .and_then(owned_data)
            .and_then(|custom| custom.get("moddedmc:data"))
            .and_then(|value| match value {
                Value::ByteArray(bytes) => Some(bytes),
                _ => None,
            })
            .and_then(|bytes| {
                let raw: Vec<_> = bytes.iter().map(|&value| value as u8).collect();
                fastnbt::from_bytes::<HashMap<String, Value>>(&raw).ok()
            })
            .is_none_or(|fields| fields.get("Enabled") != Some(&Value::Byte(0)));
        lines.push(note(
            if enabled {
                "Collecting: On"
            } else {
                "Collecting: Off"
            },
            "dark_gray",
        ));
    }
    if id == "storagenetwork:builder_remote" {
        let selected = item
            .and_then(owned_data)
            .and_then(|data| data.get("blockstate"))
            .and_then(|value| match value {
                Value::Compound(block) => block.get("Name"),
                _ => None,
            })
            .and_then(|value| match value {
                Value::String(id) => Some(id),
                _ => None,
            });
        if let Some(id) = selected {
            lines.push(
                fastnbt::nbt!({"text": "Selected block: ", "color": "aqua", "italic": 0i8,
                "extra": [{"translate": format!("block.{}", id.replace(':', "."))}]}),
            );
        } else {
            lines.push(note("No block selected", "aqua"));
        }
    }
    lines
}

/// Keep user-authored lore intact while replacing only this tool's former
/// guidance. Native and stock clients do not run the Java tooltip callback.
pub(crate) fn refresh_tooltip(item: &mut Stack, previous: &[Value]) -> Option<()> {
    let next = tooltip_lines(&item.id, Some(item));
    let Value::Compound(parts) = item.key.get_mut("components")? else {
        return None;
    };
    let Value::List(current) = parts
        .entry("minecraft:lore".into())
        .or_insert_with(|| Value::List(Vec::new()))
    else {
        return None;
    };
    for prior in previous {
        if let Some(at) = current.iter().position(|line| line == prior) {
            current.remove(at);
        }
    }
    for line in current.iter_mut() {
        if let Value::String(text) = line {
            *line = fastnbt::nbt!({"text": text.as_str()});
        }
    }
    current.splice(0..0, next);
    Some(())
}

pub(crate) fn bind_item(
    mut item: Stack,
    previous_data: Option<&[u8]>,
    dimension: &str,
    pos: Pos,
) -> Option<Vec<u8>> {
    let prior = tooltip_lines(&item.id, Some(&item));
    let encoded = crate::encode_binding(previous_data, dimension, pos)?;
    let Value::Compound(parts) = item.key.get_mut("components")? else {
        return None;
    };
    let Value::Compound(custom) = parts
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    custom.insert(
        "moddedmc:data".into(),
        Value::ByteArray(fastnbt::ByteArray::new(
            encoded.into_iter().map(|byte| byte as i8).collect(),
        )),
    );
    refresh_tooltip(&mut item, &prior)?;
    item.with_count(item.count)
}
#[derive(Clone)]
pub struct Remote {
    slot: Held,
    id: String,
    pub target: Address,
    pub listing: Listing,
    pub full_stack: Option<bool>,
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
        let full_stack = match data.get("fullstack") {
            Some(Value::Byte(value)) => Some(*value != 0),
            _ => None,
        };
        Some(Self {
            slot,
            id: item.id.clone(),
            target: Address { dimension, pos },
            listing: Listing::read(Owner::Remote, data),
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
            setting.apply(Owner::Remote, custom(&mut item)?);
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
    terminal: bool,
) -> Option<(Network, Identity)> {
    with_entry(api, world, site, remote, |source, identity| {
        if expected.is_some_and(|previous| previous != identity) {
            return None;
        }
        Some((
            crate::receiver::graph(api, source, site, terminal).ok()?,
            identity,
        ))
    })
}
