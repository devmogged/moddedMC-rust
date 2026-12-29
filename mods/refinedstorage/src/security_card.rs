//! Refined Storage v3.2.1 security card editing. The six built-in permissions
//! default to allowed; an explicit decision can be reset independently.
use crate::{NEXT_SESSION, OPERATIONS, RUNTIME, Runtime, SESSION_TTL, Stack, decorated};
use fastnbt::Value;
use moddedmc_api::{
    Player,
    content::{World, loaded_worlds},
    entities::Entity,
    interaction::{UseItem, UseResult},
    inventory_menu::{Access, Action, ActionSlots, Control},
    mobs,
    player_transactions::SlotEdit,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, atomic::Ordering},
};

pub const CARD: &str = "refinedstorage:security_card";
pub const FALLBACK: &str = "refinedstorage:fallback_security_card";
const KEY: &str = "refinedstorage:security_card";
const PERMISSIONS: [&str; 6] = [
    "insert",
    "extract",
    "autocrafting",
    "open",
    "build",
    "security",
];
const TOGGLE: u64 = 1;
const RESET: u64 = 10;
const BIND: u64 = 100;
const PREVIOUS: u64 = 200;
const NEXT: u64 = 201;
const PAGE: usize = 27;
type Compound = HashMap<String, Value>;

