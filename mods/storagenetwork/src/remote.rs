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
use moddedmc_api::{
    Player, Pos,
    carried_item_ticks::{CarriedItem, InventoryTick},
    content::World,
    entities::Entity,
};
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

/// Fill in guidance missing from a previously saved physical tool. The
/// generated prefix is recognizable, but arbitrary user lore is not.
fn migrate_tooltip(item: &mut Stack) -> Option<Vec<u8>> {
    if item.count != 1
        || owned_data(item).is_some_and(|data| data.contains_key("moddedmc:data"))
            && picker::binding(item).is_none()
    {
        return None;
    }
    let expected = tooltip_lines(&item.id, Some(item));
    if expected.is_empty() {
        return None;
    }
    let defaults = tooltip_lines(&item.id, None);
    let Value::Compound(parts) = item.key.get_mut("components")? else {
        return None;
    };
    if parts
        .get("minecraft:custom_data")
        .is_some_and(|data| !matches!(data, Value::Compound(_)))
    {
        return None;
    }
    if let Some(lore) = parts.get_mut("minecraft:lore") {
        let Value::List(current) = lore else {
            return None;
        };
        if current.starts_with(&expected) {
            return None;
        }
        // Remove at most one occurrence of each owned line from the old
        // leading generated prefix, including the original unbound defaults.
        // Never remove matching text elsewhere in user-authored lore.
        if current.first() == expected.first() {
            let mut owned = expected;
            for line in defaults {
                if !owned.contains(&line) {
                    owned.push(line);
                }
            }
            let prefix = current
                .iter()
                .take_while(|line| {
                    let Some(at) = owned.iter().position(|known| known == *line) else {
                        return false;
                    };
                    owned.remove(at);
                    true
                })
                .count();
            drop(current.drain(..prefix));
        }
    }
    refresh_tooltip(item, &[])?;
    item.with_count(1)
}

pub(super) struct PassiveTooltip;

impl CarriedItem for PassiveTooltip {
    fn inventory_tick(event: InventoryTick<'_>) {
        // Inspect each actually carried remote once per second. No global
        // inventory scan, per-player cache, held action, or repeated write.
        if event.count != 1
            || !(event.slot < 36 || event.slot == 40)
            || !event
                .world
                .game_time()
                .is_some_and(|tick| tick.rem_euclid(20) == i64::from(event.slot % 20))
        {
            return;
        }
        let Ok(_guard) = crate::OPERATIONS.try_lock() else {
            return;
        };
        let held = Held::Slot(event.slot as usize);
        let Some(mut item) = held.read(event.world, event.player) else {
            return;
        };
        if item.id != event.item || item.count != 1 {
            return;
        }
        if let Some(replacement) = migrate_tooltip(&mut item) {
            let _ = held.replace(event.world, event.player, &item.raw, &replacement);
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy(id: &str) -> Option<Stack> {
        let binding = crate::encode_binding(
            None,
            "minecraft:the_nether",
            Pos {
                x: 7,
                y: 84,
                z: -13,
            },
        )?;
        let mut saved: HashMap<String, Value> = fastnbt::from_bytes(&binding).ok()?;
        saved.insert("Enabled".into(), Value::Byte(0));
        let encoded = fastnbt::to_bytes(&saved).ok()?;
        let custom: HashMap<String, Value> = HashMap::from([
            (
                "moddedmc:data".into(),
                Value::ByteArray(fastnbt::ByteArray::new(
                    encoded.into_iter().map(|byte| byte as i8).collect(),
                )),
            ),
            ("MigrationMark".into(), Value::Int(605)),
            ("fullstack".into(), Value::Byte(1)),
            (
                "blockstate".into(),
                fastnbt::nbt!({"Name": "minecraft:oak_planks"}),
            ),
        ]);
        let components: HashMap<String, Value> = HashMap::from([
            ("minecraft:custom_data".into(), Value::Compound(custom)),
            ("minecraft:max_stack_size".into(), Value::Int(1)),
        ]);
        let raw = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(id.into())),
            ("count", Value::Int(1)),
            ("components", Value::Compound(components)),
        ]))
        .ok()?;
        Stack::parse(&raw)
    }

    #[test]
    fn legacy_remote_migration_adds_only_missing_guidance_once() -> Result<(), &'static str> {
        for id in [
            "storagenetwork:inventory_remote",
            "storagenetwork:crafting_remote",
            "storagenetwork:expanded_remote",
            "storagenetwork:collector_remote",
            "storagenetwork:picker_remote",
            "storagenetwork:builder_remote",
        ] {
            let mut item = legacy(id).ok_or("legacy remote")?;
            let owned = owned_data(&item).ok_or("legacy data")?.clone();
            let expected = tooltip_lines(id, Some(&item));
            let replacement = migrate_tooltip(&mut item).ok_or("missing lore")?;
            let updated = Stack::parse(&replacement).ok_or("updated remote")?;
            assert_eq!(updated.id, id);
            assert_eq!(updated.count, 1);
            assert_eq!(owned_data(&updated), Some(&owned));
            let Some(Value::Compound(parts)) = updated.key.get("components") else {
                return Err("updated components");
            };
            assert_eq!(parts.get("minecraft:lore"), Some(&Value::List(expected)));
            assert_eq!(parts.get("minecraft:max_stack_size"), Some(&Value::Int(1)));
            let mut next = updated;
            assert_eq!(migrate_tooltip(&mut next), None);
        }
        Ok(())
    }

    #[test]
    fn old_default_prefix_is_replaced_but_user_lore_and_data_stay() -> Result<(), &'static str> {
        let mut item = legacy("storagenetwork:collector_remote").ok_or("legacy collector")?;
        let expected = tooltip_lines(&item.id, Some(&item));
        let mut old = tooltip_lines(&item.id, None);
        let user_text = note("Keepsake", "green");
        let user_copy = old.first().ok_or("default guidance")?.clone();
        old.extend([user_text.clone(), user_copy.clone()]);
        let Some(Value::Compound(parts)) = item.key.get_mut("components") else {
            return Err("legacy components");
        };
        parts.insert("minecraft:lore".into(), Value::List(old));
        let owned = owned_data(&item).ok_or("legacy data")?.clone();
        let replacement = migrate_tooltip(&mut item).ok_or("missing lore")?;
        let updated = Stack::parse(&replacement).ok_or("updated remote")?;
        let Some(Value::Compound(parts)) = updated.key.get("components") else {
            return Err("updated components");
        };
        let mut wanted = expected;
        wanted.extend([user_text, user_copy]);
        assert_eq!(parts.get("minecraft:lore"), Some(&Value::List(wanted)));
        assert_eq!(owned_data(&updated), Some(&owned));
        Ok(())
    }
    #[test]
    fn malformed_saved_binding_is_not_migrated() -> Result<(), &'static str> {
        let mut item = legacy("storagenetwork:builder_remote").ok_or("legacy builder")?;
        let custom = custom(&mut item).ok_or("legacy data")?;
        custom.insert(
            "moddedmc:data".into(),
            Value::ByteArray(fastnbt::ByteArray::new(vec![1])),
        );
        let before = item.key.clone();
        assert_eq!(migrate_tooltip(&mut item), None);
        assert_eq!(item.key, before);
        Ok(())
    }
}
