//! Independent implementation of the observable backpack item behavior.
mod alchemy;
mod automation;
mod battery;
mod battery_external;
mod carried_storage;
mod deposit;
mod display;
pub mod dye;
mod everlasting;
mod feeding;
mod filters;
mod inception;
mod jukebox;
mod linked;
mod loot;
mod magnet;
mod mob_backpacks;
mod mob_catcher;
mod nerfs;
mod placed_transfer;
pub mod player_upgrades;
mod processing;
mod pump;
mod recipe_output;
mod recovery;
mod restock;
mod settings;
mod stack_effects;
mod storage_config;
mod tank;
mod tier_config;
mod tool_mappings;
pub mod tool_swapper;
mod transfers;
mod xp;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    crafting::{self, Finish, Finished},
    effects::{self, Effects},
    entities::{self, Entities, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseItem, UseResult},
    inventory_menu::{
        self, Access, Action, Control, Infinity, Managed, ManagedChange, ManagedSlots, MenuKind,
        Validity,
    },
    items::{self, Item},
    mobs::{self, Mobs, MobsExtension},
    player_actions,
    player_transactions::{self, SlotEdit},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex, OnceLock},
};

const NS: &str = "sophisticatedbackpacks:";
// The host authorizes crafting finishers by mod ID, not by item namespace.
const RECIPE_NS: &str = "sophisticated-backpacks:";
const PAGE_SIZE: usize = 45;
const SLOTS: usize = 54;
const UPGRADES: u8 = 4;
const SELECTOR: u8 = 10;
const MAX_UPGRADES: u8 = tier_config::MAX_UPGRADES;
const RETURN_PARENT: u64 = 8;
const OPEN_CHILD: u64 = 16;
const FILTER_PAGE: u8 = 16;
const VOID_FLUID_PAGE: u8 = 200;
const VOID_FLUID_TOGGLE: u64 = 7400;

fn void_fluid_slot(page: u8) -> Option<usize> {
    (VOID_FLUID_PAGE..VOID_FLUID_PAGE + MAX_UPGRADES)
        .contains(&page)
        .then(|| usize::from(page - VOID_FLUID_PAGE))
}

fn filter_page_slot(page: u8) -> Option<usize> {
    (FILTER_PAGE..FILTER_PAGE + MAX_UPGRADES)
        .contains(&page)
        .then(|| usize::from(page - FILTER_PAGE))
        .or_else(|| alchemy::extra_filter_slot(page))
        .or_else(|| void_fluid_slot(page))
}

fn placed_page_supported(page: u8) -> bool {
    page <= UPGRADES
        || mob_catcher::menu_page(page).is_some()
        || jukebox_slot(page).is_some()
        || page == processing::PAGE
        || processing::is_choice_page(page)
        || (SELECTOR..SELECTOR + UPGRADES).contains(&page)
        || filter_page_slot(page).is_some()
        || processing::cooking_page_kind(page).is_some()
        || (MEMORY_PAGE..NOSORT_PAGE + UPGRADES).contains(&page)
        || processing::craft_index(page).is_some()
        || processing::stone_index(page).is_some()
        || processing::smith_index(page).is_some()
        || processing::anvil_index(page).is_some()
        || tank::index(page).is_some()
        || battery::index(page).is_some()
        || xp::index(page).is_some()
        || pump::index(page).is_some()
        || (DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&page)
}
// Native ticking tabs mutate their live projection. Two endpoints must not
// tick the same archive through independent native menus.
fn linked_live_page(page: u8) -> bool {
    xp::index(page).is_some()
        || pump::index(page).is_some()
        || tank::index(page).is_some()
        || battery::index(page).is_some()
        || jukebox_slot(page).is_some()
        || processing::cooking_page_kind(page).is_some()
}
const GHOST: u64 = 100;
const FILTER_MODE: u64 = 120;
const FILTER_DIRECTION: u64 = 121;
const FILTER_ENABLED: u64 = 122;
const FILTER_PRIMARY: u64 = 123;
const FILTER_DAMAGE: u64 = 124;
const FILTER_COMPONENTS: u64 = 125;
const FILTER_BLOCK_PICK: u64 = 126;
const FILTER_TAG_ADD: u64 = 127;
const FILTER_TAG_REMOVE: u64 = 128;
const FILTER_ANY_TAG: u64 = 129;
const COMPACT_NON_REVERSIBLE: u64 = 130;
const COMPACT_IN_GUI: u64 = 131;
const VOID_MODE: u64 = 132;
const VOID_IN_GUI: u64 = 133;
const FEEDING_HUNGER: u64 = 134;
const FEEDING_HURT: u64 = 135;
const MAGNET_ITEMS: u64 = 136;
const MAGNET_XP: u64 = 137;
const TOOL_SWAP_WEAPON: u64 = 138;
const TOOL_SWAP_MODE: u64 = 139;
const FILTER_TARGET: u64 = 140;
const MEMORY_PAGE: u8 = 26;
const NOSORT_PAGE: u8 = 30;
const MEMORY_TOGGLE: u64 = 220;
const NOSORT_TOGGLE: u64 = 270;
const MEMORY_COMPONENTS: u64 = 320;
const SORT_COUNT: u64 = 321;
const SORT_MODE: u64 = 323;
const DISPLAY_PAGE: u8 = 147;
const DISPLAY_SLOT: u64 = 7100;
const DISPLAY_ROTATE_LEFT: u64 = 7150;
const DISPLAY_ROTATE_RIGHT: u64 = 7151;
const DISPLAY_DEPTH_DOWN: u64 = 7152;
const DISPLAY_DEPTH_UP: u64 = 7153;
const DISPLAY_DEPTH_RESET: u64 = 7154;
const DISPLAY_COLOR: u64 = 7155;
const JUKEBOX_PAGE: u8 = 34;
const TANK_OPEN: u64 = 6000;
const BATTERY_OPEN: u64 = 6010;
const XP_OPEN: u64 = 6020;
const JUKEBOX_PLAY: u64 = 90;
const JUKEBOX_STOP: u64 = 91;
const JUKEBOX_NEXT: u64 = 92;
const JUKEBOX_PREVIOUS: u64 = 93;
const JUKEBOX_SHUFFLE: u64 = 94;
const JUKEBOX_REPEAT: u64 = 95;
const TIER_RECIPES: &[&str] = &[
    "sophisticated-backpacks:copper_backpack",
    "sophisticated-backpacks:iron_backpack",
    "sophisticated-backpacks:iron_backpack_from_copper",
    "sophisticated-backpacks:gold_backpack",
    "sophisticated-backpacks:diamond_backpack",
];
const NETHERITE_RECIPE: &str = "sophisticated-backpacks:netherite_backpack";
// The core's next-tier recipes carry the source upgrade's component patch.
// Entries are (recipe, input upgrade, output upgrade), without namespaces.
const UPGRADE_TRANSITIONS: &[(&str, &str, &str)] = &[
    (
        "advanced_alchemy_upgrade",
        "alchemy_upgrade",
        "advanced_alchemy_upgrade",
    ),
    (
        "advanced_compacting_upgrade",
        "compacting_upgrade",
        "advanced_compacting_upgrade",
    ),
    (
        "advanced_deposit_upgrade",
        "deposit_upgrade",
        "advanced_deposit_upgrade",
    ),
    (
        "advanced_feeding_upgrade",
        "feeding_upgrade",
        "advanced_feeding_upgrade",
    ),
    (
        "advanced_filter_upgrade",
        "filter_upgrade",
        "advanced_filter_upgrade",
    ),
    (
        "advanced_jukebox_upgrade",
        "jukebox_upgrade",
        "advanced_jukebox_upgrade",
    ),
    (
        "advanced_magnet_upgrade",
        "advanced_pickup_upgrade",
        "advanced_magnet_upgrade",
    ),
    (
        "advanced_magnet_upgrade_from_basic",
        "magnet_upgrade",
        "advanced_magnet_upgrade",
    ),
    (
        "advanced_mob_catcher_upgrade",
        "mob_catcher_upgrade",
        "advanced_mob_catcher_upgrade",
    ),
    (
        "advanced_pickup_upgrade",
        "pickup_upgrade",
        "advanced_pickup_upgrade",
    ),
    (
        "advanced_pump_upgrade",
        "pump_upgrade",
        "advanced_pump_upgrade",
    ),
    (
        "advanced_refill_upgrade",
        "refill_upgrade",
        "advanced_refill_upgrade",
    ),
    (
        "advanced_restock_upgrade",
        "restock_upgrade",
        "advanced_restock_upgrade",
    ),
    (
        "advanced_tool_swapper_upgrade",
        "tool_swapper_upgrade",
        "advanced_tool_swapper_upgrade",
    ),
    (
        "advanced_void_upgrade",
        "void_upgrade",
        "advanced_void_upgrade",
    ),
    (
        "auto_blasting_upgrade",
        "blasting_upgrade",
        "auto_blasting_upgrade",
    ),
    (
        "auto_smelting_upgrade",
        "smelting_upgrade",
        "auto_smelting_upgrade",
    ),
    (
        "auto_smoking_upgrade",
        "smoking_upgrade",
        "auto_smoking_upgrade",
    ),
    ("magnet_upgrade", "pickup_upgrade", "magnet_upgrade"),
];
const CONVERSION_ITEMS: &[&str] = &[
    "stack_upgrade_starter_tier_to_tier_1_conversion",
    "stack_upgrade_starter_tier_to_tier_2_conversion",
    "stack_upgrade_starter_tier_to_tier_3_conversion",
    "stack_upgrade_starter_tier_to_tier_4_conversion",
    "stack_upgrade_tier_1_to_tier_2_conversion",
    "stack_upgrade_tier_1_to_tier_3_conversion",
    "stack_upgrade_tier_1_to_tier_4_conversion",
    "stack_upgrade_tier_2_to_tier_3_conversion",
    "stack_upgrade_tier_2_to_tier_4_conversion",
    "stack_upgrade_tier_3_to_tier_4_conversion",
];
const INCEPTION: &str = "sophisticatedbackpacks:inception_upgrade";
const TIERS: [(&str, &str, usize, usize); 6] = [
    ("backpack", "Backpack", 27, 1),
    ("copper_backpack", "Copper Backpack", 45, 1),
    ("iron_backpack", "Iron Backpack", 54, 2),
    ("gold_backpack", "Gold Backpack", 81, 3),
    ("diamond_backpack", "Diamond Backpack", 108, 5),
    ("netherite_backpack", "Netherite Backpack", 120, 7),
];
// Most effects still require additional host support.
const UPGRADE_ITEMS: &[&str] = &[
    "pickup_upgrade",
    "advanced_pickup_upgrade",
    "filter_upgrade",
    "advanced_filter_upgrade",
    "magnet_upgrade",
    "advanced_magnet_upgrade",
    "feeding_upgrade",
    "advanced_feeding_upgrade",
    "compacting_upgrade",
    "advanced_compacting_upgrade",
    "void_upgrade",
    "advanced_void_upgrade",
    "restock_upgrade",
    "advanced_restock_upgrade",
    "deposit_upgrade",
    "advanced_deposit_upgrade",
    "refill_upgrade",
    "advanced_refill_upgrade",
    "inception_upgrade",
    "everlasting_upgrade",
    "mob_catcher_upgrade",
    "advanced_mob_catcher_upgrade",
    "smelting_upgrade",
    "auto_smelting_upgrade",
    "smoking_upgrade",
    "auto_smoking_upgrade",
    "blasting_upgrade",
    "auto_blasting_upgrade",
    "crafting_upgrade",
    "stonecutter_upgrade",
    "stack_upgrade_starter_tier",
    "stack_upgrade_tier_1",
    "stack_upgrade_tier_2",
    "stack_upgrade_tier_3",
    "stack_upgrade_tier_4",
    "stack_upgrade_omega_tier",
    "stack_downgrade_tier_1",
    "stack_downgrade_tier_2",
    "stack_downgrade_tier_3",
    "jukebox_upgrade",
    "advanced_jukebox_upgrade",
    "tool_swapper_upgrade",
    "advanced_tool_swapper_upgrade",
    "tank_upgrade",
    "battery_upgrade",
    "pump_upgrade",
    "advanced_pump_upgrade",
    "xp_pump_upgrade",
    "anvil_upgrade",
    "smithing_upgrade",
    "infinity_upgrade",
    "survival_infinity_upgrade",
    "alchemy_upgrade",
    "advanced_alchemy_upgrade",
];

type Stack = Option<Vec<u8>>;
#[derive(Clone, Serialize, Deserialize)]
struct Bag {
    tier: u8,
    items: Vec<Stack>,
    upgrades: Vec<Stack>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slot_profile: Option<tier_config::Profile>,
    #[serde(default)]
    settings: settings::Settings,
    #[serde(default)]
    void_filter: Stack,
    #[serde(default)]
    pending_void: std::collections::BTreeMap<usize, Vec<u8>>,
    #[serde(default)]
    pending_compact: std::collections::BTreeMap<usize, bool>,
    #[serde(default)]
    cooking: processing::Cooking,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    captured_mobs: Vec<mob_catcher::Captured>,
}
impl Bag {
    fn new(tier: u8) -> Self {
        let profile = tier_config::profile(tier).expect("valid backpack tier");
        Self::with_profile(tier, profile)
    }
    fn with_profile(tier: u8, profile: tier_config::Profile) -> Self {
        Self {
            tier,
            items: vec![None; profile.inventory_slot_count],
            upgrades: vec![None; profile.upgrade_slot_count],
            slot_profile: Some(profile),
            settings: settings::Settings::default(),
            void_filter: None,
            pending_void: Default::default(),
            pending_compact: Default::default(),
            cooking: processing::Cooking::default(),
            captured_mobs: Vec::new(),
        }
    }
    fn valid(&self) -> bool {
        tier_config::Profile::release(self.tier)
            .map(|release| self.slot_profile.unwrap_or(release))
            .is_some_and(|p| {
                p.valid()
                    && self.items.len() == p.inventory_slot_count
                    && self.upgrades.len() == p.upgrade_slot_count
            })
            && mob_catcher::valid(self)
    }
    fn grow(&mut self, tier: u8) -> bool {
        if !self.valid() || tier < self.tier {
            return false;
        }
        let Some(profile) = tier_config::profile(tier) else {
            return false;
        };
        self.grow_to(tier, profile)
    }
    fn grow_to(&mut self, tier: u8, profile: tier_config::Profile) -> bool {
        let profile = profile.expanded(tier_config::Profile {
            inventory_slot_count: self.items.len(),
            upgrade_slot_count: self.upgrades.len(),
        });
        if !profile.valid() || !mob_catcher::relayout(self, profile.inventory_slot_count) {
            return false;
        }
        self.items.resize(profile.inventory_slot_count, None);
        self.upgrades.resize(profile.upgrade_slot_count, None);
        self.slot_profile = Some(profile);
        self.tier = tier;
        true
    }
    fn has_inception(&self) -> bool {
        self.upgrades.iter().flatten().any(|s| is_inception(s))
    }
    fn infinity(&self) -> u8 {
        infinity_mode(&self.upgrades)
    }
    fn has_children(&self) -> bool {
        self.items
            .iter()
            .chain(&self.upgrades)
            .flatten()
            .any(|s| item_id(s).is_some_and(|id| tier(&id).is_some()))
    }
    fn references(&self) -> impl Iterator<Item = u64> + '_ {
        // Include misplaced carriers in legacy upgrade slots as well.
        self.items
            .iter()
            .chain(&self.upgrades)
            .flatten()
            .filter_map(|raw| stack_bag(raw).map(|(id, _)| id))
    }
    fn count(&self, page: u8) -> usize {
        let page = if page == processing::PAGE { 0 } else { page };
        if page == UPGRADES {
            self.upgrades.len()
        } else {
            self.items
                .len()
                .saturating_sub(usize::from(page) * PAGE_SIZE)
                .min(PAGE_SIZE)
        }
    }
    fn page(&self, page: u8) -> Option<&[Stack]> {
        let page = if page == processing::PAGE { 0 } else { page };
        if page == UPGRADES {
            Some(&self.upgrades)
        } else {
            let start = usize::from(page) * PAGE_SIZE;
            self.items.get(start..start + self.count(page))
        }
    }
    fn replace_page(&mut self, page: u8, slots: &[Stack]) -> bool {
        let page = if page == processing::PAGE { 0 } else { page };
        if slots.len() != self.count(page) || slots.is_empty() {
            return false;
        }
        if page == UPGRADES {
            if !mob_catcher::can_change_upgrades(self, slots) {
                return false;
            }
            self.upgrades.clone_from_slice(slots);
            if !processing::has_void(self) {
                self.void_filter = None;
                self.pending_void.clear();
            }
            if !self.upgrades.iter().flatten().any(|raw| {
                filters::kind(raw).is_some_and(|(kind, _, _)| kind == filters::Kind::Compacting)
            }) {
                self.pending_compact.clear();
            }
        } else {
            let start = usize::from(page) * PAGE_SIZE;
            if slots
                .iter()
                .enumerate()
                .any(|(i, slot)| slot.is_some() && mob_catcher::blocked(self, start + i))
            {
                return false;
            }
            self.items[start..start + slots.len()].clone_from_slice(slots);
        }
        true
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Store {
    next: u64,
    // Even an infinite source records a durable feed without changing its seed.
    #[serde(default)]
    food_revision: u64,
    bags: BTreeMap<u64, Bag>,
    // The durable placement adapter publishes this ledger with the physical
    // block/hand transition, never in a separate saved-data write.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    placed: BTreeMap<u64, PlacedCarrier>,
    #[serde(default)]
    groups: BTreeMap<u64, linked::Group>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    access: BTreeMap<u64, recovery::Access>,
}

/// Retain the exact item stack, not just its storage id: the placed wrapper
/// in the release owns the original component patch and returns it on pickup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PlacedCarrier {
    dimension: String,
    position: [i32; 3],
    facing: HorizontalFacing,
    waterlogged: bool,
    stack: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum HorizontalFacing {
    North,
    East,
    South,
    West,
}

impl Store {
    fn encode(&self) -> Option<Vec<u8>> {
        self.bags
            .values()
            .all(mob_catcher::valid)
            .then(|| serde_json::to_vec(self).ok())
            .flatten()
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut store: Self = serde_json::from_slice(bytes).ok()?;
        if !store.placements_valid()
            || !store.valid_groups()
            || !store.bags.values().all(mob_catcher::valid)
        {
            return None;
        }
        for bag in store.bags.values_mut() {
            processing::migrate_void_filter(bag);
        }
        // Persist the observed watermark with the next successful write, even
        // if that write extracts the last dangling carrier from storage.
        store.next = store.highest_observed_id();
        Some(store)
    }
    fn placements_valid(&self) -> bool {
        let mut positions = std::collections::HashSet::new();
        self.placed.iter().all(|(&id, placement)| {
            let Some((carrier_id, tier)) = single_bag(&placement.stack) else {
                return false;
            };
            carrier_id == id
                && !placement.dimension.is_empty()
                && self
                    .bags
                    .get(&id)
                    .is_some_and(|bag| bag.valid() && bag.tier == tier)
                && !self.nested(id)
                && positions.insert((placement.dimension.as_str(), placement.position))
        })
    }
    /// Build the archive and hand postimages for a survival placement.
    /// The caller must publish both together with the complete physical cell
    /// transition, while excluding active views of the same storage.
    #[allow(dead_code, reason = "awaiting the durable live cell adapter")]
    fn plan_placement(
        &mut self,
        placement: PlacedCarrier,
        slots: &[Vec<u8>],
        slot: usize,
        cursor: &[u8],
    ) -> Option<(u64, Vec<Vec<u8>>)> {
        self.plan_placement_mode(placement, slots, slot, cursor, false)
    }

    fn plan_placement_mode(
        &mut self,
        mut placement: PlacedCarrier,
        slots: &[Vec<u8>],
        slot: usize,
        cursor: &[u8],
        creative: bool,
    ) -> Option<(u64, Vec<Vec<u8>>)> {
        if slots.len() != 41
            || !(slot < 9 || slot == 40)
            || slots.get(slot)? != &placement.stack
            || placement.dimension.is_empty()
            || self.placed.values().any(|existing| {
                existing.dimension == placement.dimension && existing.position == placement.position
            })
        {
            return None;
        }
        let (tier, identity) = carrier(&placement.stack)?;
        let id = match identity {
            Identity::Fresh => {
                let (id, stack) = self.bind_fresh(&placement.stack, tier)?;
                placement.stack = stack;
                id
            }
            Identity::Existing(id) => {
                if self.root_lockout(id, tier).is_some()
                    || !unique_carrier(slots.iter().cloned(), id, tier)
                    || stack_bag(cursor).is_some_and(|(other, _)| other == id)
                {
                    return None;
                }
                if creative {
                    let clone = self.clone_placement_storage(id, tier)?;
                    placement.stack = with_replaced_identity(&placement.stack, clone)?;
                    clone
                } else {
                    if !self.bags.get_mut(&id)?.grow(tier) {
                        return None;
                    }
                    id
                }
            }
        };
        self.placed.insert(id, placement);
        let mut replacement = slots.to_vec();
        if !creative {
            replacement[slot].clear();
        }
        Some((id, replacement))
    }

    /// Copy ordinary storage and its admitted Inception children, or create
    /// an additional physical endpoint of a linked group.
    fn clone_placement_storage(&mut self, id: u64, tier: u8) -> Option<u64> {
        if self.group_view(id, tier).is_some() {
            return self.clone_linked_endpoint(id, tier);
        }
        let mut bag = self.bags.get(&id)?.clone();
        let mut captured = mob_catcher::captured_identities(self);
        if !bag.grow(tier) {
            return None;
        }
        mob_catcher::clone_captured(&mut bag, &mut captured)?;
        let mut children = Vec::new();
        for (slot, stack) in bag.items.iter().enumerate() {
            let Some(raw) = stack.as_deref() else {
                continue;
            };
            if item_id(raw).and_then(|name| crate::tier(&name)).is_none() {
                continue;
            }
            let (child_tier, identity) = carrier(raw)?;
            if let Identity::Existing(child) = identity {
                let source_tier = self.bags.get(&id)?.tier;
                let parent = Parent {
                    bag: id,
                    tier: source_tier,
                    slot,
                };
                if self.child_lockout(child, child_tier, parent).is_some() {
                    return None;
                }
                let mut contents = self.bags.get(&child)?.clone();
                if contents.has_children() || !contents.grow(child_tier) {
                    return None;
                }
                mob_catcher::clone_captured(&mut contents, &mut captured)?;
                children.push((slot, raw.to_vec(), contents));
            }
        }
        if bag
            .upgrades
            .iter()
            .flatten()
            .any(|raw| stack_bag(raw).is_some())
        {
            return None;
        }
        let root = self.next_id()?;
        let mut next = root;
        let mut copies = Vec::new();
        for (slot, raw, contents) in children {
            next = next.checked_add(1)?;
            bag.items[slot] = Some(with_replaced_identity(&raw, next)?);
            copies.push((next, contents));
        }
        self.next = next;
        self.bags.insert(root, bag);
        self.bags.extend(copies);
        Some(root)
    }

    /// Pick up only the exact observed placed wrapper into an empty main hand.
    /// No inventory page is copied or cleared; the same storage id is returned.
    #[allow(dead_code, reason = "awaiting the durable live cell adapter")]
    fn plan_pickup(
        &mut self,
        expected: &PlacedCarrier,
        slots: &[Vec<u8>],
        selected: usize,
        cursor: &[u8],
        admin: bool,
    ) -> Option<Vec<Vec<u8>>> {
        let (id, tier) = single_bag(&expected.stack)?;
        if slots.len() != 41
            || selected >= 9
            || !slots[selected].is_empty()
            || self.placed.get(&id)? != expected
            || self.nested(id)
            || stack_bag(cursor).is_some_and(|(other, _)| other == id)
            || slots
                .iter()
                .any(|raw| stack_bag(raw).is_some_and(|(other, _)| other == id))
        {
            return None;
        }
        let bag = self.bags.get(&id)?;
        let storage = self.bags.get(&self.canonical(id))?;
        if !bag.valid()
            || bag.tier != tier
            || !storage.valid()
            || (storage.infinity() == 2 && !admin)
        {
            return None;
        }
        let mut replacement = slots.to_vec();
        replacement[selected] = expected.stack.clone();
        self.placed.remove(&id);
        Some(replacement)
    }
    fn plan_break(&mut self, expected: &PlacedCarrier) -> Option<Vec<u8>> {
        let (id, tier) = single_bag(&expected.stack)?;
        if self.placed.get(&id)? != expected
            || self.nested(id)
            || !self
                .bags
                .get(&id)
                .is_some_and(|b| b.valid() && b.tier == tier)
            || !self.bags.get(&self.canonical(id)).is_some_and(Bag::valid)
        {
            return None;
        }
        self.placed.remove(&id);
        Some(expected.stack.clone())
    }
    fn highest_observed_id(&self) -> u64 {
        let last = self.bags.last_key_value().map_or(0, |(&id, _)| id);
        let placed = self.placed.last_key_value().map_or(0, |(&id, _)| id);
        self.bags.values().flat_map(Bag::references).fold(
            self.next
                .max(last)
                .max(placed)
                .max(self.groups.last_key_value().map_or(0, |(&id, _)| id)),
            u64::max,
        )
    }
    fn next_id(&self) -> Option<u64> {
        self.highest_observed_id().checked_add(1)
    }
    fn reserve(&mut self, tier: u8) -> Option<u64> {
        let id = self.next_id()?;
        self.next = id;
        self.bags.insert(id, Bag::new(tier));
        Some(id)
    }

    /// Complete a tier transition only for the primary, uniquely held carrier.
    /// The pure recipe finisher must never resize a saved bag during preview.
    fn complete_carrier_tier(&mut self, id: u64, tier: u8) -> bool {
        if self.root_lockout(id, tier).is_some() || self.canonical(id) != id {
            return false;
        }
        let Some(bag) = self.bags.get_mut(&id) else {
            return false;
        };
        bag.tier < tier && bag.grow(tier)
    }

    fn nested(&self, id: u64) -> bool {
        self.bags
            .values()
            .any(|bag| bag.references().any(|child| child == id))
    }
    fn record_lockout(&self, id: u64, tier: u8) -> Option<&'static str> {
        let Some(bag) = self.bags.get(&id) else {
            return Some("Backpack storage record is missing or unavailable.");
        };
        if !bag.valid() {
            return Some("Backpack storage record is invalid.");
        }
        if bag.tier > tier {
            return Some("Backpack tier is lower than its saved storage tier.");
        }
        if self.placed.contains_key(&id) {
            return Some("Backpack storage belongs to a placed carrier.");
        }
        None
    }
    fn root_lockout(&self, id: u64, tier: u8) -> Option<&'static str> {
        if let Some(message) = self.record_lockout(id, tier) {
            return Some(message);
        }
        // A self-reference or a cycle is also an incoming carrier.
        // Opening it would let a second physical carrier escape.
        self.nested(id)
            .then_some("Backpack storage is referenced by another stored carrier.")
    }
    fn idle_upgrade_root(&self, id: u64) -> bool {
        self.canonical(id) == id
            && ACTIVE
                .try_lock()
                .is_ok_and(|views| views.keys().all(|endpoint| self.canonical(*endpoint) != id))
    }
    fn lockout(&self, id: u64, tier: u8, parent: Option<Parent>) -> Option<&'static str> {
        parent.map_or_else(
            || self.root_lockout(id, tier),
            |parent| self.child_lockout(id, tier, parent),
        )
    }
    #[cfg(test)]
    fn accessible(&self, id: u64, tier: u8, parent: Option<Parent>) -> bool {
        self.lockout(id, tier, parent).is_none()
    }
    fn child_lockout(&self, id: u64, tier: u8, parent: Parent) -> Option<&'static str> {
        self.child_lockout_at(id, tier, parent, false)
    }

    fn child_lockout_at(
        &self,
        id: u64,
        tier: u8,
        parent: Parent,
        placed: bool,
    ) -> Option<&'static str> {
        self.record_lockout(id, tier)
            .or_else(|| self.child_reference_lockout(id, tier, parent, placed))
    }

    fn child_reference_lockout(
        &self,
        id: u64,
        tier: u8,
        parent: Parent,
        placed: bool,
    ) -> Option<&'static str> {
        let valid_parent = if placed {
            self.placed
                .get(&parent.bag)
                .is_some_and(|p| single_bag(&p.stack) == Some((parent.bag, parent.tier)))
                && self.bags.get(&parent.bag).is_some_and(Bag::valid)
                && !self.nested(parent.bag)
        } else {
            self.root_lockout(parent.bag, parent.tier).is_none()
        };
        if id == parent.bag || !valid_parent {
            return Some("Nested backpack parent storage is inaccessible.");
        }
        let root = &self.bags[&parent.bag];
        if root.tier != parent.tier || !root.has_inception() {
            return Some("Nested backpack parent tier or Inception upgrade changed.");
        }
        if root
            .items
            .get(parent.slot)
            .and_then(Option::as_deref)
            .and_then(single_bag)
            != Some((id, tier))
        {
            return Some("Nested backpack carrier changed or is missing.");
        }
        if self.group_view(id, tier).is_some() {
            return Some("Linked backpack cannot be nested.");
        }
        if self.bags[&id].has_inception() {
            return Some("Nested backpack cannot have an Inception upgrade.");
        }
        // A nested view is tied to a single parent slot; duplicated carriers
        // must never expose independent editable views of the same contents.
        (self
            .bags
            .values()
            .flat_map(Bag::references)
            .filter(|&child| child == id)
            .count()
            != 1)
            .then_some("Nested backpack storage is referenced by multiple stored carriers.")
    }
    fn valid_context(&self, ctx: Context) -> bool {
        self.context_lockout(ctx).is_none()
    }
    fn live_context(&self, world: World<'_>, ctx: Context) -> bool {
        self.valid_context(ctx)
            && ctx.placed.is_none_or(|cell| {
                placed_transfer::live_session(world, self, ctx.root().0, ctx.root().1, cell)
            })
    }
    fn recipe_bag_mut(&mut self, ctx: Context) -> Option<&mut Bag> {
        if !self.valid_context(ctx) {
            return None;
        }
        let id = self.canonical(ctx.bag);
        self.bags.get_mut(&id)
    }
    fn recipe_upgrade_mut(&mut self, ctx: Context, index: usize) -> Option<&mut Vec<u8>> {
        let raw = self.recipe_bag_mut(ctx)?.upgrades.get_mut(index)?;
        if ctx.link.is_some() {
            let views = ACTIVE.lock().ok()?;
            let view = views.get(&ctx.root().0)?;
            if view.context != ctx || !same_stack(raw, view.selector.as_ref()?.first()?) {
                return None;
            }
        }
        raw.as_mut()
    }
    fn context_lockout(&self, ctx: Context) -> Option<&'static str> {
        let (root, carrier_tier) = ctx.root();
        if let Some(cell) = ctx.placed {
            if (ctx.parent.is_some() && ctx.link.is_some())
                || !placed_page_supported(ctx.page)
                || !self.placed.get(&root).is_some_and(|p| {
                    p.position == cell.position
                        && single_bag(&p.stack) == Some((root, carrier_tier))
                })
                || self.nested(root)
                || self.group_view(root, carrier_tier) != ctx.link
                || !self
                    .bags
                    .get(&root)
                    .is_some_and(|bag| bag.valid() && bag.tier == carrier_tier)
            {
                return Some("Placed backpack ownership changed.");
            }
            if ctx.link.is_some()
                && !self
                    .bags
                    .get(&self.canonical(root))
                    .is_some_and(|bag| bag.valid() && bag.tier == ctx.tier)
            {
                return Some("Linked backpack storage changed.");
            }
            if let Some(parent) = ctx.parent {
                return self
                    .child_lockout_at(ctx.bag, ctx.tier, parent, true)
                    .or_else(|| {
                        (self.bags[&ctx.bag].tier != ctx.tier || ctx.selector_page().is_some())
                            .then_some("Nested backpack view changed.")
                    });
            }
            return None;
        }
        let lockout = self.lockout(
            ctx.bag,
            if ctx.link.is_some() {
                carrier_tier
            } else {
                ctx.tier
            },
            ctx.parent,
        );
        lockout.or_else(|| {
            if self.group_view(ctx.bag, carrier_tier) != ctx.link
                || (ctx.parent.is_some() && ctx.link.is_some())
            {
                return Some("Linked storage changed. Reopen the backpack.");
            }
            (self.bags[&self.canonical(ctx.bag)].tier != ctx.tier)
                .then_some("Backpack storage tier changed. Reopen the backpack.")
        })
    }
    fn select_child(
        &mut self,
        ctx: Context,
        slot: usize,
        expected: &Stack,
    ) -> Result<(u64, u8, Parent, bool), &'static str> {
        let page = ctx
            .child_page()
            .ok_or("Nested backpack selector is no longer valid.")?;
        if ctx.parent.is_some() || slot >= ctx.slots || !self.valid_context(ctx) {
            return Err("Nested backpack parent storage changed or is inaccessible.");
        }
        let parent = Parent {
            bag: ctx.bag,
            tier: ctx.tier,
            slot: usize::from(page) * PAGE_SIZE + slot,
        };
        let root = &self.bags[&parent.bag];
        if !root.has_inception() {
            return Err("Nested backpack parent no longer has Inception.");
        }
        let current = root
            .items
            .get(parent.slot)
            .ok_or("Nested backpack slot is no longer valid.")?;
        if !same_stack(current, expected) {
            return Err("Nested backpack carrier changed or is missing.");
        }
        let raw = current
            .clone()
            .ok_or("Nested backpack carrier changed or is missing.")?;
        let (tier, identity) =
            carrier(&raw).ok_or("Nested backpack carrier is malformed or invalid.")?;
        if let Identity::Existing(id) = identity {
            return match self.child_lockout_at(id, tier, parent, ctx.placed.is_some()) {
                Some(message) => Err(message),
                None => Ok((id, tier, parent, false)),
            };
        }
        let (id, replacement) = self
            .bind_fresh(&raw, tier)
            .ok_or("Nested backpack carrier could not be initialized.")?;
        self.bags
            .get_mut(&parent.bag)
            .ok_or("Nested backpack parent storage is inaccessible.")?
            .items[parent.slot] = Some(replacement);
        Ok((id, tier, parent, true))
    }
    fn bind_fresh(&mut self, raw: &[u8], tier: u8) -> Option<(u64, Vec<u8>)> {
        if carrier(raw)? != (tier, Identity::Fresh) {
            return None;
        }
        let id = self.next_id()?;
        let mut bag = Bag::new(tier);
        mob_backpacks::bind(raw, &mut bag)?;
        let replacement = with_new_identity(raw, id)?;
        if self.reserve(tier)? != id {
            return None;
        }
        self.bags.insert(id, bag);
        Some((id, replacement))
    }

    fn valid_change(&self, ctx: Context, slots: &[Stack]) -> bool {
        if ctx.selector_page().is_some()
            || ctx.filter_slot().is_some()
            || ctx.settings_page().is_some()
            || !self.valid_context(ctx)
        {
            return false;
        }
        let bag = &self.bags[&self.canonical(ctx.bag)];
        let Some(previous) = bag.page(ctx.page) else {
            return false;
        };
        if ctx.infinity != bag.infinity()
            || slots.len() != ctx.slots
            || previous.len() != slots.len()
            || slots
                .iter()
                .zip(previous)
                .enumerate()
                .any(|(i, (new, old))| {
                    !same_stack(new, old)
                        && new
                            .as_ref()
                            .is_some_and(|stack| !accepts_item(ctx, i as u8, stack))
                })
        {
            return false;
        }
        if ctx.page == UPGRADES {
            if bag.cooking.busy() && !processing::same_cooking_upgrade(bag, slots) {
                return false;
            }
            if !ctx.admin
                && previous.iter().zip(slots).any(|(old, new)| {
                    old.as_deref().is_some_and(admin_infinity) && !same_stack(old, new)
                })
            {
                return false;
            }
            if bag.infinity() == 0
                && infinity_mode(slots) != 0
                && bag
                    .items
                    .iter()
                    .flatten()
                    .any(|raw| !processing::safe_stack(raw))
            {
                return false;
            }
            return valid_upgrades(previous, slots)
                && mob_catcher::can_change_upgrades(bag, slots)
                && (!bag.has_inception()
                    || slots.iter().flatten().any(|s| is_inception(s))
                    || !bag.has_children());
        }
        if bag.infinity() != 0 && !valid_infinity_change(bag.infinity(), ctx.admin, previous, slots)
        {
            return false;
        }
        if let Some(host) = HOST.get() {
            for (index, (new, old)) in slots.iter().zip(previous).enumerate() {
                if same_stack(new, old) {
                    continue;
                }
                let old_count = old.as_deref().and_then(stack_count).unwrap_or(0);
                let new_count = new.as_deref().and_then(stack_count).unwrap_or(0);
                let same = match (new, old) {
                    (Some(a), Some(b)) => same_stack(&filters::ghost(a), &filters::ghost(b)),
                    _ => false,
                };
                if let Some(raw) = new
                    && (!same || new_count > old_count)
                    && !filters::manual_slot_allowed(
                        bag,
                        usize::from(ctx.storage_page()) * PAGE_SIZE + index,
                        raw,
                        &host.stacks,
                    )
                {
                    return false;
                }
            }
        }
        let mut proposed = bag.clone();
        if !proposed.replace_page(ctx.page, slots) {
            return false;
        }
        for (index, (new, old)) in proposed.items.iter().zip(&bag.items).enumerate() {
            // Legacy invalid contents must remain extractable one at a time.
            // Only new or replaced carriers need to pass insertion checks.
            if same_stack(new, old) {
                continue;
            }
            let Some(raw) = new else {
                continue;
            };
            if !item_id(raw).is_some_and(|id| tier(&id).is_some()) {
                continue;
            }
            let Some((child_tier, identity)) = carrier(raw) else {
                return false;
            };
            if !bag.has_inception() {
                return false;
            }
            // An unopened bag has no identity yet. An initialized child must be
            // distinct, backed by saved data, and not itself an Inception bag.
            if let Identity::Existing(child) = identity
                && (child == ctx.bag
                    || self.placed.contains_key(&child)
                    || self.group_view(child, child_tier).is_some()
                    || proposed.items.iter().enumerate().any(|(other, raw)| {
                        other != index
                            && raw
                                .as_deref()
                                .and_then(stack_bag)
                                .is_some_and(|(id, _)| id == child)
                    })
                    || !self.bags.get(&child).is_some_and(|b| {
                        b.valid() && b.tier <= child_tier && !b.has_inception() && !b.has_children()
                    })
                    || proposed
                        .upgrades
                        .iter()
                        .flatten()
                        .any(|raw| stack_bag(raw).is_some_and(|(id, _)| id == child))
                    || self.bags.iter().any(|(&id, b)| {
                        id != ctx.bag && b.references().any(|nested| nested == child)
                    }))
            {
                return false;
            }
        }
        true
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct Parent {
    bag: u64,
    tier: u8,
    slot: usize,
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct Owner {
    entity: i32,
    uuid: [u8; 16],
}
impl Owner {
    fn capture(entity: Entity<'_>) -> Option<Self> {
        entity.as_player()?;
        Some(Self {
            entity: entity.id(),
            uuid: HOST.get()?.mobs.uuid(entity)?,
        })
    }
    fn matches(self, entity: Entity<'_>) -> bool {
        Self::capture(entity) == Some(self)
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct Context {
    bag: u64,
    owner: Owner,
    tier: u8,
    page: u8,
    menu: u64,
    slots: usize,
    inception: bool,
    #[serde(default)]
    infinity: u8,
    #[serde(default)]
    admin: bool,
    parent: Option<Parent>,
    #[serde(default)]
    link: Option<linked::View>,
    #[serde(default)]
    placed: Option<placed_transfer::Session>,
}
impl Context {
    fn storage_page(self) -> u8 {
        if self.page == processing::PAGE {
            0
        } else {
            self.page
        }
    }
    fn jukebox_slot(self) -> Option<usize> {
        jukebox_slot(self.page)
    }
    fn owns_change(self, inventory: u64, player_uuid: [u8; 16]) -> bool {
        self.menu == inventory && self.owner.uuid == player_uuid
    }
    fn root(self) -> (u64, u8) {
        if let Some(link) = self.link {
            return (self.bag, link.carrier_tier);
        }
        self.parent
            .map_or((self.bag, self.tier), |p| (p.bag, p.tier))
    }
    fn carrier_tier(self) -> u8 {
        self.link.map_or(self.tier, |link| link.carrier_tier)
    }
    fn selector_page(self) -> Option<u8> {
        (SELECTOR..SELECTOR + UPGRADES)
            .contains(&self.page)
            .then(|| self.page - SELECTOR)
    }
    fn child_page(self) -> Option<u8> {
        self.selector_page()
            .or_else(|| (self.page < UPGRADES).then_some(self.page))
    }
    fn filter_slot(self) -> Option<usize> {
        filter_page_slot(self.page)
    }
    fn settings_page(self) -> Option<(bool, u8)> {
        if (MEMORY_PAGE..MEMORY_PAGE + UPGRADES).contains(&self.page) {
            Some((true, self.page - MEMORY_PAGE))
        } else if (NOSORT_PAGE..NOSORT_PAGE + UPGRADES).contains(&self.page) {
            Some((false, self.page - NOSORT_PAGE))
        } else if (DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&self.page) {
            Some((false, self.page - DISPLAY_PAGE))
        } else {
            None
        }
    }
    fn display_page(self) -> bool {
        (DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&self.page)
    }
}
fn jukebox_slot(page: u8) -> Option<usize> {
    (JUKEBOX_PAGE..JUKEBOX_PAGE + MAX_UPGRADES)
        .contains(&page)
        .then(|| usize::from(page - JUKEBOX_PAGE))
}
struct Host {
    entities: Entities,
    mobs: Mobs,
    effects: Effects,
    menus: Managed,
    screens: moddedmc_api::native_screen::Screens,
    cursor: inventory_menu::Cursor,
    stacks: moddedmc_api::stacks::ItemStacks,
    ground: moddedmc_api::stacks::GroundEntities,
    ground_placed: moddedmc_api::stacks::JournaledGroundPlaced,
    ground_item_custody: moddedmc_api::stacks::JournaledGroundItemCustody,
    ground_custody: moddedmc_api::stacks::JournaledGroundCustody,
    tags: moddedmc_api::tags::Tags,
    saved: SavedData,
    transfers: player_transactions::ArchiveTransfers,
}
static HOST: OnceLock<Host> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();
// Serialize read/modify/write operations across dimensions. Menu validity never takes this lock.
static STORE_LOCK: Mutex<()> = Mutex::new(());
// Canonical linked storage may have carried endpoints in several dimensions.
// Run archive-only processing at most once per server tick.
static LINKED_PROCESSING: Mutex<(u64, std::collections::BTreeSet<u64>)> =
    Mutex::new((0, std::collections::BTreeSet::new()));
static NEXT_MENU: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
struct ActiveView {
    context: Context,
    screen: Option<moddedmc_api::native_screen::View>,
    selector: Option<Vec<Stack>>,
    bag: Option<Bag>,
    processing_slots: Option<Vec<Stack>>,
    choices: Option<Vec<processing::Choice>>,
    anvil_preview: Option<crafting::AnvilResult>,
    projection: Vec<Stack>,
}
impl ActiveView {
    fn displayed_child(&self, context: Context, slot: usize) -> Option<&Stack> {
        if self.context != context {
            return None;
        }
        if context.selector_page().is_some() {
            self.selector.as_ref()?.get(slot)
        } else if context.page < UPGRADES && slot < context.slots {
            self.projection.get(slot)
        } else {
            None
        }
    }
}
static ACTIVE: LazyLock<Mutex<HashMap<u64, ActiveView>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
#[derive(Clone, Copy)]
enum Destination {
    Page(u8),
    Child(usize),
    HoveredChild(usize, u64),
    Parent,
    Link,
    Unlink,
    ClearLinker,
    Jukebox(jukebox::Control),
    Process(processing::Operation),
    RecipeChoice(usize),
    AnvilTake(processing::OutputTarget),
    RecipeShift,
    CraftTake(processing::OutputTarget),
    CraftRefill,
    CraftNext,
    SmithTake(processing::OutputTarget),
    StoneSelect(usize),
    StoneTake(processing::OutputTarget),
    StoneRefill,
}
fn rename_from_screen(world: World<'_>, context: &[u8], name: &str) {
    let Ok(ctx) = serde_json::from_slice::<Context>(context) else {
        return;
    };
    let (Some(host), Some(index), Some(&key)) =
        (HOST.get(), processing::anvil_index(ctx.page), KEY.get())
    else {
        return;
    };
    if !processing::valid_anvil_name(name) {
        return;
    }
    host.entities
        .with_entity(world, ctx.owner.entity, |entity| {
            if !ctx.owner.matches(entity) || !active(ctx) || !authorized_context(world, entity, ctx)
            {
                return None;
            }
            let snapshot = host.transfers.snapshot(entity)?;
            let _lock = STORE_LOCK.try_lock().ok()?;
            let before = host.transfers.read(world, key)??;
            let mut store = Store::decode(&before)?;
            if !store.valid_context(ctx) || !active(ctx) {
                return None;
            }
            let raw = store.recipe_upgrade_mut(ctx, index)?;
            let mut state = processing::Anvil::decode(raw)?;
            state.slots[0].as_ref()?;
            if state.name.as_deref() == Some(name) {
                return None;
            }
            state.name = Some(name.to_owned());
            *raw = state.encode(raw)?;
            let applied = if let Some(session) = ctx.placed {
                let (id, tier) = ctx.root();
                let placement = store.placed.get(&id)?;
                let cell = placed_transfer::live_carrier_snapshot(
                    world,
                    &store,
                    id,
                    tier,
                    placement.position,
                )?;
                if !placed_transfer::live_session(world, &store, id, tier, session) {
                    return None;
                }
                let [x, y, z] = placement.position;
                world.compare_entity_archive(
                    moddedmc_api::Pos { x, y, z },
                    &cell,
                    &cell.nbt,
                    moddedmc_api::block_output::ArchiveEdit {
                        key,
                        expected: Some(&before),
                        replacement: &store.encode()?,
                    },
                )
            } else {
                if !unique_carrier(snapshot.slots.iter().cloned(), ctx.root().0, ctx.root().1)
                    || stack_bag(&snapshot.cursor).is_some_and(|(id, _)| id == ctx.root().0)
                {
                    return None;
                }
                transfers::commit(
                    world,
                    entity,
                    host,
                    key,
                    Some(&before),
                    &store,
                    &snapshot,
                    &snapshot.slots,
                    None,
                    None,
                )?
            };
            if applied {
                queue(
                    world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(ctx.page),
                    },
                );
            }
            Some(())
        });
}

fn placed_destination_supported(page: u8, destination: Destination) -> bool {
    match destination {
        Destination::Page(page) => placed_page_supported(page),
        Destination::Child(_) => (SELECTOR..SELECTOR + UPGRADES).contains(&page),
        Destination::HoveredChild(_, _) => page < UPGRADES,
        Destination::Parent => true,
        Destination::Link | Destination::Unlink | Destination::ClearLinker => page == 0,
        Destination::Process(_) => page == processing::PAGE,
        Destination::RecipeChoice(_) => processing::is_choice_page(page),
        Destination::CraftTake(_) | Destination::CraftRefill | Destination::CraftNext => {
            processing::craft_index(page).is_some()
        }
        Destination::StoneSelect(_) | Destination::StoneTake(_) | Destination::StoneRefill => {
            processing::stone_index(page).is_some()
        }
        Destination::SmithTake(_) => processing::smith_index(page).is_some(),
        Destination::AnvilTake(_) => processing::anvil_index(page).is_some(),
        Destination::RecipeShift => processing::recipe_index(page).is_some(),
        Destination::Jukebox(_) => jukebox_slot(page).is_some(),
    }
}
enum OpenRequest {
    Placed {
        bag: u64,
        tier: u8,
        cell: placed_transfer::Session,
    },
    Place {
        position: moddedmc_api::Pos,
        raw: Vec<u8>,
        facing: HorizontalFacing,
        waterlogged: bool,
        expected_state: u32,
        creative: bool,
    },
    Pickup {
        position: moddedmc_api::Pos,
        state: u32,
        incarnation: u64,
        selected: u8,
    },
    Root {
        bag: u64,
        tier: u8,
    },
    Fresh {
        raw: Vec<u8>,
        tier: u8,
    },
    TankCursor {
        context: Context,
        cursor: Vec<u8>,
    },
    XpExchange {
        context: Context,
        slot: usize,
        tag: u64,
    },
    ReleaseMob {
        context: Context,
        uuid: [u8; 16],
    },
    From {
        context: Context,
        destination: Destination,
    },
}
type Pending = HashMap<(usize, i32), (Owner, OpenRequest)>;
static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(|| Mutex::new(HashMap::new()));
type CapabilityRefresh = HashMap<(usize, i32), Context>;
static CAPABILITY_REFRESH: LazyLock<Mutex<CapabilityRefresh>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn queue_capability_refresh(world: World<'_>, context: Context) {
    if let Ok(mut pending) = CAPABILITY_REFRESH.lock() {
        pending.insert((world.id(), context.owner.entity), context);
    }
}

fn refresh_capability_views(world: World<'_>, host: &Host, now: u64) {
    let contexts = if let Ok(mut pending) = CAPABILITY_REFRESH.lock() {
        if pending.is_empty() {
            return;
        }
        let keys: Vec<_> = pending
            .keys()
            .filter(|k| k.0 == world.id())
            .copied()
            .collect();
        keys.into_iter()
            .filter_map(|key| pending.remove(&key))
            .collect::<Vec<_>>()
    } else {
        return;
    };
    let Some(&kind) = KIND.get() else { return };
    for context in contexts {
        // Never reopen a closed or replaced menu. Run outside STORE_LOCK and
        // after explicit navigation requests to preserve the native lock order.
        host.entities
            .with_entity(world, context.owner.entity, |entity| {
                if let Some(player) = entity.as_player()
                    && context.owner.matches(entity)
                    && active(context)
                    && host.cursor.get(&player, kind, context.menu).is_some()
                {
                    open(
                        world,
                        entity,
                        context.owner,
                        OpenRequest::From {
                            context,
                            destination: Destination::Page(context.page),
                        },
                        now,
                    );
                }
            });
    }
}

fn tier(id: &str) -> Option<u8> {
    TIERS
        .iter()
        .position(|t| id.strip_prefix(NS) == Some(t.0))
        .map(|i| i as u8)
}
fn upgrade(id: &str) -> bool {
    id.strip_prefix(NS)
        .is_some_and(|id| UPGRADE_ITEMS.contains(&id))
}
fn admin_infinity(raw: &[u8]) -> bool {
    single_item_id(raw).as_deref() == Some("sophisticatedbackpacks:infinity_upgrade")
}
fn infinity_mode(slots: &[Stack]) -> u8 {
    if slots.iter().flatten().any(|raw| admin_infinity(raw)) {
        2
    } else if slots.iter().flatten().any(|raw| {
        single_item_id(raw).as_deref() == Some("sophisticatedbackpacks:survival_infinity_upgrade")
    }) {
        1
    } else {
        0
    }
}
// The managed host restores the exact saved seed after each extraction.
// Validate that invariant again before publishing the archive, including
// permission to populate empty slots. Unsafe legacy stacks remain finite.
fn valid_infinity_change(mode: u8, admin: bool, before: &[Stack], after: &[Stack]) -> bool {
    before.len() == after.len()
        && before.iter().zip(after).all(|(old, new)| {
            if same_stack(old, new) {
                return true;
            }
            match old.as_deref() {
                Some(raw) if processing::safe_stack(raw) => false,
                Some(_) => new.is_none(),
                None => (mode != 2 || admin) && new.as_deref().is_some_and(processing::safe_stack),
            }
        })
}
fn upgrade_counts(slots: &[Stack]) -> [usize; 9] {
    let mut groups = [0; 9];
    for stack in slots.iter().flatten() {
        // Unknown legacy items have no upgrade family. The insertion predicate
        // rejects new invalid items; counting them here would trap them.
        let Some(id) = item_id(stack) else {
            continue;
        };
        let Some(id) = id.strip_prefix(NS).filter(|id| UPGRADE_ITEMS.contains(id)) else {
            continue;
        };
        let group = match id {
            id if id.starts_with("stack_upgrade_") || id.starts_with("stack_downgrade_") => 0,
            "smelting_upgrade"
            | "auto_smelting_upgrade"
            | "smoking_upgrade"
            | "auto_smoking_upgrade"
            | "blasting_upgrade"
            | "auto_blasting_upgrade" => 1,
            "jukebox_upgrade" | "advanced_jukebox_upgrade" => 2,
            "inception_upgrade" => 3,
            "everlasting_upgrade" => 4,
            "tool_swapper_upgrade" | "advanced_tool_swapper_upgrade" => 5,
            "mob_catcher_upgrade" | "advanced_mob_catcher_upgrade" => 6,
            "tank_upgrade" => 7,
            "battery_upgrade" => 8,
            _ => continue,
        };
        groups[group] += 1;
    }
    groups
}
fn valid_upgrades(previous: &[Stack], slots: &[Stack]) -> bool {
    if infinity_mode(slots) != 0
        && slots.iter().flatten().count() > 1
        && slots
            .iter()
            .zip(previous)
            .any(|(new, old)| new.is_some() && !same_stack(new, old))
    {
        return false;
    }
    let (old, new) = (upgrade_counts(previous), upgrade_counts(slots));
    // Existing worlds may contain upgrades installed before all conflicts were enforced.
    // Allow taking them out, but never increase an over-limit group.
    storage_config::permits_counts(previous, slots)
        && new
            .into_iter()
            .zip(old)
            .zip(storage_config::group_limits())
            .all(|((count, previous), max)| count <= max.max(previous))
}
fn stack_fields(bytes: &[u8]) -> Option<HashMap<String, Value>> {
    fastnbt::from_bytes(bytes).ok()
}
// The host canonicalizes NBT, while locally initialized carriers may have
// been serialized in a different compound key order.
fn same_stack(a: &Stack, b: &Stack) -> bool {
    a == b
        || match (a, b) {
            (Some(a), Some(b)) => stack_fields(a)
                .is_some_and(|fields| stack_fields(b).is_some_and(|other| fields == other)),
            _ => false,
        }
}
fn item_id(bytes: &[u8]) -> Option<String> {
    let Value::String(id) = stack_fields(bytes)?.remove("id")? else {
        return None;
    };
    Some(id)
}
fn stack_count(bytes: &[u8]) -> Option<i32> {
    match stack_fields(bytes)?.get("count")? {
        Value::Int(n) if *n > 0 => Some(*n),
        _ => None,
    }
}
fn stack_bag(bytes: &[u8]) -> Option<(u64, u8)> {
    // Extract references even from invalid carriers, for duplicate detection.
    let tier = tier(&item_id(bytes)?)?;
    let Value::ByteArray(raw) = custom_data(bytes)?.remove("moddedmc:data")? else {
        return None;
    };
    let data: Vec<u8> = raw.iter().map(|v| *v as u8).collect();
    Some((decode_id(&data)?, tier))
}
fn single_item_id(bytes: &[u8]) -> Option<String> {
    let mut fields = stack_fields(bytes)?;
    if fields.get("count") != Some(&Value::Int(1)) {
        return None;
    }
    let Value::String(id) = fields.remove("id")? else {
        return None;
    };
    Some(id)
}
fn single_bag_tier(bytes: &[u8]) -> Option<u8> {
    tier(&single_item_id(bytes)?)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Identity {
    Fresh,
    Existing(u64),
}
// Absence alone permits initialization. Invalid metadata is not absence.
fn carrier(bytes: &[u8]) -> Option<(u8, Identity)> {
    let tier = single_bag_tier(bytes)?;
    let fields = stack_fields(bytes)?;
    let Some(components) = fields.get("components") else {
        return Some((tier, Identity::Fresh));
    };
    let Value::Compound(components) = components else {
        return None;
    };
    let custom = components.get("minecraft:custom_data");
    if let Some(removed) = components.get("!minecraft:custom_data")
        && (custom.is_some() || !matches!(removed, Value::Compound(fields) if fields.is_empty()))
    {
        return None;
    }
    let Some(custom) = custom else {
        return Some((tier, Identity::Fresh));
    };
    let Value::Compound(custom) = custom else {
        return None;
    };
    match custom.get("moddedmc:data") {
        None => Some((tier, Identity::Fresh)),
        Some(Value::ByteArray(raw)) => {
            let data: Vec<u8> = raw.iter().map(|v| *v as u8).collect();
            Some((tier, Identity::Existing(decode_id(&data)?)))
        }
        _ => None,
    }
}
fn is_inception(bytes: &[u8]) -> bool {
    single_item_id(bytes).as_deref() == Some(INCEPTION)
}
fn single_bag(bytes: &[u8]) -> Option<(u64, u8)> {
    let (tier, Identity::Existing(id)) = carrier(bytes)? else {
        return None;
    };
    Some((id, tier))
}
fn custom_data(bytes: &[u8]) -> Option<HashMap<String, Value>> {
    let mut fields = stack_fields(bytes)?;
    let Value::Compound(mut components) = fields.remove("components")? else {
        return None;
    };
    let Value::Compound(custom) = components.remove("minecraft:custom_data")? else {
        return None;
    };
    Some(custom)
}
// A recipe preview is pure: the bag grows after the result enters verified player custody.
fn finish_tier(finish: &Finish<'_>) -> Option<Finished> {
    let (old, new) = match finish.recipe.strip_prefix(RECIPE_NS)? {
        "copper_backpack" => (0, 1),
        "iron_backpack" => (0, 2),
        "iron_backpack_from_copper" => (1, 2),
        "gold_backpack" => (2, 3),
        "diamond_backpack" => (3, 4),
        _ => return None,
    };
    let mut inputs = finish
        .grid
        .iter()
        .filter(|s| item_id(s).is_some_and(|id| tier(&id).is_some()));
    let source = *inputs.next()?;
    if inputs.next().is_some()
        || carrier(source)?.0 != old
        || carrier(finish.result) != Some((new, Identity::Fresh))
    {
        return None;
    }
    let mut output = stack_fields(finish.result)?;
    if let Some(components) = stack_fields(source)?.remove("components") {
        output.insert("components".into(), components);
    }
    Some(Finished {
        result: fastnbt::to_bytes(&output).ok()?,
        remainders: Vec::new(),
    })
}
fn finish_recipe(finish: &Finish<'_>) -> Option<Finished> {
    if let Some(name) = finish.recipe.strip_prefix(dye::RECIPE_PREFIX) {
        return dye::finish(name, finish);
    }
    if finish.recipe == NETHERITE_RECIPE {
        let [template, base, addition] = finish.grid.as_slice() else {
            return None;
        };
        if item_id(template).as_deref() != Some("minecraft:netherite_upgrade_smithing_template")
            || item_id(addition).as_deref() != Some("minecraft:netherite_ingot")
        {
            return None;
        }
        let (4, identity) = carrier(base)? else {
            return None;
        };
        if carrier(finish.result) != Some((5, identity)) {
            return None;
        }
        return Some(Finished {
            result: finish.result.to_vec(),
            remainders: Vec::new(),
        });
    }
    if TIER_RECIPES.contains(&finish.recipe) {
        return finish_tier(finish);
    }
    let name = finish.recipe.strip_prefix(RECIPE_NS)?;
    let &(_, input, output) = UPGRADE_TRANSITIONS.iter().find(|entry| entry.0 == name)?;
    let mut sources = finish
        .grid
        .iter()
        .filter(|raw| item_id(raw).is_some_and(|id| upgrade(&id)));
    let source = *sources.next()?;
    if sources.next().is_some()
        || single_item_id(source)?.strip_prefix(NS) != Some(input)
        || single_item_id(finish.result)?.strip_prefix(NS) != Some(output)
    {
        return None;
    }
    let mut result = stack_fields(finish.result)?;
    if let Some(components) = stack_fields(source)?.remove("components") {
        if !matches!(components, Value::Compound(_)) {
            return None;
        }
        result.insert("components".into(), components);
    }
    Some(Finished {
        result: fastnbt::to_bytes(&result).ok()?,
        remainders: Vec::new(),
    })
}
fn decode_id(data: &[u8]) -> Option<u64> {
    let id = u64::from_le_bytes(data.try_into().ok()?);
    (id != 0).then_some(id)
}
fn marker(id: &str) -> Stack {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(1)),
    ]))
    .ok()
}
struct CachedStore {
    bytes: Vec<u8>,
    store: Store,
}