pub fn is_card(id: &str) -> bool {
    matches!(id, CARD | FALLBACK)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Actor {
    pub(crate) uuid: String,
    pub(crate) name: String,
}

pub(crate) fn actor(entity: Entity<'_>) -> Option<Actor> {
    let uuid = mobs::require().ok()?.uuid(entity)?;
    let player = entity.as_player()?;
    Some(Actor {
        uuid: format!("{:032x}", u128::from_be_bytes(uuid)),
        name: player.name().into(),
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) bound: Option<Actor>,
    permissions: [Option<bool>; 6],
    nonce: u64,
}

impl Card {
    pub(crate) fn allowed(&self, index: usize) -> bool {
        self.permissions[index].unwrap_or(true)
    }

    pub(crate) fn decode(stack: &Stack) -> Option<Self> {
        if !is_card(&stack.id) || stack.count != 1 {
            return None;
        }
        let Some(value) = stack.key.get("components") else {
            return Some(Self::default());
        };
        let Value::Compound(components) = value else {
            return None;
        };
        let Some(value) = components.get("minecraft:custom_data") else {
            return Some(Self::default());
        };
        let Value::Compound(data) = value else {
            return None;
        };
        let Some(value) = data.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(card) = value else {
            return None;
        };
        let bound = match (card.get("playerId"), card.get("playerName")) {
            (None, None) => None,
            (Some(Value::String(uuid)), Some(Value::String(name)))
                if stack.id == CARD
                    && uuid.len() == 32
                    && uuid.bytes().all(|b| b.is_ascii_hexdigit())
                    && !name.is_empty() =>
            {
                Some(Actor {
                    uuid: uuid.clone(),
                    name: name.clone(),
                })
            }
            _ => return None,
        };
        let mut permissions = [None; 6];
        if let Some(value) = card.get("permissions") {
            let Value::Compound(map) = value else {
                return None;
            };
            for (i, permission) in PERMISSIONS.iter().enumerate() {
                permissions[i] = match map.get(*permission) {
                    None => None,
                    Some(Value::Byte(0)) => Some(false),
                    Some(Value::Byte(1)) => Some(true),
                    _ => return None,
                };
            }
        }
        let nonce = match card.get("nonce") {
            None => 0,
            Some(Value::Long(nonce)) => *nonce as u64,
            _ => return None,
        };
        Some(Self {
            bound,
            permissions,
            nonce,
        })
    }

    fn encode(&self, stack: &Stack) -> Option<Vec<u8>> {
        let mut root = stack.key.clone();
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
        let mut card = Compound::from([("nonce".into(), Value::Long(self.nonce as i64))]);
        if let Some(bound) = &self.bound {
            card.insert("playerId".into(), Value::String(bound.uuid.clone()));
            card.insert("playerName".into(), Value::String(bound.name.clone()));
        }
        let permissions: Compound = PERMISSIONS
            .iter()
            .zip(self.permissions)
            .filter_map(|(name, value)| Some(((*name).into(), Value::Byte(i8::from(value?)))))
            .collect();
        if !permissions.is_empty() {
            card.insert("permissions".into(), Value::Compound(permissions));
        }
        data.insert(KEY.into(), Value::Compound(card));
        let bytes = fastnbt::to_bytes(&root).ok()?;
        (bytes.len() <= moddedmc_api::abi::MAX_STACK_BYTES).then_some(bytes)
    }
}

#[derive(Clone)]
struct View {
    owner: Actor,
    slot: u32,
    expected: Stack,
    page: usize,
    offered: Vec<Actor>,
    expires: u64,
}
static VIEWS: LazyLock<Mutex<HashMap<u64, View>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn world_candidates(api: Runtime, world: World<'_>) -> Option<Vec<Actor>> {
    api.entities
        .players(world)
        .into_iter()
        .map(|id| api.entities.with_entity(world, id, actor).flatten())
        .collect()
}

// The release uses the server's online player list, not the world of the
// card holder. Only owned identities leave a loaded-world callback.
fn candidates(api: Runtime, world: World<'_>) -> Option<Vec<Actor>> {
    let local = world.dimension_id()?;
    let worlds = loaded_worlds::require().ok()?;
    let mut dimensions: Vec<_> = moddedmc_api::world::require().ok()?.dimensions().collect();
    dimensions.sort_unstable();
    if !dimensions.contains(&local) || dimensions.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }
    let mut players = Vec::new();
    for dimension in dimensions {
        if dimension == local {
            players.extend(world_candidates(api, world)?);
        } else {
            players.extend(worlds.with_world(dimension, |other| world_candidates(api, other))??);
        }
    }
    roster(players)
}

fn roster(players: Vec<Actor>) -> Option<Vec<Actor>> {
    let mut by_uuid = HashMap::<String, Actor>::new();
    for player in players {
        match by_uuid.entry(player.uuid.clone()) {
            std::collections::hash_map::Entry::Occupied(prior) => {
                if prior.get().name != player.name {
                    return None;
                }
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(player);
            }
        }
    }
    let mut players: Vec<_> = by_uuid.into_values().collect();
    players.sort_by(|a, b| a.name.cmp(&b.name).then(a.uuid.cmp(&b.uuid)));
    Some(players)
}

fn show(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    owner: Actor,
    slot: u32,
    expected: Stack,
    page: usize,
) -> bool {
    let Some(card) = Card::decode(&expected) else {
        return false;
    };
    let players = if expected.id == CARD {
        let Some(players) = candidates(api, world) else {
            return false;
        };
        players
    } else {
        Vec::new()
    };
    let page = page.min(players.len().saturating_sub(1) / PAGE);
    let offered: Vec<_> = players
        .iter()
        .skip(page * PAGE)
        .take(PAGE)
        .cloned()
        .collect();
    let mut slots = vec![None; 54];
    let mut controls = Vec::new();
    let mut button = |slot: usize, tag, item, label: &str| {
        slots[slot] = Stack::of(item).and_then(|icon| decorated(&icon, Some(label), &[], false));
        controls.push(Control {
            slot: slot as u8,
            tag,
        });
    };
    for (i, name) in PERMISSIONS.iter().enumerate() {
        let status = if card.allowed(i) { "Allowed" } else { "Denied" };
        let dirty = if card.permissions[i].is_some() {
            " (explicit)"
        } else {
            " (default)"
        };
        button(
            i,
            TOGGLE + i as u64,
            if card.allowed(i) {
                "minecraft:lime_dye"
            } else {
                "minecraft:red_dye"
            },
            &format!("{name}: {status}{dirty}"),
        );
        button(
            9 + i,
            RESET + i as u64,
            "minecraft:paper",
            &format!("Reset {name}"),
        );
    }
    for (i, candidate) in offered.iter().enumerate() {
        let bound = card
            .bound
            .as_ref()
            .is_some_and(|a| a.uuid == candidate.uuid);
        button(
            18 + i,
            BIND + i as u64,
            if bound {
                "minecraft:lime_dye"
            } else {
                "minecraft:player_head"
            },
            &candidate.name,
        );
    }
    if page > 0 {
        button(45, PREVIOUS, "minecraft:arrow", "Previous players");
    }
    if (page + 1) * PAGE < players.len() {
        button(53, NEXT, "minecraft:arrow", "Next players");
    }
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    let Ok(mut views) = VIEWS.lock() else {
        return false;
    };
    views.retain(|_, view| view.owner.uuid != owner.uuid && view.expires >= now);
    views.insert(
        id,
        View {
            owner,
            slot,
            expected,
            page,
            offered,
            expires: now.saturating_add(SESSION_TTL),
        },
    );
    drop(views);
    let title = card.bound.map_or_else(
        || "Fallback Security Card".to_owned(),
        |a| format!("Security Card: {}", a.name),
    );
    let opened = api.menus.open(
        player,
        api.kind,
        id,
        &title,
        ActionSlots {
            world,
            access: &[Access {
                take: false,
                insert: false,
            }; 54],
            controls: &controls,
        },
        || Some(slots),
    );
    if !opened && let Ok(mut views) = VIEWS.lock() {
        views.remove(&id);
    }
    opened
}

pub fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if !is_card(ctx.item) {
        return UseResult::Pass;
    }
    let Some(api) = RUNTIME.get().copied() else {
        return UseResult::Fail;
    };
    let Some(entity) = ctx.player else {
        return UseResult::Fail;
    };
    let Some(player) = entity.as_player() else {
        return UseResult::Fail;
    };
    let Some(owner) = actor(entity) else {
        return UseResult::Fail;
    };
    let Some(stack) = ctx.stack.read().as_deref().and_then(Stack::parse) else {
        return UseResult::Fail;
    };
    let Some(mut card) = Card::decode(&stack) else {
        return UseResult::Fail;
    };
    let Ok(_guard) = OPERATIONS.lock() else {
        return UseResult::Fail;
    };
    if stack.id == CARD && card.bound.is_none() {
        card.bound = Some(owner.clone());
    }
    card.nonce = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    if ctx.sneaking() {
        card.permissions = [None; 6];
        if card
            .encode(&stack)
            .is_some_and(|bytes| ctx.stack.write(&bytes))
        {
            player.action_bar("Cleared security card permissions");
            return UseResult::Consume;
        }
        return UseResult::Fail;
    }
    // The immediate-use ABI omits the hand. Refuse ambiguous identical hands
    // rather than authorizing a view against a different physical card.
    let mut matches = [entity.player_selected_slot().filter(|s| *s < 9), Some(40)]
        .into_iter()
        .flatten()
        .filter(|slot| {
            entity
                .player_inventory_stack(*slot)
                .as_deref()
                .and_then(Stack::parse)
                .is_some_and(|live| live.same_item(&stack) && live.count == 1)
        });
    let Some(slot) = matches.next() else {
        return UseResult::Fail;
    };
    if matches.next().is_some() {
        player.action_bar("Hold only one identical security card when editing");
        return UseResult::Consume;
    }
    let Some(bytes) = card.encode(&stack) else {
        return UseResult::Fail;
    };
    let Some(expected) = Stack::parse(&bytes) else {
        return UseResult::Fail;
    };
    if !ctx.stack.write(&bytes) {
        return UseResult::Fail;
    }
    let _ = show(api, ctx.world, &player, owner, slot, expected, 0);
    UseResult::Consume
}

