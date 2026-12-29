//! Inception delegates to the parent's direct, validated children in slot order.
use super::*;
use moddedmc_api::player_transactions::InventorySnapshot;

use crate::release_settings::JsonInceptionConfig as Config;

const FIELD: &str = "sophisticatedbackpacks:inventory_order";
pub(super) const ORDER: u64 = 322;
pub(super) const TOGGLE: u64 = 326;
const ENABLED: &str = "sophisticatedcore:enabled";

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(|| {
        std::fs::read(moddedmc_api::data_dir().join("inception.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    });
}
pub(super) fn inventories_enabled() -> bool {
    CONFIG
        .get()
        .copied()
        .unwrap_or_default()
        .upgrades_use_inventories_of_backpacks_in_backpack
}
pub(super) fn upgrades_enabled() -> bool {
    CONFIG
        .get()
        .copied()
        .unwrap_or_default()
        .upgrades_in_contained_backpacks_are_functional
}
// Installed Inception always protects the physical child. Only its live
// wrapper delegates automation, transfer and upgrade access to the child.
fn enabled(raw: &[u8]) -> bool {
    matches!(tank::field(raw, ENABLED), Some(None | Some(Value::Byte(1))))
}

pub(super) fn active(bag: &Bag) -> bool {
    bag.upgrades
        .iter()
        .flatten()
        .any(|raw| is_inception(raw) && enabled(raw))
}

pub(super) fn toggle_enabled(raw: &mut Vec<u8>) -> Option<bool> {
    if !is_inception(raw) {
        return None;
    }
    let before = match tank::field(raw, ENABLED)? {
        None | Some(Value::Byte(1)) => true,
        Some(Value::Byte(0)) => false,
        _ => return None,
    };
    *raw = tank::set_field(raw, ENABLED, Value::Byte(i8::from(!before)))?;
    Some(!before)
}

pub(super) fn children_first(bag: &Bag) -> bool {
    bag.upgrades
        .iter()
        .flatten()
        .find(|raw| is_inception(raw))
        .and_then(|raw| tank::field(raw, FIELD).flatten())
        == Some(Value::String("incepted_first".into()))
}

fn toggle_order(raw: &[u8], first: bool) -> Stack {
    if !is_inception(raw) {
        return None;
    }
    tank::set_field(
        raw,
        FIELD,
        Value::String(
            if first {
                "main_first"
            } else {
                "incepted_first"
            }
            .into(),
        ),
    )
}

fn guest_order_carrier(bag: &Bag) -> Option<(u64, u8)> {
    let is_carrier = |raw: &[u8]| item_id(raw).is_some_and(|id| tier(&id).is_some());
    if bag.upgrades.iter().flatten().any(|raw| is_carrier(raw)) {
        return None;
    }
    let mut carriers = bag.items.iter().flatten().filter(|raw| is_carrier(raw));
    let child = single_bag(carriers.next()?)?;
    carriers.next().is_none().then_some(child)
}

pub(super) fn guest_order_child(store: &Store, root: u64, bag: &Bag) -> Option<(u64, u8)> {
    let child = guest_order_carrier(bag)?;
    if !active(bag)
        || bag.infinity() != 0
        || !inventories_enabled()
        || children(store, root).as_slice() != [root, child.0]
    {
        return None;
    }
    let child_bag = store.bags.get(&child.0)?;
    (!child_bag.has_inception() && !child_bag.has_children() && child_bag.infinity() == 0)
        .then_some(child)
}

pub(super) fn toggle(event: &Action<'_>, ctx: Context) {
    let toggling_order = event.tag == ORDER;
    if toggling_order && !inventories_enabled() {
        return;
    }
    let guest_sample = if ctx.guest_holder.is_some() {
        if !guest_inception_order(ctx, event.tag) {
            return;
        }
        let Some(&kind) = KIND.get() else { return };
        let Some(cursor) = HOST
            .get()
            .and_then(|host| host.cursor.get(&event.player, kind, ctx.menu))
        else {
            return;
        };
        if !cursor.is_empty() {
            return;
        }
        let Some((child, items, upgrades)) = ACTIVE.lock().ok().and_then(|views| {
            let view = views.get(&ctx.bag)?;
            if view.context != ctx || view.pending_upgrade_redraw {
                return None;
            }
            let bag = view.bag.as_ref()?;
            Some((guest_order_carrier(bag)?, bag.items.clone(), bag.upgrades.clone()))
        }) else {
            return;
        };
        // Observe physical child custody before the store lock, as with the
        // actual guest wearer check at the authenticated menu-action boundary.
        if !no_foreign_carrier(event.world, None, child.0) {
            return;
        }
        Some((child, items, upgrades))
    } else {
        None
    };
    let Ok(_lock) = STORE_LOCK.lock() else { return };
    let Some(snapshot) = ACTIVE.lock().ok().and_then(|views| {
        let view = views.get(&ctx.bag)?;
        (view.context == ctx && !view.pending_upgrade_redraw)
            .then(|| view.bag.clone())
            .flatten()
    }) else {
        return;
    };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !store.live_context(event.world, ctx) {
        return;
    }
    let bank = store.canonical(ctx.bag);
    if let Some((child, items, upgrades)) = guest_sample
        && (bank != ctx.bag
            || snapshot.items != items
            || snapshot.upgrades != upgrades
            || !store.bags.get(&bank).is_some_and(|bag| {
                bag.settings.another_player_can_open
                    && bag.items == items
                    && bag.upgrades == upgrades
                    && guest_order_child(&store, bank, bag) == Some(child)
            }))
    {
        return;
    }
    let Some(bag) = store.bags.get_mut(&bank) else {
        return;
    };
    if bag.upgrades != snapshot.upgrades {
        return;
    }
    let first = children_first(bag);
    let Some(raw) = bag
        .upgrades
        .iter_mut()
        .flatten()
        .find(|raw| is_inception(raw))
    else {
        return;
    };
    let message = if toggling_order {
        if !enabled(raw) {
            return;
        }
        let Some(next) = toggle_order(raw, first) else {
            return;
        };
        *raw = next;
        if first {
            "Inception: main backpack first"
        } else {
            "Inception: nested backpacks first"
        }
    } else {
        let Some(enabled) = toggle_enabled(raw) else {
            return;
        };
        if enabled {
            "Inception automation enabled"
        } else {
            "Inception automation disabled"
        }
    };
    if write(event.world, &store) {
        event.player.action_bar(message);
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(UPGRADES),
            },
        );
    }
}

// Java's wrapper accessor always enumerates the main backpack before its children.
// Inventory, fluid and energy handlers instead use the persisted inventory order.
pub(super) fn members(store: &Store, root: u64) -> Vec<u64> {
    children(store, root)
}

fn children(store: &Store, root: u64) -> Vec<u64> {
    let Some(bag) = store.bags.get(&root) else {
        return Vec::new();
    };
    let mut ids = vec![root];
    let link = store.group_view(root, bag.tier);
    if !active(bag) || link.is_some() {
        return ids;
    }
    let placed = store.placed.contains_key(&root);
    for (slot, raw) in bag.items.iter().enumerate() {
        let Some((id, tier)) = raw.as_deref().and_then(single_bag) else {
            continue;
        };
        if store.record_lockout(id, tier).is_none()
            && store
                .child_reference_lockout(
                    id,
                    tier,
                    Parent {
                        bag: root,
                        tier: bag.tier,
                        slot,
                        link,
                    },
                    placed,
                )
                .is_none()
            && store.group_view(id, tier).is_none()
            && store.bags[&id].tier == tier
        {
            ids.push(id);
        }
    }
    ids
}

// Released attached handlers resolve the parent and each physically present
// child independently. An alias can name a bank, but never provides a second
// route to the same bank. The caller admits the physical child, not its alias.
fn routed_children(
    store: &Store,
    carrier: u64,
    tier: u8,
    enabled: bool,
    placed: bool,
    available: impl Fn(u64, u64) -> bool,
) -> Vec<u64> {
    let root = store.canonical(carrier);
    let mut routes = vec![root];
    let Some(bag) = store.bags.get(&root) else {
        return routes;
    };
    if !enabled || !active(bag) {
        return routes;
    }
    let link = store.group_view(carrier, tier);
    let mut seen = std::collections::BTreeSet::from([root]);
    for (slot, raw) in bag.items.iter().enumerate() {
        let Some((child, child_tier)) = raw.as_deref().and_then(single_bag) else {
            continue;
        };
        let bank = store.canonical(child);
        let parent = Parent {
            bag: carrier,
            tier,
            slot,
            link,
        };
        if !seen.contains(&bank)
            && store.bags.get(&child).is_some_and(|b| b.tier == child_tier)
            && store
                .child_lockout_at(child, child_tier, parent, placed)
                .is_none()
            && available(child, bank)
        {
            seen.insert(bank);
            routes.push(bank);
        }
    }
    routes
}

pub(super) fn placed_routes(
    store: &Store,
    carrier: u64,
    tier: u8,
    enabled: bool,
    available: impl Fn(u64, u64) -> bool,
) -> Vec<u64> {
    let mut routes = routed_children(store, carrier, tier, enabled, true, available);
    if routes.len() > 1 && store.bags.get(&routes[0]).is_some_and(children_first) {
        routes.rotate_left(1);
    }
    routes
}

pub(super) fn placed_passive_members(
    store: &Store,
    root: u64,
    tier: u8,
    available: impl Fn(u64) -> bool,
) -> Vec<u64> {
    debug_assert_eq!(store.canonical(root), root);
    routed_children(store, root, tier, true, true, |child, _| available(child))
}

pub(super) fn held_members(store: &Store, root: u64, snapshot: &InventorySnapshot) -> Vec<u64> {
    held_children(members(store, root), root, snapshot)
}

// Only callers that already admitted the actual held primary use this.
pub(super) fn held_passive_members(
    store: &Store,
    root: u64,
    snapshot: &InventorySnapshot,
    available: impl Fn(u64) -> bool,
) -> Vec<u64> {
    let Some(parent) = store.bags.get(&root) else {
        return Vec::new();
    };
    debug_assert_eq!(store.canonical(root), root);
    routed_children(store, root, parent.tier, true, false, |child, _| {
        held_child_is_unique(snapshot, child) && available(child)
    })
}

fn held_child_is_unique(snapshot: &InventorySnapshot, id: u64) -> bool {
    !snapshot
        .slots
        .iter()
        .chain(std::iter::once(&snapshot.cursor))
        .any(|raw| stack_bag(raw).is_some_and(|(other, _)| other == id))
}

fn held_children(members: Vec<u64>, root: u64, snapshot: &InventorySnapshot) -> Vec<u64> {
    members
        .into_iter()
        .filter(|&id| id == root || held_child_is_unique(snapshot, id))
        .collect()
}

pub(super) fn upgrade_bags(members: &[u64]) -> impl Iterator<Item = u64> + '_ {
    members
        .iter()
        .copied()
        .take(if upgrades_enabled() { members.len() } else { 1 })
}