static STORE_CACHE: LazyLock<Mutex<HashMap<usize, CachedStore>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn with_cached_store<R>(world: World<'_>, f: impl FnOnce(&Store) -> R) -> Option<R> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let Some(bytes) = host.saved.read(&world, key) else {
        if let Ok(mut cache) = STORE_CACHE.lock() {
            cache.remove(&world.id());
        }
        return Some(f(&Store::default()));
    };
    if let Ok(cache) = STORE_CACHE.lock()
        && let Some(entry) = cache.get(&world.id())
        && entry.bytes == bytes
    {
        return Some(f(&entry.store));
    }
    let store = Store::decode(&bytes)?;
    let result = f(&store);
    if let Ok(mut cache) = STORE_CACHE.lock() {
        cache.insert(world.id(), CachedStore { bytes, store });
    }
    Some(result)
}

fn store_summary(world: World<'_>) -> (bool, bool) {
    with_cached_store(world, |store| {
        (!store.bags.is_empty(), !store.placed.is_empty())
    })
    .unwrap_or((false, false))
}

fn read(world: World<'_>) -> Option<Store> {
    with_cached_store(world, Clone::clone)
}
fn write(world: World<'_>, store: &Store) -> bool {
    let Some(host) = HOST.get() else {
        return false;
    };
    let Some(&key) = KEY.get() else {
        return false;
    };
    store.encode().is_some_and(|bytes| {
        let ok = host
            .saved
            .commit(&world, key, &bytes)
            .unwrap_or_else(|| host.saved.write(&world, key, &bytes));
        if ok && let Ok(mut cache) = STORE_CACHE.lock() {
            cache.insert(
                world.id(),
                CachedStore {
                    bytes,
                    store: store.clone(),
                },
            );
        }
        ok
    })
}
fn has_bag(entity: Entity<'_>, id: u64, tier: u8) -> bool {
    unique_carrier(
        (0..=40).filter_map(|slot| {
            crate::tier(&entity.player_inventory_item(slot)?)?;
            entity.player_inventory_stack(slot)
        }),
        id,
        tier,
    )
}

/// Compare against loaded and persisted foreign player images across dimensions.
fn no_foreign_carrier(world: World<'_>, except: Option<i32>, id: u64) -> bool {
    player_transactions::require_player_custody().is_ok_and(|custody| {
        custody.foreign_clear(world, except, |raw| {
            stack_bag(raw).is_some_and(|(other, _)| other == id)
        })
    })
}
fn carries_id(entity: Entity<'_>, id: u64) -> bool {
    (0..=40).any(|slot| {
        entity
            .player_inventory_stack(slot)
            .as_deref()
            .and_then(stack_bag)
            .is_some_and(|(other, _)| other == id)
    })
}

fn has_unique_loaded_carrier(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8) -> bool {
    has_bag(entity, id, tier) && no_foreign_carrier(world, Some(entity.id()), id)
}

fn everlasting(store: &Store, raw: &[u8]) -> bool {
    let Some((id, tier)) = single_bag(raw) else {
        return false;
    };
    store.root_lockout(id, tier).is_none() && everlasting_upgrade(store, id)
}

fn everlasting_upgrade(store: &Store, id: u64) -> bool {
    store.bags.get(&store.canonical(id)).is_some_and(|bag| {
        bag.valid()
            && bag.upgrades.iter().flatten().any(|stack| {
                single_item_id(stack).as_deref()
                    == Some("sophisticatedbackpacks:everlasting_upgrade")
            })
    })
}

fn item_loss(world: World<'_>, raw: &[u8], _cause: &str) -> bool {
    item_explosion_immunity(world, raw)
}
fn item_explosion_immunity(world: World<'_>, raw: &[u8]) -> bool {
    if single_bag(raw).is_none() {
        return false;
    }
    read(world).is_some_and(|store| everlasting(&store, raw))
}

fn everlasting_placements(world: World<'_>) -> Vec<[i32; 3]> {
    let Some(dimension) = world.dimension_id() else {
        return Vec::new();
    };
    let Some(store) = read(world) else {
        return Vec::new();
    };
    store
        .placed
        .iter()
        .filter(|(id, placement)| {
            placement.dimension == dimension
                && everlasting_upgrade(&store, **id)
                && pump::live_endpoint(world, &store, **id, placement)
        })
        .map(|(_, placement)| placement.position)
        .collect()
}

fn protect_placed_explosion(event: &mut interaction::ExplosionBlocks<'_>) {
    let protected = everlasting_placements(event.world);
    event.retain(|pos| !protected.contains(&[pos.x, pos.y, pos.z]));
}

fn placed_explosion_resistance(world: World<'_>) -> Vec<(moddedmc_api::Pos, f32)> {
    // BackpackBlock.BEDROCK_RESISTANCE in the source release.
    const BEDROCK_RESISTANCE: f32 = 3_600_000.0;
    everlasting_placements(world)
        .into_iter()
        .map(|[x, y, z]| (moddedmc_api::Pos { x, y, z }, BEDROCK_RESISTANCE))
        .collect()
}
fn unique_carrier(stacks: impl IntoIterator<Item = Vec<u8>>, id: u64, tier: u8) -> bool {
    // Count even malformed duplicates, but never authorize one as the carrier.
    let mut matching = stacks
        .into_iter()
        .filter(|raw| stack_bag(raw).is_some_and(|(bag, _)| bag == id));
    matching.next().as_deref().and_then(single_bag) == Some((id, tier)) && matching.next().is_none()
}
fn active(context: Context) -> bool {
    ACTIVE.lock().is_ok_and(|active| {
        active
            .get(&context.root().0)
            .is_some_and(|view| view.context == context)
    })
}

