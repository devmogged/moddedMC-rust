//! Independent implementation of the observable backpack item behavior.
mod alchemy;
use std::sync::Arc;
mod automation;
mod battery;
mod battery_external;
mod carried_storage;
mod deposit;
mod display;
mod dye;
mod everlasting;
mod feeding;
mod filters;
mod inception;
mod jukebox;
mod linked;
#[path = "../../../shared/sophisticated-linker-presentation.rs"]
mod linker_presentation;
mod loot;
mod magnet;
mod menu;
mod mob_backpacks;
mod mob_catcher;
mod nerfs;
mod placed_transfer;
mod player_upgrades;
mod processing;
mod pump;
mod recipe_output;
mod recovery;
mod registration;
mod release_admission;
mod release_crafting_materials;
mod release_factories;
mod release_finishers;
mod release_ground_routes;
mod release_item_conditions;
mod release_machine_owners;
mod release_placement;
mod release_scalar_components;
mod release_settings;
mod release_startup_id_lists;
mod release_tool_properties;
mod restock;
mod settings;
mod sleeping;
mod stack_effects;
mod storage_config;
mod tank;
mod templates;
mod tier_config;
mod tool_mappings;
mod tool_swapper;
mod transfers;
#[path = "../../../shared/sophisticated-water-wash.rs"]
mod water_wash;
mod worn;
mod xp;
use fastnbt::Value;
use menu::open;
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
const SETTINGS_SELECT_ALL: u64 = 324;
const SETTINGS_CLEAR_ALL: u64 = 325;
const WORN_SHARING: u64 = 326;
const NOSORT_COLOR: u64 = 327;
const NOSORT_COLOR_SLOT: u8 = 51;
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
const TIERS: [(&str, &str, usize, usize); 6] = {
    use release_settings as defaults;

    const fn profile(
        id: &'static str,
        name: &'static str,
        (slots, upgrades): (usize, usize),
    ) -> (&'static str, &'static str, usize, usize) {
        (id, name, slots, upgrades)
    }

    [
        profile("backpack", "Backpack", defaults::LEATHER_BACKPACK),
        profile(
            "copper_backpack",
            "Copper Backpack",
            defaults::COPPER_BACKPACK,
        ),
        profile("iron_backpack", "Iron Backpack", defaults::IRON_BACKPACK),
        profile("gold_backpack", "Gold Backpack", defaults::GOLD_BACKPACK),
        profile(
            "diamond_backpack",
            "Diamond Backpack",
            defaults::DIAMOND_BACKPACK,
        ),
        profile(
            "netherite_backpack",
            "Netherite Backpack",
            defaults::NETHERITE_BACKPACK,
        ),
    ]
};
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
    "sleeping_upgrade",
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
            if !processing::has_insert_compaction(self) {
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
    // A feed, infinite extraction or voided input can leave every seed unchanged.
    #[serde(default, rename = "food_revision")]
    transfer_revision: u64,
    bags: BTreeMap<u64, Bag>,
    // The durable placement adapter publishes this ledger with the physical
    // block/hand transition, never in a separate saved-data write.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    placed: BTreeMap<u64, PlacedCarrier>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    sleeping: BTreeMap<u64, sleeping::Deployment>,
    #[serde(default)]
    groups: BTreeMap<u64, linked::Group>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    access: BTreeMap<u64, recovery::Access>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    templates: BTreeMap<String, templates::PlayerTemplates>,
}

/// Retain the exact item stack, not just its storage id: the placed wrapper
/// in the release owns the original component patch and returns it on pickup.
// Survival Sleeping Bag deployment remembers the physical origin, not a
// transient entity id. A normal placement or creative copy has no return slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PickupReturn {
    owner: [u8; 16],
    slot: u8,
}

#[derive(Clone, Copy)]
struct PickupRecipient {
    uuid: [u8; 16],
    chest_equippable: bool,
}

impl PickupReturn {
    fn destination(self, recipient: PickupRecipient, slots: &[Vec<u8>]) -> Option<usize> {
        let slot = usize::from(self.slot);
        (self.owner == recipient.uuid
            && (slot < 36 || slot == 40 || (slot == 38 && recipient.chest_equippable))
            && slots.get(slot).is_some_and(Vec::is_empty))
        .then_some(slot)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct PlacedCarrier {
    dimension: String,
    position: [i32; 3],
    facing: HorizontalFacing,
    waterlogged: bool,
    stack: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pickup_return: Option<PickupReturn>,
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
        (self.bags.values().all(mob_catcher::valid) && sleeping::valid(self))
            .then(|| serde_json::to_vec(self).ok())
            .flatten()
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        let mut store: Self = serde_json::from_slice(bytes).ok()?;
        if !store.placements_valid()
            || !store.valid_groups()
            || !sleeping::valid(&store)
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
            || !(slot < 36 || slot == 38 || slot == 40)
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
        for (slot, stack) in bag.items.iter_mut().enumerate() {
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
                    link: None,
                };
                if self.child_lockout(child, child_tier, parent).is_some() {
                    return None;
                }
                // The released ordinary Creative clone excludes a foreign linked
                // child from the new physical inventory. The source reference and
                // its group remain intact; never clone a canonical linked bank.
                if self.group_view(child, child_tier).is_some() {
                    *stack = None;
                    continue;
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

    /// Pick up only the exact observed placed wrapper with an empty main hand.
    /// Return the same carrier to an eligible original camp slot, otherwise
    /// to the selected hand. No inventory page is copied or cleared.
    fn plan_pickup(
        &mut self,
        expected: &PlacedCarrier,
        slots: &[Vec<u8>],
        selected: usize,
        cursor: &[u8],
        admin: bool,
        recipient: Option<PickupRecipient>,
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
        let destination = expected
            .pickup_return
            .zip(recipient)
            .and_then(|(origin, recipient)| origin.destination(recipient, slots))
            .unwrap_or(selected);
        let mut replacement = slots.to_vec();
        replacement[destination] = expected.stack.clone();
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
    fn unique_nested_reference(&self, id: u64) -> bool {
        let mut references = self
            .bags
            .values()
            .flat_map(Bag::references)
            .filter(|&child| child == id);
        references.next().is_some() && references.next().is_none()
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
    fn view_uses_bank(&self, ctx: Context, bank: u64) -> bool {
        self.canonical(ctx.root().0) == bank || ctx.link.is_some_and(|link| link.canonical == bank)
    }

    fn any_view_uses_bank(&self, bank: u64, contexts: impl IntoIterator<Item = Context>) -> bool {
        contexts
            .into_iter()
            .any(|ctx| self.view_uses_bank(ctx, bank))
    }

    fn idle_upgrade_root(&self, id: u64) -> bool {
        self.canonical(id) == id
            && ACTIVE.try_lock().is_ok_and(|views| {
                views
                    .values()
                    .all(|view| !self.view_uses_bank(view.context, id))
            })
    }

    fn linked_child_allowed(&self, child: u64, parent: u64) -> bool {
        let canonical = self.canonical(child);
        canonical != self.canonical(parent)
            && self
                .bags
                .get(&canonical)
                .is_some_and(|bag| bag.valid() && !bag.has_inception() && !bag.has_children())
    }
    fn lockout(&self, id: u64, tier: u8, parent: Option<Parent>) -> Option<&'static str> {
        parent.map_or_else(
            || self.root_lockout(id, tier),
            |parent| self.child_lockout(id, tier, parent),
        )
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
        if self.group_view(parent.bag, parent.tier) != parent.link {
            return Some("Nested backpack parent link changed. Reopen the backpack.");
        }
        let valid_parent = if placed {
            self.placed
                .get(&parent.bag)
                .is_some_and(|p| single_bag(&p.stack) == Some((parent.bag, parent.tier)))
                && self.bags.get(&parent.bag).is_some_and(Bag::valid)
                && !self.nested(parent.bag)
        } else {
            self.root_lockout(parent.bag, parent.tier).is_none()
        };
        if id == parent.bag || id == parent.backing() || !valid_parent {
            return Some("Nested backpack parent storage is inaccessible.");
        }
        let Some(root) = self.bags.get(&parent.backing()) else {
            return Some("Nested backpack parent storage is inaccessible.");
        };
        if (parent.link.is_none() && root.tier != parent.tier) || !root.has_inception() {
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
        if self.group_view(id, tier).is_some() && !self.linked_child_allowed(id, parent.bag) {
            return Some("This linked child no longer has an eligible Inception parent.");
        }
        if self.bags[&id].has_inception() {
            return Some("Nested backpack cannot have an Inception upgrade.");
        }
        // A nested view is tied to a single parent slot; duplicated carriers
        // must never expose independent editable views of the same contents.
        (!self.unique_nested_reference(id))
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
        if ctx.link.is_some()
            || (ctx.parent.is_some() && processing::recipe_index(ctx.page).is_some())
        {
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
            let root_link = ctx.parent.map_or(ctx.link, |parent| parent.link);
            if !placed_page_supported(ctx.page)
                || !self.placed.get(&root).is_some_and(|p| {
                    p.position == cell.position
                        && single_bag(&p.stack) == Some((root, carrier_tier))
                })
                || self.nested(root)
                || self.group_view(root, carrier_tier) != root_link
                || !self
                    .bags
                    .get(&root)
                    .is_some_and(|bag| bag.valid() && bag.tier == carrier_tier)
            {
                return Some("Placed backpack ownership changed.");
            }
            if let Some(parent) = ctx.parent {
                return self
                    .child_lockout_at(ctx.bag, ctx.carrier_tier(), parent, true)
                    .or_else(|| {
                        ctx.selector_page()
                            .is_some()
                            .then_some("Nested backpack view changed.")
                    })
                    .or_else(|| self.backing_lockout(ctx));
            }
            return self.backing_lockout(ctx);
        }
        self.lockout(ctx.bag, ctx.carrier_tier(), ctx.parent)
            .or_else(|| self.backing_lockout(ctx))
    }

    fn backing_lockout(&self, ctx: Context) -> Option<&'static str> {
        if self.group_view(ctx.bag, ctx.carrier_tier()) != ctx.link {
            return Some("Linked storage changed. Reopen the backpack.");
        }
        (!self
            .bags
            .get(&self.canonical(ctx.bag))
            .is_some_and(|bag| bag.valid() && bag.tier == ctx.tier))
        .then_some("Backpack storage tier changed. Reopen the backpack.")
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
            tier: ctx.carrier_tier(),
            slot: usize::from(page) * PAGE_SIZE + slot,
            link: ctx.link,
        };
        let root = self
            .bags
            .get(&parent.backing())
            .ok_or("Nested backpack parent storage is inaccessible.")?;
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
            .get_mut(&parent.backing())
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
                && (!self.sleeping.contains_key(&self.canonical(ctx.bag))
                    || sleeping::unchanged(previous, slots))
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
        let bank = self.canonical(ctx.bag);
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
            if !inception::active(bag) {
                return false;
            }
            // An unopened bag has no identity yet. An initialized child must be
            // distinct, backed by saved data, and not itself an Inception bag.
            if let Identity::Existing(child) = identity
                && (child == ctx.bag
                    || child == bank
                    || self.placed.contains_key(&child)
                    || (self.group_view(child, child_tier).is_some()
                        && !self.linked_child_allowed(child, bank))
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
                    || self
                        .bags
                        .iter()
                        .any(|(&id, b)| id != bank && b.references().any(|nested| nested == child)))
            {
                return false;
            }
        }
        true
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct Parent {
    // Physical carrier of the menu. Its own tier can differ from the shared bank.
    bag: u64,
    tier: u8,
    slot: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    link: Option<linked::View>,
}

impl Parent {
    fn backing(self) -> u64 {
        self.link.map_or(self.bag, |link| link.canonical)
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    guest_holder: Option<Owner>,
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
    const fn can_defer_upgrade_redraw(self) -> bool {
        self.page == UPGRADES
            && self.placed.is_none()
            && self.parent.is_none()
            && self.link.is_none()
            && self.guest_holder.is_none()
            && self.infinity == 0
            && !self.admin
    }
    fn root(self) -> (u64, u8) {
        // A linked child resolves its own bank, but the one physical lease
        // remains the ordinary parent worn or carried by the consenting player.
        self.parent
            .map_or((self.bag, self.carrier_tier()), |p| (p.bag, p.tier))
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
    automation: moddedmc_api::containers::GuardedArchiveTransfer,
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
    pending_upgrade_redraw: bool,
    screen: Option<moddedmc_api::native_screen::View>,
    selector: Option<Vec<Stack>>,
    bag: Option<Bag>,
    processing_slots: Option<Vec<Stack>>,
    choices: Option<Vec<processing::Choice>>,
    anvil_preview: Option<crafting::AnvilResult>,
    projection: Vec<Stack>,
    templates: Option<templates::Screen>,
}
impl ActiveView {
    fn displayed_child(&self, context: Context, slot: usize) -> Option<&Stack> {
        if self.context != context {
            return None;
        }
        if let Some(preimages) = &self.selector {
            preimages.get(slot)
        } else if context.page < UPGRADES && slot < context.slots {
            self.projection.get(slot)
        } else {
            None
        }
    }
}
struct TrackedMap<K, V> {
    non_empty: std::sync::atomic::AtomicBool,
    inner: LazyLock<Mutex<HashMap<K, V>>>,
}

struct TrackedMapGuard<'a, K, V> {
    non_empty: &'a std::sync::atomic::AtomicBool,
    guard: std::sync::MutexGuard<'a, HashMap<K, V>>,
}

impl<K, V> TrackedMap<K, V> {
    const fn new() -> Self {
        fn init<K, V>() -> Mutex<HashMap<K, V>> {
            Mutex::new(HashMap::new())
        }
        Self {
            non_empty: std::sync::atomic::AtomicBool::new(false),
            inner: LazyLock::new(init::<K, V>),
        }
    }

    fn has_entries(&self) -> bool {
        self.non_empty.load(std::sync::atomic::Ordering::Acquire)
    }

    fn lock(&self) -> Result<TrackedMapGuard<'_, K, V>, ()> {
        self.inner
            .lock()
            .map(|guard| TrackedMapGuard {
                non_empty: &self.non_empty,
                guard,
            })
            .map_err(|_| ())
    }

    fn try_lock(&self) -> Result<TrackedMapGuard<'_, K, V>, ()> {
        self.inner
            .try_lock()
            .map(|guard| TrackedMapGuard {
                non_empty: &self.non_empty,
                guard,
            })
            .map_err(|_| ())
    }
}

impl<K, V> std::ops::Deref for TrackedMapGuard<'_, K, V> {
    type Target = HashMap<K, V>;
    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<K, V> std::ops::DerefMut for TrackedMapGuard<'_, K, V> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard
    }
}

impl<K, V> Drop for TrackedMapGuard<'_, K, V> {
    fn drop(&mut self) {
        self.non_empty
            .store(!self.guard.is_empty(), std::sync::atomic::Ordering::Release);
    }
}