pub(super) fn ordered(store: &Store, id: u64, allowed: &[u64], enabled: bool) -> Vec<u64> {
    let mut result = vec![id];
    if enabled {
        result = members(store, id)
            .into_iter()
            .filter(|member| allowed.contains(member))
            .collect();
        if result.len() > 1 && children_first(&store.bags[&id]) {
            result.rotate_left(1);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_order_requires_one_ordinary_existing_child() -> Result<(), &'static str> {
        let mut store = Store::default();
        let mut root = Bag::new(3);
        root.upgrades[0] = super::marker(INCEPTION);
        let child = super::marker("sophisticatedbackpacks:backpack").ok_or("child item")?;
        let child = with_new_identity(&child, 2).ok_or("child identity")?;
        root.items[0] = Some(child.clone());
        store.bags.insert(1, root);
        store.bags.insert(2, Bag::new(0));
        assert_eq!(
            guest_order_child(&store, 1, &store.bags[&1]),
            Some((2, 0))
        );
        store.bags.get_mut(&1).ok_or("root")?.items[1] = Some(child);
        assert_eq!(guest_order_child(&store, 1, &store.bags[&1]), None);
        store.bags.get_mut(&1).ok_or("root")?.items[1] = None;
        store.bags.get_mut(&2).ok_or("child")?.upgrades[0] = super::marker(INCEPTION);
        assert_eq!(guest_order_child(&store, 1, &store.bags[&1]), None);
        Ok(())
    }

    #[test]
    fn disabling_preserves_upgrade_order_and_stack_components() {
        let initial = super::marker("sophisticatedbackpacks:inception_upgrade").unwrap();
        let mut raw = toggle_order(&initial, false).unwrap();
        assert!(enabled(&raw));
        assert_eq!(toggle_enabled(&mut raw), Some(false));
        assert!(!enabled(&raw));
        assert_eq!(
            tank::field(&raw, FIELD),
            Some(Some(Value::String("incepted_first".into())))
        );
        assert!(is_inception(&raw));
        assert_eq!(toggle_enabled(&mut raw), Some(true));
        assert!(enabled(&raw));
        assert_eq!(
            tank::field(&raw, FIELD),
            Some(Some(Value::String("incepted_first".into())))
        );
    }

    #[test]
    fn generated_inception_config_retains_independent_boolean_admission()
    -> Result<(), serde_json::Error> {
        let default: Config = serde_json::from_str("{}")?;
        assert!(default.upgrades_use_inventories_of_backpacks_in_backpack);
        assert!(default.upgrades_in_contained_backpacks_are_functional);
        let selected: Config = serde_json::from_str(
            r#"{"upgradesUseInventoriesOfBackpacksInBackpack":false,"other":1}"#,
        )?;
        assert!(!selected.upgrades_use_inventories_of_backpacks_in_backpack);
        assert!(selected.upgrades_in_contained_backpacks_are_functional);
        assert!(
            serde_json::from_str::<Config>(r#"{"upgradesInContainedBackpacksAreFunctional":0}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<Config>(
                r#"{"upgradesInContainedBackpacksAreFunctional":true,
                    "upgradesInContainedBackpacksAreFunctional":false}"#
            )
            .is_err()
        );
        Ok(())
    }
}