fn authorized_context(world: World<'_>, entity: Entity<'_>, ctx: Context) -> bool {
    if let Some(cell) = ctx.placed {
        placed_transfer::authorize(world, entity, ctx.root().0, ctx.root().1, cell)
            && read(world).is_some_and(|store| store.valid_context(ctx))
            && (ctx.parent.is_none()
                || (!carries_id(entity, ctx.bag)
                    && no_foreign_carrier(world, Some(entity.id()), ctx.bag)))
    } else {
        has_unique_loaded_carrier(world, entity, ctx.root().0, ctx.root().1)
    }
}
/// The host's native view, not the last remembered page, determines whether
/// a carrier currently has a menu. Never acquire a native menu lock under
/// STORE_LOCK (the click path locks in the opposite order).
fn closed_root(host: &Host, entity: Entity<'_>, id: u64) -> Option<bool> {
    let context = ACTIVE.lock().ok()?.get(&id).map(|v| v.context);
    if let Some(ctx) = context {
        let player = entity.as_player()?;
        if ctx.owner.matches(entity) && host.cursor.get(&player, *KIND.get()?, ctx.menu).is_some() {
            return Some(false);
        }
        let mut views = ACTIVE.lock().ok()?;
        if views.get(&id).is_some_and(|v| v.context == ctx) {
            views.remove(&id);
        }
    }
    Some(!ACTIVE.lock().ok()?.contains_key(&id))
}
fn retire_linked_sessions(world: World<'_>) {
    let (Some(host), Some(&kind)) = (HOST.get(), KIND.get()) else {
        return;
    };
    let contexts: Vec<_> = match ACTIVE.try_lock() {
        Ok(views) => views
            .values()
            .map(|view| view.context)
            .filter(|ctx| ctx.link.is_some())
            .collect(),
        Err(_) => return,
    };
    for ctx in contexts {
        let live = host
            .entities
            .with_entity_uuid(world, ctx.owner.uuid, |actual, entity| {
                if actual.id() != world.id() {
                    return true;
                }
                ctx.owner.matches(entity)
                    && authorized_context(actual, entity, ctx)
                    && read(actual).is_some_and(|store| store.valid_context(ctx))
                    && entity
                        .as_player()
                        .is_some_and(|player| host.cursor.get(&player, kind, ctx.menu).is_some())
            })
            .unwrap_or(false);
        if !live
            && let Ok(mut views) = ACTIVE.try_lock()
            && views.get(&ctx.bag).is_some_and(|view| view.context == ctx)
        {
            views.remove(&ctx.bag);
        }
    }
}
fn displayed_child(context: Context, slot: usize) -> Option<Stack> {
    let active = ACTIVE.lock().ok()?;
    let view = active.get(&context.root().0)?;
    view.displayed_child(context, slot).cloned()
}
fn valid(event: Validity<'_>) -> bool {
    let Ok(context) = serde_json::from_slice::<Context>(event.context) else {
        return false;
    };
    if context.menu != event.inventory || !active(context) {
        return false;
    }
    if (context.page == UPGRADES || context.placed.is_some() || context.infinity == 2)
        && context.admin
            != HOST
                .get()
                .is_some_and(|h| h.menus.gamemaster(&event.player))
    {
        return false;
    }
    HOST.get()
        .and_then(|h| {
            h.entities
                .with_entity(event.world, context.owner.entity, |entity| {
                    context.owner.matches(entity)
                        && entity
                            .as_player()
                            .is_some_and(|player| player.name() == event.player.name())
                        && authorized_context(event.world, entity, context)
                })
        })
        .unwrap_or(false)
}
fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    let Ok(ctx) = serde_json::from_slice::<Context>(context) else {
        return false;
    };
    if !accepts_item(ctx, slot, stack) {
        return false;
    }
    if processing::smith_index(ctx.page).is_some() {
        return processing::Smithing::menu_accepts(slot, |role| {
            crafting::require().is_ok_and(|craft| craft.smithing_menu_ingredient(role, stack))
        });
    }
    if ctx.page == UPGRADES
        || ctx.jukebox_slot().is_some()
        || tank::index(ctx.page).is_some()
        || battery::index(ctx.page).is_some()
        || processing::anvil_index(ctx.page).is_some()
        || processing::craft_index(ctx.page).is_some()
        || processing::stone_index(ctx.page).is_some()
        || processing::cooking_page_kind(ctx.page).is_some()
    {
        return true;
    }
    let Some(host) = HOST.get() else {
        return false;
    };
    ACTIVE
        .lock()
        .ok()
        .and_then(|active| {
            let view = active.get(&ctx.root().0)?;
            if view.context != ctx {
                return None;
            }
            let bag = view.bag.as_ref()?;
            Some(
                !mob_catcher::blocked(
                    bag,
                    usize::from(ctx.storage_page()) * PAGE_SIZE + usize::from(slot),
                ) && filters::manual_slot_allowed(
                    bag,
                    usize::from(ctx.storage_page()) * PAGE_SIZE + usize::from(slot),
                    stack,
                    &host.stacks,
                ),
            )
        })
        .unwrap_or(false)
}
fn accepts_item(ctx: Context, slot: u8, stack: &[u8]) -> bool {
    if processing::smith_index(ctx.page).is_some() {
        return usize::from(slot) < processing::Smithing::ROLES.len()
            && processing::safe_stack(stack);
    }
    if processing::stone_index(ctx.page).is_some() {
        return slot == 0 && processing::safe_stack(stack);
    }
    if processing::craft_index(ctx.page).is_some() {
        return processing::GRID_SLOTS.contains(&usize::from(slot))
            && processing::safe_stack(stack);
    }
    if ctx.jukebox_slot().is_some() {
        return ctx.link.is_none()
            && jukebox::menu_slots(ctx.slots).any(|index| index == usize::from(slot))
            && jukebox::accepts_disc(stack);
    }
    if ctx.selector_page().is_some()
        || processing::is_choice_page(ctx.page)
        || xp::index(ctx.page).is_some()
        || pump::index(ctx.page).is_some()
        || ctx.filter_slot().is_some()
        || ctx.settings_page().is_some()
        || usize::from(slot) >= ctx.slots
    {
        return false;
    }
    if processing::cooking_page_kind(ctx.page).is_some() {
        slot < 2 && processing::safe_stack(stack)
    } else if tank::index(ctx.page).is_some() {
        tank::accepts(usize::from(slot), stack)
    } else if processing::anvil_index(ctx.page).is_some() {
        processing::safe_stack(stack)
    } else if battery::index(ctx.page).is_some() {
        battery::accepts(stack)
    } else if ctx.page == UPGRADES {
        single_item_id(stack).is_some_and(|id| {
            upgrade(&id) && ((ctx.parent.is_none() && ctx.link.is_none()) || id != INCEPTION)
        })
    } else {
        if ctx.infinity != 0
            && ((ctx.infinity == 2 && !ctx.admin) || !processing::safe_stack(stack))
        {
            return false;
        }
        let Some(id) = item_id(stack) else {
            return false;
        };
        storage_config::allows(&id, stack)
            && (tier(&id).is_none() || (ctx.inception && carrier(stack).is_some()))
    }
}
fn route(context: &[u8], stack: &[u8]) -> u64 {
    let Ok(ctx) = serde_json::from_slice::<Context>(context) else {
        return 0;
    };
    if ctx.slots > PAGE_SIZE {
        return 0;
    }
    if processing::craft_index(ctx.page).is_some() {
        return processing::GRID_SLOTS
            .into_iter()
            .filter(|&slot| accepts(context, slot as u8, stack))
            .fold(0, |mask, slot| mask | (1 << slot));
    }
    if ctx.jukebox_slot().is_some() {
        return jukebox::menu_slots(ctx.slots)
            .filter(|&slot| accepts(context, slot as u8, stack))
            .fold(0, |mask, slot| mask | (1 << slot));
    }
    if let Some(kind) = processing::cooking_page_kind(ctx.page)
        && processing::safe_stack(stack)
    {
        // Fuel has a dedicated destination; the input's recipe is checked
        // against the live world again in the managed change transaction.
        return if crafting::require().is_ok_and(|craft| craft.cooking_fuel(kind, stack).is_some()) {
            2
        } else {
            1
        };
    }
    let slots = if tank::index(ctx.page).is_some() {
        2.min(ctx.slots)
    } else {
        ctx.slots
    };
    (0..slots)
        .filter(|&slot| accepts(context, slot as u8, stack))
        .fold(0, |mask, slot| mask | (1 << slot))
}
fn changed(mut event: ManagedChange<'_>) {
    let Ok(ctx) = serde_json::from_slice::<Context>(event.context) else {
        return;
    };
    if !ctx.owns_change(event.change.inventory, event.change.player_uuid)
        || !active(ctx)
        || ctx.slots > PAGE_SIZE
        || processing::is_choice_page(ctx.page)
    {
        return;
    }
    let proposed: Vec<_> = event.change.slots().collect();
    if proposed.len() != SLOTS || event.change.overflow().len() != 0 {
        return;
    }
    let indices: Vec<_> = if processing::craft_index(ctx.page).is_some() {
        processing::GRID_SLOTS.to_vec()
    } else if ctx.jukebox_slot().is_some() {
        jukebox::menu_slots(ctx.slots).collect()
    } else {
        (0..ctx.slots).collect()
    };
    let slots: Vec<_> = indices
        .iter()
        .map(|&i| proposed[i].map(<[u8]>::to_vec))
        .collect();
    let Ok(_lock) = STORE_LOCK.lock() else {
        return;
    };
    if !active(ctx) {
        return;
    }
    let world = event.change.world;
    let Some(mut store) = read(world) else {
        return;
    };
    if ctx.placed.is_some() && !store.live_context(world, ctx) {
        return;
    }
    let Some(before) = event.change.before_slots() else {
        return;
    };
    if before.len() != SLOTS {
        return;
    }
    let before: Vec<_> = before.collect();
    let before: Vec<_> = indices
        .iter()
        .map(|&i| before[i].map(<[u8]>::to_vec))
        .collect();
    if let Some(kind) = processing::cooking_page_kind(ctx.page) {
        let Some(bag) = store.recipe_bag_mut(ctx) else {
            return;
        };
        let Some((index, mut state)) = processing::Smelting::on_page(bag, ctx.page) else {
            return;
        };
        let Some(xp) = state.replace_slots(world, kind, &before, &slots) else {
            return;
        };
        let Some(raw) = bag.upgrades[index]
            .as_deref()
            .and_then(|raw| state.encode(raw))
        else {
            return;
        };
        bag.upgrades[index] = Some(raw);
        let snapshot = bag.clone();
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit_experience(key, &bytes, xp)
            && let Ok(mut views) = ACTIVE.lock()
            && let Some(view) = views.get_mut(&ctx.root().0)
            && view.context == ctx
        {
            view.bag = Some(snapshot);
            view.projection[..3].clone_from_slice(&slots);
        }
        return;
    }
    if let Some(index) = processing::stone_index(ctx.page) {
        let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
            return;
        };
        let Some(mut state) = processing::Stonecutter::decode(raw) else {
            return;
        };
        if !state.replace_input(&before[0], &slots[0]) {
            return;
        }
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit(key, &bytes)
        {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(index) = processing::smith_index(ctx.page) {
        let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
            return;
        };
        let Some(mut state) = processing::Smithing::decode(raw) else {
            return;
        };
        let Ok(craft) = crafting::require() else {
            return;
        };
        if !state.replace_inputs(&before, &slots, |role, raw| {
            craft.smithing_ingredient(world, role, raw)
        }) {
            return;
        }
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit(key, &bytes)
        {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(index) = processing::craft_index(ctx.page) {
        let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
            return;
        };
        let Some(mut state) = processing::CraftGrid::decode(raw) else {
            return;
        };
        if !state.replace_inputs(&before, &slots) {
            return;
        }
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit(key, &bytes)
        {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(index) = processing::anvil_index(ctx.page) {
        if ctx.parent.is_some() {
            return;
        }
        let Some(raw) = store.recipe_upgrade_mut(ctx, index) else {
            return;
        };
        let Some(mut state) = processing::Anvil::decode(raw) else {
            return;
        };
        if !state.replace_inputs(&before, &slots) {
            return;
        }
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
            && event.change.commit(key, &bytes)
        {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(index) = tank::index(ctx.page) {
        let Some(bag) = store.recipe_bag_mut(ctx) else {
            return;
        };
        let Some(raw) = bag.upgrades.get_mut(index).and_then(Option::as_mut) else {
            return;
        };
        let Some(mut state) = tank::Tank::decode(raw) else {
            return;
        };
        if before.len() != 4
            || slots.len() != 4
            || !before
                .iter()
                .zip(&state.slots)
                .all(|(a, b)| same_stack(a, b))
            || slots.iter().enumerate().any(|(i, s)| {
                !same_stack(s, &state.slots[i])
                    && s.as_deref()
                        .is_some_and(|raw| !state.accepts_change(i, raw, state.slots[i].as_deref()))
            })
        {
            return;
        }
        state.slots.clone_from_slice(&slots);
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
        {
            event.change.commit(key, &bytes);
        }
        return;
    }
    if let Some(index) = battery::index(ctx.page) {
        let Some(bag) = store.recipe_bag_mut(ctx) else {
            return;
        };
        let Some(raw) = bag.upgrades.get_mut(index).and_then(Option::as_mut) else {
            return;
        };
        let Some(mut state) = battery::Battery::decode(raw) else {
            return;
        };
        if before.len() != 2
            || slots.len() != 2
            || !before
                .iter()
                .zip(&state.slots)
                .all(|(a, b)| same_stack(a, b))
            || slots.iter().zip(&before).any(|(new, old)| {
                !same_stack(new, old) && new.as_deref().is_some_and(|raw| !battery::accepts(raw))
            })
        {
            return;
        }
        state.slots.clone_from_slice(&slots);
        let Some(replacement) = state.encode(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
        {
            event.change.commit(key, &bytes);
        }
        return;
    }
    if let Some(index) = ctx.jukebox_slot() {
        if !store.live_context(world, ctx) {
            return;
        }
        let canonical = store.canonical(ctx.bag);
        let Some(raw) = store
            .bags
            .get_mut(&canonical)
            .and_then(|bag| bag.upgrades.get_mut(index))
            .and_then(Option::as_mut)
        else {
            return;
        };
        let Some(mut state) = jukebox::Jukebox::load(raw) else {
            return;
        };
        if before.len() != state.discs.len()
            || !before
                .iter()
                .zip(&state.discs)
                .all(|(a, b)| same_stack(a, b))
            || !state.replace_discs(&slots)
        {
            return;
        }
        let Some(replacement) = state.save(raw) else {
            return;
        };
        *raw = replacement;
        if let Some(&key) = KEY.get()
            && let Some(bytes) = store.encode()
        {
            event.change.commit(key, &bytes);
        }
        return;
    }
    if !store.matches_page(ctx, &before) {
        if ctx.link.is_some() {
            queue_root(world, ctx.owner, ctx.root().0, ctx.root().1);
        }
        return;
    }
    if !store.valid_change(ctx, &slots) {
        return;
    }
    let canonical = store.canonical(ctx.bag);
    let Some(bag) = store.bags.get_mut(&canonical) else {
        return;
    };
    if ctx.page == UPGRADES
        && bag.infinity() == 0
        && infinity_mode(&slots) != 0
        && HOST.get().is_none_or(|host| {
            bag.items
                .iter()
                .flatten()
                .any(|raw| !processing::fits_native(raw, host.stacks))
        })
    {
        return;
    }
    if ctx.page == UPGRADES
        && !stack_effects::permits_upgrade_change(bag, &slots, |raw| {
            moddedmc_api::stacks::require()
                .ok()?
                .info(raw)
                .map(|info| info.max_count)
        })
    {
        return;
    }
    if !bag.valid() || bag.tier != ctx.tier || !bag.replace_page(ctx.page, &slots) {
        return;
    }
    let Some(&key) = KEY.get() else {
        return;
    };
    if ctx.page != UPGRADES
        && ctx.link.is_none()
        && let Some(host) = HOST.get()
    {
        processing::schedule_gui_void(bag, ctx.page, &before, &slots, &host.stacks);
        processing::schedule_gui_compaction(world, bag, ctx.page, &before, &slots);
    }
    let snapshot = bag.clone();
    let mut trial = snapshot.clone();
    let auto = ctx.page != UPGRADES
        && ctx.link.is_none()
        && (processing::filtered_void(&mut trial)
            | processing::automatic_compaction(world, &mut trial));
    let upgrades_changed = ctx.page == UPGRADES
        && before
            .iter()
            .zip(&slots)
            .any(|(old, new)| !same_stack(old, new));
    if let Some(bytes) = store.encode()
        && event.change.commit(key, &bytes)
    {
        if auto || upgrades_changed {
            queue(
                world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        if let Ok(mut views) = ACTIVE.lock()
            && let Some(view) = views.get_mut(&ctx.root().0)
            && view.context == ctx
        {
            view.bag = Some(snapshot);
            view.projection[..ctx.slots].clone_from_slice(&slots);
            if ctx.page == processing::PAGE {
                view.processing_slots = Some(slots);
            }
        }
    }
}
fn backpack_screen_slots(
    page: u8,
    access: &[Access],
    controls: &[Control],
    stacks: &[Stack],
    cursor_controls: u64,
) -> Vec<moddedmc_api::native_screen::Slot> {
    use moddedmc_api::native_screen::{Role, Slot};

    let control_slots = controls
        .iter()
        .fold(0u64, |mask, control| mask | (1 << control.slot));
    access
        .iter()
        .zip(stacks)
        .enumerate()
        .filter_map(|(index, (access, stack))| {
            let bit = 1 << index;
            let role = if control_slots & bit != 0 {
                if cursor_controls & bit != 0 {
                    Role::CursorControl
                } else {
                    Role::Control
                }
            } else if access.insert {
                if processing::craft_index(page).is_some()
                    && processing::GRID_SLOTS.contains(&index)
                {
                    Role::Input
                } else {
                    Role::Storage
                }
            } else if access.take {
                Role::Result
            } else if stack.is_some() {
                Role::Display
            } else {
                return None;
            };
            Some(Slot {
                index: index as u8,
                role,
                x: 8 + (index % 9) as u16 * 18,
                y: 30 + (index / 9) as u16 * 18,
            })
        })
        .collect()
}

fn open(
    world: World<'_>,
    entity: Entity<'_>,
    owner: Owner,
    request: OpenRequest,
    now: u64,
) -> bool {
    if !owner.matches(entity) {
        return false;
    }
    let (Some(host), Some(&kind), Some(player)) = (HOST.get(), KIND.get(), entity.as_player())
    else {
        return false;
    };
    let (root_id, root_tier) = match request {
        OpenRequest::Root { bag, tier } => (bag, tier),
        OpenRequest::Placed { bag, tier, .. } => (bag, tier),
        OpenRequest::From { context, .. } => context.root(),
        OpenRequest::Fresh { .. }
        | OpenRequest::Place { .. }
        | OpenRequest::Pickup { .. }
        | OpenRequest::TankCursor { .. }
        | OpenRequest::XpExchange { .. }
        | OpenRequest::ReleaseMob { .. } => {
            return false;
        }
    };
    if let OpenRequest::From { context, .. } = request
        && context.owner != owner
    {
        return false;
    }
    let placed = match request {
        OpenRequest::Placed { cell, .. } => Some(cell),
        OpenRequest::From { context, .. } => context.placed,
        _ => None,
    };
    if !placed.map_or_else(
        || has_unique_loaded_carrier(world, entity, root_id, root_tier),
        |cell| placed_transfer::authorize(world, entity, root_id, root_tier, cell),
    ) {
        player.action_bar("Backpack carrier changed, is missing, or is duplicated.");
        return false;
    }
    let Some(store_lock) = STORE_LOCK.lock().ok() else {
        player.action_bar("Backpack storage is unavailable.");
        return false;
    };
    let Some(mut store) = read(world) else {
        drop(store_lock);
        player.action_bar("Backpack storage is unavailable.");
        return false;
    };
    if let Some(cell) = placed {
        if !placed_transfer::live_session(world, &store, root_id, root_tier, cell) {
            return false;
        }
        // Reject a second viewer rather than replacing a live admission.
        let Ok(views) = ACTIVE.lock() else {
            return false;
        };
        if views.values().any(|view| {
            store.canonical(view.context.root().0) == store.canonical(root_id)
                && view.context.owner != owner
        }) {
            return false;
        }
    }
    let selected = (|| match request {
        OpenRequest::Root { bag, tier } => Ok((bag, tier, 0, None, false)),
        OpenRequest::Placed { bag, tier, .. } => Ok((bag, tier, 0, None, false)),
        OpenRequest::Fresh { .. }
        | OpenRequest::Place { .. }
        | OpenRequest::Pickup { .. }
        | OpenRequest::TankCursor { .. }
        | OpenRequest::XpExchange { .. }
        | OpenRequest::ReleaseMob { .. } => Err("Backpack carrier is not initialized."),
        OpenRequest::From {
            context,
            destination,
        } => {
            if !active(context) {
                return Err("Backpack menu is no longer active.");
            }
            if let Some(message) = store.context_lockout(context) {
                return Err(message);
            }
            if context.parent.is_some()
                && (processing::craft_index(context.page).is_some()
                    || processing::stone_index(context.page).is_some()
                    || processing::smith_index(context.page).is_some())
                && (carries_id(entity, context.bag)
                    || !no_foreign_carrier(world, Some(entity.id()), context.bag)
                    || host.transfers.snapshot(entity).is_none_or(|snapshot| {
                        stack_bag(&snapshot.cursor).is_some_and(|(id, _)| id == context.bag)
                    }))
            {
                return Err("Nested recipe backpack carrier is duplicated or unavailable.");
            }
            if placed.is_some() && !placed_destination_supported(context.page, destination) {
                return Err("This page is not available for a placed backpack.");
            }
            match destination {
                Destination::Page(page) => Ok((
                    context.bag,
                    context.link.map_or(context.tier, |link| link.carrier_tier),
                    page,
                    context.parent,
                    false,
                )),
                Destination::Link | Destination::Unlink | Destination::ClearLinker => {
                    if context.parent.is_some() || context.page != 0 {
                        return Err("Open the first backpack page to manage its link.");
                    }
                    let expected = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            views
                                .get(&root_id)
                                .filter(|v| v.context == context)
                                .and_then(|view| view.bag.as_ref())
                                .and_then(|bag| bag.items.first().cloned())
                        })
                        .ok_or("Backpack menu is no longer active.")?;
                    match destination {
                        Destination::Link => store.link_slot(root_id, owner.uuid, &expected)?,
                        Destination::Unlink => store.unlink_secondary(
                            context.link.ok_or("Backpack is not linked.")?,
                            root_id,
                        )?,
                        Destination::ClearLinker => store.clear_linker(root_id, &expected)?,
                        _ => unreachable!(),
                    }
                    // Close admission to the old projection before publishing
                    // the new canonical mapping; no physical carrier changes.
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((root_id, root_tier, 0, None, true))
                }
                Destination::Jukebox(control) => {
                    if !jukebox::transport(world, entity, context, &mut store, control, now) {
                        return Err("Jukebox playback could not be changed.");
                    }
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        false,
                    ))
                }
                Destination::RecipeChoice(index) => {
                    if !processing::is_choice_page(context.page) || context.parent.is_some() {
                        return Err("Recipe selection is no longer active.");
                    }
                    let (expected, choice) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            Some((
                                view.processing_slots.clone()?,
                                view.choices.as_ref()?.get(index)?.clone(),
                            ))
                        })
                        .ok_or("Recipe selection is no longer active.")?;
                    let bag = store
                        .bags
                        .get_mut(&context.bag)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_choice(world, bag, context.page, &expected, &choice)?;
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((context.bag, context.tier, processing::PAGE, None, true))
                }
                Destination::Process(op) => {
                    if context.page != processing::PAGE || context.parent.is_some() {
                        return Err("Open the processing page first.");
                    }
                    let expected = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            views
                                .get(&root_id)
                                .filter(|view| view.context == context)
                                .and_then(|view| view.processing_slots.clone())
                        })
                        .ok_or("Processing menu is no longer active.")?;
                    let bag = store
                        .bags
                        .get_mut(&context.bag)
                        .ok_or("Backpack is missing.")?;
                    if op == processing::Operation::Craft {
                        let index = bag
                            .upgrades
                            .iter()
                            .position(|raw| {
                                raw.as_deref()
                                    .and_then(processing::CraftGrid::decode)
                                    .is_some()
                            })
                            .ok_or("Install a crafting upgrade first.")?;
                        return Ok((
                            context.bag,
                            context.tier,
                            processing::CRAFT_FIRST_PAGE + index as u8,
                            None,
                            false,
                        ));
                    }
                    if op == processing::Operation::Stonecut {
                        let index = bag
                            .upgrades
                            .iter()
                            .position(|raw| {
                                raw.as_deref()
                                    .and_then(processing::Stonecutter::decode)
                                    .is_some()
                            })
                            .ok_or("Install a stonecutter upgrade first.")?;
                        return Ok((
                            context.bag,
                            context.tier,
                            processing::STONE_FIRST_PAGE + index as u8,
                            None,
                            false,
                        ));
                    }
                    if op == processing::Operation::Smith {
                        let index = bag
                            .upgrades
                            .iter()
                            .position(|raw| {
                                raw.as_deref()
                                    .and_then(processing::Smithing::decode)
                                    .is_some()
                            })
                            .ok_or("Install a smithing upgrade first.")?;
                        return Ok((
                            context.bag,
                            context.tier,
                            processing::SMITH_FIRST_PAGE + index as u8,
                            None,
                            false,
                        ));
                    }
                    if op == processing::Operation::Anvil {
                        let index = bag
                            .upgrades
                            .iter()
                            .position(|raw| {
                                raw.as_deref().and_then(processing::Anvil::decode).is_some()
                            })
                            .ok_or("Install an anvil upgrade first.")?;
                        return Ok((
                            context.bag,
                            context.tier,
                            processing::ANVIL_FIRST_PAGE + index as u8,
                            None,
                            false,
                        ));
                    }
                    processing::execute(world, bag, op, &expected)?;
                    // All source and destination slots are in the same record.
                    // Retire the old projection before saving and reopening.
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((context.bag, context.tier, processing::PAGE, None, true))
                }
                Destination::StoneSelect(_)
                | Destination::StoneTake(_)
                | Destination::StoneRefill => {
                    let index = processing::stone_index(context.page)
                        .ok_or("Stonecutter menu is no longer active.")?;
                    let (expected, choice) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            let expected = view.selector.as_ref()?.first()?.clone();
                            let choices = view.choices.as_ref()?;
                            let choice = match destination {
                                Destination::StoneSelect(i) => Some(choices.get(i)?.clone()),
                                Destination::StoneTake(_) => Some(
                                    processing::Stonecutter::decode(expected.as_deref()?)?
                                        .preview(choices)?
                                        .clone(),
                                ),
                                Destination::StoneRefill => None,
                                _ => unreachable!(),
                            };
                            Some((expected, choice))
                        })
                        .ok_or("Stonecutting recipe is no longer available.")?;
                    let target = match destination {
                        Destination::StoneTake(target) => target.for_recipe(&expected),
                        _ => processing::OutputTarget::Backpack,
                    };
                    let mut delivery = recipe_output::Delivery::prepare(
                        world, entity, context, &mut store, target, false,
                    )?;
                    let mut sources = processing::RefillSources::for_menu(world, &store, context);
                    let bag = store
                        .recipe_bag_mut(context)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_stone(
                        world,
                        bag,
                        &mut sources,
                        &mut delivery.output(),
                        index,
                        &expected,
                        choice.as_ref(),
                        matches!(destination, Destination::StoneTake(_)),
                        host.menus.gamemaster(&player),
                    )?;
                    sources.apply(&mut store);
                    let needs_save = delivery.commit(world, entity, &store)?;
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        needs_save,
                    ))
                }
                Destination::SmithTake(target) => {
                    let index = processing::smith_index(context.page)
                        .ok_or("Smithing menu is no longer active.")?;
                    let (expected, preview) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            Some((
                                view.selector.as_ref()?.first()?.clone(),
                                view.choices.as_ref()?.first()?.clone(),
                            ))
                        })
                        .ok_or("Smithing result is no longer available.")?;
                    let mut delivery = recipe_output::Delivery::prepare(
                        world,
                        entity,
                        context,
                        &mut store,
                        target.for_recipe(&expected),
                        false,
                    )?;
                    let bag = store
                        .recipe_bag_mut(context)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_smith(
                        world,
                        bag,
                        &mut delivery.output(),
                        index,
                        &expected,
                        &preview,
                    )?;
                    let needs_save = delivery.commit(world, entity, &store)?;
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        needs_save,
                    ))
                }
                Destination::CraftTake(_) | Destination::CraftRefill | Destination::CraftNext => {
                    let index = processing::craft_index(context.page)
                        .ok_or("Crafting menu is no longer active.")?;
                    let (expected, preview) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            let expected = view.selector.as_ref()?.first()?.clone();
                            let preview = if matches!(
                                destination,
                                Destination::CraftTake(_) | Destination::CraftNext
                            ) {
                                Some(view.choices.as_ref()?.first()?.clone())
                            } else {
                                None
                            };
                            Some((expected, preview))
                        })
                        .ok_or("Crafting result is no longer available.")?;
                    let target = match destination {
                        Destination::CraftTake(target) => target.for_recipe(&expected),
                        _ => processing::OutputTarget::Backpack,
                    };
                    let player_refill = matches!(destination, Destination::CraftTake(_))
                        && expected
                            .as_deref()
                            .and_then(processing::CraftGrid::decode)
                            .is_some_and(|grid| grid.refill);
                    let mut delivery = recipe_output::Delivery::prepare(
                        world,
                        entity,
                        context,
                        &mut store,
                        target,
                        player_refill,
                    )?;
                    let mut sources = processing::RefillSources::for_menu(world, &store, context);
                    let bag = store
                        .recipe_bag_mut(context)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_grid(
                        world,
                        bag,
                        &mut delivery.output(),
                        &mut sources,
                        index,
                        &expected,
                        preview.as_ref(),
                        matches!(destination, Destination::CraftNext),
                        host.menus.gamemaster(&player),
                    )?;
                    sources.apply(&mut store);
                    let needs_save = delivery.commit(world, entity, &store)?;
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        needs_save,
                    ))
                }
                Destination::RecipeShift => {
                    let index = processing::recipe_index(context.page)
                        .ok_or("Recipe menu is no longer active.")?;
                    let expected =
                        displayed_child(context, 0).ok_or("Recipe menu is no longer active.")?;
                    let raw = store
                        .recipe_upgrade_mut(context, index)
                        .filter(|raw| same_stack(&Some((*raw).clone()), &expected))
                        .ok_or("Recipe upgrade changed.")?;
                    *raw = processing::flip_shift_destination(raw)
                        .ok_or("Recipe settings could not be saved.")?;
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        context.parent,
                        true,
                    ))
                }
                Destination::AnvilTake(target) => {
                    let index = processing::anvil_index(context.page)
                        .filter(|_| context.parent.is_none())
                        .ok_or("Anvil menu is no longer active.")?;
                    let (expected, preview) = ACTIVE
                        .lock()
                        .ok()
                        .and_then(|views| {
                            let view =
                                views.get(&root_id).filter(|view| view.context == context)?;
                            Some((
                                view.selector.as_ref()?.first()?.clone(),
                                view.anvil_preview.clone()?,
                            ))
                        })
                        .ok_or("Anvil result is no longer available.")?;
                    let target = target.for_recipe(&expected);
                    let mut delivery = recipe_output::Delivery::prepare(
                        world, entity, context, &mut store, target, true,
                    )?;
                    let bag = store
                        .recipe_bag_mut(context)
                        .ok_or("Backpack is missing.")?;
                    processing::execute_anvil(
                        player,
                        bag,
                        &mut delivery.output(),
                        index,
                        &expected,
                        &preview,
                        host.menus.gamemaster(&player),
                    )?;
                    delivery
                        .settle(world, entity, &store, Some(preview.levels))
                        .map_err(|_| "Anvil failed: levels, carrier, or destination changed.")?;
                    ACTIVE
                        .lock()
                        .map_err(|_| "Backpack menu is unavailable.")?
                        .remove(&root_id);
                    Ok((
                        context.bag,
                        context.carrier_tier(),
                        context.page,
                        None,
                        false,
                    ))
                }
                Destination::Parent => {
                    let Some(parent) = context.parent else {
                        return Err("Nested backpack parent is no longer available.");
                    };
                    Ok((
                        parent.bag,
                        parent.tier,
                        (parent.slot / PAGE_SIZE) as u8,
                        None,
                        false,
                    ))
                }
                Destination::Child(slot) | Destination::HoveredChild(slot, _) => {
                    let expected = displayed_child(context, slot)
                        .ok_or("Nested backpack selector is no longer active.")?;
                    if let Destination::HoveredChild(_, fingerprint) = destination
                        && stack_fingerprint(&expected) != fingerprint
                    {
                        return Err("Hovered backpack changed. Try again.");
                    }
                    let (id, tier, parent, initialized) =
                        store.select_child(context, slot, &expected)?;
                    if carries_id(entity, id)
                        || !no_foreign_carrier(world, Some(entity.id()), id)
                        || host.transfers.snapshot(entity).is_none_or(|snapshot| {
                            stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
                        })
                    {
                        return Err("Nested backpack carrier is duplicated or unavailable.");
                    }
                    Ok((id, tier, 0, Some(parent), initialized))
                }
            }
        }
    })();
    let (bag_id, tier, page, parent, initialized) = match selected {
        Ok(selected) => selected,
        Err(message) => {
            drop(store_lock);
            player.action_bar(message);
            return false;
        }
    };
    if placed.is_none()
        && let Some(message) = store.lockout(bag_id, tier, parent)
    {
        drop(store_lock);
        player.action_bar(message);
        return false;
    }
    let selector = (SELECTOR..SELECTOR + UPGRADES).contains(&page);
    let catcher_page = mob_catcher::menu_page(page);
    let choice_page = processing::is_choice_page(page);
    let anvil_slot = processing::anvil_index(page);
    let craft_slot = processing::craft_index(page);
    let stone_slot = processing::stone_index(page);
    let smith_slot = processing::smith_index(page);
    let cooking_kind = processing::cooking_page_kind(page);
    let smelting_page = cooking_kind.is_some();
    let jukebox_index = jukebox_slot(page);
    let tank_slot = tank::index(page);
    let battery_slot = battery::index(page);
    let xp_slot = xp::index(page);
    let pump_slot = pump::index(page);
    let filter_slot = filter_page_slot(page);
    let storage_page = if selector {
        page - SELECTOR
    } else if page == processing::PAGE || choice_page || catcher_page.is_some() {
        0
    } else if filter_slot.is_some() {
        UPGRADES
    } else if (MEMORY_PAGE..MEMORY_PAGE + UPGRADES).contains(&page) {
        page - MEMORY_PAGE
    } else if (NOSORT_PAGE..NOSORT_PAGE + UPGRADES).contains(&page) {
        page - NOSORT_PAGE
    } else if (DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&page) {
        page - DISPLAY_PAGE
    } else {
        page
    };
    if page > UPGRADES
        && !selector
        && page != processing::PAGE
        && !choice_page
        && catcher_page.is_none()
        && anvil_slot.is_none()
        && craft_slot.is_none()
        && stone_slot.is_none()
        && smith_slot.is_none()
        && !smelting_page
        && filter_slot.is_none()
        && jukebox_index.is_none()
        && tank_slot.is_none()
        && battery_slot.is_none()
        && xp_slot.is_none()
        && pump_slot.is_none()
        && !(MEMORY_PAGE..NOSORT_PAGE + UPGRADES).contains(&page)
        && !(DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&page)
    {
        return false;
    }
    let link = store.group_view(bag_id, tier);
    if let Some(link) = link {
        let Ok(views) = ACTIVE.lock() else {
            return false;
        };
        if views.values().any(|view| {
            view.context.root().0 != root_id
                && store.canonical(view.context.root().0) == link.canonical
                && store.valid_context(view.context)
                && (linked_live_page(page) || linked_live_page(view.context.page))
        }) {
            return false;
        }
    }
    if link.is_some() && parent.is_some() {
        return false;
    }
    let canonical = store.canonical(bag_id);
    let Some(bag) = store.bags.get_mut(&canonical) else {
        return false;
    };
    if catcher_page.is_some() && (canonical != bag_id || !mob_catcher::installed(&bag.upgrades)) {
        return false;
    }
    let tier = if canonical != bag_id { bag.tier } else { tier };
    let previous_layout = (bag.tier, bag.items.len(), bag.upgrades.len());
    if (page == processing::PAGE || choice_page)
        && (parent.is_some() || link.is_some() || !processing::enabled(bag))
    {
        drop(store_lock);
        player.action_bar("Install a supported processing upgrade first.");
        return false;
    }
    if anvil_slot.is_some() && parent.is_some() {
        return false;
    }
    if smelting_page && (parent.is_some() || processing::Smelting::on_page(bag, page).is_none()) {
        return false;
    }
    if selector && (parent.is_some() || !bag.has_inception()) {
        drop(store_lock);
        player.action_bar("Nested backpack selector requires a parent with Inception.");
        return false;
    }
    if (xp_slot.is_some() || pump_slot.is_some()) && parent.is_some() {
        return false;
    }
    if !bag.grow(tier)
        || (jukebox_index.is_none()
            && tank_slot.is_none()
            && battery_slot.is_none()
            && xp_slot.is_none()
            && pump_slot.is_none()
            && anvil_slot.is_none()
            && craft_slot.is_none()
            && stone_slot.is_none()
            && smith_slot.is_none()
            && !smelting_page
            && bag.count(storage_page) == 0)
    {
        drop(store_lock);
        player.action_bar("Backpack storage page is no longer available. Reopen the backpack.");
        return false;
    }
    let grew = previous_layout != (bag.tier, bag.items.len(), bag.upgrades.len());
    let compacted = link.is_none()
        && (page < UPGRADES || page == processing::PAGE)
        && (processing::filtered_void(bag) | processing::automatic_compaction(world, bag));
    let bag = bag.clone();
    let logged = matches!(
        request,
        OpenRequest::Root { .. } | OpenRequest::Placed { .. }
    ) && recovery::remember(&mut store, entity, root_id, root_tier, player.name());
    if (grew || initialized || compacted || logged) && !write(world, &store) {
        drop(store_lock);
        player.action_bar("Backpack storage could not be saved.");
        return false;
    }
    let jukebox_state = jukebox_index
        .and_then(|index| jukebox::Jukebox::load(bag.upgrades.get(index)?.as_deref()?));
    let anvil_state = anvil_slot
        .and_then(|index| processing::Anvil::decode(bag.upgrades.get(index)?.as_deref()?));
    let anvil_preview = anvil_state.as_ref().and_then(|state| state.preview(player));
    let craft_state = craft_slot
        .and_then(|index| processing::CraftGrid::decode(bag.upgrades.get(index)?.as_deref()?));
    let craft_choices = craft_state.as_ref().and_then(|state| state.previews(world));
    let craft_preview = craft_state.as_ref().and_then(|state| {
        let choices = craft_choices.as_ref()?;
        choices.get(state.selected_index(choices)).cloned()
    });
    let smith_state = smith_slot
        .and_then(|index| processing::Smithing::decode(bag.upgrades.get(index)?.as_deref()?));
    let smith_preview = smith_state.as_ref().and_then(|state| state.preview(world));
    let stone_state = stone_slot
        .and_then(|index| processing::Stonecutter::decode(bag.upgrades.get(index)?.as_deref()?));
    let stone_choices = stone_state.as_ref().map(|state| state.choices(world));
    let stone_preview = stone_state
        .as_ref()
        .and_then(|state| state.preview(stone_choices.as_deref()?));
    let smelting_state = smelting_page
        .then(|| processing::Smelting::on_page(&bag, page))
        .flatten();
    let tank_state =
        tank_slot.and_then(|index| tank::Tank::decode(bag.upgrades.get(index)?.as_deref()?));
    let battery_state = battery_slot
        .and_then(|index| battery::Battery::decode(bag.upgrades.get(index)?.as_deref()?));
    let xp_state = xp_slot.and_then(|index| xp::Pump::decode(bag.upgrades.get(index)?.as_deref()?));
    let pump_state = pump_slot.and_then(|index| {
        let raw = bag.upgrades.get(index)?.as_deref()?;
        Some((pump::Pump::decode(raw)?, pump::Pump::advanced(raw)))
    });
    if xp_slot.is_some() && xp_state.is_none() {
        return false;
    }
    if pump_slot.is_some() && pump_state.is_none() {
        return false;
    }
    let contents = if xp_slot.is_some() || pump_slot.is_some() || catcher_page.is_some() {
        &[][..]
    } else if let Some((_, state)) = &smelting_state {
        state.slots.as_slice()
    } else if smith_slot.is_some() {
        let Some(state) = &smith_state else {
            return false;
        };
        state.slots.as_slice()
    } else if stone_slot.is_some() {
        let Some(state) = &stone_state else {
            return false;
        };
        std::slice::from_ref(&state.input)
    } else if craft_slot.is_some() {
        let Some(state) = &craft_state else {
            return false;
        };
        state.slots.as_slice()
    } else if anvil_slot.is_some() {
        let Some(state) = &anvil_state else {
            return false;
        };
        state.slots.as_slice()
    } else if battery_slot.is_some() {
        let Some(state) = &battery_state else {
            return false;
        };
        state.slots.as_slice()
    } else if tank_slot.is_some() {
        let Some(state) = &tank_state else {
            return false;
        };
        state.slots.as_slice()
    } else if jukebox_index.is_some() {
        let Some(state) = &jukebox_state else {
            return false;
        };
        state.discs.as_slice()
    } else {
        let Some(contents) = bag.page(storage_page) else {
            return false;
        };
        contents
    };
    let filter = if let Some(slot) = filter_slot {
        let Some(raw) = bag.upgrades.get(slot).and_then(|s| s.as_deref()) else {
            return false;
        };
        let Some(settings) = filters::Filter::read(raw) else {
            return false;
        };
        let Some(kind) = filters::kind(raw) else {
            return false;
        };
        if void_fluid_slot(page).is_some() && kind.0 != filters::Kind::Void {
            return false;
        }
        if alchemy::page_start(page) > 0
            && (kind.0 != filters::Kind::Alchemy
                || alchemy::page_start(page) >= settings.templates.len())
        {
            return false;
        }
        Some((raw, settings, kind))
    } else {
        None
    };
    let choices = if choice_page {
        Some(processing::choices(world, &bag, page).unwrap_or_default())
    } else {
        None
    };
    let ctx = Context {
        bag: bag_id,
        owner,
        tier,
        page,
        menu: NEXT_MENU.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        slots: contents.len(),
        inception: bag.has_inception(),
        infinity: bag.infinity(),
        admin: host.menus.gamemaster(&player),
        parent,
        link,
        placed,
    };
    let Ok(mut context) = serde_json::to_value(ctx) else {
        return false;
    };
    context["base_slot_limit"] = serde_json::json!(stack_effects::base_limit(&bag.upgrades));
    let Ok(context) = serde_json::to_vec(&context) else {
        return false;
    };
    let mut access = vec![
        Access {
            take: false,
            insert: false
        };
        SLOTS
    ];
    let mut stacks = vec![None; SLOTS];
    let mut controls = Vec::new();
    if let Some(choices) = &choices {
        for (slot, choice) in choices.iter().enumerate() {
            stacks[slot] = Some(choice.result.clone());
            controls.push(Control {
                slot: slot as u8,
                tag: processing::CHOICE_TAG + slot as u64,
            });
        }
    } else if let Some((_, settings, (kind, advanced, _))) = &filter {
        for (index, template) in settings.templates.iter().enumerate() {
            if *kind == filters::Kind::Alchemy {
                let start = alchemy::page_start(page);
                if !(start..start + alchemy::PAGE_SLOTS).contains(&index) {
                    continue;
                }
            }
            let slot = filters::menu_slot(*kind, *advanced, settings.templates.len(), index, false);
            stacks[slot] = if void_fluid_slot(page).is_some() {
                settings.void_fluids[index].as_ref().and_then(|fluid| {
                    let label = if fluid.components.is_empty() {
                        fluid.id.clone()
                    } else {
                        format!("{} (component-specific)", fluid.id)
                    };
                    linked::control_icon("minecraft:water_bucket", &label)
                })
            } else {
                template.clone()
            }
            .or_else(|| marker("minecraft:gray_stained_glass_pane"));
            if *kind != filters::Kind::Deposit || !settings.storage {
                controls.push(Control {
                    slot: slot as u8,
                    tag: GHOST + index as u64,
                });
            }
        }
    } else if let Some((memory, storage_page)) = ctx.settings_page() {
        for (slot, raw) in contents.iter().enumerate() {
            let index = usize::from(storage_page) * PAGE_SIZE + slot;
            if ctx.display_page() {
                let selected = bag.settings.display.slot == Some(index);
                stacks[slot] = if selected {
                    linked::control_icon(
                        raw.as_ref()
                            .and_then(|r| item_id(r))
                            .as_deref()
                            .unwrap_or("minecraft:lime_stained_glass_pane"),
                        "Displayed slot",
                    )
                } else {
                    raw.clone()
                        .or_else(|| marker("minecraft:gray_stained_glass_pane"))
                };
                controls.push(Control {
                    slot: slot as u8,
                    tag: DISPLAY_SLOT + slot as u64,
                });
                continue;
            }
            stacks[slot] = if memory {
                bag.settings
                    .memory
                    .get(&index)
                    .cloned()
                    .or_else(|| raw.clone())
            } else {
                raw.clone()
            };
            if stacks[slot].is_none() {
                stacks[slot] = marker(if !memory && bag.settings.no_sort.contains(&index) {
                    "minecraft:red_stained_glass_pane"
                } else {
                    "minecraft:gray_stained_glass_pane"
                });
            }
            controls.push(Control {
                slot: slot as u8,
                tag: (if memory { MEMORY_TOGGLE } else { NOSORT_TOGGLE }) + slot as u64,
            });
        }
    } else if craft_slot.is_some() {
        for (i, slot) in processing::GRID_SLOTS.into_iter().enumerate() {
            access[slot] = Access {
                take: true,
                insert: true,
            };
            stacks[slot] = contents[i].clone();
        }
    } else if jukebox_index.is_some() {
        for (i, slot) in jukebox::menu_slots(ctx.slots).enumerate() {
            access[slot] = Access {
                take: true,
                insert: true,
            };
            stacks[slot] = contents[i].clone();
        }
    } else if selector {
        for (slot, raw) in contents.iter().enumerate() {
            if let Some(id) = raw.as_deref().and_then(item_id)
                && crate::tier(&id).is_some()
            {
                stacks[slot] = marker(&id);
                controls.push(Control {
                    slot: slot as u8,
                    tag: OPEN_CHILD + slot as u64,
                });
            }
        }
    } else {
        access[..ctx.slots].fill(Access {
            take: true,
            insert: true,
        });
        stacks[..ctx.slots].clone_from_slice(contents);
    }
    if smelting_page {
        access[2].insert = false;
    }
    let mut control = |slot: u8, target: u64, icon: &str| {
        controls.push(Control { slot, tag: target });
        stacks[usize::from(slot)] = match target {
            linked::LINK => linked::control_icon(icon, "Bind or link using slot 1"),
            linked::CLEAR => linked::control_icon(icon, "Clear linker in slot 1"),
            linked::UNLINK => linked::control_icon(icon, "Detach this secondary backpack"),
            VOID_FLUID_TOGGLE => linked::control_icon(
                icon,
                if void_fluid_slot(page).is_some() {
                    "Item filters"
                } else {
                    "Fluid filters"
                },
            ),
            DISPLAY_ROTATE_LEFT => linked::control_icon(icon, "Rotate display counterclockwise"),
            DISPLAY_ROTATE_RIGHT => linked::control_icon(icon, "Rotate display clockwise"),
            DISPLAY_DEPTH_DOWN => linked::control_icon(icon, "Decrease display depth"),
            DISPLAY_DEPTH_UP => linked::control_icon(icon, "Increase display depth"),
            DISPLAY_DEPTH_RESET => linked::control_icon(icon, "Reset display depth"),
            DISPLAY_COLOR => linked::control_icon(icon, "Cycle display selection color"),
            tag if (u64::from(DISPLAY_PAGE)..u64::from(DISPLAY_PAGE + UPGRADES)).contains(&tag) => {
                linked::control_icon(icon, "Item display settings")
            }
            SORT_MODE => linked::control_icon(
                icon,
                &format!(
                    "Sort by {} - click to change",
                    bag.settings.sort_mode.label()
                ),
            ),
            SORT_COUNT => {
                linked::control_icon(icon, &format!("Sort by {}", bag.settings.sort_mode.label()))
            }
            _ => marker(icon),
        };
    };
    if let Some(catcher_page) = catcher_page {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
        if catcher_page > 0 {
            control(48, u64::from(page - 1), "minecraft:arrow");
        }
        if !mob_catcher::menu_mobs(&bag, catcher_page + 1).is_empty() {
            control(50, u64::from(page + 1), "minecraft:arrow");
        }
    } else if choice_page {
        control(45, u64::from(processing::PAGE), "minecraft:arrow");
    } else if anvil_slot.is_some()
        || craft_slot.is_some()
        || stone_slot.is_some()
        || smith_slot.is_some()
        || smelting_page
    {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
    } else if let Some((_, _, (filters::Kind::Alchemy, _, _))) = &filter {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
    } else if let Some((_, settings, (kind, advanced, _))) = &filter {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
        control(
            46,
            FILTER_ENABLED,
            if settings.enabled {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            },
        );
        if *kind != filters::Kind::Refill {
            control(
                47,
                FILTER_MODE,
                if settings.storage {
                    "minecraft:chest"
                } else if settings.allow {
                    "minecraft:green_wool"
                } else {
                    "minecraft:red_wool"
                },
            );
        }
        if *kind == filters::Kind::Io {
            control(
                48,
                FILTER_DIRECTION,
                match settings.direction {
                    filters::Direction::Both => "minecraft:hopper",
                    filters::Direction::Input => "minecraft:dropper",
                    filters::Direction::Output => "minecraft:dispenser",
                },
            );
        }
        if *kind == filters::Kind::Compacting {
            control(
                48,
                COMPACT_NON_REVERSIBLE,
                if settings.compact_non_reversible {
                    "minecraft:bricks"
                } else {
                    "minecraft:iron_block"
                },
            );
            control(
                52,
                COMPACT_IN_GUI,
                if settings.compact_in_gui {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                },
            );
        }
        if *kind == filters::Kind::Void {
            control(53, VOID_FLUID_TOGGLE, "minecraft:water_bucket");
            control(
                48,
                VOID_MODE,
                match settings.void_mode {
                    filters::VoidMode::Always => "minecraft:lava_bucket",
                    filters::VoidMode::SlotOverflow => "minecraft:hopper",
                    filters::VoidMode::StorageOverflow => "minecraft:chest",
                },
            );
            control(
                52,
                VOID_IN_GUI,
                if settings.void_in_gui {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                },
            );
        }
        if *kind == filters::Kind::Feeding && *advanced {
            control(
                48,
                FEEDING_HUNGER,
                match settings.feeding.level {
                    player_upgrades::HungerLevel::Any => "minecraft:apple",
                    player_upgrades::HungerLevel::Half => "minecraft:bread",
                    player_upgrades::HungerLevel::Full => "minecraft:cooked_beef",
                },
            );
            control(
                52,
                FEEDING_HURT,
                if settings.feeding.immediate_when_hurt {
                    "minecraft:golden_apple"
                } else {
                    "minecraft:gray_dye"
                },
            );
        }
        if *advanced && *kind != filters::Kind::Refill {
            control(
                49,
                FILTER_PRIMARY,
                match settings.primary {
                    filters::Primary::Item => "minecraft:iron_ingot",
                    filters::Primary::Mod => "minecraft:compass",
                    filters::Primary::Tags => "minecraft:name_tag",
                },
            );
            control(
                50,
                FILTER_DAMAGE,
                if settings.durability {
                    "minecraft:iron_pickaxe"
                } else {
                    "minecraft:stick"
                },
            );
            control(
                51,
                FILTER_COMPONENTS,
                if settings.components {
                    "minecraft:enchanted_book"
                } else {
                    "minecraft:book"
                },
            );
            if settings.primary == filters::Primary::Tags {
                control(32, FILTER_TAG_ADD, "minecraft:name_tag");
                control(33, FILTER_TAG_REMOVE, "minecraft:shears");
                control(
                    34,
                    FILTER_ANY_TAG,
                    if settings.any_tag {
                        "minecraft:lever"
                    } else {
                        "minecraft:repeater"
                    },
                );
            }
        }
        if *advanced && *kind == filters::Kind::Refill {
            control(
                52,
                FILTER_BLOCK_PICK,
                if settings.block_pick {
                    "minecraft:grass_block"
                } else {
                    "minecraft:dirt"
                },
            );
            for (slot, template) in settings.templates.iter().enumerate() {
                if template.is_some() {
                    control(
                        filters::menu_slot(*kind, *advanced, settings.templates.len(), slot, true)
                            as u8,
                        FILTER_TARGET + slot as u64,
                        "minecraft:target",
                    );
                }
            }
        }
    } else if let Some((memory, storage_page)) = ctx.settings_page() {
        control(45, u64::from(storage_page), "minecraft:arrow");
        if !ctx.display_page() {
            control(
                52,
                u64::from(DISPLAY_PAGE + storage_page),
                "minecraft:item_frame",
            );
        }
        if ctx.display_page() {
            control(46, DISPLAY_ROTATE_LEFT, "minecraft:arrow");
            control(47, DISPLAY_ROTATE_RIGHT, "minecraft:arrow");
            control(48, DISPLAY_DEPTH_DOWN, "minecraft:stone_button");
            control(49, DISPLAY_DEPTH_UP, "minecraft:stone_button");
            control(50, DISPLAY_DEPTH_RESET, "minecraft:barrier");
            control(51, DISPLAY_COLOR, "minecraft:red_dye");
        } else if memory {
            control(
                49,
                MEMORY_COMPONENTS,
                if bag.settings.ignore_components {
                    "minecraft:book"
                } else {
                    "minecraft:enchanted_book"
                },
            );
        } else {
            control(49, SORT_MODE, "minecraft:comparator");
        }
    } else if selector {
        control(45, u64::from(storage_page), "minecraft:arrow");
    } else if tank_slot.is_some()
        || battery_slot.is_some()
        || xp_slot.is_some()
        || pump_slot.is_some()
    {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
        if tank_slot.is_some() {
            control(13, tank::EXCHANGE, "minecraft:glass_bottle");
        }
    } else if page == processing::PAGE || page == UPGRADES {
        control(45, 0, "minecraft:arrow");
        if page == UPGRADES {
            for (slot, raw) in bag.upgrades.iter().enumerate() {
                if link.is_none()
                    && parent.is_none()
                    && inception::inventories_enabled()
                    && raw.as_deref().is_some_and(is_inception)
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        inception::ORDER,
                        if inception::children_first(&bag) {
                            "minecraft:bundle"
                        } else {
                            "minecraft:chest"
                        },
                    );
                } else if canonical == bag_id && mob_catcher::installed(std::slice::from_ref(raw)) {
                    control(
                        MAX_UPGRADES + slot as u8,
                        u64::from(mob_catcher::MENU),
                        "minecraft:name_tag",
                    );
                } else if raw.as_deref().and_then(tank::Tank::decode).is_some() {
                    control(
                        MAX_UPGRADES + slot as u8,
                        TANK_OPEN + slot as u64,
                        "minecraft:bucket",
                    );
                } else if raw.as_deref().and_then(battery::Battery::decode).is_some() {
                    control(
                        MAX_UPGRADES + slot as u8,
                        BATTERY_OPEN + slot as u64,
                        "minecraft:redstone",
                    );
                } else if parent.is_none() && raw.as_deref().and_then(xp::Pump::decode).is_some() {
                    control(
                        MAX_UPGRADES + slot as u8,
                        XP_OPEN + slot as u64,
                        "minecraft:experience_bottle",
                    );
                } else if parent.is_none() && raw.as_deref().and_then(pump::Pump::decode).is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        pump::OPEN + slot as u64,
                        "minecraft:bucket",
                    );
                } else if parent.is_none()
                    && raw.as_deref().and_then(processing::Anvil::decode).is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        processing::ANVIL_OPEN + slot as u64,
                        "minecraft:anvil",
                    );
                } else if raw
                    .as_deref()
                    .and_then(processing::CraftGrid::decode)
                    .is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        processing::CRAFT_OPEN + slot as u64,
                        "minecraft:crafting_table",
                    );
                } else if raw
                    .as_deref()
                    .and_then(processing::Stonecutter::decode)
                    .is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        processing::STONE_OPEN + slot as u64,
                        "minecraft:stonecutter",
                    );
                } else if raw
                    .as_deref()
                    .and_then(processing::Smithing::decode)
                    .is_some()
                {
                    control(
                        MAX_UPGRADES + slot as u8,
                        processing::SMITH_OPEN + slot as u64,
                        "minecraft:smithing_table",
                    );
                } else if parent.is_none()
                    && let Some(kind) = raw.as_deref().and_then(processing::slot_cooking_kind)
                    && raw
                        .as_deref()
                        .and_then(processing::Smelting::decode)
                        .is_some()
                {
                    let (page, _, icon) = processing::cooking_tab(kind);
                    control(MAX_UPGRADES + slot as u8, u64::from(page), icon);
                } else if raw.as_deref().and_then(jukebox::capacity).is_some() {
                    control(
                        MAX_UPGRADES + slot as u8,
                        u64::from(JUKEBOX_PAGE) + slot as u64,
                        "minecraft:jukebox",
                    );
                }
            }
        }
        for (slot, raw) in contents.iter().enumerate() {
            if raw.as_deref().and_then(filters::kind).is_some() {
                control(
                    (usize::from(MAX_UPGRADES) * 2 + slot) as u8,
                    u64::from(FILTER_PAGE) + slot as u64,
                    "minecraft:comparator",
                );
            }
        }
    } else if jukebox_index.is_some() {
        control(45, u64::from(UPGRADES), "minecraft:arrow");
        control(49, JUKEBOX_PLAY, "minecraft:music_disc_cat");
        control(51, JUKEBOX_STOP, "minecraft:barrier");
        if let Some(state) = &jukebox_state
            && jukebox_index
                .and_then(|index| bag.upgrades.get(index)?.as_deref())
                .is_some_and(jukebox::advanced)
        {
            control(48, JUKEBOX_PREVIOUS, "minecraft:spectral_arrow");
            control(50, JUKEBOX_NEXT, "minecraft:arrow");
            control(
                52,
                JUKEBOX_SHUFFLE,
                if state.shuffle {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                },
            );
            control(
                53,
                JUKEBOX_REPEAT,
                match state.repeat {
                    jukebox::RepeatMode::Off => "minecraft:gray_dye",
                    jukebox::RepeatMode::All => "minecraft:lime_dye",
                    jukebox::RepeatMode::One => "minecraft:yellow_dye",
                },
            );
        }
    } else {
        if page > 0 {
            control(45, u64::from(page - 1), "minecraft:arrow");
        }
        if bag.count(page + 1) > 0 && page + 1 < UPGRADES {
            control(53, u64::from(page + 1), "minecraft:arrow");
        }
        if !bag.upgrades.is_empty() {
            control(49, u64::from(UPGRADES), "minecraft:smithing_table");
        }
        control(50, u64::from(MEMORY_PAGE + page), "minecraft:book");
        control(51, u64::from(NOSORT_PAGE + page), "minecraft:barrier");
        if ctx.infinity == 0 {
            control(52, SORT_COUNT, "minecraft:comparator");
        }
        if page == 0 && parent.is_none() && link.is_none() && processing::enabled(&bag) {
            control(48, u64::from(processing::PAGE), "minecraft:crafting_table");
        }
        if ctx.inception && parent.is_none() {
            control(47, u64::from(SELECTOR + page), "minecraft:bundle");
        }
    }
    if parent.is_some()
        && catcher_page.is_none()
        && filter.is_none()
        && ctx.settings_page().is_none()
        && tank_slot.is_none()
        && battery_slot.is_none()
        && xp_slot.is_none()
        && pump_slot.is_none()
        && craft_slot.is_none()
        && stone_slot.is_none()
    {
        control(47, RETURN_PARENT, "minecraft:arrow");
    }
    if parent.is_none() && page == 0 {
        control(45, linked::LINK, linked::LINKER);
        control(46, linked::CLEAR, "minecraft:grindstone");
        if link.is_some_and(|view| view.canonical != bag_id) {
            control(48, linked::UNLINK, "minecraft:shears");
        }
    }
    if let Some((_, settings, (filters::Kind::Magnet, advanced, _))) = &filter {
        for (slot, tag, item, label) in [
            (
                48,
                MAGNET_ITEMS,
                if settings.magnet.items {
                    "minecraft:hopper"
                } else {
                    "minecraft:gray_dye"
                },
                format!(
                    "Collect items: {} (magnet range: {} blocks)",
                    settings.magnet.items,
                    magnet::range(*advanced)
                ),
            ),
            (
                52,
                MAGNET_XP,
                if settings.magnet.xp {
                    "minecraft:experience_bottle"
                } else {
                    "minecraft:gray_dye"
                },
                format!(
                    "Collect XP: {} (magnet range: {} blocks)",
                    settings.magnet.xp,
                    magnet::range(*advanced)
                ),
            ),
        ] {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, &label);
        }
    }
    if let Some((_, settings, (filters::Kind::ToolSwapper, _, _))) = &filter {
        let (mode_icon, mode_label) = match settings.tool_swapper.mode {
            tool_swapper::Mode::Any => ("minecraft:iron_pickaxe", "Swap tools automatically"),
            tool_swapper::Mode::OnlyTools => ("minecraft:iron_sword", "Only swap from swords"),
            tool_swapper::Mode::NoSwap => ("minecraft:gray_dye", "Do not swap tools"),
        };
        for (slot, tag, item, label) in [
            (
                48,
                TOOL_SWAP_WEAPON,
                if settings.tool_swapper.swap_weapon {
                    "minecraft:iron_sword"
                } else {
                    "minecraft:gray_dye"
                },
                if settings.tool_swapper.swap_weapon {
                    "Swap weapon on attack"
                } else {
                    "Do not swap weapon on attack"
                },
            ),
            (52, TOOL_SWAP_MODE, mode_icon, mode_label),
        ] {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, label);
        }
    }
    if let Some((_, settings, (filters::Kind::Alchemy, advanced, _))) = &filter {
        for (slot, tag, item, label) in alchemy::controls(
            settings,
            ctx.placed.is_some(),
            *advanced,
            alchemy::page_start(page),
        ) {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, &label);
        }
    }
    if page == processing::PAGE {
        for (slot, tag, item, label) in processing::controls(&bag) {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, label);
        }
    }
    if let Some(pump) = xp_state {
        for (slot, tag, item, label) in xp::controls(pump) {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, &label);
        }
    }
    if let Some((pump, advanced)) = &pump_state {
        for (slot, tag, item, label) in pump.controls(*advanced) {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = processing::icon(item, &label);
        }
    }
    if let Some(choices) = &stone_choices {
        if let Some(state) = &stone_state {
            stacks[1] = processing::icon(
                if state.refill {
                    "minecraft:lime_dye"
                } else {
                    "minecraft:gray_dye"
                },
                if state.refill {
                    "Refill input: on"
                } else {
                    "Refill input: off"
                },
            );
            controls.push(Control {
                slot: 1,
                tag: processing::STONE_REFILL,
            });
        }
        for (index, (slot, choice)) in (3..45).chain(46..49).zip(choices).enumerate() {
            stacks[slot] = Some(choice.result.clone());
            controls.push(Control {
                slot: slot as u8,
                tag: processing::STONE_SELECT + index as u64,
            });
        }
        if let Some(preview) = stone_preview {
            stacks[2] = Some(preview.result.clone());
            controls.push(Control {
                slot: 2,
                tag: processing::STONE_TAKE,
            });
        }
    }
    if let Some(state) = &craft_state {
        stacks[14] = processing::icon(
            if state.refill {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            },
            if state.refill {
                "Refill grid: on"
            } else {
                "Refill grid: off"
            },
        );
        controls.push(Control {
            slot: 14,
            tag: processing::CRAFT_REFILL,
        });
    }
    if let Some(preview) = &craft_preview {
        stacks[13] = Some(preview.result.clone());
        controls.push(Control {
            slot: 13,
            tag: processing::CRAFT_TAKE,
        });
        if craft_choices
            .as_ref()
            .is_some_and(|choices| choices.len() > 1)
        {
            stacks[15] = processing::icon("minecraft:arrow", "Next crafting result");
            controls.push(Control {
                slot: 15,
                tag: processing::CRAFT_NEXT,
            });
        }
    }
    if smith_slot.is_some() {
        for (slot, label) in [(9, "Template"), (10, "Base"), (11, "Addition")] {
            stacks[slot] = processing::icon("minecraft:paper", label);
        }
        if let Some(preview) = &smith_preview {
            stacks[4] = Some(preview.result.clone());
            controls.push(Control {
                slot: 4,
                tag: processing::SMITH_TAKE,
            });
        }
    }
    if let Some(state) = &anvil_state {
        if let Some(preview) = &anvil_preview {
            stacks[2] = Some(preview.result.clone());
            controls.push(Control {
                slot: 2,
                tag: processing::ANVIL_TAKE,
            });
        }
        stacks[4] = processing::icon(
            "minecraft:name_tag",
            &format!(
                "Name: {} | Hold bag: /backpackanvil name {} \"new name\"",
                state.name.as_deref().unwrap_or("(unchanged)"),
                anvil_slot.unwrap_or_default() + 1
            ),
        );
        stacks[6] = processing::icon(
            "minecraft:experience_bottle",
            &anvil_preview.as_ref().map_or_else(
                || "No valid result".into(),
                |preview| format!("Cost: {} levels", preview.levels),
            ),
        );
    }
    if let Some(raw) =
        processing::recipe_index(page).and_then(|slot| bag.upgrades.get(slot)?.as_deref())
    {
        let slot = if stone_slot.is_some() { 49 } else { 8 };
        stacks[usize::from(slot)] = processing::icon(
            "minecraft:chest",
            if processing::shift_into_storage(raw) {
                "Shift-click result to backpack"
            } else {
                "Shift-click result to player"
            },
        );
        controls.push(Control {
            slot,
            tag: processing::RECIPE_SHIFT,
        });
    }
    let prefix = if parent.is_some() {
        "Nested "
    } else if let Some(view) = link {
        if view.canonical == bag_id {
            "Primary linked "
        } else {
            "Secondary linked "
        }
    } else {
        ""
    };
    if let Some(auto) = smelting_state
        .as_ref()
        .and_then(|(_, s)| s.automatic.as_ref())
        && let Some(kind) = cooking_kind
    {
        let (input_slots, fuel_slots) = processing::cooking_filter_layout(kind, auto);
        for (slots, filter, base, empty_icon) in [
            (
                input_slots,
                &auto.input,
                processing::COOK_INPUT_GHOST,
                "minecraft:gray_stained_glass_pane",
            ),
            (
                fuel_slots,
                &auto.fuel,
                processing::COOK_FUEL_GHOST,
                "minecraft:orange_stained_glass_pane",
            ),
        ] {
            for (i, (slot, template)) in slots.into_iter().zip(&filter.templates).enumerate() {
                controls.push(Control {
                    slot,
                    tag: base + i as u64,
                });
                stacks[usize::from(slot)] = template.clone().or_else(|| marker(empty_icon));
            }
        }
        for (slot, tag, icon, name) in [
            (
                46,
                527,
                "minecraft:comparator",
                format!(
                    "Input: {}",
                    if auto.input.allow { "Allow" } else { "Block" }
                ),
            ),
            (
                47,
                528,
                "minecraft:compass",
                format!("Input match: {:?}", auto.input.primary),
            ),
            (
                48,
                529,
                "minecraft:iron_pickaxe",
                format!("Match durability: {}", auto.input.durability),
            ),
            (
                49,
                530,
                "minecraft:enchanted_book",
                format!("Match components: {}", auto.input.components),
            ),
            (50, 531, "minecraft:name_tag", "Add held item's tag".into()),
            (51, 532, "minecraft:paper", "Remove last tag".into()),
            (
                52,
                533,
                "minecraft:book",
                format!(
                    "Match {} tags",
                    if auto.input.any_tag { "any" } else { "all" }
                ),
            ),
            (
                53,
                536,
                "minecraft:comparator",
                format!("Fuel: {}", if auto.fuel.allow { "Allow" } else { "Block" }),
            ),
        ] {
            controls.push(Control { slot, tag });
            stacks[usize::from(slot)] = linked::control_icon(icon, &name);
        }
    }
    if let Some(page) = catcher_page {
        for (slot, mob) in mob_catcher::menu_mobs(&bag, page).iter().enumerate() {
            stacks[slot] = mob.menu_icon();
            controls.push(Control {
                slot: slot as u8,
                tag: mob_catcher::RELEASE + slot as u64,
            });
        }
    }
    let title = if catcher_page.is_some() {
        "Captured mobs".to_owned()
    } else if let Some((_, settings, (filters::Kind::Alchemy, advanced, _))) = &filter {
        format!(
            "{}Alchemy - potion filters ({}/{})",
            if *advanced { "Advanced " } else { "" },
            alchemy::page_start(page) / alchemy::PAGE_SLOTS + 1,
            settings.templates.len().div_ceil(alchemy::PAGE_SLOTS)
        )
    } else if void_fluid_slot(page).is_some() {
        format!(
            "Void fluid filters: {}",
            if filter.as_ref().is_some_and(|(_, f, _)| f.allow) {
                "Allow"
            } else {
                "Block"
            }
        )
    } else if let Some((raw, settings, _)) = &filter {
        format!(
            "{}: {} / {:?}",
            item_id(raw)
                .unwrap_or_default()
                .trim_start_matches(NS)
                .replace('_', " "),
            if settings.storage {
                "Storage"
            } else if settings.allow {
                "Allow"
            } else {
                "Block"
            },
            settings.primary
        )
    } else if choice_page {
        format!(
            "Choose {} recipe",
            if page == processing::CRAFT_CHOICES {
                "crafting"
            } else {
                "stonecutting"
            }
        )
    } else if let Some(kind) = cooking_kind {
        let (_, title, _) = processing::cooking_tab(kind);
        let auto = smelting_state
            .as_ref()
            .is_some_and(|(_, state)| state.automatic.is_some());
        if auto {
            format!("{prefix}Auto {title} - input/fuel filters")
        } else {
            format!("{prefix}{title} - input | fuel | output")
        }
    } else if smith_slot.is_some() {
        format!("{prefix}Smithing - template | base | addition | result")
    } else if stone_slot.is_some() {
        format!("{prefix}Stonecutter - input | select | take result")
    } else if craft_slot.is_some() {
        format!("{prefix}Crafting - take result to backpack")
    } else if anvil_slot.is_some() {
        format!(
            "{prefix}Anvil - {}",
            anvil_preview.as_ref().map_or_else(
                || "No result".into(),
                |preview| format!("{} levels", preview.levels)
            )
        )
    } else if ctx.display_page() {
        let display = &bag.settings.display;
        format!(
            "Display | slot {} | {} degrees | depth {} | color {}",
            display
                .slot
                .map_or_else(|| "-".into(), |s| (s + 1).to_string()),
            display.rotation,
            display.depth,
            display.color
        )
    } else if let Some((memory, storage_page)) = ctx.settings_page() {
        format!(
            "{} settings ({})",
            if memory { "Memory" } else { "No-sort" },
            storage_page + 1
        )
    } else if selector {
        format!(
            "Choose nested backpack ({}/{})",
            storage_page + 1,
            bag.items.len().div_ceil(PAGE_SIZE)
        )
    } else if let Some((_, advanced)) = &pump_state {
        format!("{prefix}{}Pump", if *advanced { "Advanced " } else { "" })
    } else if xp_slot.is_some() {
        format!("{prefix}XP Pump")
    } else if let Some(state) = &battery_state {
        access = battery::access();
        stacks = battery::screen(state, battery::capacity(&bag));
        format!("{prefix}Battery - charge | discharge")
    } else if let Some(state) = &tank_state {
        access = tank::access();
        stacks = tank::screen(state, tank::capacity(&bag, &bag.upgrades));
        format!("{prefix}Tank - drain | fill | results")
    } else if jukebox_index.is_some() {
        format!("{prefix}{} - Jukebox", TIERS[usize::from(tier)].1)
    } else if page == processing::PAGE {
        format!("{} - Processing", TIERS[usize::from(tier)].1)
    } else if page == UPGRADES {
        format!("{prefix}{} - Upgrades", TIERS[usize::from(tier)].1)
    } else {
        format!(
            "{prefix}{} ({}/{})",
            TIERS[usize::from(tier)].1,
            page + 1,
            bag.items.len().div_ceil(PAGE_SIZE)
        )
    };
    if let Ok(mut active) = ACTIVE.lock() {
        active.insert(
            root_id,
            ActiveView {
                context: ctx,
                screen: None,
                processing_slots: (page == processing::PAGE || choice_page)
                    .then(|| contents.to_vec()),
                choices: choices
                    .or(stone_choices)
                    .or_else(|| craft_preview.map(|preview| vec![preview]))
                    .or_else(|| smith_preview.map(|preview| vec![preview])),
                anvil_preview,
                projection: stacks.clone(),
                // Keep preimages only for displayed child markers.
                selector: if let Some((raw, _, _)) = &filter {
                    Some(vec![Some(raw.to_vec())])
                } else if let Some(slot) = xp_slot.or(pump_slot) {
                    Some(vec![bag.upgrades[slot].clone()])
                } else if let Some(slot) = anvil_slot.or(craft_slot).or(stone_slot).or(smith_slot) {
                    Some(vec![bag.upgrades[slot].clone()])
                } else {
                    selector.then(|| {
                        contents
                            .iter()
                            .zip(&stacks)
                            .map(|(raw, marker)| marker.as_ref().and(raw.as_ref()).cloned())
                            .collect()
                    })
                },
                bag: Some(bag.clone()),
            },
        );
    } else {
        return false;
    }
    drop(store_lock);
    let storage_view = page < UPGRADES || page == processing::PAGE;
    let mut limits = vec![0; SLOTS];
    let mut policies = vec![Infinity::Finite; SLOTS];
    if page == UPGRADES {
        limits[..ctx.slots].fill(1);
        if !ctx.admin {
            for (slot, raw) in contents.iter().enumerate() {
                if raw.as_deref().is_some_and(admin_infinity) {
                    access[slot] = Access {
                        take: false,
                        insert: false,
                    };
                }
            }
        }
    } else if storage_view && ctx.infinity != 0 {
        for (slot, raw) in contents.iter().enumerate() {
            if raw.as_deref().is_none_or(processing::safe_stack) {
                policies[slot] = if ctx.infinity == 2 {
                    Infinity::Admin
                } else {
                    Infinity::Survival
                };
            }
        }
    }
    let managed = ManagedSlots {
        world,
        access: &access,
        controls: &controls,
        context: &context,
    };
    let cursor_controls = controls.iter().fold(0, |mask, control| {
        let tag = control.tag;
        let bit = 1 << control.slot;
        if (filter.is_some() && ((GHOST..FILTER_MODE).contains(&tag) || tag == FILTER_TAG_ADD))
            || pump_state
                .as_ref()
                .is_some_and(|(pump, _)| pump.cursor_mask() & bit != 0)
            || (tank_slot.is_some() && control.slot == 13)
            || (smelting_state
                .as_ref()
                .is_some_and(|(_, state)| state.automatic.is_some())
                && ((processing::COOK_INPUT_GHOST..processing::COOK_FUEL_GHOST + 20)
                    .contains(&tag)
                    || tag == 531))
        {
            mask | bit
        } else {
            mask
        }
    });
    let screen_slots = backpack_screen_slots(page, &access, &controls, &stacks, cursor_controls);
    let result = if battery_slot.is_some() {
        limits[..ctx.slots].fill(1);
        host.menus
            .open_limited(&player, kind, ctx.menu, &title, managed, &limits, || {
                Some(stacks)
            })
    } else if catcher_page.is_some()
        || tank_slot.is_some()
        || xp_slot.is_some()
        || pump_slot.is_some()
        || anvil_slot.is_some()
        || craft_slot.is_some()
        || stone_slot.is_some()
        || smith_slot.is_some()
        || smelting_page
    {
        host.menus
            .open(&player, kind, ctx.menu, &title, managed, || Some(stacks))
    } else if storage_view && ctx.infinity != 0 {
        host.menus.open_infinite(
            &player,
            kind,
            ctx.menu,
            &title,
            managed,
            &limits,
            &policies,
            || Some(stacks),
        )
    } else if storage_view && link.is_none() && processing::native_cooking_view(&bag) {
        host.menus
            .open_limited(&player, kind, ctx.menu, &title, managed, &limits, || {
                Some(stacks)
            })
    } else if jukebox_index.is_some() {
        let mut limits = [0; SLOTS];
        for slot in jukebox::menu_slots(ctx.slots) {
            limits[slot] = 1;
        }
        host.menus
            .open_limited(&player, kind, ctx.menu, &title, managed, &limits, || {
                Some(stacks)
            })
    } else {
        let mut limits = [0; SLOTS];
        if page == UPGRADES {
            limits[..ctx.slots].fill(1);
        }
        host.menus.open_conversion(
            &player,
            kind,
            ctx.menu,
            &title,
            managed,
            &limits,
            stack_effects::capacity,
            stack_effects::convert_click,
            || Some(stacks),
        )
    };
    if result {
        let status = smelting_state
            .as_ref()
            .map(|(_, state)| state.screen_status());
        let screen = host.screens.show_view(
            &player,
            kind,
            ctx.menu,
            moddedmc_api::native_screen::Layout {
                width: 176,
                height: 225,
                inventory: [8, 143, 201],
                slots: &screen_slots,
            },
            moddedmc_api::native_screen::State {
                text: status.as_deref().unwrap_or_default(),
                progress: battery_state.as_ref().map(|state| {
                    let capacity = u64::from(battery::capacity(&bag)).max(1);
                    (u64::from(state.stored) * 100 / capacity).min(100) as u8
                }),
                ..Default::default()
            },
        );
        if let (Some(screen), Some(anvil)) = (screen, &anvil_state) {
            moddedmc_api::native_screen::text_input(
                &player,
                screen,
                anvil.name.as_deref().unwrap_or_default(),
                rename_from_screen,
            );
        }
        if let Ok(mut active) = ACTIVE.lock()
            && let Some(view) = active.get_mut(&root_id).filter(|view| view.context == ctx)
        {
            view.screen = screen;
        }
    }
    if result && let Ok(result_actions) = inventory_menu::require_result_actions() {
        let mask = controls
            .iter()
            .filter(|c| {
                matches!(
                    c.tag,
                    processing::CRAFT_TAKE
                        | processing::STONE_TAKE
                        | processing::SMITH_TAKE
                        | processing::ANVIL_TAKE
                )
            })
            .fold(0u64, |mask, c| mask | (1u64 << c.slot));
        if mask != 0 {
            result_actions.allow(&player, kind, ctx.menu, mask);
        }
    }
    if result && compacted && storage_view && link.is_none() && !bag.pending_compact.is_empty() {
        queue(
            world,
            owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(page),
            },
        );
    }
    if !result
        && let Ok(mut active) = ACTIVE.lock()
        && active.get(&root_id).is_some_and(|view| view.context == ctx)
    {
        active.remove(&root_id);
    }
    result
}
fn action(event: Action<'_>) {
    let ctx = ACTIVE.lock().ok().and_then(|active| {
        active
            .values()
            .find(|view| view.context.menu == event.inventory)
            .map(|view| view.context)
    });
    let Some(ctx) = ctx else {
        return;
    };
    let Some(host) = HOST.get() else {
        return;
    };
    // Schedule next screen on the tick, after the existing menu's action callback has returned.
    let valid = host
        .entities
        .with_entity(event.world, ctx.owner.entity, |e| {
            ctx.owner.matches(e)
                && e.as_player()
                    .is_some_and(|p| p.name() == event.player.name())
                && authorized_context(event.world, e, ctx)
        })
        .unwrap_or(false);
    if !valid {
        return;
    }
    if let Some(page) = mob_catcher::menu_page(ctx.page) {
        let request = if (mob_catcher::RELEASE..mob_catcher::RELEASE + PAGE_SIZE as u64)
            .contains(&event.tag)
        {
            let uuid = ACTIVE.lock().ok().and_then(|views| {
                let view = views
                    .get(&ctx.root().0)
                    .filter(|view| view.context == ctx)?;
                let mobs = mob_catcher::menu_mobs(view.bag.as_ref()?, page);
                Some(
                    mobs.get((event.tag - mob_catcher::RELEASE) as usize)?
                        .identity(),
                )
            });
            let Some(uuid) = uuid else { return };
            OpenRequest::ReleaseMob { context: ctx, uuid }
        } else if let Ok(next) = u8::try_from(event.tag)
            && (next == UPGRADES
                || (mob_catcher::menu_page(next).is_some() && next.abs_diff(ctx.page) == 1))
        {
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(next),
            }
        } else {
            return;
        };
        queue(event.world, ctx.owner, request);
        return;
    }
    if ctx.page == UPGRADES && event.tag == u64::from(mob_catcher::MENU) {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(mob_catcher::MENU),
            },
        );
        return;
    }
    if ctx.page == UPGRADES
        && ctx.parent.is_none()
        && ctx.link.is_none()
        && event.tag == inception::ORDER
    {
        inception::toggle(&event, ctx);
        return;
    }
    if tank::index(ctx.page).is_some() && event.tag == tank::EXCHANGE {
        let Some(&kind) = KIND.get() else { return };
        let Some(cursor) = host.cursor.get(&event.player, kind, ctx.menu) else {
            return;
        };
        if !cursor.is_empty() {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::TankCursor {
                    context: ctx,
                    cursor,
                },
            );
        }
        return;
    }
    if let Some(slot) = pump::index(ctx.page) {
        if event.tag == u64::from(UPGRADES) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(UPGRADES),
                },
            );
            return;
        }
        let cursor = if pump::Pump::is_filter(event.tag) {
            let Some(&kind) = KIND.get() else { return };
            let Some(cursor) = host.cursor.get(&event.player, kind, ctx.menu) else {
                return;
            };
            Some(cursor)
        } else {
            None
        };
        let Ok(_lock) = STORE_LOCK.lock() else { return };
        let Some(expected) = displayed_child(ctx, 0) else {
            return;
        };
        let Some(mut store) = read(event.world) else {
            return;
        };
        if !store.live_context(event.world, ctx) {
            return;
        }
        let Some(raw) = store.recipe_upgrade_mut(ctx, slot) else {
            return;
        };
        if !same_stack(&Some(raw.clone()), &expected) {
            return;
        }
        let bytes = raw.as_slice();
        let Some(mut pump) = pump::Pump::decode(bytes) else {
            return;
        };
        if !pump.edit(bytes, event.tag, cursor.as_deref()) {
            return;
        }
        let Some(next) = pump.encode(bytes) else {
            return;
        };
        *raw = next;
        if write(event.world, &store) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(ctx.page),
                },
            );
        }
        return;
    }
    if let Some(slot) = xp::index(ctx.page) {
        if event.tag == u64::from(UPGRADES) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(UPGRADES),
                },
            );
        } else if matches!(
            event.tag,
            xp::STORE_ALL | xp::TAKE_ALL | xp::STORE_LEVEL | xp::TAKE_LEVEL
        ) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::XpExchange {
                    context: ctx,
                    slot,
                    tag: event.tag,
                },
            );
        } else {
            let Ok(_lock) = STORE_LOCK.lock() else {
                return;
            };
            let Some(expected) = displayed_child(ctx, 0) else {
                return;
            };
            let Some(mut store) = read(event.world) else {
                return;
            };
            if !store.live_context(event.world, ctx) {
                return;
            }
            let Some(raw) = store.recipe_upgrade_mut(ctx, slot) else {
                return;
            };
            if !same_stack(&Some(raw.clone()), &expected) {
                return;
            }
            let bytes = raw.as_slice();
            let Some(mut pump) = xp::Pump::decode(bytes) else {
                return;
            };
            if !pump.edit(event.tag) {
                return;
            }
            let Some(next) = pump.encode(bytes) else {
                return;
            };
            *raw = next;
            if write(event.world, &store) {
                queue(
                    event.world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(ctx.page),
                    },
                );
            }
        }
        return;
    }
    if let Some((memory, page)) = ctx.settings_page() {
        if !ctx.display_page() && event.tag == u64::from(DISPLAY_PAGE + page) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(DISPLAY_PAGE + page),
                },
            );
        } else if event.tag == u64::from(page) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(page),
                },
            );
        } else {
            edit_settings(&event, ctx, memory, page);
        }
        return;
    }
    if ctx.page < UPGRADES && event.tag == SORT_COUNT {
        edit_settings(&event, ctx, false, ctx.page);
        return;
    }
    if let Some(slot) = ctx.filter_slot() {
        if event.tag == u64::from(UPGRADES) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(UPGRADES),
                },
            );
        } else if event.tag == VOID_FLUID_TOGGLE {
            let page = if void_fluid_slot(ctx.page).is_some() {
                FILTER_PAGE
            } else {
                VOID_FLUID_PAGE
            };
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination: Destination::Page(page + slot as u8),
                },
            );
        } else if matches!(event.tag, alchemy::PREVIOUS | alchemy::NEXT) {
            let start = alchemy::page_start(ctx.page);
            let next = if event.tag == alchemy::PREVIOUS {
                start.checked_sub(alchemy::PAGE_SLOTS)
            } else {
                Some(start + alchemy::PAGE_SLOTS).filter(|start| *start < 20)
            };
            if let Some(next) = next {
                queue(
                    event.world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(alchemy::filter_page(slot, next)),
                    },
                );
            }
        } else {
            edit_filter(&event, ctx, slot);
        }
        return;
    }
    if let Some(kind) = processing::cooking_page_kind(ctx.page)
        && ((527..=536).contains(&event.tag)
            || (processing::COOK_INPUT_GHOST..processing::COOK_FUEL_GHOST + 20)
                .contains(&event.tag))
    {
        edit_auto_cooking(&event, ctx, kind);
        return;
    }
    let destination = if processing::is_choice_page(ctx.page) {
        if event.tag == u64::from(processing::PAGE) {
            Destination::Page(processing::PAGE)
        } else if let Some(index) = event
            .tag
            .checked_sub(processing::CHOICE_TAG)
            .and_then(|i| usize::try_from(i).ok())
        {
            Destination::RecipeChoice(index)
        } else {
            return;
        }
    } else if event.tag == processing::RECIPE_SHIFT && processing::recipe_index(ctx.page).is_some()
    {
        Destination::RecipeShift
    } else if processing::stone_index(ctx.page).is_some() {
        match event.tag {
            processing::STONE_TAKE => {
                Destination::StoneTake(recipe_output::target(event.quick_move))
            }
            processing::STONE_REFILL => Destination::StoneRefill,
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            tag if (processing::STONE_SELECT..processing::STONE_SELECT + 45).contains(&tag) => {
                Destination::StoneSelect((tag - processing::STONE_SELECT) as usize)
            }
            _ => return,
        }
    } else if processing::smith_index(ctx.page).is_some() {
        match event.tag {
            processing::SMITH_TAKE => {
                Destination::SmithTake(recipe_output::target(event.quick_move))
            }
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return,
        }
    } else if processing::craft_index(ctx.page).is_some() {
        match event.tag {
            processing::CRAFT_TAKE => {
                Destination::CraftTake(recipe_output::target(event.quick_move))
            }
            processing::CRAFT_REFILL => Destination::CraftRefill,
            processing::CRAFT_NEXT => Destination::CraftNext,
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return,
        }
    } else if processing::anvil_index(ctx.page).is_some() {
        match event.tag {
            processing::ANVIL_TAKE => {
                Destination::AnvilTake(recipe_output::target(event.quick_move))
            }
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return,
        }
    } else if let Some(page) = ctx.selector_page() {
        if event.tag == u64::from(page) {
            Destination::Page(page)
        } else if let Some(slot) = event
            .tag
            .checked_sub(OPEN_CHILD)
            .and_then(|slot| usize::try_from(slot).ok())
            && slot < ctx.slots
        {
            Destination::Child(slot)
        } else {
            return;
        }
    } else if ctx.page == UPGRADES
        && u8::try_from(event.tag)
            .ok()
            .and_then(processing::cooking_page_kind)
            .is_some()
    {
        Destination::Page(event.tag as u8)
    } else if ctx.page == UPGRADES
        && (TANK_OPEN..TANK_OPEN + u64::from(MAX_UPGRADES)).contains(&event.tag)
    {
        Destination::Page(tank::FIRST_PAGE + (event.tag - TANK_OPEN) as u8)
    } else if ctx.page == UPGRADES
        && (BATTERY_OPEN..BATTERY_OPEN + u64::from(MAX_UPGRADES)).contains(&event.tag)
    {
        Destination::Page(battery::FIRST_PAGE + (event.tag - BATTERY_OPEN) as u8)
    } else if ctx.page == UPGRADES
        && (XP_OPEN..XP_OPEN + u64::from(MAX_UPGRADES)).contains(&event.tag)
    {
        Destination::Page(xp::FIRST_PAGE + (event.tag - XP_OPEN) as u8)
    } else if ctx.page == UPGRADES
        && (processing::ANVIL_OPEN..processing::ANVIL_OPEN + u64::from(MAX_UPGRADES))
            .contains(&event.tag)
    {
        Destination::Page(processing::ANVIL_FIRST_PAGE + (event.tag - processing::ANVIL_OPEN) as u8)
    } else if ctx.page == UPGRADES
        && (processing::CRAFT_OPEN..processing::CRAFT_OPEN + u64::from(MAX_UPGRADES))
            .contains(&event.tag)
    {
        Destination::Page(processing::CRAFT_FIRST_PAGE + (event.tag - processing::CRAFT_OPEN) as u8)
    } else if ctx.page == UPGRADES
        && (processing::STONE_OPEN..processing::STONE_OPEN + u64::from(MAX_UPGRADES))
            .contains(&event.tag)
    {
        Destination::Page(processing::STONE_FIRST_PAGE + (event.tag - processing::STONE_OPEN) as u8)
    } else if ctx.page == UPGRADES
        && (processing::SMITH_OPEN..processing::SMITH_OPEN + u64::from(MAX_UPGRADES))
            .contains(&event.tag)
    {
        Destination::Page(processing::SMITH_FIRST_PAGE + (event.tag - processing::SMITH_OPEN) as u8)
    } else if ctx.page == UPGRADES
        && (pump::OPEN..pump::OPEN + u64::from(MAX_UPGRADES)).contains(&event.tag)
    {
        Destination::Page(pump::FIRST_PAGE + (event.tag - pump::OPEN) as u8)
    } else if (ctx.page < UPGRADES
        && (event.tag == u64::from(MEMORY_PAGE + ctx.page)
            || event.tag == u64::from(NOSORT_PAGE + ctx.page)
            || event.tag == u64::from(DISPLAY_PAGE + ctx.page)))
        || (ctx.page == UPGRADES
            && ((u64::from(FILTER_PAGE)..u64::from(FILTER_PAGE + MAX_UPGRADES))
                .contains(&event.tag)
                || (u8::try_from(event.tag)
                    .ok()
                    .and_then(jukebox_slot)
                    .is_some())))
    {
        Destination::Page(event.tag as u8)
    } else if event.tag == RETURN_PARENT && ctx.parent.is_some() {
        Destination::Parent
    } else if ctx.parent.is_none() && ctx.page == 0 && event.tag == linked::LINK {
        Destination::Link
    } else if ctx.parent.is_none() && ctx.page == 0 && event.tag == linked::CLEAR {
        Destination::ClearLinker
    } else if ctx.parent.is_none()
        && ctx.page == 0
        && event.tag == linked::UNLINK
        && ctx.link.is_some()
    {
        Destination::Unlink
    } else if ctx.jukebox_slot().is_some()
        && let Some(control) = jukebox::Control::from_tag(event.tag)
    {
        Destination::Jukebox(control)
    } else if ctx.page == processing::PAGE
        && let Some(op) = processing::Operation::from_tag(event.tag)
    {
        Destination::Process(op)
    } else if ctx.page == 0 && ctx.parent.is_none() && event.tag == u64::from(processing::PAGE) {
        Destination::Page(processing::PAGE)
    } else if event.tag <= u64::from(UPGRADES)
        || (ctx.parent.is_none()
            && ctx.inception
            && ctx.page < UPGRADES
            && event.tag == u64::from(SELECTOR + ctx.page))
    {
        Destination::Page(event.tag as u8)
    } else {
        return;
    };
    queue(
        event.world,
        ctx.owner,
        OpenRequest::From {
            context: ctx,
            destination,
        },
    );
}

