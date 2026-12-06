//! The backpack store is the canonical linked-storage backend. Membership and
//! linker mutations in this module are confined to that single saved record.
//! Physical stack/block transitions need the host durable-transfer journal.
use super::*;
use std::collections::BTreeSet;

pub const LINKER: &str = "sophisticatedcore:ender_linker";
pub const LINK: u64 = 80;
pub const UNLINK: u64 = 81;
pub const CLEAR: u64 = 82;

pub fn control_icon(id: &str, name: &str) -> Stack {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String(name.into()),
            )])),
        ),
    ]))
    .ok()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    owner: [u8; 16],
    primary: u64,
    endpoints: BTreeSet<u64>,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    pub group: u64,
    pub canonical: u64,
    pub generation: u64,
    pub carrier_tier: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Linker {
    Blank,
    Target(u64),
}

fn linker(raw: &[u8]) -> Option<Linker> {
    if single_item_id(raw)?.as_str() != LINKER {
        return None;
    }
    let fields = stack_fields(raw)?;
    let Some(components) = fields.get("components") else {
        return Some(Linker::Blank);
    };
    let Value::Compound(components) = components else {
        return None;
    };
    if let Some(removed) = components.get("!minecraft:custom_data")
        && (components.contains_key("minecraft:custom_data")
            || !matches!(removed, Value::Compound(fields) if fields.is_empty()))
    {
        return None;
    }
    match components.get("minecraft:custom_data") {
        None => Some(Linker::Blank),
        Some(Value::Compound(data)) => match data.get("moddedmc:data") {
            None => Some(Linker::Blank),
            Some(Value::ByteArray(raw)) => {
                let bytes: Vec<_> = raw.iter().map(|v| *v as u8).collect();
                Some(Linker::Target(decode_id(&bytes)?))
            }
            _ => None,
        },
        _ => None,
    }
}

fn set_target(raw: &[u8], target: Option<u64>) -> Option<Vec<u8>> {
    linker(raw)?;
    let mut fields = stack_fields(raw)?;
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(data) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    if let Some(id) = target {
        data.insert(
            "moddedmc:data".into(),
            Value::ByteArray(fastnbt::ByteArray::new(
                id.to_le_bytes().map(|v| v as i8).to_vec(),
            )),
        );
    } else {
        data.remove("moddedmc:data");
    }
    fastnbt::to_bytes(&fields).ok()
}

impl Store {
    pub fn group_view(&self, endpoint: u64, carrier_tier: u8) -> Option<View> {
        self.groups.iter().find_map(|(&id, group)| {
            group.endpoints.contains(&endpoint).then_some(View {
                group: id,
                canonical: group.primary,
                generation: group.generation,
                carrier_tier,
            })
        })
    }

    pub fn canonical(&self, endpoint: u64) -> u64 {
        self.group_view(endpoint, 0)
            .map_or(endpoint, |view| view.canonical)
    }

    pub(super) fn clone_linked_endpoint(&mut self, endpoint: u64, tier: u8) -> Option<u64> {
        let view = self.group_view(endpoint, tier)?;
        let generation = view.generation.checked_add(1)?;
        let id = self.reserve(tier)?;
        let group = self.groups.get_mut(&view.group)?;
        group.endpoints.insert(id);
        group.generation = generation;
        Some(id)
    }

    pub(super) fn rekey_endpoint(&mut self, old: u64, new: u64) -> Option<()> {
        if let Some(view) = self.group_view(old, 0) {
            let group = self.groups.get_mut(&view.group)?;
            group.generation = group.generation.checked_add(1)?;
            group.endpoints.remove(&old);
            group.endpoints.insert(new);
            if group.primary == old {
                group.primary = new;
            }
        }
        Some(())
    }

    pub fn valid_groups(&self) -> bool {
        let mut seen = BTreeSet::new();
        self.groups.iter().all(|(&id, group)| {
            id != 0
                && !self.bags.contains_key(&id)
                && group.generation > 0
                && group.endpoints.contains(&group.primary)
                && group.endpoints.iter().all(|endpoint| {
                    seen.insert(*endpoint)
                        && !self.nested(*endpoint)
                        && self.bags.get(endpoint).is_some_and(|bag| {
                            bag.valid()
                                && !bag.has_children()
                                && !bag.has_inception()
                                && (*endpoint == group.primary || empty_except(bag, None))
                        })
                })
        })
    }