static ACTIVE: TrackedMap<u64, ActiveView> = TrackedMap::new();
#[derive(Clone, Copy)]
enum Destination {
    Page(u8),
    RefreshFilter(u8),
    RefreshCargo(u8),
    Templates(templates::View),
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
/// The native text transport registers one callback per mod. Route using the
/// authenticated menu context so visiting either workshop first cannot disable
/// the other, and no submitted name can be reinterpreted as another action.
fn workshop_text_from_screen(world: World<'_>, context: &[u8], input: &str) {
    let Ok(ctx) = serde_json::from_slice::<Context>(context) else {
        return;
    };
    if ctx.page == templates::PAGE {
        templates::save_named_from_screen(world, ctx, input);
    } else if processing::anvil_index(ctx.page).is_some() {
        rename_from_screen(world, ctx, input);
    }
}

struct BackpackSearch;
impl moddedmc_api::native_screen::PhysicalSearch for BackpackSearch {
    fn submit(world: World<'_>, viewer: &moddedmc_api::Player<'_>, context: &[u8], phrase: &str) {
        let (Some(host), Ok(ctx)) = (HOST.get(), serde_json::from_slice::<Context>(context)) else {
            return;
        };
        // A guest may search the view locally without reading or saving another
        // player's phrase; no query can become an inventory operation.
        if ctx.page >= UPGRADES
            || ctx.guest_holder.is_some()
            || !sophisticated_template_data::SearchSettings::valid(phrase)
        {
            return;
        }
        host.entities
            .with_entity(world, ctx.owner.entity, |entity| {
                if !ctx.owner.matches(entity)
                    || !entity
                        .as_player()
                        .is_some_and(|p| p.name() == viewer.name())
                    || !active(ctx)
                    || !authorized_context(world, entity, ctx)
                {
                    return None;
                }
                let _lock = STORE_LOCK.try_lock().ok()?;
                let mut store = read(world)?;
                if !store.live_context(world, ctx) || !active(ctx) {
                    return None;
                }
                let bag = store.recipe_bag_mut(ctx)?;
                if !bag
                    .settings
                    .search
                    .remembers(|| templates::remember_for(world, ctx.owner.uuid))
                    || bag.settings.search.phrase == phrase
                {
                    return Some(());
                }
                bag.settings.search.phrase = phrase.to_owned();
                write(world, &store).then_some(())?;
                if let Ok(mut views) = ACTIVE.lock()
                    && let Some(view) = views
                        .get_mut(&ctx.root().0)
                        .filter(|view| view.context == ctx)
                    && let Some(bag) = view.bag.as_mut()
                {
                    bag.settings.search.phrase = phrase.to_owned();
                }
                Some(())
            });
    }
}

fn rename_from_screen(world: World<'_>, ctx: Context, name: &str) {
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
            if ctx.parent.is_some()
                && (snapshot
                    .slots
                    .iter()
                    .chain([&snapshot.cursor])
                    .any(|raw| stack_bag(raw).is_some_and(|(id, _)| id == ctx.bag))
                    || !no_foreign_carrier(world, Some(entity), ctx.bag))
            {
                return None;
            }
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
                let (root, tier) = ctx.root();
                let carries_root = |raw: &[u8]| stack_bag(raw).is_some_and(|(id, _)| id == root);
                let present = ctx.guest_holder.map_or_else(
                    || worn::unique(world, entity, &snapshot.slots, root, tier),
                    |holder| {
                        guest_write_allowed(world, entity, ctx, holder)
                            && !snapshot.slots.iter().any(|raw| carries_root(raw))
                    },
                );
                if !present || carries_root(&snapshot.cursor) {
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

fn guest_can_select_child(ctx: Context) -> bool {
    ctx.parent.is_none() && ctx.inception && ctx.child_page().is_some()
}

fn workstation_page(page: u8) -> bool {
    processing::anvil_index(page).is_some()
        || processing::cooking_page_kind(page).is_some()
        || processing::craft_index(page).is_some()
        || processing::stone_index(page).is_some()
        || processing::smith_index(page).is_some()
}

/// Shared tools operate on a single physical wrapper, but the active player
/// owns the cursor and the cost or award. Other specialized pages stay private.
fn workstation_navigation(ctx: Context, tag: u64, quick_move: bool) -> Option<Destination> {
    Some(if ctx.page == UPGRADES {
        if let Ok(page) = u8::try_from(tag)
            && processing::cooking_page_kind(page).is_some()
        {
            return Some(Destination::Page(page));
        }
        let (start, page) = [
            (processing::ANVIL_OPEN, processing::ANVIL_FIRST_PAGE),
            (processing::CRAFT_OPEN, processing::CRAFT_FIRST_PAGE),
            (processing::STONE_OPEN, processing::STONE_FIRST_PAGE),
            (processing::SMITH_OPEN, processing::SMITH_FIRST_PAGE),
        ]
        .into_iter()
        .find(|(start, _)| (*start..*start + u64::from(MAX_UPGRADES)).contains(&tag))?;
        Destination::Page(page + (tag - start) as u8)
    } else if processing::recipe_index(ctx.page).is_some() && tag == processing::RECIPE_SHIFT {
        Destination::RecipeShift
    } else if processing::anvil_index(ctx.page).is_some() {
        match tag {
            processing::ANVIL_TAKE => Destination::AnvilTake(recipe_output::target(quick_move)),
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return None,
        }
    } else if processing::cooking_page_kind(ctx.page).is_some() && tag == u64::from(UPGRADES) {
        Destination::Page(UPGRADES)
    } else if processing::stone_index(ctx.page).is_some() {
        match tag {
            processing::STONE_TAKE => Destination::StoneTake(recipe_output::target(quick_move)),
            processing::STONE_REFILL => Destination::StoneRefill,
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            tag if (processing::STONE_SELECT..processing::STONE_SELECT + 45).contains(&tag) => {
                Destination::StoneSelect((tag - processing::STONE_SELECT) as usize)
            }
            _ => return None,
        }
    } else if processing::smith_index(ctx.page).is_some() {
        match tag {
            processing::SMITH_TAKE => Destination::SmithTake(recipe_output::target(quick_move)),
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return None,
        }
    } else if processing::craft_index(ctx.page).is_some() {
        match tag {
            processing::CRAFT_TAKE => Destination::CraftTake(recipe_output::target(quick_move)),
            processing::CRAFT_REFILL => Destination::CraftRefill,
            processing::CRAFT_NEXT => Destination::CraftNext,
            tag if tag == u64::from(UPGRADES) => Destination::Page(UPGRADES),
            _ => return None,
        }
    } else {
        return None;
    })
}

fn resource_page(page: u8) -> bool {
    tank::index(page).is_some() || battery::index(page).is_some() || xp::index(page).is_some()
}

// The released AnotherPlayerSubBackpack resolves an actual linked endpoint
// in the consenting wearer's parent slot. Keep the new guest scope to one
// linked child of an ordinary worn parent; no placed or linked parent expansion.
fn guest_linked_child(ctx: Context) -> bool {
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && ctx.parent.is_some_and(|parent| parent.link.is_none())
        && ctx.link.is_some()
}

// The existing Tank/Battery paths still admit only the wearer's root or
// one ordinary child. Their mutable wrapper projection needs separate proof
// before a linked-child resource view is allowed.
fn guest_resources(ctx: Context) -> bool {
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && (ctx.parent.is_none() || ctx.link.is_none())
}

// Manual XP already compares the exact displayed wrapper and the current
// canonical Archive/physical payer. Do not authorize Tank or Battery pages.
fn guest_resource_page(ctx: Context, page: u8) -> bool {
    (guest_resources(ctx) && resource_page(page))
        || (guest_linked_child(ctx) && xp::index(page).is_some())
}

// Compare physical identities only: carrying a different real Ender member
// is not carrying either the exposed wrapper or the consenting wearer's bag.
fn guest_resource_carrier(ctx: Context, raw: &[u8]) -> bool {
    stack_bag(raw).is_some_and(|(id, _)| id == ctx.bag || id == ctx.root().0)
}

fn resource_navigation(ctx: Context, tag: u64) -> Option<Destination> {
    if ctx.page == UPGRADES {
        for (first_tag, first_page) in [
            (TANK_OPEN, tank::FIRST_PAGE),
            (BATTERY_OPEN, battery::FIRST_PAGE),
            (XP_OPEN, xp::FIRST_PAGE),
        ] {
            if (first_tag..first_tag + u64::from(MAX_UPGRADES)).contains(&tag) {
                return Some(Destination::Page(first_page + (tag - first_tag) as u8));
            }
        }
    }
    (resource_page(ctx.page) && tag == u64::from(UPGRADES)).then_some(Destination::Page(UPGRADES))
}

fn resource_view_live(world: World<'_>, host: &Host, ctx: Context) -> bool {
    host.entities
        .with_entity(world, ctx.owner.entity, |viewer| {
            if !ctx.owner.matches(viewer) || !authorized_context(world, viewer, ctx) {
                return false;
            }
            if let Some(holder) = ctx.guest_holder {
                return guest_resources(ctx) && guest_write_allowed(world, viewer, ctx, holder);
            }
            let (id, tier) = ctx.root();
            ctx.placed.is_some() || nerfs::active_carrier(world, viewer, id, tier)
        })
        .unwrap_or(false)
}

fn guest_tank_exchange(ctx: Context, tag: u64) -> bool {
    guest_resources(ctx) && tank::index(ctx.page).is_some() && tag == tank::EXCHANGE
}

fn guest_medicine(ctx: Context) -> bool {
    // Linked and ordinary child screens edit the admitted wrapper, not the
    // wearer's private settings. The actual held parent and canonical wrapper
    // are still checked for each change; passive primary selection is unchanged.
    ctx.guest_holder.is_some()
        && ctx.placed.is_none()
        && (ctx.parent.is_none() || ctx.link.is_none() || guest_linked_child(ctx))
}

fn guest_filter_page(ctx: Context, page: u8) -> bool {
    (FILTER_PAGE..FILTER_PAGE + MAX_UPGRADES).contains(&page)
        || guest_medicine(ctx) && alchemy::extra_filter_slot(page).is_some()
}

/// AnotherPlayer::onUpgradeChanged and BackpackContainer::openSettings use the
/// same worn wrapper. Neither player's private templates nor the wearer's
/// sharing preference are shared bag pages.
fn guest_destination_supported(ctx: Context, destination: Destination) -> bool {
    match destination {
        Destination::Page(page) if page < UPGRADES => {
            ctx.selector_page() == Some(page)
                || ctx.page < UPGRADES && page.abs_diff(ctx.page) <= 1
                || ctx.page == UPGRADES && page == 0
                || ctx.settings_page().is_some_and(|(_, back)| back == page)
        }
        Destination::Page(page) if page == UPGRADES => {
            ctx.page <= UPGRADES
                || guest_filter_page(ctx, ctx.page)
                || workstation_page(ctx.page)
                || guest_resource_page(ctx, ctx.page)
        }
        Destination::Page(page) if guest_resource_page(ctx, page) => {
            ctx.page == UPGRADES || ctx.page == page
        }
        Destination::Page(page) if workstation_page(page) => {
            ctx.page == UPGRADES || ctx.page == page
        }
        Destination::CraftTake(_) | Destination::CraftRefill | Destination::CraftNext => {
            processing::craft_index(ctx.page).is_some()
        }
        Destination::StoneSelect(_) | Destination::StoneTake(_) | Destination::StoneRefill => {
            processing::stone_index(ctx.page).is_some()
        }
        Destination::SmithTake(_) => processing::smith_index(ctx.page).is_some(),
        Destination::AnvilTake(_) => processing::anvil_index(ctx.page).is_some(),
        Destination::RecipeShift => processing::recipe_index(ctx.page).is_some(),
        Destination::Page(page) if guest_filter_page(ctx, page) => {
            (ctx.page == UPGRADES && alchemy::extra_filter_slot(page).is_none())
                || ctx.page == page
                || (guest_medicine(ctx)
                    && guest_filter_page(ctx, ctx.page)
                    && ctx.filter_slot().is_some_and(|slot| {
                        [alchemy::PREVIOUS, alchemy::NEXT]
                            .into_iter()
                            .any(|tag| alchemy::turn_page(ctx.page, slot, tag) == Some(page))
                    }))
        }
        Destination::RefreshFilter(page) => guest_filter_page(ctx, ctx.page) && page == ctx.page,
        Destination::RefreshCargo(page) => page == ctx.page && page < UPGRADES,
        Destination::Page(page) if (MEMORY_PAGE..NOSORT_PAGE + UPGRADES).contains(&page) => {
            ctx.page < UPGRADES
                && (page == MEMORY_PAGE + ctx.page || page == NOSORT_PAGE + ctx.page)
                || ctx.page == page
        }
        Destination::Page(page) if (DISPLAY_PAGE..DISPLAY_PAGE + UPGRADES).contains(&page) => ctx
            .settings_page()
            .is_some_and(|(_, back)| page == DISPLAY_PAGE + back),
        Destination::Page(page) => {
            guest_can_select_child(ctx) && ctx.page < UPGRADES && page == SELECTOR + ctx.page
        }
        Destination::Child(slot) => {
            guest_can_select_child(ctx) && ctx.selector_page().is_some() && slot < ctx.slots
        }
        Destination::HoveredChild(slot, _) => {
            guest_can_select_child(ctx) && ctx.page < UPGRADES && slot < ctx.slots
        }
        Destination::Parent => ctx.parent.is_some() && ctx.page < UPGRADES,
        _ => false,
    }
}

/// Only edits to the actual bag settings belonging to this live page. Do not
/// route a guest to templates, the sharing toggle, or owner-only operations.
fn guest_settings_edit(ctx: Context, tag: u64) -> bool {
    let Some((memory, _)) = ctx.settings_page() else {
        return false;
    };
    if ctx.display_page() {
        return (DISPLAY_SLOT..DISPLAY_SLOT + PAGE_SIZE as u64).contains(&tag)
            || matches!(
                tag,
                DISPLAY_ROTATE_LEFT
                    | DISPLAY_ROTATE_RIGHT
                    | DISPLAY_DEPTH_DOWN
                    | DISPLAY_DEPTH_UP
                    | DISPLAY_DEPTH_RESET
                    | DISPLAY_COLOR
            );
    }
    matches!(tag, SETTINGS_SELECT_ALL | SETTINGS_CLEAR_ALL)
        || if memory {
            tag == MEMORY_COMPONENTS
                || (MEMORY_TOGGLE..MEMORY_TOGGLE + PAGE_SIZE as u64).contains(&tag)
        } else {
            tag == SORT_MODE || (NOSORT_TOGGLE..NOSORT_TOGGLE + PAGE_SIZE as u64).contains(&tag)
        }
}

// These controls edit only the installed filter through its existing exact-stack
// compare and read the active guest's own cursor; a ghost sample is never a debit.
fn auto_cooking_control(tag: u64) -> bool {
    matches!(tag, 527..=533 | 536)
        || (processing::COOK_INPUT_GHOST..processing::COOK_FUEL_GHOST + 20).contains(&tag)
}

fn guest_cooking_edit(ctx: Context, tag: u64) -> bool {
    (ctx.parent.is_none()
        || (ctx.link.is_none() && ctx.placed.is_none())
        || guest_linked_child(ctx))
        && processing::cooking_page_kind(ctx.page).is_some()
        && auto_cooking_control(tag)
}

fn guest_filter_edit(ctx: Context, tag: u64) -> bool {
    guest_filter_page(ctx, ctx.page)
        && ((GHOST..FILTER_TARGET + PAGE_SIZE as u64).contains(&tag)
            || guest_medicine(ctx) && alchemy::worn_rule_control(ctx.page, tag))
}

fn guest_navigation(ctx: Context, tag: u64, quick_move: bool) -> Option<Destination> {
    let destination = if let Some(destination) = workstation_navigation(ctx, tag, quick_move) {
        destination
    } else if let Some(destination) = resource_navigation(ctx, tag) {
        destination
    } else if guest_medicine(ctx)
        && guest_filter_page(ctx, ctx.page)
        && let Some(page) = ctx
            .filter_slot()
            .and_then(|slot| alchemy::turn_page(ctx.page, slot, tag))
    {
        Destination::Page(page)
    } else if tag == RETURN_PARENT && ctx.parent.is_some() {
        Destination::Parent
    } else if let Some(slot) = ctx
        .selector_page()
        .and_then(|_| tag.checked_sub(OPEN_CHILD))
        .and_then(|slot| usize::try_from(slot).ok())
    {
        Destination::Child(slot)
    } else {
        Destination::Page(u8::try_from(tag).ok()?)
    };
    guest_destination_supported(ctx, destination).then_some(destination)
}

fn placed_destination_supported(page: u8, destination: Destination) -> bool {
    match destination {
        Destination::Page(page) | Destination::RefreshFilter(page) => placed_page_supported(page),
        Destination::RefreshCargo(page) => page < UPGRADES,
        Destination::Templates(_) => true,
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
    LinkPlaced {
        cell: placed_transfer::Session,
        slot: u8,
        raw: Vec<u8>,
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
    Guest {
        bag: u64,
        tier: u8,
        holder: Owner,
    },
    GuestFresh {
        tier: u8,
        holder: Owner,
        raw: Vec<u8>,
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
    ToggleBed {
        context: Context,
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
static PENDING: TrackedMap<(usize, i32), (Owner, OpenRequest)> = TrackedMap::new();
static CAPABILITY_REFRESH: TrackedMap<(usize, i32), Context> = TrackedMap::new();

fn queue_capability_refresh(world: World<'_>, context: Context) {
    if let Ok(mut pending) = CAPABILITY_REFRESH.lock() {
        pending.insert((world.id(), context.owner.entity), context);
    }
}

/// After a paid archive mutation, refresh only viewers actually showing the
/// changed cargo. Editors and unrelated pages keep their current screen.
fn queue_cargo_refresh(world: World<'_>, store: &Store, source: u64) {
    for ctx in changed_cargo_views(store, source) {
        queue_capability_refresh(world, ctx);
    }
}

fn changed_cargo_views(store: &Store, source: u64) -> Vec<Context> {
    let Some(after) = store.bags.get(&source) else {
        return Vec::new();
    };
    if let Ok(views) = ACTIVE.lock() {
        views
            .values()
            .filter_map(|view| {
                let ctx = view.context;
                if ctx.page >= UPGRADES
                    || store.canonical(ctx.bag) != source
                    || !store.valid_context(ctx)
                {
                    return None;
                }
                let before = view.bag.as_ref()?.page(ctx.storage_page())?;
                let after = after.page(ctx.storage_page())?;
                (before.len() != after.len()
                    || before.iter().zip(after).any(|(a, b)| !same_stack(a, b)))
                .then_some(ctx)
            })
            .collect()
    } else {
        Vec::new()
    }
}

fn refresh_capability_views(world: World<'_>, host: &Host, now: u64) {
    if !CAPABILITY_REFRESH.has_entries() {
        return;
    }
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
        // A deferred upgrade rebuild is serviced once by the ordinary queue.
        // A capability refresh must not retry it again in this same tick.
        if pending_upgrade_redraw(context).is_some() {
            queue_upgrade_redraw(world, context);
            continue;
        }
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
                            destination: if context.page < UPGRADES && context.infinity == 0 {
                                Destination::RefreshCargo(context.page)
                            } else {
                                Destination::Page(context.page)
                            },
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
fn upgrade_counts(slots: &[Stack]) -> [usize; 10] {
    let mut groups = [0; 10];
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
            "sleeping_upgrade" => 9,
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
    if sleeping::RECIPES.contains(&finish.recipe) {
        return sleeping::finish(finish);
    }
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
    let rule = release_finishers::FINISHERS.get(finish.recipe)?;
    let mut sources = finish
        .grid
        .iter()
        .filter(|raw| item_id(raw).is_some_and(|id| upgrade(&id)));
    let source = *sources.next()?;
    if sources.next().is_some()
        || !rule.accepts(&single_item_id(source)?, |_, _| false)
        || single_item_id(finish.result)? != rule.output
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
#[derive(Clone, Copy, Default)]
struct StoreFlags {
    has_bags: bool,
    has_placed: bool,
    has_sleeping: bool,
    has_everlasting: bool,
    has_magnet: bool,
    has_pickup: bool,
    has_feeding: bool,
    has_alchemy: bool,
    has_pump: bool,
    has_xp_pump: bool,
    has_refill: bool,
    has_processing: bool,
    has_cooking: bool,
}

struct CachedStore {
    bytes: Vec<u8>,
    store: Arc<Store>,
    flags: StoreFlags,
}

fn compute_store_flags(store: &Store) -> StoreFlags {
    let mut flags = StoreFlags {
        has_bags: !store.bags.is_empty(),
        has_placed: !store.placed.is_empty(),
        has_sleeping: !store.sleeping.is_empty(),
        ..StoreFlags::default()
    };
    for bag in store.bags.values() {
        let valid = bag.valid();
        for stack in bag.upgrades.iter().flatten() {
            let Some(id) = single_item_id(stack) else {
                continue;
            };
            let Some(name) = id.strip_prefix(NS) else {
                continue;
            };
            match name {
                "everlasting_upgrade" if valid => flags.has_everlasting = true,
                "magnet_upgrade" | "advanced_magnet_upgrade" => flags.has_magnet = true,
                "pickup_upgrade" | "advanced_pickup_upgrade" => flags.has_pickup = true,
                "feeding_upgrade" | "advanced_feeding_upgrade" => flags.has_feeding = true,
                "alchemy_upgrade" | "advanced_alchemy_upgrade" => flags.has_alchemy = true,
                "pump_upgrade" | "advanced_pump_upgrade" => flags.has_pump = true,
                "xp_pump_upgrade" => flags.has_xp_pump = true,
                "refill_upgrade" | "advanced_refill_upgrade" => flags.has_refill = true,
                "battery_upgrade"
                | "tank_upgrade"
                | "compacting_upgrade"
                | "advanced_compacting_upgrade"
                | "void_upgrade"
                | "advanced_void_upgrade" => flags.has_processing = true,
                "smelting_upgrade"
                | "auto_smelting_upgrade"
                | "smoking_upgrade"
                | "auto_smoking_upgrade"
                | "blasting_upgrade"
                | "auto_blasting_upgrade" => {
                    flags.has_processing = true;
                    flags.has_cooking = true;
                }
                _ => {}
            }
        }
    }
    flags
}

static EMPTY_STORE: LazyLock<Arc<Store>> = LazyLock::new(|| Arc::new(Store::default()));

static STORE_CACHE: TrackedMap<usize, CachedStore> = TrackedMap::new();

fn with_cached_entry<R>(
    world: World<'_>,
    f: impl FnOnce(&Arc<Store>, StoreFlags) -> R,
) -> Option<R> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    let Some(bytes) = host.saved.read(&world, key) else {
        if STORE_CACHE.has_entries()
            && let Ok(mut cache) = STORE_CACHE.lock()
        {
            cache.remove(&world.id());
        }
        return Some(f(&EMPTY_STORE, StoreFlags::default()));
    };
    if let Ok(cache) = STORE_CACHE.lock()
        && let Some(entry) = cache.get(&world.id())
        && entry.bytes == bytes
    {
        return Some(f(&entry.store, entry.flags));
    }
    let store = Arc::new(Store::decode(&bytes)?);
    let flags = compute_store_flags(&store);
    let result = f(&store, flags);
    if let Ok(mut cache) = STORE_CACHE.lock() {
        cache.insert(
            world.id(),
            CachedStore {
                bytes,
                store,
                flags,
            },
        );
    }
    Some(result)
}

fn with_cached_store<R>(world: World<'_>, f: impl FnOnce(&Store) -> R) -> Option<R> {
    with_cached_entry(world, |store, _| f(store))
}

fn store_flags(world: World<'_>) -> StoreFlags {
    with_cached_entry(world, |_, flags| flags).unwrap_or_default()
}

fn read_shared(world: World<'_>) -> Option<Arc<Store>> {
    with_cached_entry(world, |store, _| Arc::clone(store))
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
                    flags: compute_store_flags(store),
                    store: Arc::new(store.clone()),
                },
            );
        }
        ok
    })
}
fn player_bags(world: World<'_>, entity: Entity<'_>) -> impl Iterator<Item = Vec<u8>> {
    worn::carried(world, entity)
        .into_iter()
        .map(|bag| bag.raw)
        .chain((0..=40).filter_map(move |slot| {
            crate::tier(&entity.player_inventory_item(slot)?)?;
            entity.player_inventory_stack(slot)
        }))
}

fn has_bag(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8) -> bool {
    unique_carrier(player_bags(world, entity), id, tier)
}

/// Compare against loaded and persisted foreign player images across dimensions.
fn no_foreign_carrier(world: World<'_>, except: Option<Entity<'_>>, id: u64) -> bool {
    worn::foreign_clear(world, except, id)
        && player_transactions::require_player_custody().is_ok_and(|custody| {
            custody.foreign_clear(world, except.map(|player| player.id()), |raw| {
                stack_bag(raw).is_some_and(|(other, _)| other == id)
            })
        })
}
fn carries_id(world: World<'_>, entity: Entity<'_>, id: u64) -> bool {
    player_bags(world, entity).any(|raw| stack_bag(&raw).is_some_and(|(other, _)| other == id))
}

fn has_unique_loaded_carrier(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8) -> bool {
    has_bag(world, entity, id, tier) && no_foreign_carrier(world, Some(entity), id)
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
    with_cached_store(world, |store| everlasting(store, raw)).unwrap_or(false)
}

fn everlasting_placements(world: World<'_>) -> Vec<[i32; 3]> {
    let Some(dimension) = world.dimension_id() else {
        return Vec::new();
    };
    with_cached_store(world, |store| {
        store
            .placed
            .iter()
            .filter(|(id, placement)| {
                placement.dimension == dimension
                    && everlasting_upgrade(store, **id)
                    && pump::live_endpoint(world, store, **id, placement)
            })
            .map(|(_, placement)| placement.position)
            .collect()
    })
    .unwrap_or_default()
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
fn unique_carrier(stacks: impl IntoIterator<Item = impl AsRef<[u8]>>, id: u64, tier: u8) -> bool {
    // Count even malformed duplicates, but never authorize one as the carrier.
    let mut matching = stacks
        .into_iter()
        .filter(|raw| stack_bag(raw.as_ref()).is_some_and(|(bag, _)| bag == id));
    matching.next().and_then(|raw| single_bag(raw.as_ref())) == Some((id, tier))
        && matching.next().is_none()
}
fn active(context: Context) -> bool {
    ACTIVE.has_entries()
        && ACTIVE.lock().is_ok_and(|active| {
            active
                .get(&context.root().0)
                .is_some_and(|view| view.context == context)
        })
}

// The old inventory slots remain usable while their actual paid cursor is
// occupied, but none of the old dynamic control actions remain authoritative.
fn controls_active(context: Context) -> bool {
    ACTIVE.has_entries()
        && ACTIVE.lock().is_ok_and(|active| {
            active
                .get(&context.root().0)
                .is_some_and(|view| view.context == context && !view.pending_upgrade_redraw)
        })
}

// Capture the actual visible upgrade image so a further archive change
// between observing the native cursor and acquiring STORE_LOCK cannot be
// mistaken for the already observed redraw.
fn pending_upgrade_redraw(context: Context) -> Option<Vec<Stack>> {
    if !context.can_defer_upgrade_redraw() {
        return None;
    }
    let views = ACTIVE.lock().ok()?;
    let view = views.get(&context.root().0)?;
    if view.context != context || !view.pending_upgrade_redraw {
        return None;
    }
    Some(view.bag.as_ref()?.upgrades.clone())
}

fn authorized_context(world: World<'_>, entity: Entity<'_>, ctx: Context) -> bool {
    if let Some(holder) = ctx.guest_holder {
        let cargo = ctx.page < UPGRADES;
        let public_menu = ctx.page == UPGRADES
            || ctx.settings_page().is_some()
            || guest_filter_page(ctx, ctx.page)
            || workstation_page(ctx.page)
            || guest_resource_page(ctx, ctx.page);
        return (cargo || guest_can_select_child(ctx) || public_menu)
            && worn::guest_can_view(world, entity, holder, ctx.root().0, ctx.root().1)
            && ((cargo && ctx.parent.is_none())
                || with_cached_store(world, |store| store.valid_context(ctx)).unwrap_or(false));
    }
    if let Some(cell) = ctx.placed {
        placed_transfer::authorize(world, entity, ctx.root().0, ctx.root().1, cell)
            && with_cached_store(world, |store| store.valid_context(ctx)).unwrap_or(false)
            && (ctx.parent.is_none()
                || (!carries_id(world, entity, ctx.bag)
                    && no_foreign_carrier(world, Some(entity), ctx.bag)))
    } else {
        has_unique_loaded_carrier(world, entity, ctx.root().0, ctx.root().1)
            && (ctx.parent.is_none()
                || !workstation_page(ctx.page)
                || (!carries_id(world, entity, ctx.bag)
                    && no_foreign_carrier(world, Some(entity), ctx.bag)))
    }
}
/// The host's native view, not the last remembered page, determines whether
/// a carrier currently has a menu. Never acquire a native menu lock under
/// STORE_LOCK (the click path locks in the opposite order).
fn closed_root(host: &Host, world: World<'_>, entity: Entity<'_>, id: u64) -> Option<bool> {
    if !ACTIVE.has_entries() {
        return Some(true);
    }
    let context = ACTIVE.lock().ok()?.get(&id).map(|v| v.context);
    if let Some(ctx) = context {
        let kind = *KIND.get()?;
        let viewer_open = if ctx.owner.matches(entity) {
            entity
                .as_player()
                .is_some_and(|player| host.cursor.get(&player, kind, ctx.menu).is_some())
        } else if ctx.guest_holder.is_some() {
            host.entities
                .with_entity(world, ctx.owner.entity, |viewer| {
                    ctx.owner.matches(viewer)
                        && viewer.as_player().is_some_and(|player| {
                            host.cursor.get(&player, kind, ctx.menu).is_some()
                        })
                })
                .unwrap_or(false)
        } else {
            false
        };
        if viewer_open {
            return Some(false);
        }
        let mut views = ACTIVE.lock().ok()?;
        if views.get(&id).is_some_and(|v| v.context == ctx) {
            views.remove(&id);
        }
    }
    Some(!ACTIVE.lock().ok()?.contains_key(&id))
}
// A closed bag can leave the player's inventory before any upgrade tick
// observes the close. Don't leave its old view blocking recovery indefinitely.
fn retire_carried_sessions(world: World<'_>) {
    if !ACTIVE.has_entries() {
        return;
    }
    let (Some(host), Some(&kind)) = (HOST.get(), KIND.get()) else {
        return;
    };
    let contexts: Vec<_> = match ACTIVE.try_lock() {
        Ok(views) => views
            .values()
            .map(|view| view.context)
            .filter(|ctx| ctx.placed.is_none())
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
                    && entity
                        .as_player()
                        .is_some_and(|player| host.cursor.get(&player, kind, ctx.menu).is_some())
                    && ((ctx.guest_holder.is_none() && ctx.link.is_none())
                        || (authorized_context(actual, entity, ctx)
                            && read(actual).is_some_and(|store| store.valid_context(ctx))))
            })
            .unwrap_or(false);
        if !live
            && let Ok(mut views) = ACTIVE.try_lock()
            && views
                .get(&ctx.root().0)
                .is_some_and(|view| view.context == ctx)
        {
            views.remove(&ctx.root().0);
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
            if ctx.inception && carrier(stack).is_some() && !inception::active(bag) {
                return Some(false);
            }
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
            && processing::station_recipe_stack(stack);
    }
    if processing::stone_index(ctx.page).is_some() {
        return slot == 0 && processing::station_recipe_stack(stack);
    }
    if processing::craft_index(ctx.page).is_some() {
        return processing::GRID_SLOTS.contains(&usize::from(slot))
            && processing::grid_stack(stack);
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
        slot < 2 && processing::cooking_cargo_stack(stack)
    } else if tank::index(ctx.page).is_some() {
        tank::accepts(usize::from(slot), stack)
    } else if processing::anvil_index(ctx.page).is_some() {
        processing::anvil_input(usize::from(slot), stack)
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
        && processing::cooking_cargo_stack(stack)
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
/// Re-check both the physical wearer and any selected child before mutating a
/// guest's view. A read-only native screen lease alone never authorizes a write.
fn guest_write_allowed(world: World<'_>, viewer: Entity<'_>, ctx: Context, holder: Owner) -> bool {
    worn::guest_allowed(world, viewer, holder, ctx.root().0, ctx.root().1)
        && (ctx.parent.is_none() || no_foreign_carrier(world, None, ctx.bag))
}

// The action callback already validates the physical wearer, viewer, reach
// and duplicate custody. For the newly admitted linked child, recheck that
// the same ordinary parent's saved sharing flag is still true inside STORE_LOCK.
fn guest_linked_child_consent(store: &Store, ctx: Context) -> bool {
    !guest_linked_child(ctx)
        || store
            .bags
            .get(&ctx.root().0)
            .is_some_and(|bag| bag.settings.another_player_can_open)
}

fn displayed_cooking_wrapper(ctx: Context, index: usize, stack: &Stack) -> bool {
    ACTIVE.lock().ok().is_some_and(|views| {
        views
            .get(&ctx.root().0)
            .filter(|v| v.context == ctx)
            .and_then(|v| v.bag.as_ref()?.upgrades.get(index))
            .is_some_and(|raw| same_stack(raw, stack))
    })
}

// Only a successful finite singleton removal may first defer the ordinary
// upgrade-page rebuild. Real inserts, swaps of wrappers and other views retain
// their existing admission and immediate redraw behavior.
fn single_upgrade_removed(before: &[Stack], after: &[Stack]) -> bool {
    if before.len() != after.len() {
        return false;
    }
    let mut changes = before
        .iter()
        .zip(after)
        .filter(|(old, new)| !same_stack(old, new));
    let Some((Some(raw), None)) = changes.next() else {
        return false;
    };
    single_item_id(raw).is_some_and(|id| upgrade(&id)) && changes.next().is_none()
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
    let world = event.change.world;
    if let Some(holder) = ctx.guest_holder
        && !HOST
            .get()
            .and_then(|host| {
                host.entities
                    .with_entity(world, ctx.owner.entity, |viewer| {
                        ctx.owner.matches(viewer) && guest_write_allowed(world, viewer, ctx, holder)
                    })
            })
            .unwrap_or(false)
    {
        return;
    }
    // Native menu validity may already borrow the viewer's inventory. Only
    // the managed change lends both exact viewer images, including its cursor.
    if ctx.parent.is_some()
        && workstation_page(ctx.page)
        && !no_foreign_carrier(world, None, ctx.bag)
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
        if ctx.parent.is_some() && !displayed_cooking_wrapper(ctx, index, &bag.upgrades[index]) {
            return;
        }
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
    let defer_redraw = ctx.can_defer_upgrade_redraw() && snapshot.infinity() == 0;
    let removed_upgrade = defer_redraw && single_upgrade_removed(&before, &slots);
    if let Some(bytes) = store.encode()
        && event.change.commit(key, &bytes)
    {
        let mut pending_redraw = false;
        if let Ok(mut views) = ACTIVE.lock()
            && let Some(view) = views.get_mut(&ctx.root().0)
            && view.context == ctx
        {
            // The existing paid transaction already removed the real upgrade.
            // Keep the old controls inert until the player empties the cursor;
            // no player edit or returned-stack synthesis is performed here.
            view.pending_upgrade_redraw =
                defer_redraw && (view.pending_upgrade_redraw || removed_upgrade);
            pending_redraw = view.pending_upgrade_redraw;
            view.bag = Some(snapshot);
            view.projection[..ctx.slots].clone_from_slice(&slots);
            if ctx.page == processing::PAGE {
                view.processing_slots = Some(slots);
            }
        }
        if auto || upgrades_changed {
            if pending_redraw {
                queue_upgrade_redraw(world, ctx);
            } else {
                queue(
                    world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(ctx.page),
                    },
                );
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

fn action(event: Action<'_>) {
    let ctx = ACTIVE.lock().ok().and_then(|active| {
        active
            .values()
            .find(|view| view.context.menu == event.inventory)
            .filter(|view| !view.pending_upgrade_redraw)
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
                && ctx.guest_holder.is_none_or(|holder| {
                    !(guest_filter_edit(ctx, event.tag)
                        || guest_cooking_edit(ctx, event.tag)
                        || guest_settings_edit(ctx, event.tag))
                        || guest_write_allowed(event.world, e, ctx, holder)
                })
        })
        .unwrap_or(false);
    if !valid {
        return;
    }
    if tank::index(ctx.page).is_some()
        && event.tag == tank::EXCHANGE
        && (ctx.guest_holder.is_none() || guest_tank_exchange(ctx, event.tag))
    {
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
    if let Some(holder) = ctx.guest_holder {
        if let Some(slot) = xp::index(ctx.page)
            && guest_resource_page(ctx, ctx.page)
            && xp::manual_action(event.tag)
        {
            if host
                .entities
                .with_entity(event.world, ctx.owner.entity, |viewer| {
                    ctx.owner.matches(viewer)
                        && guest_write_allowed(event.world, viewer, ctx, holder)
                })
                == Some(true)
            {
                queue(
                    event.world,
                    ctx.owner,
                    OpenRequest::XpExchange {
                        context: ctx,
                        slot,
                        tag: event.tag,
                    },
                );
            }
        } else if let Some(kind) = processing::cooking_page_kind(ctx.page)
            && guest_cooking_edit(ctx, event.tag)
        {
            edit_auto_cooking(&event, ctx, kind);
        } else if let Some(slot) = ctx.filter_slot()
            && guest_filter_edit(ctx, event.tag)
        {
            edit_filter(&event, ctx, slot);
        } else if let Some((memory, page)) = ctx.settings_page()
            && guest_settings_edit(ctx, event.tag)
        {
            edit_settings(&event, ctx, memory, page, None);
        } else if let Some(destination) = guest_navigation(ctx, event.tag, event.quick_move) {
            queue(
                event.world,
                ctx.owner,
                OpenRequest::From {
                    context: ctx,
                    destination,
                },
            );
        }
        return;
    }
    if event.tag == WORN_SHARING
        && ctx.settings_page().is_some()
        && !ctx.display_page()
        && ctx.parent.is_none()
        && ctx.placed.is_none()
        && storage_config::allows_opening_other_player_backpacks()
    {
        if let Ok(_guard) = STORE_LOCK.try_lock()
            && let Some(mut store) = read(event.world)
            && store.valid_context(ctx)
            && let Some(bag) = store
                .bags
                .get_mut(&ctx.link.map_or(ctx.bag, |link| link.canonical))
        {
            bag.settings.another_player_can_open = !bag.settings.another_player_can_open;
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
    if ctx.page == UPGRADES
        && ctx.link.is_none()
        && (tool_swapper::TOGGLE..tool_swapper::TOGGLE + u64::from(MAX_UPGRADES))
            .contains(&event.tag)
    {
        tool_swapper::toggle_from_menu(&event, ctx, (event.tag - tool_swapper::TOGGLE) as usize);
        return;
    }
    if ctx.page == UPGRADES && event.tag == sleeping::TOGGLE {
        queue(
            event.world,
            ctx.owner,
            OpenRequest::ToggleBed { context: ctx },
        );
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
        && (ctx.link.is_none() || ctx.guest_holder.is_none())
        && matches!(event.tag, inception::ORDER | inception::TOGGLE)
    {
        inception::toggle(&event, ctx);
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
        } else if xp::manual_action(event.tag) {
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
    if ctx.page == templates::PAGE {
        templates::action(&event, ctx);
        return;
    }
    if let Some((memory, page)) = ctx.settings_page() {
        if !ctx.display_page() && event.tag == templates::OPEN {
            templates::navigate(event.world, ctx, templates::View::List(0));
        } else if !ctx.display_page() && event.tag == u64::from(DISPLAY_PAGE + page) {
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
            edit_settings(&event, ctx, memory, page, None);
        }
        return;
    }
    if ctx.page < UPGRADES && event.tag == SORT_COUNT {
        edit_settings(&event, ctx, false, ctx.page, None);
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
            if let Some(page) = alchemy::turn_page(ctx.page, slot, event.tag) {
                queue(
                    event.world,
                    ctx.owner,
                    OpenRequest::From {
                        context: ctx,
                        destination: Destination::Page(page),
                    },
                );
            }
        } else {
            edit_filter(&event, ctx, slot);
        }
        return;
    }
    if let Some(kind) = processing::cooking_page_kind(ctx.page)
        && auto_cooking_control(event.tag)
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
    } else if let Some(destination) = workstation_navigation(ctx, event.tag, event.quick_move) {
        destination
    } else if workstation_page(ctx.page) {
        return;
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
    } else if let Some(destination) = resource_navigation(ctx, event.tag) {
        destination
    } else if ctx.page == UPGRADES
        && (XP_OPEN..XP_OPEN + u64::from(MAX_UPGRADES)).contains(&event.tag)
    {
        Destination::Page(xp::FIRST_PAGE + (event.tag - XP_OPEN) as u8)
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

fn ordinary_settings_scope(ctx: Context, capacity: usize) -> bool {
    ctx.settings_page().is_some_and(|(_, page)| page == 0)
        && !ctx.display_page()
        && ctx.parent.is_none()
        && ctx.link.is_none()
        && ctx.placed.is_none()
        && ctx.guest_holder.is_none()
        && !ctx.inception
        && ctx.infinity == 0
        && !ctx.admin
        && capacity == ctx.slots
        && (1..=PAGE_SIZE).contains(&capacity)
}

fn ordinary_settings_bank(ctx: Context, bag: &Bag) -> bool {
    ordinary_settings_scope(ctx, bag.items.len())
        && !bag.has_inception()
        && bag.infinity() == 0
        && !bag.has_children()
}

fn held_settings_carrier(entity: Entity<'_>, ctx: Context) -> bool {
    entity.player_selected_slot()
        .filter(|slot| *slot < 9)
        .and_then(|slot| entity.player_inventory_stack(slot))
        .and_then(|raw| single_bag(&raw))
        == Some(ctx.root())
}

fn settings_sample_click(event: inventory_menu::GhostClick<'_>) {
    let click = || {
        let sweep = event.kind == inventory_menu::GhostClickKind::Drag;
        if (!sweep && event.kind != inventory_menu::GhostClickKind::Pickup)
            || event.player_slot.is_some()
            || event.cursor.is_some_and(|cursor| !cursor.is_empty())
        {
            return None;
        }
        let select = match event.button {
            0 => true,
            1 => false,
            _ => return None,
        };
        let ctx: Context = serde_json::from_slice(event.context).ok()?;
        let (memory, page) = ctx.settings_page()?;
        if ctx.menu != event.inventory
            || ctx.display_page()
            || !controls_active(ctx)
            || (memory || sweep) && !ordinary_settings_scope(ctx, ctx.slots)
        {
            return None;
        }
        let base = if memory { MEMORY_TOGGLE } else { NOSORT_TOGGLE };
        let tag = if sweep {
            if event.slot.is_some()
                || event.drag_slots.count_ones() < 2
                || event.drag_slots >> ctx.slots != 0
            {
                return None;
            }
            base
        } else {
            let slot = event.slot?;
            if !memory && slot == usize::from(NOSORT_COLOR_SLOT) && ctx.guest_holder.is_none() {
                NOSORT_COLOR
            } else if slot < ctx.slots {
                base + slot as u64
            } else {
                return None;
            }
        };
        let &kind = KIND.get()?;
        if !inventory_menu::require_cursor()
            .ok()?
            .get(&event.player, kind, event.inventory)?
            .is_empty()
        {
            return None;
        }
        let host = HOST.get()?;
        host.entities
            .with_entity(event.world, ctx.owner.entity, |e| {
                ctx.owner.matches(e)
                    && e.as_player()
                        .is_some_and(|p| p.name() == event.player.name())
                    && authorized_context(event.world, e, ctx)
                    && (!(memory || sweep) || held_settings_carrier(e, ctx))
            })?
            .then_some(())?;
        edit_settings_inner(
            &Action::click(event.player, event.world, event.inventory, tag, false),
            ctx,
            memory,
            page,
            Some(select),
            sweep.then_some(event.drag_slots),
        );
        Some(())
    };
    let _ = click();
}

fn edit_settings(event: &Action<'_>, ctx: Context, memory: bool, page: u8, select: Option<bool>) {
    edit_settings_inner(event, ctx, memory, page, select, None);
}

fn edit_settings_inner(
    event: &Action<'_>,
    ctx: Context,
    memory: bool,
    page: u8,
    select: Option<bool>,
    sweep: Option<u64>,
) {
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
    if (sweep.is_some() || memory && select.is_some()) && !ordinary_settings_bank(ctx, bag) {
        return;
    }
    if let Some(mask) = sweep {
        let Some(select) = select else { return };
        if mask.count_ones() < 2 || mask >> ctx.slots != 0 {
            return;
        }
        let mut changed = false;
        for slot in 0..ctx.slots {
            if mask & (1u64 << slot) == 0 {
                continue;
            }
            let index = usize::from(page) * PAGE_SIZE + slot;
            let Some(raw) = bag.items.get(index) else { return };
            changed |= if memory {
                bag.settings.set_memory(index, raw.as_deref(), select)
            } else if select {
                bag.settings.no_sort.insert(index)
            } else {
                bag.settings.no_sort.remove(&index)
            };
        }
        if changed {
            persist_settings(event, ctx, &store);
        }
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
        NOSORT_COLOR
            if !memory
                && !ctx.display_page()
                && ctx.guest_holder.is_none()
                && ctx.settings_page().is_some() =>
        {
            bag.settings.no_sort_color = bag.settings.no_sort_color.cycle(select == Some(false));
        }
        SORT_MODE if !memory && ctx.settings_page().is_some() => {
            bag.settings.sort_mode = bag.settings.sort_mode.next();
        }
        SETTINGS_SELECT_ALL | SETTINGS_CLEAR_ALL if !ctx.display_page() => {
            let select = event.tag == SETTINGS_SELECT_ALL;
            if !bag.settings.select_all(memory, select, &bag.items) {
                return;
            }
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
            let changed = if let Some(select) = select {
                bag.settings.set_memory(index, raw.as_deref(), select)
            } else {
                bag.settings.select(index, raw.as_deref())
            };
            if !changed {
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
            if let Some(select) = select {
                let changed = if select {
                    bag.settings.no_sort.insert(index)
                } else {
                    bag.settings.no_sort.remove(&index)
                };
                if !changed {
                    return;
                }
            } else {
                bag.settings.toggle_no_sort(index);
            }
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
    persist_settings(event, ctx, &store);
}

fn persist_settings(event: &Action<'_>, ctx: Context, store: &Store) {
    if write(event.world, store) {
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
    let cursor = if ctx.parent.is_some()
        || (COOK_INPUT_GHOST..COOK_FUEL_GHOST + 20).contains(&event.tag)
        || event.tag == 531
    {
        let Some(cursor) = host.cursor.get(&event.player, menu_kind, ctx.menu) else {
            return;
        };
        cursor
    } else {
        Vec::new()
    };
    if ctx.parent.is_some() && guest_resource_carrier(ctx, &cursor) {
        return;
    }
    let Ok(_lock) = STORE_LOCK.lock() else { return };
    let Some(mut store) = read(event.world) else {
        return;
    };
    if !active(ctx)
        || !store.valid_context(ctx)
        || !guest_linked_child_consent(&store, ctx)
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
    // Only edit the installed station shown in this guest's live menu. Passive
    // work refreshes the view's bag snapshot alongside the physical station.
    if (ctx.guest_holder.is_some() || ctx.parent.is_some())
        && !displayed_cooking_wrapper(ctx, index, &bag.upgrades[index])
    {
        return;
    }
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
        || !guest_linked_child_consent(&store, ctx)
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
        // Advanced refill adds or removes a target button with each template.
        let destination =
            if (GHOST..FILTER_MODE).contains(&event.tag) && !(kind == Kind::Refill && advanced) {
                Destination::RefreshFilter(ctx.page)
            } else {
                Destination::Page(ctx.page)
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
}
fn queue_root(world: World<'_>, owner: Owner, bag: u64, tier: u8) {
    queue(world, owner, OpenRequest::Root { bag, tier });
}
fn queue(world: World<'_>, owner: Owner, request: OpenRequest) {
    if let Ok(mut pending) = PENDING.lock() {
        pending.insert((world.id(), owner.entity), (owner, request));
    }
}

fn queue_upgrade_redraw(world: World<'_>, context: Context) {
    if let Ok(mut pending) = PENDING.lock() {
        // An explicit newer physical open or action must win. The ordinary
        // job drain consumes each key once; holding the cursor requeues only
        // this same exact context for a later tick.
        pending
            .entry((world.id(), context.owner.entity))
            .or_insert((
                context.owner,
                OpenRequest::From {
                    context,
                    destination: Destination::Page(UPGRADES),
                },
            ));
    }
}
/// Passive work is driven by the carrier, not by the player looking at the
/// menu. An admitted guest receives updates for the actual worn cooking screen.
fn cooking_view_of(ctx: Context, carrier: Owner) -> bool {
    match ctx.guest_holder {
        Some(wearer) => wearer == carrier && processing::cooking_page_kind(ctx.page).is_some(),
        None => ctx.owner == carrier,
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
        .filter(|ctx| store.view_uses_bank(*ctx, link.canonical));
    matching.next().is_some_and(|ctx| {
        ctx.bag == id
            && cooking_view_of(ctx, owner)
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
            unique_carrier(
                snapshot
                    .slots
                    .iter()
                    .chain(worn::bags(world, &owner.uuid).iter().map(|bag| &bag.raw)),
                id,
                tier,
            ) && !stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
        })
    {
        return 0;
    }
    let linked = store.group_view(id, tier);
    let (context, screen, before_projection, contexts) = {
        let Ok(views) = ACTIVE.lock() else { return 0 };
        let Some(view) = views.get(&id) else { return 0 };
        let ctx = view.context;
        if !cooking_view_of(ctx, owner)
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
    // An ordinary placed child's installed cooker changes its private timers
    // even when idle. Keep this exact upgrades view, its controls and cursor
    // instead of replacing the whole window after every such tick.
    let fixed_cooking_upgrades = context.page == UPGRADES
        && context.placed.is_some()
        && context.parent.is_some()
        && context.guest_holder.is_none()
        && context.link.is_none()
        && linked.is_none()
        && context.infinity == 0
        && before_view.upgrades.len() == context.slots
        && snapshot.upgrades.len() == context.slots
        && before_view
            .upgrades
            .iter()
            .zip(&snapshot.upgrades)
            .all(|(before, after)| processing::same_cooking_upgrade_projection(before, after));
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
    let native_projection = storage_page
        || processing::cooking_page_kind(context.page).is_some()
        || fixed_cooking_upgrades;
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
        if fixed_cooking_upgrades {
            // Do not apply a live replacement to a retired owner view. The
            // store lock is already released, before querying the native menu.
            if !host
                .entities
                .with_entity_uuid(world, ctx.owner.uuid, |actual, entity| {
                    actual.id() == world.id()
                        && ctx.owner.matches(entity)
                        && entity.as_player().is_some_and(|viewer| {
                            host.cursor.get(&viewer, kind, ctx.menu).is_some()
                        })
                })
                .unwrap_or(false)
            {
                return 0;
            }
            // Match the original conversion page's singleton upgrade limits
            // and non-admin exclusion; the existing controls stay in place.
            let mut limits = [0; SLOTS];
            limits[..ctx.slots].fill(1);
            if !ctx.admin {
                for (slot, raw) in before_view.upgrades.iter().enumerate() {
                    if raw.as_deref().is_some_and(admin_infinity) {
                        access[slot] = Access {
                            take: false,
                            insert: false,
                        };
                    }
                }
            }
            host.menus
                .mutate_wide(world, kind, ctx.menu, &access, projection, &limits, persist)
        } else if wide_projection {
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
            .with_entity_uuid(world, context.owner.uuid, |_, entity| {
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
            context.owner,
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
    let needs_upgrade = with_cached_store(world, |store| {
        store
            .bags
            .get(&id)
            .map(|bag| bag.tier < tier && store.canonical(id) == id)
    })?;
    if !needs_upgrade? {
        return Some(false);
    }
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
    let worn = worn::carried(world, entity);
    let held = || {
        snapshot
            .slots
            .iter()
            .chain(worn.iter().map(|bag| &bag.raw))
            .chain(std::iter::once(&snapshot.cursor))
    };
    let in_inventory = unique_carrier(held(), id, tier);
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
    if no_foreign_carrier(world, Some(player), id) {
        let _ = complete_held_tier(world, host, player, id, tier);
    }
}

fn recipe_dropped(world: World<'_>, player: Entity<'_>, dropped: Entity<'_>, raw: &[u8]) {
    let (Some(host), Some((id, tier))) = (HOST.get(), single_bag(raw)) else {
        return;
    };
    if no_foreign_carrier(world, Some(player), id) {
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
        with_cached_store(world, |store| {
            store.canonical(id) == id && store.bags.contains_key(&id)
        })
        .unwrap_or(false)
    })
}

fn carried_upgrades(world: World<'_>, host: &Host, cooking: bool, now: u64, flags: StoreFlags) {
    if !flags.has_bags {
        return;
    }
    let mut carriers = HashMap::<u64, Option<(Owner, u8)>>::new();
    for entity_id in host.entities.players(world) {
        host.entities.with_entity(world, entity_id, |entity| {
            let Some(owner) = Owner::capture(entity) else {
                return;
            };
            for raw in player_bags(world, entity) {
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
            if !nerfs::active_carrier(world, entity, id, tier) {
                return;
            }
            if flags.has_xp_pump {
                xp::tick(world, entity, id, tier);
            }
            if flags.has_feeding {
                feeding::tick(world, entity, id, tier, now);
            }
            if flags.has_alchemy {
                alchemy::tick(world, entity, id, tier, now);
            }
            if flags.has_pump {
                pump::tick(world, entity, id, tier, now);
            }
            if flags.has_processing || (cooking && flags.has_cooking) {
                let closed = closed_root(host, world, entity, id);
                if flags.has_processing && closed == Some(true) {
                    tick_closed_containers(world, host, entity, id, tier, now);
                }
                let xp = if cooking && flags.has_cooking && closed == Some(false) {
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
                view.context.root().0 != id && store.view_uses_bank(view.context, canonical)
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
    if !worn::unique(world, entity, &snapshot.slots, id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return None;
    }
    let linked = store.group_view(id, tier);
    let members = if let Some(view) = linked {
        // A different endpoint may have an open menu over the same archive.
        // Do not change its slot preimages through a closed endpoint.
        if store.any_view_uses_bank(
            view.canonical,
            ACTIVE.lock().ok()?.values().map(|active| active.context),
        ) {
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
                || (no_foreign_carrier(world, None, member)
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
    let flags = store_flags(world);
    placed_transfer::reconcile_orientation(world, now, events, flags.has_placed);
    placed_transfer::retire_sessions(world, events);
    if flags.has_sleeping && now.is_multiple_of(20) {
        sleeping::reconcile(world);
    }
    if now.is_multiple_of(5) {
        retire_carried_sessions(world);
    }
    everlasting::tick(world, now, flags.has_everlasting);
    mob_catcher::tick_capture(world);
    restock::tick(world);
    jukebox::tick(world, now);
    battery::tick(world);
    tank::tick(world, now);
    let jobs = if !PENDING.has_entries() {
        Vec::new()
    } else if let Ok(mut pending) = PENDING.lock() {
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
        let jobs_ran = !jobs.is_empty();
        for (owner, request) in jobs {
            host.entities.with_entity(world, owner.entity, |e| {
                if !owner.matches(e) {
                    return false;
                }
                let request = match request {
                    OpenRequest::Place { position, raw, facing, waterlogged, expected_state, creative } => {
                        return placed_transfer::place_held(world, e, position, &raw, facing, waterlogged, expected_state, creative);
                    }
                    OpenRequest::LinkPlaced { cell, slot, raw } => {
                        return placed_transfer::link_placed(world, e, owner, cell, slot, &raw) == Some(true);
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
                    OpenRequest::GuestFresh { tier, holder, raw } => {
                        let Some(bag) = worn::initialize_for_guest(world, e, holder, tier, &raw) else {
                            return false;
                        };
                        OpenRequest::Guest { bag, tier, holder }
                    }
                    OpenRequest::TankCursor { context, cursor } => {
                        return tank::exchange_cursor(world, e, context, &cursor);
                    }
                    OpenRequest::XpExchange { context, slot, tag } => {
                        return xp::exchange(world, e, context, slot, tag);
                    }
                    OpenRequest::ToggleBed { context } => {
                        if pending_upgrade_redraw(context).is_some() {
                            queue_upgrade_redraw(world, context);
                            return false;
                        }
                        return sleeping::toggle(world, e, context) == Some(true);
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
        let flags = if jobs_ran { store_flags(world) } else { flags };
        if now.is_multiple_of(5) {
            carried_upgrades(world, host, now.is_multiple_of(20), now, flags);
            if flags.has_placed {
                if flags.has_feeding {
                    feeding::tick_placed(world, now);
                }
                if flags.has_alchemy {
                    alchemy::tick_placed(world, now);
                }
                if flags.has_pump {
                    pump::tick_placed(world, now);
                }
                if flags.has_xp_pump {
                    xp::tick_placed(world);
                }
                if flags.has_processing {
                    tick_placed_processing(world, host, now);
                }
            }
            if (flags.has_bags || flags.has_placed) && flags.has_refill {
                transfers::tick(world, host);
            }
            if flags.has_placed || display::has_live() {
                display::tick(world);
            }
        }
        if now.is_multiple_of(10) && flags.has_bags && flags.has_magnet {
            transfers::tick_magnets(world, host, now);
        }
        if flags.has_placed && (flags.has_pickup || flags.has_magnet) {
            transfers::tick_placed_pickups(world, host, now);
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
    let Ok(mut pending) = PENDING.lock() else {
        return UseResult::Fail;
    };
    let key = (event.world.id(), owner.entity);
    // Stock Java predicts PASS on the paper carrier and can send an air-use
    // packet just after the block-use packet. Do not replace that exact hand's
    // already admitted placement with a menu open from the same click.
    if pending.get(&key).is_some_and(|(requested_by, request)| {
        *requested_by == owner
            && matches!(request, OpenRequest::Place { raw: placed, .. } if placed == &raw)
    }) {
        return UseResult::Success;
    }
    let request = match identity {
        Identity::Existing(id) => OpenRequest::Root { bag: id, tier },
        // The native callback owns the slot lock. The normal deferred
        // transaction still initializes a fresh carrier after that use ends.
        Identity::Fresh => OpenRequest::Fresh { raw, tier },
    };
    pending.insert(key, (owner, request));
    UseResult::Success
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
    if is_inception(raw) {
        return inception::toggle_enabled(raw);
    }
    let mut filter = filters::Filter::read(raw)?;
    filter.enabled = !filter.enabled;
    *raw = filter.write(raw)?;
    Some(filter.enabled)
}

fn toggle_upgrade_action(world: World<'_>, player: Entity<'_>, index: usize) {
    let Some(worn::Selected {
        tier,
        identity: Identity::Existing(id),
        ..
    }) = worn::first(world, player, |slot| player.player_inventory_stack(slot))
    else {
        return;
    };
    let Some(host) = HOST.get() else { return };
    if !has_unique_loaded_carrier(world, player, id, tier)
        || closed_root(host, world, player, id) != Some(true)
    {
        return;
    }
    let result = (|| {
        let _lock = STORE_LOCK.lock().ok()?;
        let mut store = read(world)?;
        if store.root_lockout(id, tier).is_some() || !has_bag(world, player, id, tier) {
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
        let bag = store.bags.get_mut(&canonical)?;
        let raw = bag.upgrades.get_mut(index)?.as_mut()?;
        let enabled = if tool_swapper::upgrade_enabled(raw).is_some() {
            tool_swapper::toggle_key(raw)?
        } else {
            toggle_key_upgrade(bag, index)?
        };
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
        if !restock::key_interact(world, player) && sleeping::key_roll(world, player).is_none() {
            let _ = sleeping::key_deploy(world, player);
        }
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
    let Some(bag) = worn::first(world, player, |slot| player.player_inventory_stack(slot)) else {
        return;
    };
    open_player_slot(
        world,
        player,
        bag.location,
        &bag.raw,
        bag.tier,
        bag.identity,
    );
}

fn open_player_slot(
    world: World<'_>,
    player: Entity<'_>,
    slot: worn::Location,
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
    let initialized = match slot {
        worn::Location::Inventory(slot) => {
            transfers::initialize_slot(world, player, slot, raw, tier)
        }
        worn::Location::Accessory(slot, index) => {
            worn::initialize(world, owner, &slot, index, raw, tier)
        }
    };
    if let Some(bag) = initialized {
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
            open_player_slot(
                world,
                player,
                worn::Location::Inventory(slot),
                raw,
                tier,
                identity,
            );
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
moddedmc_api::export_mod!(Backpacks);

#[cfg(test)]
mod upgrade_redraw_tests {
    use super::*;

    fn sample(id: &str, count: i32, mark: i32) -> Vec<u8> {
        fastnbt::to_bytes(&HashMap::from([
            ("id".to_owned(), Value::String(id.to_owned())),
            ("count".to_owned(), Value::Int(count)),
            (
                "components".to_owned(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".to_owned(),
                    Value::Compound(HashMap::from([("Mark".to_owned(), Value::Int(mark))])),
                )])),
            ),
        ]))
        .unwrap()
    }

    #[test]
    fn opened_linked_child_protects_the_canonical_bank_from_closed_ticks()
    -> Result<(), &'static str> {
        let mut store = Store::default();
        let group: linked::Group = serde_json::from_value(serde_json::json!({
            "owner": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            "primary": 1,
            "endpoints": [1, 3],
            "generation": 1,
        }))
        .map_err(|_| "linked group")?;
        store.groups.insert(7, group);
        let wearer = Owner {
            entity: 10,
            uuid: [1; 16],
        };
        let guest = Owner {
            entity: 20,
            uuid: [2; 16],
        };
        let child = Context {
            bag: 3,
            owner: guest,
            tier: 4,
            page: processing::cooking_tab(crafting::CookingKind::Smoking).0,
            menu: 8,
            slots: 3,
            inception: false,
            infinity: 0,
            admin: false,
            parent: Some(Parent {
                bag: 4,
                tier: 2,
                slot: 0,
                link: None,
            }),
            link: Some(store.group_view(3, 0).ok_or("linked child")?),
            placed: None,
            guest_holder: Some(wearer),
        };
        assert_eq!(child.root().0, 4);
        assert_eq!(store.canonical(child.root().0), 4);
        assert_eq!(store.canonical(child.bag), 1);
        assert!(store.any_view_uses_bank(1, [child]));
        assert!(store.any_view_uses_bank(4, [child]));
        assert!(!store.any_view_uses_bank(9, [child]));
        let ordinary = Context {
            bag: 9,
            parent: None,
            link: None,
            guest_holder: None,
            ..child
        };
        assert!(!store.any_view_uses_bank(1, [ordinary]));
        let primary = Context {
            bag: 1,
            parent: None,
            link: store.group_view(1, 4),
            guest_holder: None,
            owner: wearer,
            ..child
        };
        assert!(store.any_view_uses_bank(1, [primary]));
        assert!(!store.any_view_uses_bank(1, []));
        Ok(())
    }

    #[test]
    fn held_settings_sweep_needs_the_complete_finite_root_page() {
        let ctx = Context {
            bag: 1,
            owner: Owner { entity: 10, uuid: [1; 16] },
            tier: 0,
            page: MEMORY_PAGE,
            menu: 8,
            slots: 27,
            inception: false,
            infinity: 0,
            admin: false,
            parent: None,
            link: None,
            placed: None,
            guest_holder: None,
        };
        let mut ordinary = Bag::with_profile(0, tier_config::Profile {
            inventory_slot_count: 27,
            upgrade_slot_count: 1,
        });
        assert!(ordinary_settings_bank(ctx, &ordinary));
        assert!(!ordinary_settings_scope(Context { slots: 45, ..ctx }, 54));
        assert!(!ordinary_settings_scope(Context { page: MEMORY_PAGE + 1, ..ctx }, 27));
        ordinary.upgrades[0] = Some(sample(INCEPTION, 1, 1130));
        assert!(!ordinary_settings_bank(ctx, &ordinary));
        ordinary.upgrades[0] = None;
        ordinary.items[0] = Some(sample("sophisticatedbackpacks:backpack", 1, 1131));
        assert!(!ordinary_settings_bank(ctx, &ordinary));
    }

    #[test]
    fn only_one_registered_singleton_removal_defers() {
        let inception = Some(sample(INCEPTION, 1, 1113));
        let feeding = Some(sample("sophisticatedbackpacks:feeding_upgrade", 1, 1114));
        let both = [inception.clone(), feeding.clone()];
        assert!(single_upgrade_removed(&both, &[None, feeding.clone()]));
        assert!(single_upgrade_removed(&both, &[inception.clone(), None]));
        assert!(!single_upgrade_removed(&both, &both));
        assert!(!single_upgrade_removed(&both, &[None, None]));
        assert!(!single_upgrade_removed(&[None, feeding.clone()], &both));
        assert!(!single_upgrade_removed(&both, &[feeding.clone(), None]));
        assert!(!single_upgrade_removed(
            &both,
            &[
                None,
                Some(sample("sophisticatedbackpacks:feeding_upgrade", 1, 1115)),
            ],
        ));
        assert!(!single_upgrade_removed(
            &[Some(sample(INCEPTION, 2, 1113))],
            &[None],
        ));
        assert!(!single_upgrade_removed(
            &[Some(sample("minecraft:diamond", 1, 1113))],
            &[None],
        ));
        assert!(!single_upgrade_removed(&[Some(vec![0])], &[None]));
        assert!(!single_upgrade_removed(&both, &[None]));
    }
}