fn edit_settings(event: &Action<'_>, ctx: Context, memory: bool, page: u8) {
    let Some(host) = HOST.get() else {
        return;
    };
    let Ok(_guard) = STORE_LOCK.lock() else {
        return;
    };
    let Some(snapshot) = ACTIVE.lock().ok().and_then(|active| {
        let view = active.get(&ctx.root().0)?;
        (view.context == ctx).then(|| view.bag.clone()).flatten()
    }) else {
        return;
    };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !store.valid_context(ctx)
        || ctx.placed.is_some_and(|cell| {
            !placed_transfer::live_session(event.world, &store, ctx.root().0, ctx.root().1, cell)
        })
    {
        return;
    }
    let canonical = store.canonical(ctx.bag);
    let Some(bag) = store.bags.get_mut(&canonical) else {
        return;
    };
    if bag.settings != snapshot.settings
        || bag.items.len() != snapshot.items.len()
        || !bag
            .items
            .iter()
            .zip(&snapshot.items)
            .all(|(a, b)| same_stack(a, b))
    {
        return;
    }
    match event.tag {
        tag if ctx.display_page()
            && (DISPLAY_SLOT..DISPLAY_SLOT + PAGE_SIZE as u64).contains(&tag) =>
        {
            let index = usize::from(page) * PAGE_SIZE + (tag - DISPLAY_SLOT) as usize;
            if index >= bag.items.len() {
                return;
            }
            bag.settings.display.toggle(index);
        }
        DISPLAY_ROTATE_LEFT if ctx.display_page() => bag.settings.display.rotate(false),
        DISPLAY_ROTATE_RIGHT if ctx.display_page() => bag.settings.display.rotate(true),
        DISPLAY_DEPTH_DOWN if ctx.display_page() => bag.settings.display.offset(-1),
        DISPLAY_DEPTH_UP if ctx.display_page() => bag.settings.display.offset(1),
        DISPLAY_DEPTH_RESET if ctx.display_page() => bag.settings.display.depth = 0,
        DISPLAY_COLOR if ctx.display_page() => {
            bag.settings.display.color = (bag.settings.display.color % 16 + 1) % 16
        }
        SORT_COUNT if ctx.page < UPGRADES => {
            // Infinite inventory slots cannot be cleared or overwritten.
            if bag.infinity() != 0 {
                return;
            }
            let mut settings = bag.settings.clone();
            settings
                .no_sort
                .extend((0..bag.items.len()).filter(|&i| mob_catcher::blocked(bag, i)));
            let base = stack_effects::base_limit(&bag.upgrades);
            let Some(sorted) = settings.sort(
                &bag.items,
                &host.stacks,
                |raw| {
                    let id = item_id(raw)?;
                    let native = host.stacks.info(raw)?.max_count;
                    Some(stack_effects::limit(&id, native, base))
                },
                |id| host.tags.memberships("item", id),
            ) else {
                event.player.action_bar(
                    "Cannot sort without changing reserved slots or exceeding capacity.",
                );
                return;
            };
            bag.items = sorted;
        }
        SORT_MODE if !memory && ctx.settings_page().is_some() => {
            bag.settings.sort_mode = bag.settings.sort_mode.next();
        }
        MEMORY_COMPONENTS if memory => {
            bag.settings.ignore_components = !bag.settings.ignore_components;
            if !bag.settings.ignore_components {
                for (&index, template) in &mut bag.settings.memory {
                    if let Some(raw) = bag
                        .items
                        .get(index)
                        .and_then(|s| s.as_deref())
                        .and_then(filters::ghost)
                    {
                        *template = raw;
                    }
                }
            }
        }
        tag if memory && (MEMORY_TOGGLE..MEMORY_TOGGLE + PAGE_SIZE as u64).contains(&tag) => {
            let index = usize::from(page) * PAGE_SIZE + (tag - MEMORY_TOGGLE) as usize;
            let Some(raw) = bag.items.get(index) else {
                return;
            };
            if !bag.settings.select(index, raw.as_deref()) {
                return;
            }
            event
                .player
                .action_bar(if bag.settings.memory.contains_key(&index) {
                    "Memory slot selected"
                } else {
                    "Memory slot cleared"
                });
        }
        tag if !memory && (NOSORT_TOGGLE..NOSORT_TOGGLE + PAGE_SIZE as u64).contains(&tag) => {
            let index = usize::from(page) * PAGE_SIZE + (tag - NOSORT_TOGGLE) as usize;
            if index >= bag.items.len() {
                return;
            }
            bag.settings.toggle_no_sort(index);
            event
                .player
                .action_bar(if bag.settings.no_sort.contains(&index) {
                    "Slot excluded from sorting"
                } else {
                    "Slot included in sorting"
                });
        }
        _ => return,
    }
    if write(event.world, &store) {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(ctx.page),
            },
        );
    }
}