    /// The linker is already inside a managed backpack slot. No external
    /// carrier or player slot is rewritten: the caller persists the entire
    /// Store once, then reopens the menu. A future journal adapter can call
    /// the same admission rules with physical-slot/block preimages instead.
    pub fn link_slot(
        &mut self,
        endpoint: u64,
        owner: [u8; 16],
        expected: &Stack,
    ) -> Result<(), &'static str> {
        let backing = self.canonical(endpoint);
        let bag = self.bags.get(&backing).ok_or("Missing backpack storage.")?;
        if self.nested(endpoint) || bag.has_inception() || bag.has_children() {
            return Err("Linked storage with nested backpacks is not supported yet.");
        }
        if !same_stack(&bag.items[0], expected) {
            return Err("Linker slot changed. Reopen the backpack.");
        }
        let raw = expected
            .as_deref()
            .ok_or("Put one Ender Linker in the first slot.")?;
        let state = linker(raw).ok_or("Put one valid Ender Linker in the first slot.")?;
        match (self.group_view(endpoint, 0), state) {
            (Some(view), Linker::Blank) => {
                let replacement =
                    set_target(raw, Some(view.group)).ok_or("Invalid linker data.")?;
                self.bags.get_mut(&backing).unwrap().items[0] = Some(replacement);
            }
            (Some(_), Linker::Target(_)) => return Err("Backpack is already linked."),
            (None, Linker::Blank) => {
                let id = self
                    .next_id()
                    .ok_or("Linked storage identity limit reached.")?;
                let replacement = set_target(raw, Some(id)).ok_or("Invalid linker data.")?;
                self.next = id;
                self.groups.insert(
                    id,
                    Group {
                        owner,
                        primary: endpoint,
                        endpoints: BTreeSet::from([endpoint]),
                        generation: 1,
                    },
                );
                self.bags.get_mut(&endpoint).unwrap().items[0] = Some(replacement);
            }
            (None, Linker::Target(id)) => {
                if !empty_except(bag, Some(0)) {
                    return Err("A secondary backpack must have no other contents or upgrades.");
                }
                let group = self
                    .groups
                    .get_mut(&id)
                    .ok_or("Linker target no longer exists.")?;
                let generation = group
                    .generation
                    .checked_add(1)
                    .ok_or("Group revision limit reached.")?;
                group.endpoints.insert(endpoint);
                group.generation = generation;
                // Source behavior consumes the bound linker on successful addition.
                self.bags.get_mut(&endpoint).unwrap().items[0] = None;
            }
        }
        Ok(())
    }

    pub fn clear_linker(&mut self, endpoint: u64, expected: &Stack) -> Result<(), &'static str> {
        let backing = self.canonical(endpoint);
        let bag = self
            .bags
            .get_mut(&backing)
            .ok_or("Missing backpack storage.")?;
        if !same_stack(&bag.items[0], expected) {
            return Err("Linker slot changed. Reopen the backpack.");
        }
        let raw = expected
            .as_deref()
            .ok_or("Put a bound Ender Linker in the first slot.")?;
        if !matches!(linker(raw), Some(Linker::Target(_))) {
            return Err("Put a bound Ender Linker in the first slot.");
        }
        bag.items[0] = Some(set_target(raw, None).ok_or("Invalid linker data.")?);
        Ok(())
    }

    /// Explicit secondary detach retains canonical contents and restores its
    /// own empty bag. The source forbids ordinary primary unregister.
    pub fn unlink_secondary(&mut self, view: View, endpoint: u64) -> Result<(), &'static str> {
        if self.group_view(endpoint, view.carrier_tier) != Some(view) {
            return Err("Linked storage changed. Reopen the backpack.");
        }
        let group = self
            .groups
            .get_mut(&view.group)
            .ok_or("Group is missing.")?;
        if group.primary == endpoint {
            return Err("The primary backpack cannot be unlinked.");
        }
        let generation = group
            .generation
            .checked_add(1)
            .ok_or("Group revision limit reached.")?;
        group.endpoints.remove(&endpoint);
        group.generation = generation;
        Ok(())
    }

    pub fn matches_page(&self, ctx: Context, before: &[Stack]) -> bool {
        self.valid_context(ctx)
            && self
                .bags
                .get(&self.canonical(ctx.bag))
                .and_then(|bag| bag.page(ctx.page))
                .is_some_and(|current| {
                    current.len() == before.len()
                        && current.iter().zip(before).all(|(a, b)| same_stack(a, b))
                })
    }
}