/// Return true for a recognized card view even if its current preimage fails.
pub fn action(api: Runtime, ctx: &Action<'_>) -> bool {
    let Some(view) = VIEWS
        .lock()
        .ok()
        .and_then(|views| views.get(&ctx.inventory).cloned())
    else {
        return false;
    };
    let Ok(_guard) = OPERATIONS.lock() else {
        return true;
    };
    if moddedmc_api::tick_count() > view.expires {
        return true;
    }
    let result = ctx
        .player
        .with_entity_context(|_, entity| {
            let owner = actor(entity)?;
            if owner.uuid != view.owner.uuid {
                return None;
            }
            let before = entity.player_inventory_stack(view.slot)?;
            let stack = Stack::parse(&before)?;
            if stack.count != 1 || !stack.same_item(&view.expected) {
                return None;
            }
            let mut card = Card::decode(&stack)?;
            let mut page = view.page;
            match ctx.tag {
                PREVIOUS => page = page.saturating_sub(1),
                NEXT => page = page.saturating_add(1),
                tag if (TOGGLE..TOGGLE + 6).contains(&tag) => {
                    let i = (tag - TOGGLE) as usize;
                    card.permissions[i] = Some(!card.allowed(i));
                }
                tag if (RESET..RESET + 6).contains(&tag) => {
                    card.permissions[(tag - RESET) as usize] = None
                }
                tag if (BIND..BIND + PAGE as u64).contains(&tag) && stack.id == CARD => {
                    let target = view.offered.get((tag - BIND) as usize)?;
                    // Resolve the exact originally offered UUID from the
                    // current global online roster; it may have changed worlds.
                    card.bound = Some(
                        candidates(api, ctx.world)?
                            .into_iter()
                            .find(|actor| actor.uuid == target.uuid)?,
                    );
                }
                _ => return None,
            }
            card.nonce = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
            let bytes = card.encode(&stack)?;
            if !api.player_transactions.compare(
                ctx.world,
                entity,
                &[SlotEdit {
                    slot: view.slot,
                    expected: &before,
                    replacement: &bytes,
                }],
                None,
            ) {
                return None;
            }
            Some((owner, Stack::parse(&bytes)?, page))
        })
        .flatten();
    if let Some((owner, expected, page)) = result {
        let _ = show(
            api,
            ctx.world,
            &ctx.player,
            owner,
            view.slot,
            expected,
            page,
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(uuid: &str, name: &str) -> Actor {
        Actor {
            uuid: uuid.into(),
            name: name.into(),
        }
    }

    #[test]
    fn server_roster_deduplicates_uuid_and_preserves_existing_order() {
        let alice = player("01", "Alice");
        let bob = player("02", "Bob");
        let other_bob = player("03", "Bob");
        assert_eq!(
            roster(vec![
                other_bob.clone(),
                bob.clone(),
                alice.clone(),
                alice.clone(),
            ]),
            Some(vec![alice, bob, other_bob])
        );
        assert_eq!(roster(Vec::new()), Some(Vec::new()));
    }

    #[test]
    fn conflicting_current_identity_for_same_uuid_is_not_offered() {
        assert_eq!(
            roster(vec![player("01", "Alice"), player("01", "Bob")]),
            None
        );
    }
}