fn edit_auto_cooking(event: &Action<'_>, ctx: Context, kind: crafting::CookingKind) {
    use processing::{COOK_FUEL_GHOST, COOK_INPUT_GHOST};
    let (Some(host), Some(&menu_kind)) = (HOST.get(), KIND.get()) else {
        return;
    };
    let cursor =
        if (COOK_INPUT_GHOST..COOK_FUEL_GHOST + 20).contains(&event.tag) || event.tag == 531 {
            let Some(cursor) = host.cursor.get(&event.player, menu_kind, ctx.menu) else {
                return;
            };
            cursor
        } else {
            Vec::new()
        };
    let Ok(_lock) = STORE_LOCK.lock() else { return };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !active(ctx)
        || !store.valid_context(ctx)
        || ctx.placed.is_some_and(|cell| {
            !placed_transfer::live_session(event.world, &store, ctx.root().0, ctx.root().1, cell)
        })
    {
        return;
    }
    let Some(bag) = store.recipe_bag_mut(ctx) else {
        return;
    };
    let Some((index, mut state)) = processing::Smelting::on_page(bag, ctx.page) else {
        return;
    };
    let Some(auto) = state.automatic.as_mut() else {
        return;
    };
    let Ok(craft) = crafting::require() else {
        return;
    };
    use filters::Primary;
    match event.tag {
        tag if (COOK_INPUT_GHOST..COOK_INPUT_GHOST + 20).contains(&tag) => {
            if !cursor.is_empty() && craft.cooking_recipe(event.world, kind, &cursor).is_none() {
                return;
            }
            if !auto.input.set_template(
                (tag - COOK_INPUT_GHOST) as usize,
                (!cursor.is_empty()).then_some(cursor.as_slice()),
            ) {
                return;
            }
        }
        tag if (COOK_FUEL_GHOST..COOK_FUEL_GHOST + 20).contains(&tag) => {
            if !cursor.is_empty() && craft.cooking_fuel(kind, &cursor).is_none() {
                return;
            }
            if !auto.fuel.set_template(
                (tag - COOK_FUEL_GHOST) as usize,
                (!cursor.is_empty()).then_some(cursor.as_slice()),
            ) {
                return;
            }
        }
        527 => auto.input.allow = !auto.input.allow,
        528 => {
            auto.input.primary = match auto.input.primary {
                Primary::Item => Primary::Mod,
                Primary::Mod => Primary::Tags,
                Primary::Tags => Primary::Item,
            }
        }
        529 => auto.input.durability = !auto.input.durability,
        530 => auto.input.components = !auto.input.components,
        531 if auto.input.primary == Primary::Tags => {
            let Some(id) = item_id(&cursor) else { return };
            let Some(tags) = host.tags.memberships("item", &id) else {
                return;
            };
            let Some(tag) = tags.into_iter().find(|tag| !auto.input.tags.contains(tag)) else {
                return;
            };
            auto.input.tags.push(tag);
        }
        532 if auto.input.primary == Primary::Tags => {
            auto.input.tags.pop();
        }
        533 if auto.input.primary == Primary::Tags => auto.input.any_tag = !auto.input.any_tag,
        536 => auto.fuel.allow = !auto.fuel.allow,
        _ => return,
    }
    auto.reset_cooldowns();
    let Some(next) = bag.upgrades[index]
        .as_deref()
        .and_then(|raw| state.encode(raw))
    else {
        return;
    };
    bag.upgrades[index] = Some(next);
    if write(event.world, &store) {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(ctx.page),
            },
        );
    }
}

fn edit_filter(event: &Action<'_>, ctx: Context, slot: usize) {
    let (Some(host), Some(&kind)) = (HOST.get(), KIND.get()) else {
        return;
    };
    let cursor = if (GHOST..FILTER_MODE).contains(&event.tag) || event.tag == FILTER_TAG_ADD {
        let Some(cursor) = host.cursor.get(&event.player, kind, ctx.menu) else {
            return;
        };
        Some(cursor)
    } else {
        None
    };
    let Ok(_guard) = STORE_LOCK.lock() else {
        return;
    };
    let Some(expected) = displayed_child(ctx, 0) else {
        return;
    };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !store.valid_context(ctx)
        || ctx.placed.is_some_and(|cell| {
            !placed_transfer::live_session(event.world, &store, ctx.root().0, ctx.root().1, cell)
        })
    {
        return;
    }
    let canonical = store.canonical(ctx.bag);
    let Some(bag) = store.bags.get_mut(&canonical) else {
        return;
    };
    let Some(raw) = bag.upgrades.get_mut(slot) else {
        return;
    };
    if !same_stack(raw, &expected) {
        return;
    }
    let Some(bytes) = raw.as_deref() else {
        return;
    };
    let Some(mut filter) = filters::Filter::read(bytes) else {
        return;
    };
    let Some((kind, advanced, _)) = filters::kind(bytes) else {
        return;
    };
    use filters::{Direction, Kind, Primary};
    match event.tag {
        tag if kind == Kind::Void
            && void_fluid_slot(ctx.page).is_some()
            && (GHOST..FILTER_MODE).contains(&tag) =>
        {
            if !cursor
                .as_deref()
                .is_some_and(|cursor| filter.set_void_fluid((tag - GHOST) as usize, cursor))
            {
                event.player.action_bar("Select a fluid container.");
                return;
            }
        }
        tag if kind == Kind::Alchemy => {
            let changed = if (GHOST..FILTER_MODE).contains(&tag) {
                cursor.as_deref().is_some_and(|cursor| {
                    alchemy::set_template(&mut filter, (tag - GHOST) as usize, cursor, |one| {
                        moddedmc_api::stacks::require_inspection()
                            .ok()?
                            .potion_effects(one)
                    })
                })
            } else {
                alchemy::edit(&mut filter, tag, ctx.placed.is_some(), advanced)
            };
            if !changed {
                return;
            }
        }
        tag if (GHOST..FILTER_MODE).contains(&tag) => {
            if kind == Kind::Deposit && filter.storage {
                return;
            }
            let Some(cursor) = cursor else {
                return;
            };
            if kind == Kind::Compacting
                && !cursor.is_empty()
                && !processing::can_compact(
                    event.world,
                    &cursor,
                    advanced,
                    filter.compact_non_reversible,
                )
            {
                event
                    .player
                    .action_bar("This item has no eligible compacting recipe.");
                return;
            }
            if kind == Kind::Feeding
                && !cursor.is_empty()
                && !filters::ghost(&cursor).is_some_and(|one| {
                    moddedmc_api::stacks::require_inspection().is_ok_and(|inspect| {
                        inspect.food(&one).is_some_and(|food| food.nutrition >= 1)
                    })
                })
            {
                event.player.action_bar("Select an edible food item.");
                return;
            }
            let slot = (tag - GHOST) as usize;
            let template = (!cursor.is_empty()).then_some(cursor.as_slice());
            let native = moddedmc_api::stacks::require().ok();
            let changed = filter.set_upgrade_template(kind, slot, template, native.as_ref());
            if !changed {
                return;
            }
        }
        FILTER_ENABLED => filter.enabled = !filter.enabled,
        FILTER_MODE if kind != Kind::Refill => {
            if kind == Kind::Deposit {
                deposit::cycle_mode(&mut filter);
            } else if matches!(
                kind,
                Kind::Compacting | Kind::Void | Kind::Feeding | Kind::ToolSwapper
            ) {
                filter.allow = !filter.allow;
            } else if filter.storage {
                filter.storage = false;
                filter.allow = false;
            } else if filter.allow {
                filter.storage = true;
            } else {
                filter.allow = true;
            }
        }
        FILTER_DIRECTION if kind == Kind::Io => {
            filter.direction = match filter.direction {
                Direction::Both => Direction::Input,
                Direction::Input => Direction::Output,
                Direction::Output => Direction::Both,
            }
        }
        COMPACT_NON_REVERSIBLE if kind == Kind::Compacting => {
            filter.compact_non_reversible = !filter.compact_non_reversible;
            event.player.action_bar(if filter.compact_non_reversible {
                "Compact reversible and non-reversible recipes"
            } else {
                "Compact reversible recipes only"
            });
        }
        COMPACT_IN_GUI if kind == Kind::Compacting => {
            filter.compact_in_gui = !filter.compact_in_gui;
            event.player.action_bar(if filter.compact_in_gui {
                "Automatic compaction in storage screen enabled"
            } else {
                "Automatic compaction in storage screen disabled"
            });
        }
        VOID_MODE if kind == Kind::Void => {
            use filters::VoidMode;
            filter.void_mode = filter.void_mode.next(advanced);
            event.player.action_bar(match filter.void_mode {
                VoidMode::Always => "Void matching inserted items",
                VoidMode::SlotOverflow => "Void matching slot overflow",
                VoidMode::StorageOverflow => "Void matching storage overflow",
            });
        }
        VOID_IN_GUI if kind == Kind::Void => {
            filter.void_in_gui = !filter.void_in_gui;
            event.player.action_bar(if filter.void_in_gui {
                "Void matching changed storage slots"
            } else {
                "Do not void items placed in the storage screen"
            });
        }
        FEEDING_HUNGER if kind == Kind::Feeding && advanced => {
            use player_upgrades::HungerLevel;
            filter.feeding.level = match filter.feeding.level {
                HungerLevel::Any => HungerLevel::Half,
                HungerLevel::Half => HungerLevel::Full,
                HungerLevel::Full => HungerLevel::Any,
            };
            event.player.action_bar(match filter.feeding.level {
                HungerLevel::Any => "Feed whenever hungry",
                HungerLevel::Half => "Feed when half the food nutrition is missing",
                HungerLevel::Full => "Feed when the full food nutrition is missing",
            });
        }
        FEEDING_HURT if kind == Kind::Feeding && advanced => {
            filter.feeding.immediate_when_hurt = !filter.feeding.immediate_when_hurt;
            event
                .player
                .action_bar(if filter.feeding.immediate_when_hurt {
                    "Feed immediately when hurt and hungry"
                } else {
                    "Ignore health when feeding"
                });
        }
        MAGNET_ITEMS if kind == Kind::Magnet => {
            filter.magnet.items = !filter.magnet.items;
        }
        MAGNET_XP if kind == Kind::Magnet => {
            filter.magnet.xp = !filter.magnet.xp;
        }
        TOOL_SWAP_WEAPON if kind == Kind::ToolSwapper => {
            filter.tool_swapper.swap_weapon = !filter.tool_swapper.swap_weapon;
        }
        TOOL_SWAP_MODE if kind == Kind::ToolSwapper => {
            filter.tool_swapper.mode = filter.tool_swapper.mode.next();
        }
        FILTER_PRIMARY if advanced && kind != Kind::Refill => {
            filter.primary = match filter.primary {
                Primary::Item => Primary::Mod,
                Primary::Mod => Primary::Tags,
                Primary::Tags => Primary::Item,
            }
        }
        FILTER_DAMAGE if advanced && kind != Kind::Refill => filter.durability = !filter.durability,
        FILTER_COMPONENTS if advanced && kind != Kind::Refill => {
            filter.components = !filter.components
        }
        FILTER_TAG_ADD if advanced && kind != Kind::Refill && filter.primary == Primary::Tags => {
            let Some(id) = cursor.as_deref().and_then(item_id) else {
                return;
            };
            let Some(tags) = host.tags.memberships("item", &id) else {
                return;
            };
            let Some(tag) = tags.into_iter().find(|t| !filter.tags.contains(t)) else {
                event.player.action_bar("No additional tags on held item.");
                return;
            };
            event.player.action_bar(&format!("Added filter tag #{tag}"));
            filter.tags.push(tag);
        }
        FILTER_TAG_REMOVE
            if advanced && kind != Kind::Refill && filter.primary == Primary::Tags =>
        {
            let Some(tag) = filter.tags.pop() else {
                return;
            };
            event
                .player
                .action_bar(&format!("Removed filter tag #{tag}"));
        }
        FILTER_ANY_TAG if advanced && kind != Kind::Refill && filter.primary == Primary::Tags => {
            filter.any_tag = !filter.any_tag;
            event.player.action_bar(if filter.any_tag {
                "Match any selected tag"
            } else {
                "Match all selected tags"
            });
        }
        FILTER_BLOCK_PICK if advanced && kind == Kind::Refill => {
            filter.block_pick = !filter.block_pick
        }
        tag if advanced
            && kind == Kind::Refill
            && (FILTER_TARGET..FILTER_TARGET + filter.templates.len() as u64).contains(&tag) =>
        {
            let index = (tag - FILTER_TARGET) as usize;
            if !filter.templates.get(index).is_some_and(Option::is_some) {
                return;
            }
            filter.targets[index] = (filter.targets[index] + 1) % 12;
            event.player.action_bar(&format!(
                "Refill target: {}",
                match filter.targets[index] {
                    0 => "ANY".to_owned(),
                    1 => "Main hand".to_owned(),
                    2 => "Offhand".to_owned(),
                    n => format!("Hotbar {}", n - 2),
                }
            ));
        }
        _ => return,
    }
    let Some(replacement) = filter.write(bytes) else {
        return;
    };
    *raw = Some(replacement);
    if write(event.world, &store) {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::From {
                context: ctx,
                destination: Destination::Page(ctx.page),
            },
        );
    }
}
fn queue_root(world: World<'_>, owner: Owner, bag: u64, tier: u8) {
    queue(world, owner, OpenRequest::Root { bag, tier });
}
fn queue(world: World<'_>, owner: Owner, request: OpenRequest) {
    if let Ok(mut pending) = PENDING.lock() {
        pending.insert((world.id(), owner.entity), (owner, request));
    }
}
fn exclusive_linked_cooking_view(
    store: &Store,
    id: u64,
    owner: Owner,
    link: linked::View,
    contexts: impl IntoIterator<Item = Context>,
) -> bool {
    let mut matching = contexts
        .into_iter()
        .filter(|ctx| store.canonical(ctx.root().0) == link.canonical);
    matching.next().is_some_and(|ctx| {
        ctx.bag == id
            && ctx.owner == owner
            && ctx.link == Some(link)
            && store.valid_context(ctx)
            && (processing::cooking_page_kind(ctx.page).is_some()
                || (ctx.page < UPGRADES
                    && store
                        .bags
                        .get(&link.canonical)
                        .is_some_and(|bag| processing::cooking_upgrade(bag).is_some())))
    }) && matching.next().is_none()
}

fn cooking_projection_page(page: u8) -> bool {
    page <= UPGRADES || page == processing::PAGE || processing::cooking_page_kind(page).is_some()
}

fn cooking_projection_slots(bag: &Bag, ctx: Context) -> Option<Vec<Stack>> {
    if processing::cooking_page_kind(ctx.page).is_some() {
        return Some(
            processing::Smelting::on_page(bag, ctx.page)?
                .1
                .slots
                .to_vec(),
        );
    }
    Some(bag.page(ctx.page)?.to_vec())
}

// The live view can show a child while processing is driven by its root.
// Reject stale preimages before publishing any of the participating bags.
fn cooking_view_projection(
    before: &Bag,
    after: &Bag,
    ctx: Context,
    projection: &[Stack],
) -> Option<Option<Vec<Stack>>> {
    if !cooking_projection_page(ctx.page) {
        return Some(None);
    }
    let old = cooking_projection_slots(before, ctx)?;
    let new = cooking_projection_slots(after, ctx)?;
    if old.len() != ctx.slots || new.len() != ctx.slots || projection.len() != SLOTS {
        return None;
    }
    if !old.iter().zip(projection).all(|(a, b)| same_stack(a, b)) {
        return None;
    }
    if old.iter().zip(&new).all(|(a, b)| same_stack(a, b)) {
        return Some(None);
    }
    let mut replacement = projection.to_vec();
    replacement[..ctx.slots].clone_from_slice(&new);
    Some(Some(replacement))
}

fn cooking_member_views_clear(
    root: u64,
    members: &[u64],
    contexts: impl IntoIterator<Item = Context>,
) -> bool {
    contexts.into_iter().all(|ctx| {
        ctx.root().0 == root || (!members.contains(&ctx.root().0) && !members.contains(&ctx.bag))
    })
}

fn tick_cooking(
    world: World<'_>,
    host: &Host,
    owner: Owner,
    id: u64,
    tier: u8,
    placed: Option<Context>,
    carried: Option<&moddedmc_api::player_transactions::InventorySnapshot>,
) -> u32 {
    let Some(&key) = KEY.get() else { return 0 };
    let Some(lock) = STORE_LOCK.lock().ok() else {
        return 0;
    };
    let Some(before) = host.saved.read(&world, key) else {
        return 0;
    };
    let Some(mut store) = Store::decode(&before) else {
        return 0;
    };
    if let Some(ctx) = placed {
        if !store.live_context(world, ctx)
            || !store
                .placed
                .get(&id)
                .is_some_and(|p| pump::live_endpoint(world, &store, id, p))
            || !active(ctx)
        {
            return 0;
        }
    } else if store.root_lockout(id, tier).is_some()
        || !carried.is_some_and(|snapshot| {
            unique_carrier(snapshot.slots.iter().cloned(), id, tier)
                && !stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
        })
    {
        return 0;
    }
    let linked = store.group_view(id, tier);
    let (context, screen, before_projection, contexts) = {
        let Ok(views) = ACTIVE.lock() else { return 0 };
        let Some(view) = views.get(&id) else { return 0 };
        let ctx = view.context;
        if ctx.owner != owner
            || ctx.root().0 != id
            || !store.live_context(world, ctx)
            || placed.is_some_and(|placed| placed != ctx)
        {
            return 0;
        }
        // Closed linked archives are already processed by tick_closed_containers.
        // An open cooking tab or sole native storage view must update its
        // projection; never tick through competing linked endpoints.
        if linked.is_some_and(|link| {
            !exclusive_linked_cooking_view(
                &store,
                id,
                owner,
                link,
                views.values().map(|view| view.context),
            )
        }) {
            return 0;
        }
        (
            ctx,
            view.screen,
            view.projection.clone(),
            views.values().map(|view| view.context).collect::<Vec<_>>(),
        )
    };
    let canonical = store.canonical(id);
    let displayed = store.canonical(context.bag);
    let Some(before_view) = store.bags.get(&displayed).cloned() else {
        return 0;
    };
    let members = if linked.is_none() && cooking_projection_page(context.page) {
        let mut members = carried.map_or_else(
            || inception::members(&store, id),
            |snapshot| inception::held_members(&store, id, snapshot),
        );
        members.retain(|&member| {
            member == id
                || (no_foreign_carrier(world, None, member)
                    && cooking_member_views_clear(id, &[member], contexts.iter().copied()))
        });
        members
    } else {
        vec![canonical]
    };
    if cooking_projection_page(context.page) && !members.contains(&displayed) {
        return 0;
    }
    let mut changed = false;
    let mut xp = 0u32;
    for member in inception::upgrade_bags(&members) {
        let Some(bag) = store.bags.get_mut(&member) else {
            return 0;
        };
        if bag.infinity() != 0 {
            continue;
        }
        changed |= processing::filtered_void(bag);
        if placed.is_none() {
            let (cooked, earned) = processing::cooking_tick(world, bag, 20);
            changed |= cooked;
            xp = xp.saturating_add(earned);
        }
        changed |= processing::smelting_tick_ordered(world, &mut store, member, &members, 20);
        if placed.is_some()
            && let Some(bag) = store.bags.get_mut(&member)
        {
            changed |= processing::automatic_compaction(world, bag);
        }
    }
    if !changed {
        return 0;
    }
    let Some(snapshot) = store.bags.get(&displayed).cloned() else {
        return 0;
    };
    let native_view = processing::native_cooking_view(&before_view);
    let status = processing::Smelting::on_page(&snapshot, context.page)
        .map(|(_, state)| state.screen_status());
    let Some(projection) =
        cooking_view_projection(&before_view, &snapshot, context, &before_projection)
    else {
        return 0;
    };
    drop(lock);
    // The native managed view lock precedes STORE_LOCK, as it does for click
    // transactions. Compare the exact backing preimage again inside the callback.
    let persist = || {
        let Ok(_lock) = STORE_LOCK.lock() else {
            return false;
        };
        let Ok(mut views) = ACTIVE.lock() else {
            return false;
        };
        if !views.get(&id).is_some_and(|view| {
            view.context == context
                && view.projection.len() == before_projection.len()
                && view
                    .projection
                    .iter()
                    .zip(&before_projection)
                    .all(|(a, b)| same_stack(a, b))
        }) || !cooking_member_views_clear(id, &members, views.values().map(|view| view.context))
            || linked.is_some_and(|link| {
                !exclusive_linked_cooking_view(
                    &store,
                    id,
                    owner,
                    link,
                    views.values().map(|view| view.context),
                )
            })
            || !store.live_context(world, context)
            || host.saved.read(&world, key).as_deref() != Some(before.as_slice())
            || !write(world, &store)
        {
            return false;
        }
        if let Some(view) = views.get_mut(&id) {
            view.bag = Some(snapshot);
            if let Some(projection) = &projection {
                view.projection.clone_from(projection);
                if view.context.page == processing::PAGE {
                    view.processing_slots = Some(projection[..view.context.slots].to_vec());
                }
            }
        }
        true
    };
    let storage_page = context.page < UPGRADES || context.page == processing::PAGE;
    let wide_projection = storage_page && (linked.is_some() || !native_view);
    let native_projection = storage_page || processing::cooking_page_kind(context.page).is_some();
    let committed = if native_projection && let Some(projection) = &projection {
        let Some(&kind) = KIND.get() else { return 0 };
        let ctx = context;
        let mut access = vec![
            Access {
                take: false,
                insert: false
            };
            SLOTS
        ];
        access[..ctx.slots].fill(Access {
            take: true,
            insert: true,
        });
        if processing::cooking_page_kind(ctx.page).is_some() {
            access[2].insert = false;
        }
        if wide_projection {
            host.menus.mutate_wide(
                world,
                kind,
                ctx.menu,
                &access,
                projection,
                &[0; SLOTS],
                persist,
            )
        } else {
            host.menus
                .mutate(world, kind, ctx.menu, &access, projection, persist)
        }
    } else {
        persist()
    };
    if committed && let (Some(text), Some(screen)) = (&status, screen) {
        host.entities
            .with_entity_uuid(world, owner.uuid, |_, entity| {
                if let Some(player) = entity.as_player() {
                    host.screens.update(
                        &player,
                        screen,
                        moddedmc_api::native_screen::State {
                            text,
                            ..Default::default()
                        },
                    );
                }
            });
    }
    if committed && !native_projection && projection.is_some() {
        queue(
            world,
            owner,
            OpenRequest::From {
                context,
                destination: Destination::Page(context.page),
            },
        );
    }
    if committed { xp } else { 0 }
}