fn empty_except(bag: &Bag, exception: Option<usize>) -> bool {
    bag.captured_mobs.is_empty()
        && bag
            .items
            .iter()
            .enumerate()
            .all(|(slot, stack)| Some(slot) == exception || stack.is_none())
        && bag.upgrades.iter().all(Option::is_none)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(store: &mut Store, endpoint: u64, token: Stack) {
        store.bags.get_mut(&endpoint).unwrap().items[0] = token.clone();
        store.link_slot(endpoint, [7; 16], &token).unwrap();
    }

    #[test]
    fn group_persists_one_canonical_inventory_and_consumes_secondary_linker() {
        let mut store = Store::default();
        let primary = store.reserve(2).unwrap();
        let secondary = store.reserve(0).unwrap();
        store.bags.get_mut(&primary).unwrap().items[1] = marker("minecraft:diamond");
        link(&mut store, primary, marker(LINKER));
        let token = store.bags.get_mut(&primary).unwrap().items[0].take();
        link(&mut store, secondary, token);
        assert_eq!(store.canonical(secondary), primary);
        assert!(store.bags[&secondary].items.iter().all(Option::is_none));
        let bytes = serde_json::to_vec(&store).unwrap();
        let mut recovered = Store::decode(&bytes).unwrap();
        let view = recovered.group_view(secondary, 0).unwrap();
        assert!(same_stack(
            &recovered.bags[&view.canonical].items[1],
            &marker("minecraft:diamond")
        ));
        assert!(
            recovered
                .unlink_secondary(recovered.group_view(primary, 2).unwrap(), primary)
                .is_err()
        );
        recovered.unlink_secondary(view, secondary).unwrap();
        assert_eq!(recovered.canonical(secondary), secondary);
        assert!(recovered.bags[&secondary].items.iter().all(Option::is_none));
        assert!(recovered.bags[&primary].items[1].is_some());
        assert!(recovered.unlink_secondary(view, secondary).is_err());
    }

    #[test]
    fn nonempty_secondary_and_stale_linker_are_rejected_without_mutation() {
        let mut store = Store::default();
        let primary = store.reserve(0).unwrap();
        let secondary = store.reserve(0).unwrap();
        link(&mut store, primary, marker(LINKER));
        let token = store.bags.get_mut(&primary).unwrap().items[0].take();
        let bag = store.bags.get_mut(&secondary).unwrap();
        bag.items[0] = token.clone();
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_tier_1");
        let before = serde_json::to_vec(&store).unwrap();
        assert!(store.link_slot(secondary, [8; 16], &token).is_err());
        assert!(store.link_slot(secondary, [8; 16], &None).is_err());
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
    }

    #[test]
    fn concurrent_views_share_canonical_capacity_and_reject_stale_preimages() {
        let mut store = Store::default();
        let primary = store.reserve(2).unwrap();
        let secondary = store.reserve(0).unwrap();
        link(&mut store, primary, marker(LINKER));
        let token = store.bags.get_mut(&primary).unwrap().items[0].take();
        link(&mut store, secondary, token);
        let make_ctx = |endpoint, tier, entity| Context {
            bag: endpoint,
            owner: Owner {
                entity,
                uuid: [entity as u8; 16],
            },
            tier: 2,
            page: 0,
            menu: entity as u64,
            slots: PAGE_SIZE,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: store.group_view(endpoint, tier),
            placed: None,
        };
        let a = make_ctx(primary, 2, 5);
        let b = make_ctx(secondary, 0, 6);
        let snapshot = store.bags[&primary].page(0).unwrap().to_vec();
        assert_eq!(a.root(), (primary, 2));
        assert_eq!(b.root(), (secondary, 0));
        assert!(store.matches_page(a, &snapshot));
        assert!(store.matches_page(b, &snapshot));
        let mut after = snapshot.clone();
        after[0] = marker("minecraft:diamond");
        assert!(store.valid_change(a, &after));
        assert!(
            store
                .bags
                .get_mut(&primary)
                .unwrap()
                .replace_page(0, &after)
        );
        assert!(!store.matches_page(b, &snapshot));
        assert!(store.matches_page(b, &after));
        store.unlink_secondary(b.link.unwrap(), secondary).unwrap();
        assert!(!store.matches_page(a, &after));
        assert!(!store.matches_page(b, &after));
    }

    #[test]
    fn recipe_menus_share_primary_storage_and_reject_detached_endpoints() {
        let mut store = Store::default();
        let primary = store.reserve(0).unwrap();
        let secondary = store.reserve(2).unwrap();
        link(&mut store, primary, marker(LINKER));
        let token = store.bags.get_mut(&primary).unwrap().items[0].take();
        link(&mut store, secondary, token);
        let view = store.group_view(secondary, 2).unwrap();
        let ctx = Context {
            bag: secondary,
            owner: Owner {
                entity: 1,
                uuid: [1; 16],
            },
            tier: 0,
            page: processing::CRAFT_FIRST_PAGE,
            menu: 1,
            slots: 9,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: Some(view),
            placed: None,
        };
        let ingredient = marker("minecraft:stone").unwrap();
        assert_eq!(ctx.carrier_tier(), 2);
        assert!(accepts_item(
            ctx,
            processing::GRID_SLOTS[0] as u8,
            &ingredient
        ));
        let upgrade = marker("sophisticatedbackpacks:crafting_upgrade");
        store.recipe_bag_mut(ctx).unwrap().upgrades[0] = upgrade.clone();
        assert_eq!(store.bags[&primary].upgrades[0], upgrade);
        assert!(store.bags[&secondary].upgrades[0].is_none());
        store.unlink_secondary(view, secondary).unwrap();
        assert!(store.recipe_bag_mut(ctx).is_none());
        assert_eq!(store.bags[&primary].upgrades[0], upgrade);
    }

    #[test]
    fn placed_secondary_resolves_canonical_and_rejects_stale_group() {
        let mut store = Store::default();
        let primary = store.reserve(2).unwrap();
        let secondary = store.reserve(0).unwrap();
        link(&mut store, primary, marker(LINKER));
        let token = store.bags.get_mut(&primary).unwrap().items[0].take();
        link(&mut store, secondary, token);
        let position = [1, 64, 2];
        store.placed.insert(
            secondary,
            PlacedCarrier {
                dimension: "minecraft:overworld".into(),
                position,
                facing: HorizontalFacing::North,
                waterlogged: false,
                stack: with_new_identity(
                    &marker("sophisticatedbackpacks:backpack").unwrap(),
                    secondary,
                )
                .unwrap(),
            },
        );
        let view = store.group_view(secondary, 0).unwrap();
        let ctx = Context {
            bag: secondary,
            owner: Owner {
                entity: 1,
                uuid: [1; 16],
            },
            tier: 2,
            page: 0,
            menu: 1,
            slots: 27,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: Some(view),
            placed: Some(placed_transfer::Session {
                position,
                state: 1,
                incarnation: 1,
            }),
        };
        assert!(store.valid_context(ctx));
        assert_eq!(ctx.root(), (secondary, 0));
        store.recipe_bag_mut(ctx).unwrap().items[1] = marker("minecraft:diamond");
        assert!(store.bags[&primary].items[1].is_some());
        assert!(store.bags[&secondary].items[1].is_none());
        store.unlink_secondary(view, secondary).unwrap();
        assert!(!store.valid_context(ctx));
    }

    #[test]
    fn linked_live_tabs_resolve_the_primary_archive() {
        let mut store = Store::default();
        let primary = store.reserve(3).unwrap();
        let secondary = store.reserve(0).unwrap();
        link(&mut store, primary, marker(LINKER));
        let token = store.bags.get_mut(&primary).unwrap().items[0].take();
        link(&mut store, secondary, token);
        let view = store.group_view(secondary, 0).unwrap();
        let mut ctx = Context {
            bag: secondary,
            owner: Owner {
                entity: 1,
                uuid: [1; 16],
            },
            tier: 3,
            page: tank::FIRST_PAGE,
            menu: 1,
            slots: 4,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: Some(view),
            placed: None,
        };
        assert!(linked_live_page(ctx.page));
        let upgrade = marker(tank::ID);
        store.recipe_bag_mut(ctx).unwrap().upgrades[0] = upgrade.clone();
        ctx.page = battery::FIRST_PAGE;
        ctx.slots = 2;
        assert!(linked_live_page(ctx.page));
        let battery = marker(battery::ID);
        store.recipe_bag_mut(ctx).unwrap().upgrades[1] = battery.clone();
        ctx.page = processing::cooking_tab(crafting::CookingKind::Smelting).0;
        ctx.slots = 3;
        assert!(linked_live_page(ctx.page));
        assert!(accepts_item(ctx, 0, &marker("minecraft:iron_ore").unwrap()));
        assert!(!accepts_item(
            ctx,
            2,
            &marker("minecraft:iron_ingot").unwrap()
        ));
        let smelting = marker("sophisticatedbackpacks:smelting_upgrade");
        store.recipe_bag_mut(ctx).unwrap().upgrades[2] = smelting.clone();
        assert_eq!(store.bags[&primary].upgrades[0], upgrade);
        assert_eq!(store.bags[&primary].upgrades[1], battery);
        assert_eq!(store.bags[&primary].upgrades[2], smelting);
        assert!(store.bags[&secondary].upgrades.iter().all(Option::is_none));
        assert!(exclusive_linked_cooking_view(
            &store,
            secondary,
            ctx.owner,
            view,
            [ctx]
        ));
        ctx.page = 0;
        ctx.slots = store.bags[&primary].count(0);
        assert!(exclusive_linked_cooking_view(
            &store,
            secondary,
            ctx.owner,
            view,
            [ctx]
        ));
        let mut other = ctx;
        other.bag = primary;
        other.link = store.group_view(primary, 3);
        assert!(!exclusive_linked_cooking_view(
            &store,
            secondary,
            ctx.owner,
            view,
            [ctx, other]
        ));
        store.unlink_secondary(view, secondary).unwrap();
        assert!(store.recipe_bag_mut(ctx).is_none());
    }

    #[test]
    fn everlasting_follows_canonical_upgrade_until_unlinked() {
        let mut store = Store::default();
        let primary = store.reserve(0).unwrap();
        let secondary = store.reserve(0).unwrap();
        link(&mut store, primary, marker(LINKER));
        let token = store.bags.get_mut(&primary).unwrap().items[0].take();
        link(&mut store, secondary, token);
        store.bags.get_mut(&primary).unwrap().upgrades[0] =
            marker("sophisticatedbackpacks:everlasting_upgrade");
        assert!(everlasting_upgrade(&store, secondary));
        let view = store.group_view(secondary, 0).unwrap();
        store.unlink_secondary(view, secondary).unwrap();
        assert!(!everlasting_upgrade(&store, secondary));
        assert!(everlasting_upgrade(&store, primary));
    }

    #[test]
    fn clear_preserves_unrelated_metadata_and_never_reuses_group_identity() {
        let mut store = Store::default();
        let primary = store.reserve(0).unwrap();
        link(&mut store, primary, marker(LINKER));
        let group = store.group_view(primary, 0).unwrap().group;
        let bound = store.bags[&primary].items[0].clone();
        store.clear_linker(primary, &bound).unwrap();
        assert_eq!(
            linker(store.bags[&primary].items[0].as_deref().unwrap()),
            Some(Linker::Blank)
        );
        assert_eq!(store.group_view(primary, 0).unwrap().group, group);
        assert!(store.reserve(0).unwrap() > group);
    }
}
