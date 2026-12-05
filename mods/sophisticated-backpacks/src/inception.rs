//! Inception delegates to the parent's direct, validated children in slot order.
use super::*;
use moddedmc_api::player_transactions::InventorySnapshot;

const FIELD: &str = "sophisticatedbackpacks:inventory_order";
pub(super) const ORDER: u64 = 322;

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    upgrades_use_inventories_of_backpacks_in_backpack: bool,
    upgrades_in_contained_backpacks_are_functional: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            upgrades_use_inventories_of_backpacks_in_backpack: true,
            upgrades_in_contained_backpacks_are_functional: true,
        }
    }
}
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

pub(super) fn toggle(event: &Action<'_>, ctx: Context) {
    if !inventories_enabled() {
        return;
    }
    let Ok(_lock) = STORE_LOCK.lock() else { return };
    let Some(snapshot) = ACTIVE.lock().ok().and_then(|views| {
        let view = views.get(&ctx.bag)?;
        (view.context == ctx).then(|| view.bag.clone()).flatten()
    }) else {
        return;
    };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !store.live_context(event.world, ctx) {
        return;
    }
    let Some(bag) = store.bags.get_mut(&ctx.bag) else {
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
    let Some(next) = toggle_order(raw, first) else {
        return;
    };
    *raw = next;
    if write(event.world, &store) {
        event.player.action_bar(if first {
            "Inception: main backpack first"
        } else {
            "Inception: nested backpacks first"
        });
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
    let Some(bag) = store.bags.get(&root) else {
        return Vec::new();
    };
    let mut ids = vec![root];
    if !bag.has_inception() || store.group_view(root, bag.tier).is_some() {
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

pub(super) fn held_members(store: &Store, root: u64, snapshot: &InventorySnapshot) -> Vec<u64> {
    members(store, root)
        .into_iter()
        .filter(|&id| {
            id == root
                || (!snapshot
                    .slots
                    .iter()
                    .any(|raw| stack_bag(raw).is_some_and(|(other, _)| other == id))
                    && !stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id))
        })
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

    fn carrier(id: u64) -> Stack {
        tank::set_field(
            &marker("sophisticatedbackpacks:backpack").unwrap(),
            "moddedmc:data",
            Value::ByteArray(fastnbt::ByteArray::new(
                id.to_le_bytes().map(|b| b as i8).to_vec(),
            )),
        )
    }

    #[test]
    fn order_is_stored_on_upgrade_and_children_are_slot_ordered() {
        let mut store = Store::default();
        let mut root = Bag::new(2);
        root.upgrades[0] = marker(INCEPTION);
        root.items[2] = carrier(3);
        root.items[4] = carrier(2);
        store.bags.insert(1, root);
        store.bags.insert(2, Bag::new(0));
        store.bags.insert(3, Bag::new(0));
        assert_eq!(members(&store, 1), vec![1, 3, 2]);
        assert_eq!(ordered(&store, 1, &[1, 2, 3], true), vec![1, 3, 2]);
        let root = store.bags.get_mut(&1).unwrap();
        root.upgrades[0] = toggle_order(root.upgrades[0].as_deref().unwrap(), false);
        let mut store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        assert_eq!(ordered(&store, 1, &[1, 2, 3], true), vec![3, 2, 1]);
        assert_eq!(ordered(&store, 1, &[1, 2, 3], false), vec![1]);
        assert_eq!(ordered(&store, 3, &[1, 2, 3], true), vec![3]);
        store.bags.get_mut(&1).unwrap().items[5] = carrier(3);
        assert_eq!(members(&store, 1), vec![1, 2]);
        store.bags.get_mut(&1).unwrap().upgrades[0] = None;
        assert_eq!(members(&store, 1), vec![1]);
    }
}