/// Reconcile a taken tier result as soon as it is observed in player custody,
/// including when the bag is not worn. Fence the archive and entire inventory
/// image together, so previews, duplicate identities and stale menus cannot
/// resize storage.
fn complete_held_tier(
    world: World<'_>,
    host: &Host,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
) -> Option<bool> {
    complete_taken_tier(world, host, entity, id, tier, None)
}

fn complete_taken_tier(
    world: World<'_>,
    host: &Host,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    taken: Option<(Entity<'_>, &[u8])>,
) -> Option<bool> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    let key = *KEY.get()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    if store.bags.get(&id)?.tier >= tier || store.canonical(id) != id {
        return Some(false);
    }
    if ACTIVE
        .lock()
        .ok()?
        .keys()
        .any(|endpoint| store.canonical(*endpoint) == id)
    {
        return None;
    }
    let snapshot = host.transfers.snapshot(entity)?;
    let held = || {
        snapshot
            .slots
            .iter()
            .chain(std::iter::once(&snapshot.cursor))
    };
    let in_inventory = unique_carrier(held().cloned(), id, tier);
    // The native take event runs after the result has left the recipe slot.
    // A throw can leave it on the ground instead of in the inventory or cursor.
    // Never accept a ground result when any local slot already carries this ID.
    let on_ground = !in_inventory
        && !held().any(|raw| stack_bag(raw).is_some_and(|(bag, _)| bag == id))
        && taken.is_some_and(|(dropped, raw)| {
            if !host
                .stacks
                .entity_stack(dropped)
                .is_some_and(|stack| stack == raw)
            {
                return false;
            }
            let Some(view) = entity.view() else {
                return false;
            };
            let min = view.position.map(|v| v - 3.0);
            let max = view.position.map(|v| v + 3.0);
            let nearby = host.ground.query(world, min, max, false);
            let mut matching = nearby.into_iter().filter_map(|ground| {
                host.entities
                    .with_entity(world, ground, |item| {
                        let stack = host.stacks.entity_stack(item)?;
                        (stack_bag(&stack).is_some_and(|(bag, _)| bag == id)).then_some(item.id())
                    })
                    .flatten()
            });
            matching.next() == Some(dropped.id()) && matching.next().is_none()
        });
    if !(in_inventory || on_ground) || !store.complete_carrier_tier(id, tier) {
        return None;
    }
    transfers::commit(
        world,
        entity,
        host,
        key,
        Some(&before),
        &store,
        &snapshot,
        &snapshot.slots,
        None,
        None,
    )
}

fn recipe_taken(world: World<'_>, player: Entity<'_>, raw: &[u8]) {
    let (Some(host), Some((id, tier))) = (HOST.get(), single_bag(raw)) else {
        return;
    };
    if no_foreign_carrier(world, Some(player.id()), id) {
        let _ = complete_held_tier(world, host, player, id, tier);
    }
}

fn recipe_dropped(world: World<'_>, player: Entity<'_>, dropped: Entity<'_>, raw: &[u8]) {
    let (Some(host), Some((id, tier))) = (HOST.get(), single_bag(raw)) else {
        return;
    };
    if no_foreign_carrier(world, Some(player.id()), id) {
        let _ = complete_taken_tier(world, host, player, id, tier, Some((dropped, raw)));
    }
}

fn tier_recipe_source(input: &[u8], output: &[u8]) -> Option<u64> {
    let (id, tier) = single_bag(input)?;
    let (output_id, output_tier) = single_bag(output)?;
    (id == output_id && output_tier > tier).then_some(id)
}

fn recipe_permission(world: World<'_>, _player: Entity<'_>, input: &[u8], output: &[u8]) -> bool {
    tier_recipe_source(input, output).is_none_or(|id| {
        read(world).is_some_and(|store| store.canonical(id) == id && store.bags.contains_key(&id))
    })
}

fn carried_upgrades(world: World<'_>, host: &Host, cooking: bool, now: u64) {
    let mut carriers = HashMap::<u64, Option<(Owner, u8)>>::new();
    for entity_id in host.entities.players(world) {
        host.entities.with_entity(world, entity_id, |entity| {
            let Some(owner) = Owner::capture(entity) else {
                return;
            };
            for slot in 0..=40 {
                if entity
                    .player_inventory_item(slot)
                    .as_deref()
                    .and_then(tier)
                    .is_none()
                {
                    continue;
                }
                let Some(raw) = entity.player_inventory_stack(slot) else {
                    continue;
                };
                let Some((id, _)) = stack_bag(&raw) else {
                    continue;
                };
                let candidate = single_bag(&raw).map(|(_, tier)| (owner, tier));
                carriers
                    .entry(id)
                    .and_modify(|value| *value = None)
                    .or_insert(candidate);
            }
        });
    }
    for (id, candidate) in carriers {
        let Some((owner, tier)) = candidate else {
            continue;
        };
        host.entities.with_entity(world, owner.entity, |entity| {
            if !owner.matches(entity) || !has_unique_loaded_carrier(world, entity, id, tier) {
                return;
            }
            let _ = complete_held_tier(world, host, entity, id, tier);
            if !nerfs::active_carrier(entity, id, tier) {
                return;
            }
            xp::tick(world, entity, id, tier);
            feeding::tick(world, entity, id, tier, now);
            alchemy::tick(world, entity, id, tier, now);
            pump::tick(world, entity, id, tier, now);
            let closed = closed_root(host, entity, id);
            if closed == Some(true) {
                tick_closed_containers(world, host, entity, id, tier, now);
            }
            let xp = if cooking && closed == Some(false) {
                host.transfers.snapshot(entity).map_or(0, |snapshot| {
                    tick_cooking(world, host, owner, id, tier, None, Some(&snapshot))
                })
            } else {
                0
            };
            if xp > 0
                && let Some(player) = entity.as_player()
            {
                let p = player.position();
                let _ = host.mobs.award_experience(world, [p.x, p.y, p.z], xp);
            }
        });
    }
}

fn tick_placed_processing(world: World<'_>, host: &Host, now: u64) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Ok(_lock) = STORE_LOCK.lock() else {
        return;
    };
    let Some(mut store) = read(world) else {
        return;
    };
    let mut changed = false;
    let mut open_cooking = Vec::new();
    for (id, placement) in store.placed.clone() {
        if placement.dimension != dimension || !pump::live_endpoint(world, &store, id, &placement) {
            continue;
        }
        let linked = store.group_view(id, 0);
        let canonical = store.canonical(id);
        let Ok(views) = ACTIVE.lock() else { return };
        let active_context = views.get(&id).map(|view| view.context);
        let active_page = active_context.map(|ctx| ctx.page);
        if linked.is_some()
            && views.values().any(|view| {
                view.context.root().0 != id && store.canonical(view.context.root().0) == canonical
            })
        {
            continue;
        }
        drop(views);
        if linked.is_some() && active_context.is_none() {
            let Ok(mut processed) = LINKED_PROCESSING.lock() else {
                return;
            };
            let server_tick = moddedmc_api::tick_count();
            if processed.0 != server_tick {
                processed.0 = server_tick;
                processed.1.clear();
            }
            if !processed.1.insert(canonical) {
                continue;
            }
        }
        if now.is_multiple_of(20)
            && let Some(ctx) = active_context
            && ctx.placed.is_some()
        {
            open_cooking.push(ctx);
        }
        // A child view shares the parent's admission. Never independently
        // mutate that archive while its native projection is open.
        if active_context.is_some_and(|ctx| ctx.parent.is_some() || ctx.link.is_some()) {
            continue;
        }
        let mut members = if linked.is_some() {
            vec![canonical]
        } else {
            inception::members(&store, id)
        };
        members.retain(|&member| {
            member == canonical
                || (no_foreign_carrier(world, None, member)
                    && ACTIVE
                        .lock()
                        .is_ok_and(|views| !views.contains_key(&member)))
        });
        for member in inception::upgrade_bags(&members) {
            let mut cook = false;
            if let Some(bag) = store.bags.get_mut(&member) {
                let page = (member == id).then_some(active_page).flatten();
                changed |= battery::process_bag_except(bag, page.and_then(battery::index))
                    | tank::process_bag_except(bag, now, page.and_then(tank::index));
                if member != id || active_page.is_none() {
                    changed |= processing::automatic_compaction(world, bag);
                    if now.is_multiple_of(20)
                        && bag.infinity() == 0
                        && !active_page.is_some_and(cooking_projection_page)
                    {
                        changed |= processing::filtered_void(bag);
                        cook = true;
                    }
                }
            }
            if cook {
                changed |=
                    processing::smelting_tick_ordered(world, &mut store, member, &members, 20);
            }
        }
    }
    if changed {
        write(world, &store);
    }
    drop(_lock);
    // Live menus must publish cooking slot changes through the native menu
    // transaction, never by independently rewriting the backing archive.
    for ctx in open_cooking {
        let (root, tier) = ctx.root();
        tick_cooking(world, host, ctx.owner, root, tier, Some(ctx), None);
    }
}

fn tick_closed_containers(
    world: World<'_>,
    host: &Host,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    now: u64,
) -> Option<bool> {
    let _lock = STORE_LOCK.try_lock().ok()?;
    if ACTIVE.lock().ok()?.contains_key(&id) {
        return None;
    }
    let mut store = read(world)?;
    if store.root_lockout(id, tier).is_some() {
        return None;
    }
    let snapshot = host.transfers.snapshot(entity)?;
    if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return None;
    }
    let linked = store.group_view(id, tier);
    let members = if let Some(view) = linked {
        // A different endpoint may have an open menu over the same archive.
        // Do not change its slot preimages through a closed endpoint.
        if ACTIVE
            .lock()
            .ok()?
            .values()
            .any(|active| store.canonical(active.context.root().0) == view.canonical)
        {
            return None;
        }
        let mut processed = LINKED_PROCESSING.lock().ok()?;
        let server_tick = moddedmc_api::tick_count();
        if processed.0 != server_tick {
            processed.0 = server_tick;
            processed.1.clear();
        }
        if !processed.1.insert(view.canonical) {
            return Some(false);
        }
        vec![view.canonical]
    } else {
        let mut members = inception::held_members(&store, id, &snapshot);
        members.retain(|&member| {
            member == id
                || (no_foreign_carrier(world, Some(entity.id()), member)
                    && ACTIVE
                        .lock()
                        .is_ok_and(|views| !views.contains_key(&member)))
        });
        members
    };
    // Transfers stay within the same archive record, so no external participant
    // needs a separate commit. Nested upgrades tick with the parent's carrier.
    let mut changed = false;
    let mut xp = 0u32;
    for member in inception::upgrade_bags(&members) {
        let bag = store.bags.get_mut(&member)?;
        changed |= battery::process_bag(bag)
            | tank::process_bag(bag, now)
            | processing::automatic_compaction(world, bag);
        if now.is_multiple_of(20) && bag.infinity() == 0 {
            changed |= processing::filtered_void(bag);
            let (cooked, earned) = if member == id && linked.is_none() {
                processing::cooking_tick(world, bag, 20)
            } else {
                (false, 0)
            };
            changed |= cooked;
            xp = xp.saturating_add(earned);
            changed |= processing::smelting_tick_ordered(world, &mut store, member, &members, 20);
            if member != id || linked.is_some() {
                let (cooked, earned) =
                    processing::cooking_tick(world, store.bags.get_mut(&member)?, 20);
                changed |= cooked;
                xp = xp.saturating_add(earned);
            }
        }
    }
    let committed = changed && write(world, &store);
    drop(_lock);
    if committed
        && xp > 0
        && let Some(player) = entity.as_player()
    {
        let p = player.position();
        let _ = host.mobs.award_experience(world, [p.x, p.y, p.z], xp);
    }
    Some(committed)
}

fn tick(world: World<'_>, now: u64, events: &[content::ContentEvent]) {
    placed_transfer::reconcile_orientation(world, now, events);
    placed_transfer::retire_sessions(world, events);
    if now.is_multiple_of(5) {
        retire_linked_sessions(world);
    }
    everlasting::tick(world, now);
    mob_catcher::tick_capture(world);
    restock::tick(world);
    jukebox::tick(world, now);
    battery::tick(world);
    tank::tick(world, now);
    let jobs = if let Ok(mut pending) = PENDING.lock() {
        if pending.is_empty() {
            Vec::new()
        } else {
            let keys: Vec<_> = pending
                .keys()
                .filter(|k| k.0 == world.id())
                .copied()
                .collect();
            keys.into_iter()
                .filter_map(|key| pending.remove(&key))
                .collect::<Vec<_>>()
        }
    } else {
        return;
    };
    if let Some(host) = HOST.get() {
        for (owner, request) in jobs {
            host.entities.with_entity(world, owner.entity, |e| {
                if !owner.matches(e) {
                    return false;
                }
                let request = match request {
                    OpenRequest::Place { position, raw, facing, waterlogged, expected_state, creative } => {
                        return placed_transfer::place_held(world, e, position, &raw, facing, waterlogged, expected_state, creative);
                    }
                    OpenRequest::Pickup { position, state, incarnation, selected } => {
                        return placed_transfer::pickup_observed(world, e, position, state, incarnation, selected);
                    }
                    OpenRequest::Fresh { raw, tier } => {
                        let Some(bag) = transfers::initialize_held(world, e, &raw, tier) else {
                            if let Some(player) = e.as_player() {
                                player.action_bar("Backpack carrier changed or could not be initialized. Try again.");
                            }
                            return false;
                        };
                        OpenRequest::Root { bag, tier }
                    }
                    OpenRequest::TankCursor { context, cursor } => {
                        return tank::exchange_cursor(world, e, context, &cursor);
                    }
                    OpenRequest::XpExchange { context, slot, tag } => {
                        return xp::exchange(world, e, context, slot, tag);
                    }
                    OpenRequest::ReleaseMob { context, uuid } => {
                        if !mob_catcher::release_from_menu(world, e, context, uuid) {
                            return false;
                        }
                        OpenRequest::From { context, destination: Destination::Page(context.page) }
                    }
                    request => request,
                };
                open(world, e, owner, request, now)
            });
        }
        refresh_capability_views(world, host, now);
        alchemy::finish_due(world, now);
        nerfs::tick(world, host, now);
        let (has_bags, has_placed) = store_summary(world);
        if now.is_multiple_of(5) {
            carried_upgrades(world, host, now.is_multiple_of(20), now);
            if has_placed {
                feeding::tick_placed(world, now);
                alchemy::tick_placed(world, now);
                pump::tick_placed(world, now);
                xp::tick_placed(world);
                tick_placed_processing(world, host, now);
            }
            if has_bags {
                transfers::tick(world, host);
            }
            if has_placed || display::has_live() {
                display::tick(world);
            }
        }
        if now.is_multiple_of(10) && has_bags {
            transfers::tick_magnets(world, host, now);
        }
        if has_placed {
            transfers::tick_placed_magnets(world, host, now);
        }
    }
}
fn use_item(event: &mut UseItem<'_>) -> UseResult {
    let Some(tier) = tier(event.item) else {
        return UseResult::Pass;
    };
    let Some(entity) = event.player else {
        return UseResult::Fail;
    };
    if !entity.player_item_ready(event.item, 0) {
        return UseResult::Fail;
    }
    let Some(owner) = Owner::capture(entity) else {
        return UseResult::Fail;
    };
    let Some(player) = entity.as_player() else {
        return UseResult::Fail;
    };
    let Some(raw) = event.stack.read() else {
        player.action_bar("Backpack carrier could not be read.");
        return UseResult::Fail;
    };
    let Some((actual_tier, identity)) = carrier(&raw) else {
        player.action_bar("Backpack carrier is malformed.");
        return UseResult::Fail;
    };
    if event.stack.count() != 1 || actual_tier != tier {
        player.action_bar("Backpack carrier is malformed.");
        return UseResult::Fail;
    }
    match identity {
        Identity::Existing(id) => queue_root(event.world, owner, id, tier),
        Identity::Fresh => {
            // The native held-stack callback owns its slot lock. Defer the
            // durable archive/player transaction until the staged use ends.
            queue(event.world, owner, OpenRequest::Fresh { raw, tier });
        }
    }
    UseResult::Success
}
fn first_openable_bag<T>(at: impl FnMut(u32) -> Option<T>) -> Option<T> {
    // PlayerInventoryProvider prepends handlers: armor, offhand, then main.
    [38, 40].into_iter().chain(0..36).find_map(at)
}
fn with_new_identity(raw: &[u8], id: u64) -> Option<Vec<u8>> {
    if id == 0 || carrier(raw)?.1 != Identity::Fresh {
        return None;
    }
    with_replaced_identity(raw, id)
}

fn with_replaced_identity(raw: &[u8], id: u64) -> Option<Vec<u8>> {
    if id == 0 {
        return None;
    }
    carrier(raw)?;
    let mut fields = stack_fields(raw)?;
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    // An explicit removal is replaced by the new custom data component.
    components.remove("!minecraft:custom_data");
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    mob_backpacks::clear_spawn_metadata(custom);
    custom.insert(
        "moddedmc:data".into(),
        Value::ByteArray(fastnbt::ByteArray::new(
            id.to_le_bytes().map(|b| b as i8).to_vec(),
        )),
    );
    fastnbt::to_bytes(&fields).ok()
}
const TOGGLE_KEYS: [&str; 5] = [
    "sophisticatedbackpacks:toggle_upgrade_1",
    "sophisticatedbackpacks:toggle_upgrade_2",
    "sophisticatedbackpacks:toggle_upgrade_3",
    "sophisticatedbackpacks:toggle_upgrade_4",
    "sophisticatedbackpacks:toggle_upgrade_5",
];

fn toggle_key_upgrade(bag: &mut Bag, index: usize) -> Option<bool> {
    let raw = bag.upgrades.get_mut(index)?.as_mut()?;
    let mut filter = filters::Filter::read(raw)?;
    filter.enabled = !filter.enabled;
    *raw = filter.write(raw)?;
    Some(filter.enabled)
}

fn toggle_upgrade_action(world: World<'_>, player: Entity<'_>, index: usize) {
    let Some((id, tier)) = first_openable_bag(|slot| {
        let raw = player.player_inventory_stack(slot)?;
        carrier(&raw)?;
        Some(single_bag(&raw))
    })
    .flatten() else {
        return;
    };
    let Some(host) = HOST.get() else { return };
    if !has_unique_loaded_carrier(world, player, id, tier)
        || closed_root(host, player, id) != Some(true)
    {
        return;
    }
    let result = (|| {
        let _lock = STORE_LOCK.lock().ok()?;
        let mut store = read(world)?;
        if store.root_lockout(id, tier).is_some() || !has_bag(player, id, tier) {
            return None;
        }
        let canonical = store.canonical(id);
        if ACTIVE
            .lock()
            .ok()?
            .keys()
            .any(|endpoint| store.canonical(*endpoint) == canonical)
        {
            return None;
        }
        let enabled = toggle_key_upgrade(store.bags.get_mut(&canonical)?, index)?;
        write(world, &store).then_some(enabled)
    })();
    if let (Some(requester), Some(enabled)) = (player.as_player(), result) {
        requester.action_bar(if enabled {
            "Upgrade enabled"
        } else {
            "Upgrade disabled"
        });
    }
}

fn key_action(world: World<'_>, player: Entity<'_>, action: &str, phase: u8) {
    if phase != player_actions::ACTION_PRESSED {
        return;
    }
    if action == "sophisticatedbackpacks:capture_mob" {
        if !restock::key_interact(world, player) {
            mob_catcher::capture_key(world, player, action, phase);
        }
        return;
    }
    if action == "sophisticatedbackpacks:inventory_interaction" {
        restock::key_interact(world, player);
        return;
    }
    if action == "sophisticatedbackpacks:tool_swap" {
        tool_swapper::key_swap(world, player);
        return;
    }
    if let Some(index) = TOGGLE_KEYS.iter().position(|key| *key == action) {
        toggle_upgrade_action(world, player, index);
        return;
    }
    if action != "sophisticatedbackpacks:open_backpack" {
        return;
    }
    let Some((slot, raw, tier, identity)) = first_openable_bag(|slot| {
        let raw = player.player_inventory_stack(slot)?;
        let (tier, identity) = carrier(&raw)?;
        Some((slot, raw, tier, identity))
    }) else {
        return;
    };
    open_player_slot(world, player, slot, &raw, tier, identity);
}

fn open_player_slot(
    world: World<'_>,
    player: Entity<'_>,
    slot: u32,
    raw: &[u8],
    tier: u8,
    identity: Identity,
) {
    let Some(owner) = Owner::capture(player) else {
        return;
    };
    if let Identity::Existing(bag) = identity {
        queue_root(world, owner, bag, tier);
        return;
    }
    let Some(requester) = player.as_player() else {
        return;
    };
    if let Some(bag) = transfers::initialize_slot(world, player, slot, raw, tier) {
        queue_root(world, owner, bag, tier);
    } else {
        requester.action_bar("Backpack carrier could not be updated. Try opening it again.");
    }
}

fn stack_fingerprint(stack: &Stack) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    stack.hash(&mut hash);
    hash.finish()
}

fn hover_action(
    world: World<'_>,
    player: Entity<'_>,
    action: &str,
    kind: Option<MenuKind>,
    inventory: u64,
    slot: u32,
    raw: &[u8],
) {
    if action != "sophisticatedbackpacks:open_backpack" {
        return;
    }
    if kind.is_none() && inventory == 0 {
        if !matches!(slot, 0..=35 | 38 | 40) {
            return;
        }
        let Some((tier, identity)) = carrier(raw) else {
            return;
        };
        if player
            .player_inventory_stack(slot)
            .is_some_and(|current| same_stack(&Some(current), &Some(raw.to_vec())))
        {
            open_player_slot(world, player, slot, raw, tier, identity);
        }
        return;
    }
    if KIND.get().copied() != kind || kind.is_none() {
        return;
    }
    let Some(owner) = Owner::capture(player) else {
        return;
    };
    let selection = ACTIVE.lock().ok().and_then(|views| {
        let view = views
            .values()
            .find(|view| view.context.menu == inventory && view.context.owner == owner)?;
        let context = view.context;
        if slot == u32::MAX || raw.is_empty() || carrier(raw).is_none() {
            return context.parent.map(|_| (context, Destination::Parent));
        }
        if context.parent.is_some()
            || context.link.is_some()
            || !context.inception
            || context.page >= UPGRADES
        {
            return None;
        }
        let slot = usize::try_from(slot).ok()?;
        let expected = view.displayed_child(context, slot)?;
        if !same_stack(expected, &Some(raw.to_vec())) {
            return None;
        }
        Some((
            context,
            Destination::HoveredChild(slot, stack_fingerprint(expected)),
        ))
    });
    if let Some((context, destination)) = selection
        && authorized_context(world, player, context)
    {
        queue(
            world,
            owner,
            OpenRequest::From {
                context,
                destination,
            },
        );
    }
}
fn defaults(
    carrier: &str,
    equippable: bool,
    fire_resistant: bool,
) -> Result<Vec<u8>, RegistrationError> {
    let mut components = HashMap::from([("minecraft:max_stack_size".to_string(), Value::Int(1))]);
    if fire_resistant {
        components.insert(
            "minecraft:damage_resistant".into(),
            Value::Compound(HashMap::from([(
                "types".into(),
                Value::String("#minecraft:is_fire".into()),
            )])),
        );
    }
    if equippable {
        components.insert(
            "minecraft:equippable".into(),
            Value::Compound(HashMap::from([
                ("slot".into(), Value::String("chest".into())),
                (
                    "asset_id".into(),
                    Value::String("sophisticatedbackpacks:backpack".into()),
                ),
                (
                    "equip_sound".into(),
                    Value::String("minecraft:item.armor.equip_leather".into()),
                ),
            ])),
        );
    }
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(carrier.into())),
        ("components", Value::Compound(components)),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}
struct Backpacks;
impl Mod for Backpacks {
    fn command(&self, tag: u64, command: moddedmc_api::Command<'_>) -> i32 {
        if tag >= recovery::LIST {
            return recovery::command(tag, &command);
        }
        let (Some(player), Some(host), Ok(commands), Ok(content)) = (
            command.player,
            HOST.get(),
            moddedmc_api::commands::require(),
            content::require(),
        ) else {
            return 0;
        };
        let Some(world) = content.command_world(&command) else {
            return 0;
        };
        let Some(index) = commands
            .integer(&command, "slot")
            .and_then(|slot| usize::try_from(slot - 1).ok())
            .filter(|&slot| slot < usize::from(MAX_UPGRADES))
        else {
            return 0;
        };
        let name = match tag {
            0 => None,
            1 => {
                let Some(name) = commands
                    .string(&command, "text")
                    .filter(|name| processing::valid_anvil_name(name))
                else {
                    command.reply("Use a name of at most 50 characters without control codes.");
                    return 0;
                };
                Some(name)
            }
            2 => Some(String::new()),
            _ => return 0,
        };
        let mut outcome = Err("Hold the backpack containing the anvil upgrade.");
        for entity_id in host.entities.players(world) {
            let Some(result) = host
                .entities
                .with_entity(world, entity_id, |entity| {
                    if !entity
                        .as_player()
                        .is_some_and(|p| p.name() == player.name())
                    {
                        return None;
                    }
                    Some((|| {
                        let (id, tier) = entity
                            .player_selected_slot()
                            .and_then(|slot| entity.player_inventory_stack(slot))
                            .as_deref()
                            .and_then(single_bag)
                            .ok_or("Hold the backpack containing the anvil upgrade.")?;
                        if !has_bag(entity, id, tier) || closed_root(host, entity, id) != Some(true)
                        {
                            return Err("Close the backpack menu and hold its unique carrier.");
                        }
                        let _lock = STORE_LOCK
                            .lock()
                            .map_err(|_| "Backpack storage is unavailable.")?;
                        if ACTIVE
                            .lock()
                            .map_err(|_| "Backpack menu is unavailable.")?
                            .contains_key(&id)
                        {
                            return Err("Close the backpack menu first.");
                        }
                        let mut store = read(world).ok_or("Backpack storage is unavailable.")?;
                        if let Some(message) = store.root_lockout(id, tier) {
                            return Err(message);
                        }
                        if store.group_view(id, tier).is_some() {
                            return Err("Anvil upgrades require an unlinked backpack.");
                        }
                        let raw = store
                            .bags
                            .get_mut(&id)
                            .and_then(|bag| bag.upgrades.get_mut(index))
                            .and_then(Option::as_mut)
                            .ok_or("No anvil upgrade in that upgrade slot.")?;
                        let mut state = processing::Anvil::decode(raw)
                            .ok_or("No anvil upgrade in that upgrade slot.")?;
                        if state.slots[0].is_none() {
                            return Err("Put an item in the anvil base slot first.");
                        }
                        state.name = name.clone();
                        *raw = state
                            .encode(raw)
                            .ok_or("Anvil state could not be encoded.")?;
                        if !write(world, &store) {
                            return Err("Anvil name could not be saved.");
                        }
                        Ok(())
                    })())
                })
                .flatten()
            else {
                continue;
            };
            outcome = result;
            break;
        }
        match outcome {
            Ok(()) => {
                command.reply("Anvil name saved. Reopen the anvil upgrade to see the result.");
                1
            }
            Err(message) => {
                command.reply(message);
                0
            }
        }
    }
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_sneak_use()?;
        player_transactions::require_player_custody()?;
        moddedmc_api::block_output::require()?.require_protection()?;
        player_transactions::require_archive_cell_transfers()?;
        player_transactions::require_archive_placement_transfers()?;
        interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
        content::require()?.require_extension(content::WorldExtension::ContentEntityTransaction)?;
        content::require()?.require_extension(content::WorldExtension::Dimension)?;
        content::require()?.require_extension(content::WorldExtension::DescribeState)?;
        content::require()?.require_extension(content::WorldExtension::BlockEntities)?;
        interaction::require()?.require_extension(InteractionExtension::PreActions)?;
        content::require()?.require_extension(content::WorldExtension::Survival)?;
        content::require()?.require_extension(content::WorldExtension::MovementProperties)?;
        content::require()?.require_extension(content::WorldExtension::DimensionMinimumY)?;
        moddedmc_api::stacks::require_inspection()?;
        interaction::require_consumable_finish()?;
        interaction::require_durable_consumable()?;
        interaction::require_food_archive()?;
        interaction::require_durable_potion()?;
        moddedmc_api::fluid_world::require_tick_control()?;
        moddedmc_api::services::fluid_handlers::require()?;
        moddedmc_api::commands::require()?;
        moddedmc_api::resources::require()?;
        moddedmc_api::container_loot::require()?.require_tables()?;
        let crafting = crafting::require()?;
        crafting.require_anvil()?;
        crafting.require_cooking()?;
        crafting.require_smithing_menu_ingredient()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        entities.require_extension(EntitiesExtension::ItemLoss)?;
        entities.require_extension(EntitiesExtension::ItemExplosionImmunity)?;
        entities.require_extension(EntitiesExtension::Carriers)?;
        entities.require_extension(EntitiesExtension::Data)?;
        entities.require_extension(EntitiesExtension::WaterContact)?;
        entities.require_extension(EntitiesExtension::PlayerActivity)?;
        entities.require_extension(EntitiesExtension::Players)?;
        entities.require_extension(EntitiesExtension::MayBuild)?;
        entities.require_extension(EntitiesExtension::ScoreboardTags)?;
        let mobs = mobs::require()?;
        let effects = effects::require()?;
        effects.require_orb_debit()?;
        effects.require_entity_audio()?;
        mobs.require_extension(MobsExtension::Taming)?;
        interaction::require()?.require_extension(InteractionExtension::ImmediateItemUse)?;
        interaction::require()?.require_extension(InteractionExtension::BlockUse)?;
        interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
        interaction::require()?.require_extension(InteractionExtension::ExplosionBlocks)?;
        interaction::require()?.require_extension(InteractionExtension::RecipeTaken)?;
        interaction::require()?.require_extension(InteractionExtension::RecipePermission)?;
        interaction::require()?.require_extension(InteractionExtension::RecipeDropped)?;
        interaction::require()?.require_extension(InteractionExtension::ExplosionResistance)?;
        mob_catcher::configure()?;
        moddedmc_api::containers::require()?;
        items::require_defaults()?;
        player_actions::require()?;
        player_transactions::require()?.require_equipment()?;
        let menus = inventory_menu::require_managed()?;
        menus.require_limits()?;
        menus.require_infinity()?;
        menus.require_conversion()?;
        inventory_menu::require_before_slots()?;
        inventory_menu::require_durable_checkpoint()?;
        let cursor = inventory_menu::require_cursor()?;
        let stacks = moddedmc_api::stacks::require()?;
        stacks.require_extension(moddedmc_api::stacks::StacksExtension::Match)?;
        stacks.require_extension(moddedmc_api::stacks::StacksExtension::Component)?;
        moddedmc_api::text_localization::require()?;
        moddedmc_api::stacks::require_displays()?;
        let tags = moddedmc_api::tags::require()?;
        let _ = HOST.set(Host {
            entities,
            mobs,
            effects,
            menus,
            screens: moddedmc_api::native_screen::require()?,
            cursor,
            stacks,
            ground: moddedmc_api::stacks::require_ground_entities()?,
            ground_placed: moddedmc_api::stacks::require_journaled_ground_placed()?,
            ground_item_custody: moddedmc_api::stacks::require_journaled_ground_item_custody()?,
            ground_custody: moddedmc_api::stacks::require_journaled_ground_custody()?,
            tags,
            saved: saved_data::require()?,
            transfers: player_transactions::require_archive_transfers()?,
        });
        inception::configure();
        tier_config::configure();
        storage_config::configure();
        automation::configure();
        carried_storage::configure();
        nerfs::configure();
        tank::configure();
        pump::configure();
        xp::configure();
        processing::configure();
        magnet::configure();
        filters::configure();
        battery::configure();
        jukebox::configure();
        stack_effects::configure();
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        use moddedmc_api::commands::{self, Argument, Node};
        recovery::register(reg)?;
        if let Ok(lifecycle) =
            moddedmc_api::lifecycle::require().and_then(|hooks| hooks.require_config_reload())
        {
            lifecycle.on_config_reload(reg, stack_effects::reload)?;
        }
        commands::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "backpackanvil",
                "Set the held backpack's anvil name",
                0,
                &[
                    Node {
                        parent: None,
                        name: "name",
                        argument: Argument::Literal,
                        tag: None,
                    },
                    Node {
                        parent: Some(0),
                        name: "slot",
                        argument: Argument::Integer {
                            min: 1,
                            max: i32::from(MAX_UPGRADES),
                        },
                        tag: Some(0),
                    },
                    Node {
                        parent: Some(1),
                        name: "text",
                        argument: Argument::String,
                        tag: Some(1),
                    },
                    Node {
                        parent: None,
                        name: "clear",
                        argument: Argument::Literal,
                        tag: None,
                    },
                    Node {
                        parent: Some(3),
                        name: "slot",
                        argument: Argument::Integer {
                            min: 1,
                            max: i32::from(MAX_UPGRADES),
                        },
                        tag: Some(2),
                    },
                ],
            )?;
        moddedmc_api::container_loot::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register_tables(reg, loot::tables)?;
        let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
        let _ = KEY.set(host.saved.register(reg, "backpacks")?);
        placed_transfer::register(reg)?;
        battery_external::register(reg)?;
        automation::register(reg)?;
        carried_storage::register(reg)?;
        let hooks = player_transactions::require_transfer_hooks()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        hooks.on_pickup(reg, transfers::pickup)?;
        hooks.on_block_pick_journaled(reg, transfers::journaled_block_pick)?;
        host.entities.on_item_loss(reg, item_loss)?;
        host.entities
            .on_item_explosion_immunity(reg, item_explosion_immunity)?;
        let interaction =
            interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        interaction.on_pre_mine(reg, tool_swapper::pre_mine)?;
        interaction.on_pre_attack(reg, tool_swapper::pre_attack)?;
        interaction.on_explosion_blocks(reg, protect_placed_explosion)?;
        interaction.on_recipe_taken(reg, recipe_taken)?;
        interaction.on_recipe_permission(reg, recipe_permission)?;
        interaction.on_recipe_dropped(reg, recipe_dropped)?;
        interaction.on_explosion_resistance(reg, placed_explosion_resistance)?;
        let _ = KIND.set(
            host.menus
                .register(reg, changed, action, valid, accepts, route)?,
        );
        let item_defaults =
            items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
        let bag_defaults = defaults("minecraft:paper", true, false)?;
        let netherite_defaults = defaults("minecraft:paper", true, true)?;
        let upgrade_defaults = defaults("minecraft:paper", false, false)?;
        items::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_item(
                reg,
                &Item {
                    id: linked::LINKER,
                    display_name: "Ender Linker",
                    carrier: "minecraft:paper",
                    model: "minecraft:item/ender_eye",
                },
            )?;
        let base_defaults = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String("minecraft:paper".into())),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    Value::Int(16),
                )])),
            ),
        ]))
        .map_err(|_| RegistrationError::InvalidDefinition)?;
        item_defaults.add_item(
            reg,
            &Item {
                id: "sophisticatedbackpacks:upgrade_base",
                display_name: "Upgrade Base",
                carrier: "minecraft:paper",
                model: "minecraft:item/paper",
            },
            &base_defaults,
        )?;
        let upgrade_recipes: Vec<_> = UPGRADE_TRANSITIONS
            .iter()
            .map(|entry| format!("{RECIPE_NS}{}", entry.0))
            .collect();
        let dye_recipes = TIERS.map(|(name, _, _, _)| format!("{}{name}", dye::RECIPE_PREFIX));
        let recipe_ids: Vec<_> = TIER_RECIPES
            .iter()
            .copied()
            .chain(std::iter::once(NETHERITE_RECIPE))
            .chain(upgrade_recipes.iter().map(String::as_str))
            .chain(dye_recipes.iter().map(String::as_str))
            .collect();
        crafting::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .finish_recipes(reg, &recipe_ids, finish_recipe)?;
        for (id, name, _, _) in TIERS {
            item_defaults.add_item(
                reg,
                &Item {
                    id: &format!("{NS}{id}"),
                    display_name: name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/bundle",
                },
                if id == "netherite_backpack" {
                    &netherite_defaults
                } else {
                    &bag_defaults
                },
            )?;
        }
        mob_backpacks::register(reg)?;
        for id in UPGRADE_ITEMS {
            let name = id.replace('_', " ");
            item_defaults.add_item(
                reg,
                &Item {
                    id: &format!("{NS}{id}"),
                    display_name: &name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
                &upgrade_defaults,
            )?;
        }
        let plain_items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for id in CONVERSION_ITEMS {
            plain_items.add_item(
                reg,
                &Item {
                    id: &format!("{NS}{id}"),
                    display_name: &id.replace('_', " "),
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_tick(reg, tick)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_item(reg, use_item)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_pre_use_living(reg, mob_catcher::capture_click)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_pre_use_on_block(reg, |event| {
                // The SDK permits only one pre-use callback per mod. Preserve
                // container and mob interactions before falling back to placement.
                match mob_catcher::release(event) {
                    UseResult::Pass => match restock::use_on_block(event) {
                        UseResult::Pass => placed_transfer::placement_click(event),
                        result => result,
                    },
                    result => result,
                }
            })?;
        player_actions::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "sophisticatedbackpacks:capture_mob",
                "key.sophisticatedbackpacks.capture_mob",
                "key.keyboard.unknown",
                player_actions::ACTION_PRESSED,
                key_action,
            )?;
        player_actions::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add_hover(
                reg,
                "sophisticatedbackpacks:open_backpack",
                "key.sophisticatedbackpacks.open_backpack",
                "key.keyboard.b",
                player_actions::ACTION_PRESSED,
                key_action,
                hover_action,
            )?;
        let actions =
            player_actions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        actions.add(
            reg,
            "sophisticatedbackpacks:inventory_interaction",
            "key.sophisticatedbackpacks.inventory_interaction",
            "key.keyboard.c",
            player_actions::ACTION_PRESSED,
            key_action,
        )?;
        actions.add(
            reg,
            "sophisticatedbackpacks:tool_swap",
            "key.sophisticatedbackpacks.tool_swap",
            "key.keyboard.unknown",
            player_actions::ACTION_PRESSED,
            key_action,
        )?;
        for (index, key) in TOGGLE_KEYS.into_iter().enumerate() {
            actions.add(
                reg,
                key,
                &format!("key.sophisticatedbackpacks.toggle_upgrade_{}", index + 1),
                match index {
                    0 => "alt+key.keyboard.z",
                    1 => "alt+key.keyboard.x",
                    _ => "key.keyboard.unknown",
                },
                player_actions::ACTION_PRESSED,
                key_action,
            )?;
        }
        moddedmc_api::info("sophisticated_backpacks ready");
        Ok(())
    }
}
moddedmc_api::export_mod!(Backpacks);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_toggle_changes_only_supported_upgrade_slot() {
        let mut bag = Bag::new(3);
        bag.upgrades[0] = marker("sophisticatedbackpacks:pickup_upgrade");
        bag.upgrades[1] = marker("sophisticatedbackpacks:everlasting_upgrade");
        let protected = bag.upgrades[1].clone();
        assert_eq!(toggle_key_upgrade(&mut bag, 0), Some(false));
        assert!(
            !filters::Filter::read(bag.upgrades[0].as_deref().unwrap())
                .unwrap()
                .enabled
        );
        assert_eq!(toggle_key_upgrade(&mut bag, 0), Some(true));
        assert_eq!(toggle_key_upgrade(&mut bag, 1), None);
        assert_eq!(bag.upgrades[1], protected);
        assert_eq!(toggle_key_upgrade(&mut bag, 99), None);
    }
    #[test]
    fn smithing_rejects_malformed_or_stacked_carriers_and_preserves_identity() {
        let template = marker("minecraft:netherite_upgrade_smithing_template").unwrap();
        let ingot = marker("minecraft:netherite_ingot").unwrap();
        let base = identified("sophisticatedbackpacks:diamond_backpack", 7);
        let result = identified("sophisticatedbackpacks:netherite_backpack", 7);
        let changed = identified("sophisticatedbackpacks:netherite_backpack", 8);
        let finish = |base: &[u8], result: &[u8]| {
            finish_recipe(&Finish {
                recipe: NETHERITE_RECIPE,
                grid: vec![&template, base, &ingot],
                result,
            })
        };
        assert_eq!(finish(&base, &result).unwrap().result, result);
        assert!(finish(&base, &changed).is_none());
        let mut fields = stack_fields(&base).unwrap();
        fields.insert("count".into(), Value::Int(2));
        assert!(finish(&fastnbt::to_bytes(&fields).unwrap(), &result).is_none());
        let fresh = marker("sophisticatedbackpacks:diamond_backpack").unwrap();
        let fresh_out = marker("sophisticatedbackpacks:netherite_backpack").unwrap();
        assert!(finish(&fresh, &fresh_out).is_some());
        assert!(finish(&fresh, &result).is_none());
    }
    #[test]
    fn everlasting_explosion_immunity_requires_a_valid_identified_bag_with_the_upgrade() {
        let mut store = Store::default();
        let raw = identified("sophisticatedbackpacks:backpack", 1);
        store.bags.insert(1, Bag::new(0));
        assert!(!everlasting(&store, &raw));
        store.bags.get_mut(&1).unwrap().upgrades[0] =
            marker("sophisticatedbackpacks:magnet_upgrade");
        assert!(!everlasting(&store, &raw));
        store.bags.get_mut(&1).unwrap().upgrades[0] =
            marker("sophisticatedbackpacks:everlasting_upgrade");
        assert!(everlasting(&store, &raw));
        assert!(!everlasting(
            &store,
            &identified("sophisticatedbackpacks:backpack", 2)
        ));
        assert!(!everlasting(
            &store,
            &marker("sophisticatedbackpacks:backpack").unwrap()
        ));
        let mut fields = stack_fields(&raw).unwrap();
        fields.insert("count".into(), Value::Int(2));
        assert!(!everlasting(&store, &fastnbt::to_bytes(&fields).unwrap()));
        store.bags.get_mut(&1).unwrap().upgrades.clear();
        assert!(!everlasting(&store, &raw));
    }
    #[test]
    fn tier_recipe_permission_identifies_only_the_upgraded_carrier() {
        let base = identified("sophisticatedbackpacks:backpack", 7);
        let upgrade = identified("sophisticatedbackpacks:iron_backpack", 7);
        assert_eq!(tier_recipe_source(&base, &upgrade), Some(7));
        assert_eq!(tier_recipe_source(&base, &base), None);
        assert_eq!(tier_recipe_source(&upgrade, &base), None);
        assert_eq!(
            tier_recipe_source(
                &base,
                &identified("sophisticatedbackpacks:iron_backpack", 8)
            ),
            None
        );
    }

    #[test]
    fn upgrade_recipe_transitions_keep_components_and_match_resource_ids() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/data/sophisticated-backpacks/recipe");
        for &(recipe, input, output) in UPGRADE_TRANSITIONS {
            let source_id = format!("{NS}{input}");
            let result_id = format!("{NS}{output}");
            let recipe_id = format!("{RECIPE_NS}{recipe}");
            let resource: serde_json::Value = serde_json::from_slice(
                &std::fs::read(root.join(format!("{recipe}.json"))).unwrap(),
            )
            .unwrap();
            assert_eq!(resource["type"], "minecraft:crafting_shaped");
            assert_eq!(resource["result"]["id"], result_id);
            assert!(
                resource["key"]
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|value| value == &source_id)
            );
            assert!(upgrade(&source_id) && upgrade(&result_id));
            let mut source = stack_fields(&marker(&source_id).unwrap()).unwrap();
            let patch = Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([("settings".into(), Value::Int(17))])),
            )]));
            source.insert("components".into(), patch.clone());
            let source = fastnbt::to_bytes(&source).unwrap();
            let result = marker(&result_id).unwrap();
            let finished = finish_recipe(&Finish {
                recipe: &recipe_id,
                grid: vec![&source],
                result: &result,
            })
            .unwrap();
            assert_eq!(
                single_item_id(&finished.result).as_deref(),
                Some(result_id.as_str())
            );
            assert_eq!(
                stack_fields(&finished.result).unwrap().get("components"),
                Some(&patch)
            );
            assert!(
                finish_recipe(&Finish {
                    recipe: &recipe_id,
                    grid: vec![&source, &source],
                    result: &result,
                })
                .is_none()
            );
            assert!(
                finish_recipe(&Finish {
                    recipe: &recipe_id,
                    grid: vec![&result],
                    result: &result,
                })
                .is_none()
            );
        }
    }
    #[test]
    fn all_shipped_recipe_outputs_and_mod_ingredients_are_registered() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/data");
        let registered = |id: &str| {
            tier(id).is_some()
                || upgrade(id)
                || id == "sophisticatedbackpacks:upgrade_base"
                || id
                    .strip_prefix(NS)
                    .is_some_and(|name| CONVERSION_ITEMS.contains(&name))
        };
        let mut names = std::collections::HashSet::new();
        for namespace in ["sophisticated-backpacks", "sophisticatedbackpacks"] {
            for entry in std::fs::read_dir(root.join(namespace).join("recipe")).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                    continue;
                }
                assert!(
                    names.insert(path.file_stem().unwrap().to_owned()),
                    "duplicate recipe {path:?}"
                );
                let recipe: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                assert!(
                    registered(recipe["result"]["id"].as_str().unwrap()),
                    "{path:?}"
                );
                for id in recipe["key"]
                    .as_object()
                    .into_iter()
                    .flat_map(|key| key.values())
                    .filter_map(serde_json::Value::as_str)
                {
                    if id.starts_with(NS) {
                        assert!(registered(id), "unregistered ingredient {id} in {path:?}");
                    }
                }
            }
        }
        assert_eq!(names.len(), 76 + TIERS.len());
        for (name, _, _, _) in TIERS {
            assert!(names.contains(std::ffi::OsStr::new(&format!("dye_{name}"))));
        }
        for item in CONVERSION_ITEMS {
            assert!(!upgrade(&format!("{NS}{item}")));
            assert!(names.contains(std::ffi::OsStr::new(item)));
        }
    }
    #[test]
    fn netherite_defaults_preserve_equipment_and_add_fire_resistance() {
        let ordinary = stack_fields(&defaults("minecraft:paper", true, false).unwrap()).unwrap();
        let resistant = stack_fields(&defaults("minecraft:paper", true, true).unwrap()).unwrap();
        let Value::Compound(mut components) = resistant["components"].clone() else {
            panic!("missing components");
        };
        assert_eq!(
            components.remove("minecraft:damage_resistant"),
            Some(Value::Compound(HashMap::from([(
                "types".into(),
                Value::String("#minecraft:is_fire".into())
            )])))
        );
        assert_eq!(ordinary["components"], Value::Compound(components));
    }
    #[test]
    fn worn_backpacks_have_equipment_assets_and_all_tier_models() {
        let defaults = stack_fields(&defaults("minecraft:paper", true, false).unwrap()).unwrap();
        let Value::Compound(components) = &defaults["components"] else {
            panic!("missing components");
        };
        let Value::Compound(equippable) = &components["minecraft:equippable"] else {
            panic!("missing equippable");
        };
        assert_eq!(
            equippable["asset_id"],
            Value::String("sophisticatedbackpacks:backpack".into())
        );
        let armor: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/assets/sophisticatedbackpacks/moddedmc/armor.json"
        ))
        .unwrap();
        let parts: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/assets/sophisticatedbackpacks/moddedmc/display_parts.json"
        ))
        .unwrap();
        for (name, _, _, _) in TIERS {
            let definition = &armor[name];
            assert_eq!(definition["items"][1], format!("{NS}{name}"));
            for part in definition["item_parts"].as_array().unwrap() {
                let id = part["model"].as_str().unwrap();
                let name = id
                    .strip_prefix("sophisticatedbackpacks:moddedmc/parts/")
                    .unwrap();
                assert!(parts[name]["model"]["model"].is_string());
            }
        }
    }
    #[test]
    fn gold_backpack_extends_piglin_safe_armor() {
        let tag: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/minecraft/tags/item/piglin_safe_armor.json"
        ))
        .unwrap();
        assert_eq!(
            tag,
            serde_json::json!({
                "replace": false,
                "values": ["sophisticatedbackpacks:gold_backpack"]
            })
        );
        assert!(tier("sophisticatedbackpacks:gold_backpack").is_some());
    }
    fn select_current_child(
        store: &mut Store,
        ctx: Context,
        slot: usize,
    ) -> Result<(u64, u8, Parent, bool), &'static str> {
        let expected = store
            .bags
            .get(&ctx.bag)
            .and_then(|bag| {
                bag.items
                    .get(usize::from(ctx.selector_page().unwrap()) * PAGE_SIZE + slot)
            })
            .cloned()
            .flatten();
        store.select_child(ctx, slot, &expected)
    }
    fn owner(entity: i32) -> Owner {
        Owner {
            entity,
            uuid: [7; 16],
        }
    }
    #[test]
    fn stale_owner_cannot_reuse_menu_identity() {
        let ctx = Context {
            bag: 1,
            owner: owner(7),
            tier: 0,
            page: 0,
            menu: 9,
            slots: 27,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let decoded: Context = serde_json::from_slice(&serde_json::to_vec(&ctx).unwrap()).unwrap();
        assert!(decoded == ctx);
        assert!(ctx.owns_change(9, [7; 16]));
        assert!(!ctx.owns_change(9, [8; 16]));
        assert!(!ctx.owns_change(10, [7; 16]));
        assert!(
            ctx.owner
                != Owner {
                    entity: 7,
                    uuid: [8; 16]
                }
        );
        assert!(ctx.owner != owner(8));
    }
    #[test]
    fn key_open_prioritizes_chest_then_offhand_then_main_inventory() {
        let mut carried = HashMap::from([(0, (1, 0)), (40, (2, 1)), (38, (3, 2))]);
        assert_eq!(
            first_openable_bag(|slot| carried.get(&slot).copied()),
            Some((3, 2))
        );
        carried.remove(&38);
        assert_eq!(
            first_openable_bag(|slot| carried.get(&slot).copied()),
            Some((2, 1))
        );
        carried.remove(&40);
        assert_eq!(
            first_openable_bag(|slot| carried.get(&slot).copied()),
            Some((1, 0))
        );
        carried.remove(&0);
        assert_eq!(first_openable_bag(|slot| carried.get(&slot).copied()), None);
    }
    #[test]
    fn new_identity_preserves_components_and_never_replaces_existing_identity() {
        let id = "sophisticatedbackpacks:copper_backpack";
        let mut fields = stack_fields(&identified(id, 42)).unwrap();
        let Value::Compound(components) = fields.get_mut("components").unwrap() else {
            panic!("missing components");
        };
        let Value::Compound(custom) = components.get_mut("minecraft:custom_data").unwrap() else {
            panic!("missing custom data");
        };
        custom.remove("moddedmc:data");
        let raw = fastnbt::to_bytes(&fields).unwrap();
        let replacement = with_new_identity(&raw, 43).unwrap();
        assert_eq!(stack_bag(&replacement), Some((43, 1)));
        assert_eq!(
            custom_data(&replacement).unwrap().get("other"),
            Some(&Value::Int(42))
        );
        assert!(with_new_identity(&replacement, 44).is_none());
        assert!(with_new_identity(&raw, 0).is_none());
        assert!(with_new_identity(&marker("minecraft:stone").unwrap(), 43).is_none());
        fields.insert("count".into(), Value::Int(2));
        assert!(with_new_identity(&fastnbt::to_bytes(&fields).unwrap(), 43).is_none());
    }
    #[test]
    fn malformed_identity_cannot_be_opened_nested_or_crafted() {
        let id = "sophisticatedbackpacks:backpack";
        let child = identified(id, 2);
        let output = marker("sophisticatedbackpacks:copper_backpack").unwrap();
        let mut root = Bag::new(0);
        root.upgrades[0] = marker(INCEPTION);
        let mut store = Store::default();
        store.bags.insert(1, root);
        store.bags.insert(2, Bag::new(0));
        let ctx = Context {
            bag: 1,
            owner: owner(7),
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let selector = Context {
            page: SELECTOR,
            ..ctx
        };
        let mut invalid = Vec::new();
        for data in [
            Value::ByteArray(fastnbt::ByteArray::new(vec![])),
            Value::ByteArray(fastnbt::ByteArray::new(vec![0; 8])),
            Value::ByteArray(fastnbt::ByteArray::new(vec![1; 7])),
            Value::ByteArray(fastnbt::ByteArray::new(vec![1; 9])),
            Value::String("not an identity".into()),
        ] {
            let mut fields = stack_fields(&child).unwrap();
            let Value::Compound(components) = fields.get_mut("components").unwrap() else {
                panic!("missing components");
            };
            let Value::Compound(custom) = components.get_mut("minecraft:custom_data").unwrap()
            else {
                panic!("missing custom data");
            };
            custom.insert("moddedmc:data".into(), data);
            invalid.push(fastnbt::to_bytes(&fields).unwrap());
        }
        let mut fields = stack_fields(&child).unwrap();
        fields.insert("components".into(), Value::Int(1));
        invalid.push(fastnbt::to_bytes(&fields).unwrap());
        let mut fields = stack_fields(&child).unwrap();
        let Value::Compound(components) = fields.get_mut("components").unwrap() else {
            panic!("missing components");
        };
        components.insert("minecraft:custom_data".into(), Value::Int(1));
        invalid.push(fastnbt::to_bytes(&fields).unwrap());
        let mut fields = stack_fields(&child).unwrap();
        let Value::Compound(components) = fields.get_mut("components").unwrap() else {
            panic!("missing components");
        };
        components.insert(
            "!minecraft:custom_data".into(),
            Value::Compound(HashMap::new()),
        );
        let conflicting = fastnbt::to_bytes(&fields).unwrap();
        assert_eq!(stack_bag(&conflicting), Some((2, 0)));
        assert!(!unique_carrier([child.clone(), conflicting.clone()], 2, 0));
        invalid.push(conflicting);
        for raw in invalid {
            assert_eq!(carrier(&raw), None);
            assert_eq!(
                first_openable_bag(|slot| match slot {
                    38 => carrier(&raw),
                    40 => carrier(&child),
                    _ => None,
                }),
                Some((0, Identity::Existing(2)))
            );
            assert!(with_new_identity(&raw, 3).is_none());
            assert!(!accepts_item(ctx, 0, &raw));
            assert!(
                finish_tier(&Finish {
                    recipe: TIER_RECIPES[0],
                    grid: vec![&raw],
                    result: &output,
                })
                .is_none()
            );
            let mut page = vec![None; 27];
            page[0] = Some(raw.clone());
            assert!(!store.valid_change(ctx, &page));
            store.bags.get_mut(&1).unwrap().items[0] = Some(raw);
            let before = serde_json::to_vec(&store).unwrap();
            assert!(select_current_child(&mut store, selector, 0).is_err());
            assert_eq!(serde_json::to_vec(&store).unwrap(), before);
            page[0] = None;
            assert!(store.valid_change(ctx, &page));
            store.bags.get_mut(&1).unwrap().items[0] = None;
        }
        assert_eq!(carrier(&child), Some((0, Identity::Existing(2))));
        let fresh = marker(id).unwrap();
        assert_eq!(carrier(&fresh), Some((0, Identity::Fresh)));
        let finished = finish_tier(&Finish {
            recipe: TIER_RECIPES[0],
            grid: vec![&fresh],
            result: &output,
        })
        .unwrap();
        assert_eq!(carrier(&finished.result), Some((1, Identity::Fresh)));
    }
    #[test]
    fn initializing_explicitly_removed_custom_data_replaces_only_that_patch() {
        let mut fields = stack_fields(&marker("sophisticatedbackpacks:backpack").unwrap()).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([
                (
                    "!minecraft:custom_data".into(),
                    Value::Compound(HashMap::new()),
                ),
                ("minecraft:repair_cost".into(), Value::Int(7)),
            ])),
        );
        let raw = fastnbt::to_bytes(&fields).unwrap();
        assert_eq!(carrier(&raw), Some((0, Identity::Fresh)));
        let replacement = with_new_identity(&raw, 5).unwrap();
        assert_eq!(carrier(&replacement), Some((0, Identity::Existing(5))));
        let mut fields = stack_fields(&replacement).unwrap();
        let Value::Compound(components) = fields.remove("components").unwrap() else {
            panic!("missing components");
        };
        assert!(!components.contains_key("!minecraft:custom_data"));
        assert_eq!(
            components.get("minecraft:repair_cost"),
            Some(&Value::Int(7))
        );
    }
    #[test]
    fn stacked_carriers_cannot_authorize_root_or_nested_storage() {
        let child = identified("sophisticatedbackpacks:backpack", 2);
        let mut fields = stack_fields(&child).unwrap();
        fields.insert("count".into(), Value::Int(2));
        let stacked = fastnbt::to_bytes(&fields).unwrap();
        assert_eq!(stack_bag(&stacked), Some((2, 0)));
        assert_eq!(single_bag(&stacked), None);
        assert!(unique_carrier([child.clone()], 2, 0));
        assert!(!unique_carrier([stacked.clone()], 2, 0));
        assert!(!unique_carrier([child.clone(), stacked.clone()], 2, 0));
        assert!(!unique_carrier([stacked.clone(), child], 2, 0));

        let mut store = Store::default();
        let mut root = Bag::new(0);
        root.upgrades[0] = marker(INCEPTION);
        store.bags.insert(1, root);
        store.bags.insert(2, Bag::new(0));
        let ctx = Context {
            bag: 1,
            owner: owner(7),
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let mut proposed = vec![None; 27];
        proposed[0] = Some(stacked.clone());
        assert!(!store.valid_change(ctx, &proposed));
        store.bags.get_mut(&1).unwrap().items[0] = Some(stacked);
        let selector = Context {
            page: SELECTOR,
            ..ctx
        };
        assert!(select_current_child(&mut store, selector, 0).is_err());
        let parent = Parent {
            bag: 1,
            tier: 0,
            slot: 0,
        };
        assert!(!store.accessible(2, 0, Some(parent)));
        assert!(!store.accessible(2, 0, None));
        // Existing malformed contents can still be removed.
        proposed[0] = None;
        assert!(store.valid_change(ctx, &proposed));
    }
    #[test]
    fn reservation_does_not_overwrite_saved_identity_after_reload() {
        let mut store = Store::default();
        let mut existing = Bag::new(0);
        existing.items[0] = marker("minecraft:diamond");
        store.bags.insert(9, existing);
        store.next = 2;
        let encoded = serde_json::to_vec(&store).unwrap();
        let mut restored: Store = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(restored.reserve(1), Some(10));
        assert_eq!(restored.reserve(2), Some(11));
        assert_eq!(restored.bags[&9].items[0], store.bags[&9].items[0]);
        assert!(restored.bags[&10].items.iter().all(Option::is_none));
        restored.next = u64::MAX;
        assert_eq!(restored.reserve(0), None);
    }
    #[test]
    fn dangling_references_survive_extraction_as_reserved_ids() {
        let mut store = Store::default();
        let mut root = Bag::new(3);
        root.upgrades[0] = marker(INCEPTION);
        root.items[45] = Some(identified("sophisticatedbackpacks:backpack", 40));
        let mut malformed =
            stack_fields(&identified("sophisticatedbackpacks:backpack", 50)).unwrap();
        malformed.insert("count".into(), Value::Int(2));
        root.upgrades[1] = Some(fastnbt::to_bytes(&malformed).unwrap());
        root.items[46] = marker("sophisticatedbackpacks:backpack");
        store.bags.insert(1, root);
        assert_eq!(store.next_id(), Some(51));
        let mut store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        assert_eq!(store.next, 50);
        let ctx = Context {
            bag: 1,
            owner: owner(1),
            tier: 3,
            page: SELECTOR + 1,
            menu: 1,
            slots: 36,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        assert!(select_current_child(&mut store, ctx, 0).is_err());
        // Remove both dangling carriers before allocating any identity.
        for (page, slot) in [(1, 0), (UPGRADES, 1)] {
            let mut slots = store.bags[&1].page(page).unwrap().to_vec();
            slots[slot] = None;
            assert!(store.valid_change(
                Context {
                    page,
                    slots: slots.len(),
                    ..ctx
                },
                &slots
            ));
            assert!(store.bags.get_mut(&1).unwrap().replace_page(page, &slots));
        }
        let mut store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        let (id, _, _, created) = select_current_child(&mut store, ctx, 1).unwrap();
        assert!(created);
        assert_eq!(id, 51);
        assert!(!store.bags.contains_key(&40));
        assert!(!store.bags.contains_key(&50));
        store.bags.get_mut(&1).unwrap().items[0] =
            Some(identified("sophisticatedbackpacks:backpack", u64::MAX));
        assert_eq!(store.reserve(0), None);
        assert!(!store.bags.contains_key(&u64::MAX));
    }
    #[test]
    fn root_lockout_explains_denials_without_changing_storage() {
        let mut store = Store::default();
        store.bags.insert(1, Bag::new(2));
        let mut invalid = Bag::new(0);
        invalid.items.pop();
        store.bags.insert(2, invalid);
        let mut parent = Bag::new(3);
        parent.upgrades[0] = marker(INCEPTION);
        parent.items[0] = Some(identified("sophisticatedbackpacks:backpack", 4));
        parent.items[1] = parent.items[0].clone();
        store.bags.insert(3, parent);
        store.bags.insert(4, Bag::new(0));
        let store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        let before = serde_json::to_vec(&store).unwrap();
        for (id, tier, expected) in [
            (
                99,
                0,
                Some("Backpack storage record is missing or unavailable."),
            ),
            (2, 0, Some("Backpack storage record is invalid.")),
            (
                1,
                0,
                Some("Backpack tier is lower than its saved storage tier."),
            ),
            (
                4,
                0,
                Some("Backpack storage is referenced by another stored carrier."),
            ),
            (1, 2, None),
            (1, 5, None),
            (3, 3, None),
        ] {
            assert_eq!(store.root_lockout(id, tier), expected);
            assert_eq!(store.accessible(id, tier, None), expected.is_none());
        }
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
    }
    #[test]
    fn placed_carrier_round_trip_rejects_carried_and_nested_views() {
        let mut store = Store::default();
        let mut bag = Bag::new(0);
        bag.items[0] = marker("minecraft:diamond");
        store.bags.insert(7, bag);
        let stack = identified("sophisticatedbackpacks:backpack", 7);
        let placed = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [10, 64, -20],
            facing: HorizontalFacing::South,
            waterlogged: true,
            stack,
        };
        store.placed.insert(7, placed.clone());
        let mut restored = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        assert_eq!(restored.placed.get(&7), Some(&placed));
        assert_eq!(restored.bags[&7].items[0], store.bags[&7].items[0]);
        assert_eq!(restored.next_id(), Some(8));
        assert!(!restored.accessible(7, 0, None));
        let ctx = Context {
            bag: 7,
            owner: owner(1),
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        assert!(!restored.valid_change(ctx, &vec![None; 27]));
        let placed_ctx = Context {
            placed: Some(placed_transfer::Session {
                position: placed.position,
                state: 1,
                incarnation: 1,
            }),
            ..ctx
        };
        for page in [
            0,
            UPGRADES,
            FILTER_PAGE,
            MEMORY_PAGE,
            NOSORT_PAGE,
            JUKEBOX_PAGE,
            processing::CRAFT_FIRST_PAGE,
            processing::STONE_FIRST_PAGE,
            processing::SMITH_FIRST_PAGE,
            processing::ANVIL_FIRST_PAGE,
            processing::cooking_tab(crafting::CookingKind::Smelting).0,
            tank::FIRST_PAGE,
            battery::FIRST_PAGE,
            xp::FIRST_PAGE,
            pump::FIRST_PAGE,
        ] {
            assert!(restored.valid_context(Context { page, ..placed_ctx }));
        }
        assert!(placed_destination_supported(
            SELECTOR,
            Destination::Child(0)
        ));
        assert!(!placed_destination_supported(0, Destination::Child(0)));
        assert!(placed_destination_supported(0, Destination::Parent));
        assert!(!restored.valid_context(Context {
            page: u8::MAX,
            ..placed_ctx
        }));
        for (page, action) in [
            (
                processing::CRAFT_FIRST_PAGE,
                Destination::CraftTake(processing::OutputTarget::Backpack),
            ),
            (processing::CRAFT_FIRST_PAGE, Destination::CraftRefill),
            (processing::CRAFT_FIRST_PAGE, Destination::CraftNext),
            (processing::STONE_FIRST_PAGE, Destination::StoneSelect(0)),
            (
                processing::STONE_FIRST_PAGE,
                Destination::StoneTake(processing::OutputTarget::Backpack),
            ),
            (processing::STONE_FIRST_PAGE, Destination::StoneRefill),
            (
                processing::SMITH_FIRST_PAGE,
                Destination::SmithTake(processing::OutputTarget::Backpack),
            ),
            (
                processing::ANVIL_FIRST_PAGE,
                Destination::AnvilTake(processing::OutputTarget::Cursor),
            ),
            (JUKEBOX_PAGE, Destination::Jukebox(jukebox::Control::Play)),
        ] {
            assert!(placed_destination_supported(page, action));
            assert!(!placed_destination_supported(0, action));
        }
        assert!(placed_destination_supported(0, Destination::Link));
        assert!(!placed_destination_supported(UPGRADES, Destination::Link));
        assert!(placed_page_supported(processing::PAGE));
        let mut parent = Bag::new(0);
        parent.upgrades[0] = marker(INCEPTION);
        restored.bags.insert(8, parent);
        let mut proposed = vec![None; 27];
        proposed[0] = Some(placed.stack.clone());
        assert!(!restored.valid_change(
            Context {
                bag: 8,
                inception: true,
                ..ctx
            },
            &proposed,
        ));
        restored.bags.get_mut(&7).unwrap().upgrades[0] = marker(INCEPTION);
        let child = identified("sophisticatedbackpacks:backpack", 9);
        restored.bags.insert(9, Bag::new(0));
        restored.bags.get_mut(&7).unwrap().items[1] = Some(child.clone());
        let selector = Context {
            page: SELECTOR,
            inception: true,
            ..placed_ctx
        };
        let (id, tier, parent, initialized) = restored
            .select_child(selector, 1, &Some(child.clone()))
            .unwrap();
        assert_eq!((id, tier, initialized), (9, 0, false));
        let child_ctx = Context {
            bag: id,
            tier,
            parent: Some(parent),
            ..placed_ctx
        };
        assert_eq!(child_ctx.root(), (7, 0));
        assert!(restored.valid_context(child_ctx));
        restored.bags.get_mut(&7).unwrap().items[2] = Some(child);
        assert!(!restored.valid_context(child_ctx));
        restored.bags.get_mut(&7).unwrap().items[2] = None;
        assert!(restored.valid_context(child_ctx));
        // Removing the ledger entry is safe only as part of the eventual
        // host's atomic block-to-item transfer. The same storage then opens.
        restored.placed.remove(&7);
        assert!(restored.accessible(7, 0, None));
        assert!(!restored.valid_context(placed_ctx));
        assert!(!restored.valid_context(child_ctx));
    }

    #[test]
    fn creative_placement_retains_original_and_clones_nested_storage() {
        let mut store = Store::default();
        let mut root = Bag::new(0);
        root.upgrades[0] = marker("sophisticatedbackpacks:inception_upgrade");
        root.items[0] = Some(identified("sophisticatedbackpacks:backpack", 8));
        let mut child = Bag::new(0);
        child.items[0] = marker("minecraft:diamond");
        store.bags.insert(7, root);
        store.bags.insert(8, child);
        let stack = identified("sophisticatedbackpacks:backpack", 7);
        let placement = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [3, 64, -8],
            facing: HorizontalFacing::East,
            waterlogged: false,
            stack: stack.clone(),
        };
        let mut slots = vec![Vec::new(); 41];
        slots[2] = stack;
        let (id, hand) = store
            .plan_placement_mode(placement, &slots, 2, &[], true)
            .unwrap();
        assert_eq!(hand, slots);
        assert_ne!(id, 7);
        assert_eq!(single_bag(&store.placed[&id].stack), Some((id, 0)));
        let (copy, _) = single_bag(store.bags[&id].items[0].as_ref().unwrap()).unwrap();
        assert_ne!(copy, 8);
        assert_eq!(store.bags[&copy].items[0], store.bags[&8].items[0]);
        assert_eq!(
            single_bag(store.bags[&7].items[0].as_ref().unwrap()),
            Some((8, 0))
        );
        assert!(Store::decode(&serde_json::to_vec(&store).unwrap()).is_some());
    }

    #[test]
    fn placement_and_pickup_plan_preserves_identity_contents_and_exact_hand() {
        let mut store = Store::default();
        let mut bag = Bag::new(0);
        let contents = marker("minecraft:diamond");
        bag.items[0] = contents.clone();
        bag.upgrades[0] = marker("sophisticatedbackpacks:pickup_upgrade");
        let original_bag = serde_json::to_value(&bag).unwrap();
        store.bags.insert(7, bag);
        let stack = identified("sophisticatedbackpacks:backpack", 7);
        let placement = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [3, 64, -8],
            facing: HorizontalFacing::East,
            waterlogged: true,
            stack: stack.clone(),
        };
        let mut slots = vec![Vec::new(); 41];
        slots[2] = stack.clone();
        slots[40] = stack.clone();
        let before = serde_json::to_vec(&store).unwrap();
        assert!(
            store
                .plan_placement(placement.clone(), &slots, 2, &[])
                .is_none()
        );
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
        slots[40].clear();
        assert!(
            store
                .plan_placement(placement.clone(), &slots, 2, &stack)
                .is_none()
        );
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
        let (id, empty_hand) = store
            .plan_placement(placement.clone(), &slots, 2, &[])
            .unwrap();
        assert_eq!(id, 7);
        assert!(empty_hand[2].is_empty());
        let mut store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&store.bags[&7]).unwrap(), original_bag);
        assert_eq!(store.placed[&7].stack, stack);
        assert!(!store.accessible(7, 0, None));
        let mut stale = placement.clone();
        stale.facing = HorizontalFacing::West;
        let before = serde_json::to_vec(&store).unwrap();
        assert!(
            store
                .plan_pickup(&stale, &empty_hand, 2, &[], true)
                .is_none()
        );
        assert!(
            store
                .plan_pickup(&placement, &slots, 2, &[], true)
                .is_none()
        );
        assert!(
            store
                .plan_pickup(&placement, &empty_hand, 2, &stack, true)
                .is_none()
        );
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
        let infinity = marker("sophisticatedbackpacks:infinity_upgrade");
        store.bags.get_mut(&7).unwrap().upgrades[0] = infinity.clone();
        assert!(
            store
                .plan_pickup(&placement, &empty_hand, 2, &[], false)
                .is_none()
        );
        let restored_slots = store
            .plan_pickup(&placement, &empty_hand, 2, &[], true)
            .unwrap();
        assert_eq!(restored_slots, slots);
        assert!(store.accessible(7, 0, None));
        assert_eq!(store.bags[&7].items[0], contents);
        assert_eq!(store.bags[&7].upgrades[0], infinity);
        assert!(
            store
                .plan_pickup(&placement, &empty_hand, 2, &[], true)
                .is_none()
        );
    }

    #[test]
    fn pickup_returns_exact_carrier_and_latest_placed_storage() {
        let mut store = Store::default();
        store.bags.insert(7, Bag::new(3));
        let stack = identified("sophisticatedbackpacks:gold_backpack", 7);
        let placement = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [3, 64, -8],
            facing: HorizontalFacing::East,
            waterlogged: true,
            stack: stack.clone(),
        };
        let mut slots = vec![Vec::new(); 41];
        slots[40] = stack.clone();
        let (_, mut slots) = store
            .plan_placement(placement.clone(), &slots, 40, &[])
            .unwrap();
        let bag = store.bags.get_mut(&7).unwrap();
        bag.items[0] = marker("minecraft:diamond");
        *bag.items.last_mut().unwrap() = marker("minecraft:gold_ingot");
        bag.upgrades[0] = marker("sophisticatedbackpacks:survival_infinity_upgrade");
        let original = serde_json::to_value(bag).unwrap();
        let mut store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        slots[40] = marker("minecraft:torch").unwrap();
        slots[0] = marker("minecraft:stone").unwrap();
        let cursor = marker("minecraft:apple").unwrap();
        let before = serde_json::to_vec(&store).unwrap();
        assert!(
            store
                .plan_pickup(&placement, &slots, 0, &cursor, false)
                .is_none()
        );
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
        let after = store
            .plan_pickup(&placement, &slots, 2, &cursor, false)
            .unwrap();
        slots[2] = stack;
        assert_eq!(after, slots);
        assert_eq!(serde_json::to_value(&store.bags[&7]).unwrap(), original);
        assert!(store.accessible(7, 3, None));
        assert!(
            store
                .plan_pickup(&placement, &after, 3, &cursor, false)
                .is_none()
        );
    }

    #[test]
    fn placed_backpack_break_preserves_all_storage_and_upgrade_bytes() {
        let mut store = Store::default();
        let mut bag = Bag::new(3);
        bag.items[0] = marker("minecraft:diamond");
        *bag.items.last_mut().unwrap() = marker("minecraft:gold_ingot");
        bag.upgrades[0] = marker("sophisticatedbackpacks:pickup_upgrade");
        bag.upgrades[1] = marker("sophisticatedbackpacks:smelting_upgrade");
        let original = serde_json::to_value(&bag).unwrap();
        store.bags.insert(7, bag);
        let stack = identified("sophisticatedbackpacks:gold_backpack", 7);
        let placement = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [1, 64, 2],
            facing: HorizontalFacing::South,
            waterlogged: false,
            stack: stack.clone(),
        };
        let mut slots = vec![Vec::new(); 41];
        slots[40] = stack.clone();
        let (id, after) = store
            .plan_placement(placement.clone(), &slots, 40, &[])
            .unwrap();
        assert_eq!(id, 7);
        assert!(after[40].is_empty());
        let mut store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&store.bags[&id]).unwrap(), original);
        assert_eq!(store.plan_break(&placement), Some(stack));
        assert_eq!(store.plan_break(&placement), None);
        assert_eq!(serde_json::to_value(&store.bags[&id]).unwrap(), original);
        assert!(store.accessible(id, 3, None));
    }

    #[test]
    fn fresh_placement_reserves_once_and_rejects_duplicate_cell() {
        let mut store = Store::default();
        let raw = marker("sophisticatedbackpacks:backpack").unwrap();
        let mut slots = vec![Vec::new(); 41];
        slots[40] = raw.clone();
        let placement = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [1, 2, 3],
            facing: HorizontalFacing::North,
            waterlogged: false,
            stack: raw,
        };
        let (id, replacement) = store
            .plan_placement(placement.clone(), &slots, 40, &[])
            .unwrap();
        assert_eq!(id, 1);
        assert!(replacement[40].is_empty());
        assert_eq!(single_bag(&store.placed[&id].stack), Some((id, 0)));
        let before = serde_json::to_vec(&store).unwrap();
        assert!(store.plan_placement(placement, &slots, 40, &[]).is_none());
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
        assert_eq!(store.next_id(), Some(2));
        assert!(Store::decode(&before).is_some());
    }

    #[test]
    fn placement_ledger_rejects_wrong_identity_tier_and_duplicate_position() {
        let mut store = Store::default();
        store.bags.insert(1, Bag::new(0));
        store.bags.insert(2, Bag::new(0));
        let mut entry = PlacedCarrier {
            dimension: "minecraft:overworld".into(),
            position: [1, 64, 2],
            facing: HorizontalFacing::North,
            waterlogged: false,
            stack: identified("sophisticatedbackpacks:backpack", 2),
        };
        store.placed.insert(1, entry.clone());
        assert!(Store::decode(&serde_json::to_vec(&store).unwrap()).is_none());
        entry.stack = identified("sophisticatedbackpacks:iron_backpack", 1);
        store.placed.insert(1, entry.clone());
        assert!(Store::decode(&serde_json::to_vec(&store).unwrap()).is_none());
        entry.stack = identified("sophisticatedbackpacks:backpack", 1);
        store.placed.insert(1, entry.clone());
        entry.stack = identified("sophisticatedbackpacks:backpack", 2);
        store.placed.insert(2, entry.clone());
        assert!(Store::decode(&serde_json::to_vec(&store).unwrap()).is_none());
        entry.dimension = "minecraft:the_nether".into();
        store.placed.insert(2, entry);
        assert!(Store::decode(&serde_json::to_vec(&store).unwrap()).is_some());
    }
    #[test]
    fn legacy_self_and_mutual_references_stay_locked_without_mutation() {
        let mut store = Store::default();
        let mut root = Bag::new(0);
        root.upgrades[0] = marker(INCEPTION);
        root.items[0] = Some(identified("sophisticatedbackpacks:backpack", 1));
        root.items[1] = marker("minecraft:diamond");
        store.bags.insert(1, root);
        let ctx = Context {
            bag: 1,
            owner: owner(1),
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let mut store = Store::decode(&serde_json::to_vec(&store).unwrap()).unwrap();
        let before = serde_json::to_vec(&store).unwrap();
        assert!(store.root_lockout(1, 0).is_some());
        assert!(!store.accessible(1, 0, None));
        assert!(!store.valid_change(ctx, &vec![None; 27]));
        assert!(
            select_current_child(
                &mut store,
                Context {
                    page: SELECTOR,
                    ..ctx
                },
                0
            )
            .is_err()
        );
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);

        // A misplaced carrier in an upgrade slot can close a mutual cycle.
        let mut other = Bag::new(0);
        other.upgrades[0] = Some(identified("sophisticatedbackpacks:backpack", 1));
        store.bags.insert(2, other);
        store.bags.get_mut(&1).unwrap().items[0] =
            Some(identified("sophisticatedbackpacks:backpack", 2));
        let before = serde_json::to_vec(&store).unwrap();
        assert!(store.root_lockout(1, 0).is_some());
        assert!(store.root_lockout(2, 0).is_some());
        assert!(!store.accessible(1, 0, None));
        assert!(!store.accessible(2, 0, None));
        assert!(!store.accessible(
            2,
            0,
            Some(Parent {
                bag: 1,
                tier: 0,
                slot: 0
            })
        ));
        assert!(!store.valid_change(ctx, &vec![None; 27]));
        assert_eq!(serde_json::to_vec(&store).unwrap(), before);
    }
    #[test]
    fn configured_capacity_preserves_contents_and_all_pages() {
        let mut bag = Bag::with_profile(
            0,
            tier_config::Profile {
                inventory_slot_count: 144,
                upgrade_slot_count: 10,
            },
        );
        bag.items[143] = marker("minecraft:diamond");
        bag.upgrades[9] = marker("sophisticatedbackpacks:tank_upgrade");
        assert!(bag.valid());
        assert_eq!(bag.count(3), 9);
        assert_eq!(bag.count(UPGRADES), 10);
        assert!(bag.grow_to(1, tier_config::Profile::release(1).unwrap()));
        assert!(bag.items[143].is_some() && bag.upgrades[9].is_some());
        let recovered: Bag = serde_json::from_slice(&serde_json::to_vec(&bag).unwrap()).unwrap();
        assert!(recovered.valid());
        assert_eq!(recovered.count(3), 9);
        assert_eq!(tank::index(tank::FIRST_PAGE + 9), Some(9));
        assert_eq!(battery::index(battery::FIRST_PAGE + 9), Some(9));
        assert_eq!(xp::index(xp::FIRST_PAGE + 9), Some(9));
        assert_eq!(pump::index(pump::FIRST_PAGE + 9), Some(9));
        assert_eq!(jukebox_slot(JUKEBOX_PAGE + 9), Some(9));
        assert_eq!(
            alchemy::extra_filter_slot(alchemy::filter_page(9, 16)),
            Some(9)
        );
        let empty_upgrades = Bag::with_profile(
            0,
            tier_config::Profile {
                inventory_slot_count: 1,
                upgrade_slot_count: 0,
            },
        );
        assert!(empty_upgrades.valid());
        assert_eq!(empty_upgrades.count(UPGRADES), 0);
    }
    #[test]
    fn capacities_and_pages_match_release() {
        for (index, (_, _, slots, upgrades)) in TIERS.iter().enumerate() {
            let bag = Bag::new(index as u8);
            assert!(bag.valid());
            assert_eq!((0..UPGRADES).map(|p| bag.count(p)).sum::<usize>(), *slots);
            assert_eq!(bag.count(UPGRADES), *upgrades);
        }
    }
    #[test]
    fn page_changes_do_not_erase_other_pages() {
        let mut bag = Bag::new(5);
        let mut first = vec![None; 45];
        first[0] = marker("minecraft:diamond");
        assert!(bag.replace_page(0, &first));
        let mut last = vec![None; 30];
        last[29] = marker("minecraft:gold_ingot");
        assert!(bag.replace_page(2, &last));
        assert_eq!(bag.page(0).unwrap(), first);
        assert_eq!(bag.page(2).unwrap(), last);
        assert!(!bag.replace_page(2, &first));
        let encoded = serde_json::to_vec(&bag).unwrap();
        let restored: Bag = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(restored.items, bag.items);
    }
    #[test]
    fn backpack_cannot_be_nested_and_upgrades_only_fit_upgrade_slots() {
        let mut ctx = Context {
            bag: 1,
            owner: owner(2),
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let bag = marker("sophisticatedbackpacks:backpack").unwrap();
        let upgrade = marker("sophisticatedbackpacks:pickup_upgrade").unwrap();
        let stone = marker("minecraft:stone").unwrap();
        assert!(!accepts(&serde_json::to_vec(&ctx).unwrap(), 0, &bag));
        ctx.page = UPGRADES;
        ctx.slots = 1;
        let encoded = serde_json::to_vec(&ctx).unwrap();
        assert!(accepts(&encoded, 0, &upgrade));
        assert!(!accepts(&encoded, 0, &stone));
        assert!(!accepts(&encoded, 1, &upgrade));
    }
    fn identified(id: &str, bag: u64) -> Vec<u8> {
        let mut fields = stack_fields(&marker(id).unwrap()).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([
                    (
                        "moddedmc:data".into(),
                        Value::ByteArray(fastnbt::ByteArray::new(
                            bag.to_le_bytes().map(|b| b as i8).to_vec(),
                        )),
                    ),
                    ("other".into(), Value::Int(42)),
                ])),
            )])),
        );
        fastnbt::to_bytes(&fields).unwrap()
    }
    #[test]
    fn tier_crafting_preserves_identity_and_components_and_grows_without_erasing() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/data");
        let transitions = [(0, 1), (0, 2), (1, 2), (2, 3), (3, 4)];
        assert_eq!(TIER_RECIPES.len(), transitions.len());
        for (&recipe, (old, new)) in TIER_RECIPES.iter().zip(transitions) {
            let (namespace, name) = recipe.split_once(':').unwrap();
            assert_eq!(namespace, env!("CARGO_PKG_NAME"));
            let path = format!("recipe/{name}.json");
            let json: serde_json::Value =
                serde_json::from_slice(&std::fs::read(data.join(namespace).join(&path)).unwrap())
                    .unwrap();
            assert!(!data.join(NS.trim_end_matches(':')).join(&path).exists());
            let source_id = format!("{NS}{}", TIERS[old].0);
            let output_id = format!("{NS}{}", TIERS[new].0);
            assert_eq!(json["key"]["B"].as_str(), Some(source_id.as_str()));
            assert_eq!(json["result"]["id"].as_str(), Some(output_id.as_str()));
            let source = identified(&source_id, 42);
            let output = marker(&output_id).unwrap();
            let finished = finish_tier(&Finish {
                recipe,
                grid: vec![&source],
                result: &output,
            })
            .unwrap();
            assert_eq!(stack_bag(&finished.result), Some((42, new as u8)));
            assert_eq!(custom_data(&finished.result), custom_data(&source));
            assert!(finished.remainders.is_empty());
            // A malformed stacked input would leave the same identity on
            // both the consumed result and the remainder of the source.
            for count in [0, 2] {
                let mut fields = stack_fields(&source).unwrap();
                fields.insert("count".into(), Value::Int(count));
                let malformed = fastnbt::to_bytes(&fields).unwrap();
                assert!(
                    finish_tier(&Finish {
                        recipe,
                        grid: vec![&malformed],
                        result: &output,
                    })
                    .is_none()
                );
                let mut fields = stack_fields(&output).unwrap();
                fields.insert("count".into(), Value::Int(count));
                let malformed = fastnbt::to_bytes(&fields).unwrap();
                assert!(
                    finish_tier(&Finish {
                        recipe,
                        grid: vec![&source],
                        result: &malformed,
                    })
                    .is_none()
                );
            }
        }
        let mut bag = Bag::new(0);
        let diamond = marker("minecraft:diamond");
        let inception = marker(INCEPTION);
        bag.items[26] = diamond.clone();
        bag.upgrades[0] = inception.clone();
        assert!(bag.grow(2));
        assert_eq!((bag.items.len(), bag.upgrades.len()), (54, 2));
        // Compare the original bytes: independently serialized NBT compounds may order keys differently.
        assert_eq!(bag.items[26], diamond);
        assert_eq!(bag.upgrades[0], inception);
        assert!(!bag.grow(0));
        assert_eq!(bag.items.len(), 54);
    }
    #[test]
    fn observed_tier_completion_only_grows_the_primary_carrier_once() {
        let mut store = Store::default();
        let id = store.reserve(0).unwrap();
        let original = marker("minecraft:diamond");
        store.bags.get_mut(&id).unwrap().items[0] = original.clone();
        assert!(store.complete_carrier_tier(id, 2));
        assert_eq!(store.bags[&id].items[0], original);
        assert_eq!(store.bags[&id].tier, 2);
        assert!(!store.complete_carrier_tier(id, 2));
        assert!(!store.complete_carrier_tier(id, 0));
        assert!(!store.complete_carrier_tier(999, 2));
    }

    #[test]
    fn inception_requires_single_level_and_cannot_be_removed_with_children() {
        let mut store = Store::default();
        let mut parent = Bag::new(2);
        parent.upgrades[0] = marker(INCEPTION);
        store.bags.insert(1, parent);
        store.bags.insert(2, Bag::new(0));
        let mut ctx = Context {
            bag: 1,
            owner: owner(1),
            tier: 2,
            page: 0,
            menu: 1,
            slots: 45,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let mut slots = vec![None; 45];
        slots[0] = Some(identified("sophisticatedbackpacks:backpack", 2));
        assert!(store.valid_change(ctx, &slots));
        slots[1] = slots[0].clone();
        assert!(!store.valid_change(ctx, &slots));
        slots[1] = None;
        store.bags.get_mut(&2).unwrap().upgrades[0] = marker(INCEPTION);
        assert!(!store.valid_change(ctx, &slots));
        store.bags.get_mut(&2).unwrap().upgrades[0] = None;
        assert!(store.bags.get_mut(&1).unwrap().replace_page(0, &slots));
        assert!(store.nested(2));
        ctx.page = UPGRADES;
        ctx.slots = 2;
        assert!(!store.valid_change(ctx, &[None, None]));
        assert!(!store.valid_change(ctx, &[marker(INCEPTION), marker(INCEPTION)]));
        assert!(store.valid_change(ctx, &[marker(INCEPTION), None]));
    }
    #[test]
    fn nested_smithing_page_binds_changes_to_current_child() {
        let mut store = Store::default();
        let mut parent = Bag::new(2);
        parent.upgrades[0] = marker(INCEPTION);
        parent.items[0] = Some(identified("sophisticatedbackpacks:backpack", 2));
        store.bags.insert(1, parent);
        let mut child = Bag::new(0);
        child.upgrades[0] = marker("sophisticatedbackpacks:smithing_upgrade");
        store.bags.insert(2, child);
        let ctx = Context {
            bag: 2,
            owner: owner(7),
            tier: 0,
            page: processing::SMITH_FIRST_PAGE,
            menu: 9,
            slots: 3,
            inception: false,
            infinity: 0,
            admin: false,
            parent: Some(Parent {
                bag: 1,
                tier: 2,
                slot: 0,
            }),
            link: None,
            placed: None,
        };
        assert!(store.valid_context(ctx));
        let template = marker("minecraft:netherite_upgrade_smithing_template").unwrap();
        assert!(accepts_item(ctx, 0, &template));
        assert!(!accepts_item(ctx, 3, &template));
        let raw = store.recipe_upgrade_mut(ctx, 0).unwrap();
        let mut state = processing::Smithing::decode(raw).unwrap();
        assert!(state.replace_inputs(
            &[None, None, None],
            &[Some(template), None, None],
            |_, _| true,
        ));
        *raw = state.encode(raw).unwrap();
        assert!(store.bags[&1].has_inception());
        let raw = store.bags[&2].upgrades[0].as_deref().unwrap();
        assert_eq!(processing::Smithing::decode(raw).unwrap(), state);
        store.bags.get_mut(&1).unwrap().items.swap(0, 1);
        assert!(store.recipe_upgrade_mut(ctx, 0).is_none());
        store.bags.get_mut(&1).unwrap().items.swap(0, 1);
        store.bags.get_mut(&1).unwrap().items[1] =
            Some(identified("sophisticatedbackpacks:backpack", 2));
        assert!(store.recipe_upgrade_mut(ctx, 0).is_none());
    }

    #[test]
    fn nested_cooking_view_updates_child_slots_and_rejects_stale_projection() {
        let mut before = Bag::new(0);
        before.items[0] = marker("minecraft:raw_iron");
        let mut after = before.clone();
        after.items[0] = marker("minecraft:iron_ingot");
        let ctx = Context {
            bag: 2,
            owner: owner(7),
            tier: 0,
            page: 0,
            menu: 9,
            slots: before.count(0),
            inception: false,
            infinity: 0,
            admin: false,
            parent: Some(Parent {
                bag: 1,
                tier: 2,
                slot: 0,
            }),
            link: None,
            placed: None,
        };
        let mut projection = vec![None; SLOTS];
        projection[..ctx.slots].clone_from_slice(before.page(0).unwrap());
        projection[45] = marker("minecraft:arrow");
        let replacement = cooking_view_projection(&before, &after, ctx, &projection)
            .unwrap()
            .unwrap();
        assert!(same_stack(&replacement[0], &after.items[0]));
        assert!(same_stack(&replacement[45], &projection[45]));
        assert_eq!(
            cooking_view_projection(&before, &before, ctx, &projection),
            Some(None)
        );
        assert!(cooking_view_projection(&before, &after, ctx, &replacement).is_none());
        assert!(cooking_member_views_clear(1, &[1, 2], [ctx]));
        let foreign = Context {
            parent: None,
            owner: owner(8),
            ..ctx
        };
        assert!(!cooking_member_views_clear(1, &[1, 2], [ctx, foreign]));
        assert!(cooking_member_views_clear(1, &[1, 3], [ctx, foreign]));
    }

    #[test]
    fn selector_lockouts_preserve_storage_and_bind_displayed_child_to_owner() {
        let mut store = Store::default();
        let child = Some(identified("sophisticatedbackpacks:backpack", 2));
        let fresh = marker("sophisticatedbackpacks:backpack");
        let mut root = Bag::new(0);
        root.upgrades[0] = marker(INCEPTION);
        root.items[0] = child.clone();
        store.bags.insert(1, root);
        store.bags.insert(2, Bag::new(0));
        let ctx = Context {
            bag: 1,
            owner: owner(7),
            tier: 0,
            page: SELECTOR,
            menu: 9,
            slots: 27,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let view = ActiveView {
            context: ctx,
            screen: None,
            selector: Some(store.bags[&1].items.clone()),
            bag: None,
            processing_slots: None,
            choices: None,
            anvil_preview: None,
            projection: vec![None; SLOTS],
        };
        assert_eq!(view.displayed_child(ctx, 0), Some(&child));
        // The ordinary storage page is also a valid nested hover source.
        let storage_ctx = Context { page: 0, ..ctx };
        let mut storage = store.clone();
        let (id, _, parent, initialized) = storage.select_child(storage_ctx, 0, &child).unwrap();
        assert_eq!((id, parent.slot, initialized), (2, 0, false));
        assert!(storage.select_child(storage_ctx, 1, &child).is_err());
        assert!(
            view.displayed_child(
                Context {
                    owner: owner(8),
                    ..ctx
                },
                0
            )
            .is_none()
        );
        assert!(
            view.displayed_child(Context { menu: 10, ..ctx }, 0)
                .is_none()
        );
        assert!(
            view.displayed_child(
                Context {
                    owner: Owner {
                        uuid: [8; 16],
                        ..ctx.owner
                    },
                    ..ctx
                },
                0
            )
            .is_none()
        );
        assert!(view.displayed_child(ctx, 27).is_none());
        let deny = |store: &mut Store, expected: &Stack, reason: &str| {
            let before = serde_json::to_vec(store).unwrap();
            assert_eq!(store.select_child(ctx, 0, expected).err(), Some(reason));
            assert_eq!(serde_json::to_vec(store).unwrap(), before);
        };
        // A different (including uninitialized) carrier cannot replace the
        // displayed target, and no reservation is made for that replacement.
        store.bags.get_mut(&1).unwrap().items[0] = fresh;
        deny(
            &mut store,
            &child,
            "Nested backpack carrier changed or is missing.",
        );
        store.bags.get_mut(&1).unwrap().items[0] = child.clone();
        store.bags.remove(&2);
        deny(
            &mut store,
            &child,
            "Backpack storage record is missing or unavailable.",
        );
        let mut invalid = Bag::new(0);
        invalid.items.pop();
        store.bags.insert(2, invalid);
        deny(&mut store, &child, "Backpack storage record is invalid.");
        store.bags.insert(2, Bag::new(1));
        deny(
            &mut store,
            &child,
            "Backpack tier is lower than its saved storage tier.",
        );
        store.bags.insert(2, Bag::new(0));
        store.bags.get_mut(&1).unwrap().items[1] = child.clone();
        deny(
            &mut store,
            &child,
            "Nested backpack storage is referenced by multiple stored carriers.",
        );
        store.bags.get_mut(&1).unwrap().items[1] = None;
        store.bags.get_mut(&2).unwrap().upgrades[0] = marker(INCEPTION);
        deny(
            &mut store,
            &child,
            "Nested backpack cannot have an Inception upgrade.",
        );
        store.bags.get_mut(&2).unwrap().upgrades[0] = None;
        store.bags.get_mut(&1).unwrap().upgrades[0] = None;
        deny(
            &mut store,
            &child,
            "Nested backpack parent no longer has Inception.",
        );
        store.bags.get_mut(&1).unwrap().upgrades[0] = marker(INCEPTION);
        let malformed = Some(identified("sophisticatedbackpacks:backpack", 0));
        store.bags.get_mut(&1).unwrap().items[0] = malformed.clone();
        deny(
            &mut store,
            &malformed,
            "Nested backpack carrier is malformed or invalid.",
        );
        store.bags.get_mut(&1).unwrap().items[0] = child.clone();
        let (id, tier, parent, created) = store.select_child(ctx, 0, &child).unwrap();
        assert_eq!((id, tier, created), (2, 0, false));
        store.bags.get_mut(&1).unwrap().items[0] = None;
        assert_eq!(
            store.child_lockout(id, tier, parent),
            Some("Nested backpack carrier changed or is missing.")
        );
    }
    #[test]
    fn nested_selection_reserves_once_and_revalidates_parent_after_reload() {
        let mut store = Store::default();
        let mut root = Bag::new(3);
        root.upgrades[0] = marker(INCEPTION);
        root.items[47] = marker("sophisticatedbackpacks:copper_backpack");
        store.bags.insert(1, root);
        let selector = Context {
            bag: 1,
            owner: owner(7),
            tier: 3,
            page: SELECTOR + 1,
            menu: 1,
            slots: 36,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        assert!(!store.valid_change(selector, &vec![None; 36]));
        assert!(select_current_child(&mut store, selector, 0).is_err());
        let (id, tier, parent, created) = select_current_child(&mut store, selector, 2).unwrap();
        assert!(created);
        assert_eq!(parent.slot, 47);
        assert_eq!(
            stack_bag(store.bags[&1].items[47].as_deref().unwrap()),
            Some((id, tier))
        );
        let ctx = Context {
            bag: id,
            owner: owner(7),
            tier,
            page: 0,
            menu: 2,
            slots: 45,
            inception: false,
            infinity: 0,
            admin: false,
            parent: Some(parent),
            link: None,
            placed: None,
        };
        let mut proposed = vec![None; 45];
        proposed[0] = marker("minecraft:diamond");
        assert!(store.valid_change(ctx, &proposed));
        assert!(!store.valid_change(
            Context {
                parent: None,
                ..ctx
            },
            &proposed
        ));
        assert!(!store.valid_change(
            Context {
                page: UPGRADES,
                slots: 1,
                ..ctx
            },
            &[marker(INCEPTION)],
        ));
        assert!(store.bags.get_mut(&id).unwrap().replace_page(0, &proposed));
        let mut store: Store =
            serde_json::from_slice(&serde_json::to_vec(&store).unwrap()).unwrap();
        let (again, _, _, created) = select_current_child(&mut store, selector, 2).unwrap();
        assert_eq!(again, id);
        assert!(!created);
        assert_eq!(store.bags[&id].items[0], proposed[0]);
        let duplicate = store.bags[&1].items[47].clone();
        store.bags.get_mut(&1).unwrap().items[48] = duplicate;
        assert!(!store.valid_context(ctx));
        store.bags.get_mut(&1).unwrap().items[48] = None;
        assert!(store.valid_context(ctx));
        store.bags.get_mut(&1).unwrap().items[47] = None;
        assert!(!store.valid_change(ctx, &proposed));
        assert!(store.valid_change(
            Context {
                parent: None,
                ..ctx
            },
            &proposed
        ));
    }
    #[test]
    fn default_upgrade_group_caps_apply_across_variants() {
        let stack = marker("sophisticatedbackpacks:stack_upgrade_tier_1");
        assert!(valid_upgrades(&[], &vec![stack.clone(); 3]));
        assert!(!valid_upgrades(&[], &vec![stack; 4]));
        for (basic, advanced) in [
            ("smelting_upgrade", "auto_blasting_upgrade"),
            ("jukebox_upgrade", "advanced_jukebox_upgrade"),
            ("tool_swapper_upgrade", "advanced_tool_swapper_upgrade"),
            ("mob_catcher_upgrade", "advanced_mob_catcher_upgrade"),
            ("inception_upgrade", "inception_upgrade"),
            ("everlasting_upgrade", "everlasting_upgrade"),
        ] {
            let first = marker(&format!("{NS}{basic}"));
            let second = marker(&format!("{NS}{advanced}"));
            let old = [first.clone(), second.clone()];
            assert!(valid_upgrades(&[], std::slice::from_ref(&first)));
            assert!(!valid_upgrades(&[], &old));
            assert!(valid_upgrades(&old, &[second]));
            assert!(!valid_upgrades(
                &old,
                &[first.clone(), first.clone(), first]
            ));
        }
    }
    #[test]
    fn infinity_permissions_and_seed_preimages_match_release() {
        let stone = marker("minecraft:stone");
        let diamond = marker("minecraft:diamond");
        for (upgrade, mode) in [
            ("sophisticatedbackpacks:infinity_upgrade", 2),
            ("sophisticatedbackpacks:survival_infinity_upgrade", 1),
        ] {
            let mut store = Store::default();
            let mut bag = Bag::new(0);
            bag.items[0] = stone.clone();
            let mut ctx = Context {
                bag: 1,
                owner: owner(1),
                tier: 0,
                page: UPGRADES,
                menu: 1,
                slots: bag.upgrades.len(),
                inception: false,
                infinity: 0,
                admin: false,
                parent: None,
                link: None,
                placed: None,
            };
            let mut upgrades = bag.upgrades.clone();
            upgrades[0] = marker(upgrade);
            store.bags.insert(1, bag.clone());
            // Owning the upgrade permits installation; only admin removal
            // and seeding are permission-gated.
            assert!(store.valid_change(ctx, &upgrades));
            bag.upgrades = upgrades.clone();
            store.bags.insert(1, bag.clone());
            ctx.infinity = mode;
            let mut removed = upgrades;
            removed[0] = None;
            assert_eq!(store.valid_change(ctx, &removed), mode == 1);
            assert!(store.valid_change(Context { admin: true, ..ctx }, &removed));

            ctx.page = 0;
            ctx.slots = bag.items.len();
            let mut proposed = bag.items.clone();
            assert!(store.valid_change(ctx, &proposed)); // extraction restores seed
            proposed[0] = None;
            assert!(!store.valid_change(ctx, &proposed));
            proposed[0] = diamond.clone();
            assert!(!store.valid_change(Context { admin: true, ..ctx }, &proposed));
            proposed[0] = stone.clone();
            proposed[1] = diamond.clone();
            assert_eq!(store.valid_change(ctx, &proposed), mode == 1);
            assert!(store.valid_change(Context { admin: true, ..ctx }, &proposed));
            assert!(!store.valid_change(Context { infinity: 0, ..ctx }, &proposed));
            proposed[1] = marker("sophisticatedbackpacks:backpack");
            assert!(!store.valid_change(Context { admin: true, ..ctx }, &proposed));
        }
    }
    #[test]
    fn infinity_variants_conflict_with_every_other_upgrade() {
        let admin = marker("sophisticatedbackpacks:infinity_upgrade");
        let survival = marker("sophisticatedbackpacks:survival_infinity_upgrade");
        for infinity in [admin.clone(), survival.clone()] {
            for other in [
                admin.clone(),
                survival.clone(),
                marker("sophisticatedbackpacks:pickup_upgrade"),
            ] {
                assert!(!valid_upgrades(
                    &[other.clone(), None],
                    &[other.clone(), infinity.clone()]
                ));
                assert!(!valid_upgrades(
                    &[infinity.clone(), None],
                    &[infinity.clone(), other]
                ));
            }
        }
    }
    #[test]
    fn storage_accepts_shulker_boxes_by_release_default() {
        let mut store = Store::default();
        let mut bag = Bag::new(0);
        let shulker = marker("minecraft:shulker_box");
        let colored = marker("minecraft:red_shulker_box");
        bag.items[0] = shulker.clone();
        bag.items[1] = colored.clone();
        let mut proposed = bag.items.clone();
        store.bags.insert(1, bag);
        let ctx = Context {
            bag: 1,
            owner: owner(1),
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        assert!(accepts_item(ctx, 2, shulker.as_deref().unwrap()));
        assert!(accepts_item(ctx, 2, colored.as_deref().unwrap()));
        proposed[2] = colored;
        assert!(store.valid_change(ctx, &proposed));
        proposed[2] = marker("minecraft:diamond");
        assert!(store.valid_change(ctx, &proposed));
        proposed[0] = None;
        assert!(store.valid_change(ctx, &proposed));
    }
    #[test]
    fn nested_identity_is_unique_across_pages_and_parents_after_reload() {
        let mut store = Store::default();
        let mut parent = Bag::new(3);
        parent.upgrades[0] = marker(INCEPTION);
        let child = identified("sophisticatedbackpacks:backpack", 2);
        parent.items[0] = Some(child.clone());
        let mut other_parent = Bag::new(0);
        other_parent.upgrades[0] = marker(INCEPTION);
        other_parent.items[0] = Some(identified("sophisticatedbackpacks:backpack", 4));
        let mut child_bag = Bag::new(0);
        let diamond = marker("minecraft:diamond");
        child_bag.items[0] = diamond.clone();
        store.bags.insert(1, parent);
        store.bags.insert(2, child_bag);
        store.bags.insert(3, other_parent);
        store.bags.insert(4, Bag::new(0));
        let bytes = serde_json::to_vec(&store).unwrap();
        let mut store: Store = serde_json::from_slice(&bytes).unwrap();
        let ctx = Context {
            bag: 1,
            owner: owner(1),
            tier: 3,
            page: 1,
            menu: 1,
            slots: 36,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let mut proposed = vec![None; 36];
        proposed[0] = Some(child.clone());
        assert!(!store.valid_change(ctx, &proposed));
        proposed[0] = Some(identified("sophisticatedbackpacks:backpack", 4));
        assert!(!store.valid_change(ctx, &proposed));
        proposed[0] = Some(identified("sophisticatedbackpacks:gold_backpack", 1));
        assert!(!store.valid_change(ctx, &proposed));
        proposed[0] = marker("sophisticatedbackpacks:backpack");
        assert!(store.valid_change(ctx, &proposed));
        assert!(store.nested(2));
        let mut first_page = store.bags[&1].page(0).unwrap().to_vec();
        first_page[0] = None;
        assert!(store.valid_change(
            Context {
                page: 0,
                slots: 45,
                ..ctx
            },
            &first_page
        ));
        assert!(store.bags.get_mut(&1).unwrap().replace_page(0, &first_page));
        assert!(!store.nested(2));
        assert_eq!(store.bags[&2].items[0], diamond);
    }
    #[test]
    fn legacy_nested_conflicts_can_be_extracted_one_at_a_time() {
        let mut store = Store::default();
        let mut root = Bag::new(3);
        root.upgrades[0] = marker(INCEPTION);
        let child = identified("sophisticatedbackpacks:backpack", 2);
        root.items[0] = Some(child.clone());
        root.items[45] = Some(child.clone());
        root.items[46] = Some(child.clone());
        let mut malformed = stack_fields(&child).unwrap();
        malformed.insert("count".into(), Value::Int(2));
        root.items[47] = Some(fastnbt::to_bytes(&malformed).unwrap());
        store.bags.insert(1, root);
        store.bags.insert(2, Bag::new(0));
        let mut store: Store =
            serde_json::from_slice(&serde_json::to_vec(&store).unwrap()).unwrap();
        let ctx = Context {
            bag: 1,
            owner: owner(1),
            tier: 3,
            page: 1,
            menu: 1,
            slots: 36,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let mut page = store.bags[&1].page(1).unwrap().to_vec();
        // New duplicates still fail, even when the existing ones are invalid.
        page[3] = Some(child.clone());
        assert!(!store.valid_change(ctx, &page));
        page[3] = None;
        // Moving a malformed carrier to a new slot is not an extraction.
        page[3] = page[2].take();
        assert!(!store.valid_change(ctx, &page));
        page = store.bags[&1].page(1).unwrap().to_vec();
        for slot in 0..3 {
            page[slot] = None;
            assert!(store.valid_change(ctx, &page));
            assert!(store.bags.get_mut(&1).unwrap().replace_page(1, &page));
        }
        let parent = Parent {
            bag: 1,
            tier: 3,
            slot: 0,
        };
        assert!(store.accessible(2, 0, Some(parent)));
        assert!(!store.accessible(2, 0, None));
        // Even a legacy parent lacking Inception can remove unrelated upgrades
        // and extract children; it cannot add new ones.
        let root = store.bags.get_mut(&1).unwrap();
        root.upgrades[0] = marker("sophisticatedbackpacks:pickup_upgrade");
        let ctx = Context {
            inception: false,
            infinity: 0,
            admin: false,
            ..ctx
        };
        assert!(store.valid_change(
            Context {
                page: UPGRADES,
                slots: 3,
                ..ctx
            },
            &[None, None, None],
        ));
        page[0] = Some(child);
        assert!(!store.valid_change(ctx, &page));
        let first = Context {
            page: 0,
            slots: 45,
            ..ctx
        };
        let mut page = store.bags[&1].page(0).unwrap().to_vec();
        page[0] = None;
        assert!(store.valid_change(first, &page));
    }
    #[test]
    fn legacy_upgrade_slots_are_recoverable_without_authorizing_inception() {
        let mut store = Store::default();
        let mut root = Bag::new(3);
        let mut fields = stack_fields(&marker(INCEPTION).unwrap()).unwrap();
        fields.insert("count".into(), Value::Int(2));
        let malformed = Some(fastnbt::to_bytes(&fields).unwrap());
        root.upgrades[0] = malformed.clone();
        root.upgrades[1] = marker("minecraft:stone");
        root.upgrades[2] = marker("minecraft:dirt");
        root.items[0] = marker("sophisticatedbackpacks:backpack");
        assert!(!root.has_inception());
        store.bags.insert(1, root);
        let ctx = Context {
            bag: 1,
            owner: owner(1),
            tier: 3,
            page: UPGRADES,
            menu: 1,
            slots: 3,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let mut page = store.bags[&1].upgrades.clone();
        page[1] = malformed;
        assert!(!store.valid_change(ctx, &page));
        page[1] = None;
        assert!(store.valid_change(ctx, &page));
        assert!(
            store
                .bags
                .get_mut(&1)
                .unwrap()
                .replace_page(UPGRADES, &page)
        );
        page[2] = None;
        assert!(store.valid_change(ctx, &page));
        assert!(
            store
                .bags
                .get_mut(&1)
                .unwrap()
                .replace_page(UPGRADES, &page)
        );
        page[0] = marker(INCEPTION);
        assert!(store.valid_change(ctx, &page));
        assert!(
            store
                .bags
                .get_mut(&1)
                .unwrap()
                .replace_page(UPGRADES, &page)
        );
        assert!(store.bags[&1].has_inception());
        page[0] = None;
        assert!(!store.valid_change(ctx, &page));
    }
    #[test]
    fn child_with_legacy_descendants_cannot_be_inserted_again() {
        let mut store = Store::default();
        let mut root = Bag::new(0);
        root.upgrades[0] = marker(INCEPTION);
        let mut child = Bag::new(0);
        child.items[0] = marker("sophisticatedbackpacks:backpack");
        store.bags.insert(1, root);
        store.bags.insert(2, child);
        let ctx = Context {
            bag: 1,
            owner: owner(1),
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
            inception: true,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
        };
        let mut page = vec![None; 27];
        page[0] = Some(identified("sophisticatedbackpacks:backpack", 2));
        assert!(!store.valid_change(ctx, &page));
        store.bags.get_mut(&2).unwrap().items[0] = None;
        store.bags.get_mut(&2).unwrap().upgrades[0] = marker("sophisticatedbackpacks:backpack");
        assert!(!store.valid_change(ctx, &page));
        store.bags.get_mut(&2).unwrap().upgrades[0] = None;
        assert!(store.valid_change(ctx, &page));
    }
}
