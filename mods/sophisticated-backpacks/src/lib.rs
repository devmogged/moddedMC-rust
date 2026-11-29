//! Independent implementation of the observable backpack item behavior.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    entities::{self, Entities, EntitiesExtension, Entity},
    interaction::{self, InteractionExtension, UseItem, UseResult},
    inventory_menu::{
        self, Access, Action, Control, Managed, ManagedChange, ManagedSlots, MenuKind, Validity,
    },
    items::{self, Item},
    player_actions,
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex, OnceLock},
};

const NS: &str = "sophisticatedbackpacks:";
const PAGE_SIZE: usize = 45;
const SLOTS: usize = 54;
const UPGRADES: u8 = 3;
const TIERS: [(&str, &str, usize, usize); 6] = [
    ("backpack", "Backpack", 27, 1),
    ("copper_backpack", "Copper Backpack", 45, 1),
    ("iron_backpack", "Iron Backpack", 54, 2),
    ("gold_backpack", "Gold Backpack", 81, 3),
    ("diamond_backpack", "Diamond Backpack", 108, 5),
    ("netherite_backpack", "Netherite Backpack", 120, 7),
];
// These item identities and installation slots are supported; their effects need further host support.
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
}
impl Bag {
    fn new(tier: u8) -> Self {
        let (_, _, slots, upgrades) = TIERS[usize::from(tier)];
        Self {
            tier,
            items: vec![None; slots],
            upgrades: vec![None; upgrades],
        }
    }
    fn valid(&self) -> bool {
        TIERS
            .get(usize::from(self.tier))
            .is_some_and(|t| self.items.len() == t.2 && self.upgrades.len() == t.3)
    }
    fn count(&self, page: u8) -> usize {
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
        if page == UPGRADES {
            Some(&self.upgrades)
        } else {
            let start = usize::from(page) * PAGE_SIZE;
            self.items.get(start..start + self.count(page))
        }
    }
    fn replace_page(&mut self, page: u8, slots: &[Stack]) -> bool {
        if slots.len() != self.count(page) || slots.is_empty() {
            return false;
        }
        if page == UPGRADES {
            self.upgrades.clone_from_slice(slots);
        } else {
            let start = usize::from(page) * PAGE_SIZE;
            self.items[start..start + slots.len()].clone_from_slice(slots);
        }
        true
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Store {
    next: u64,
    bags: BTreeMap<u64, Bag>,
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct Context {
    bag: u64,
    entity: i32,
    tier: u8,
    page: u8,
    menu: u64,
    slots: usize,
}
struct Host {
    entities: Entities,
    menus: Managed,
    saved: SavedData,
}
static HOST: OnceLock<Host> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static KIND: OnceLock<MenuKind> = OnceLock::new();
// Serialize read/modify/write operations across dimensions. Menu validity never takes this lock.
static STORE_LOCK: Mutex<()> = Mutex::new(());
static NEXT_MENU: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static ACTIVE: LazyLock<Mutex<HashMap<u64, Context>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
type Pending = HashMap<(usize, i32), (u64, u8)>;
static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(|| Mutex::new(HashMap::new()));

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
fn stack_fields(bytes: &[u8]) -> Option<HashMap<String, Value>> {
    fastnbt::from_bytes(bytes).ok()
}
fn item_id(bytes: &[u8]) -> Option<String> {
    let Value::String(id) = stack_fields(bytes)?.remove("id")? else {
        return None;
    };
    Some(id)
}
fn stack_bag(bytes: &[u8]) -> Option<(u64, u8)> {
    let mut fields = stack_fields(bytes)?;
    let Value::String(id) = fields.remove("id")? else {
        return None;
    };
    let tier = tier(&id)?;
    let Value::Compound(mut components) = fields.remove("components")? else {
        return None;
    };
    let Value::Compound(mut custom) = components.remove("minecraft:custom_data")? else {
        return None;
    };
    let Value::ByteArray(raw) = custom.remove("moddedmc:data")? else {
        return None;
    };
    let data: Vec<u8> = raw.iter().map(|v| *v as u8).collect();
    Some((decode_id(&data)?, tier))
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
fn read(world: World<'_>) -> Option<Store> {
    let host = HOST.get()?;
    let key = *KEY.get()?;
    match host.saved.read(&world, key) {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(Store::default()),
    }
}
fn write(world: World<'_>, store: &Store) -> bool {
    let Some(host) = HOST.get() else {
        return false;
    };
    let Some(&key) = KEY.get() else {
        return false;
    };
    serde_json::to_vec(store).is_ok_and(|bytes| host.saved.write(&world, key, &bytes))
}
fn allocate(world: World<'_>, tier: u8) -> Option<u64> {
    let _lock = STORE_LOCK.lock().ok()?;
    let mut store = read(world)?;
    let id = store.next.checked_add(1)?;
    store.next = id;
    store.bags.insert(id, Bag::new(tier));
    write(world, &store).then_some(id)
}
fn has_bag(entity: Entity<'_>, id: u64, tier: u8) -> bool {
    (0..=40)
        .filter(|&slot| {
            entity
                .player_inventory_item(slot)
                .is_some_and(|item| crate::tier(&item) == Some(tier))
                && entity
                    .player_inventory_stack(slot)
                    .and_then(|bytes| stack_bag(&bytes))
                    == Some((id, tier))
        })
        .count()
        == 1
}
fn active(context: Context) -> bool {
    ACTIVE
        .lock()
        .is_ok_and(|active| active.get(&context.bag) == Some(&context))
}
fn valid(event: Validity<'_>) -> bool {
    let Ok(context) = serde_json::from_slice::<Context>(event.context) else {
        return false;
    };
    if context.menu != event.inventory || !active(context) {
        return false;
    }
    HOST.get()
        .and_then(|h| {
            h.entities
                .with_entity(event.world, context.entity, |entity| {
                    entity
                        .as_player()
                        .is_some_and(|player| player.name() == event.player.name())
                        && has_bag(entity, context.bag, context.tier)
                })
        })
        .unwrap_or(false)
}
fn accepts(context: &[u8], slot: u8, stack: &[u8]) -> bool {
    let Ok(ctx) = serde_json::from_slice::<Context>(context) else {
        return false;
    };
    if usize::from(slot) >= ctx.slots {
        return false;
    }
    let Some(id) = item_id(stack) else {
        return false;
    };
    if ctx.page == UPGRADES {
        upgrade(&id)
    } else {
        tier(&id).is_none()
    }
}
fn route(context: &[u8], stack: &[u8]) -> u64 {
    let Ok(ctx) = serde_json::from_slice::<Context>(context) else {
        return 0;
    };
    if ctx.slots > PAGE_SIZE || !accepts(context, 0, stack) {
        return 0;
    }
    (1u64 << ctx.slots) - 1
}
fn changed(mut event: ManagedChange<'_>) {
    let Ok(ctx) = serde_json::from_slice::<Context>(event.context) else {
        return;
    };
    if event.change.inventory != ctx.menu || !active(ctx) || ctx.slots > PAGE_SIZE {
        return;
    }
    let proposed: Vec<_> = event.change.slots().collect();
    if proposed.len() != SLOTS || event.change.overflow().len() != 0 {
        return;
    }
    let slots: Vec<_> = proposed[..ctx.slots]
        .iter()
        .map(|s| s.map(<[u8]>::to_vec))
        .collect();
    if slots.iter().enumerate().any(|(i, s)| {
        s.as_ref()
            .is_some_and(|bytes| !accepts(event.context, i as u8, bytes))
    }) {
        return;
    }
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
    let Some(bag) = store.bags.get_mut(&ctx.bag) else {
        return;
    };
    if !bag.valid() || bag.tier != ctx.tier || !bag.replace_page(ctx.page, &slots) {
        return;
    }
    let Some(&key) = KEY.get() else {
        return;
    };
    if let Ok(bytes) = serde_json::to_vec(&store) {
        event.change.commit(key, &bytes);
    }
}
fn open(world: World<'_>, entity: Entity<'_>, bag_id: u64, tier: u8, page: u8) -> bool {
    let (Some(host), Some(&kind), Some(player)) = (HOST.get(), KIND.get(), entity.as_player())
    else {
        return false;
    };
    if !has_bag(entity, bag_id, tier) {
        return false;
    }
    let Ok(store_lock) = STORE_LOCK.lock() else {
        return false;
    };
    let Some(bag) = read(world).and_then(|s| s.bags.get(&bag_id).cloned()) else {
        return false;
    };
    if !bag.valid() || bag.tier != tier || bag.count(page) == 0 {
        return false;
    }
    let Some(contents) = bag.page(page) else {
        return false;
    };
    let ctx = Context {
        bag: bag_id,
        entity: entity.id(),
        tier,
        page,
        menu: NEXT_MENU.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        slots: contents.len(),
    };
    let Ok(context) = serde_json::to_vec(&ctx) else {
        return false;
    };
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
    let mut stacks = vec![None; SLOTS];
    stacks[..ctx.slots].clone_from_slice(contents);
    let mut controls = Vec::new();
    let mut control = |slot: u8, target: u8, icon: &str| {
        controls.push(Control {
            slot,
            tag: u64::from(target),
        });
        stacks[usize::from(slot)] = marker(icon);
    };
    if page == UPGRADES {
        control(45, 0, "minecraft:arrow");
    } else {
        if page > 0 {
            control(45, page - 1, "minecraft:arrow");
        }
        if bag.count(page + 1) > 0 && page + 1 < UPGRADES {
            control(53, page + 1, "minecraft:arrow");
        }
        control(49, UPGRADES, "minecraft:smithing_table");
    }
    let title = if page == UPGRADES {
        format!("{} - Upgrades", TIERS[usize::from(tier)].1)
    } else {
        format!(
            "{} ({}/{})",
            TIERS[usize::from(tier)].1,
            page + 1,
            bag.items.len().div_ceil(PAGE_SIZE)
        )
    };
    if let Ok(mut active) = ACTIVE.lock() {
        active.insert(bag_id, ctx);
    } else {
        return false;
    }
    drop(store_lock);
    let mut limits = vec![0; SLOTS];
    if page == UPGRADES {
        limits[..ctx.slots].fill(1);
    }
    let result = host.menus.open_limited(
        &player,
        kind,
        ctx.menu,
        &title,
        ManagedSlots {
            world,
            access: &access,
            controls: &controls,
            context: &context,
        },
        &limits,
        || Some(stacks),
    );
    if !result
        && let Ok(mut active) = ACTIVE.lock()
        && active.get(&bag_id) == Some(&ctx)
    {
        active.remove(&bag_id);
    }
    result
}
fn action(event: Action<'_>) {
    let Ok(page) = u8::try_from(event.tag) else {
        return;
    };
    let ctx = ACTIVE
        .lock()
        .ok()
        .and_then(|active| active.values().find(|c| c.menu == event.inventory).copied());
    let Some(ctx) = ctx else {
        return;
    };
    let Some(host) = HOST.get() else {
        return;
    };
    // Schedule next screen on the tick, after the existing menu's action callback has returned.
    let valid = host
        .entities
        .with_entity(event.world, ctx.entity, |e| {
            e.as_player()
                .is_some_and(|p| p.name() == event.player.name())
                && has_bag(e, ctx.bag, ctx.tier)
        })
        .unwrap_or(false);
    if valid && page <= UPGRADES {
        queue(event.world, ctx.entity, ctx.bag, ctx.tier, page);
    }
}
fn queue(world: World<'_>, entity: i32, bag: u64, tier: u8, page: u8) {
    if let Ok(mut pending) = PENDING.lock() {
        pending.insert((world.id(), entity), (bag, tier * 4 + page));
    }
}
fn tick(world: World<'_>, _: u64, _: &[content::ContentEvent]) {
    let jobs = if let Ok(mut pending) = PENDING.lock() {
        let keys: Vec<_> = pending
            .keys()
            .filter(|k| k.0 == world.id())
            .copied()
            .collect();
        keys.into_iter()
            .filter_map(|key| pending.remove(&key).map(|data| (key.1, data)))
            .collect::<Vec<_>>()
    } else {
        return;
    };
    if let Some(host) = HOST.get() {
        for (entity, (bag, encoded)) in jobs {
            host.entities.with_entity(world, entity, |e| {
                open(world, e, bag, encoded / 4, encoded % 4)
            });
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
    if event.stack.count() != 1 {
        return UseResult::Fail;
    }
    let id = match event.stack.data() {
        Some(data) if !data.is_empty() => match decode_id(&data) {
            Some(id) => id,
            None => return UseResult::Fail,
        },
        _ => {
            let Some(id) = allocate(event.world, tier) else {
                return UseResult::Fail;
            };
            if !event.stack.set_data(&id.to_le_bytes()) {
                return UseResult::Fail;
            }
            id
        }
    };
    queue(event.world, entity.id(), id, tier, 0);
    UseResult::Success
}
fn key_action(world: World<'_>, player: Entity<'_>, _: &str, phase: u8) {
    if phase != player_actions::ACTION_PRESSED {
        return;
    }
    // Chest first, then carried backpack. Uninitialized bags must first be opened in hand.
    for slot in std::iter::once(38).chain(0..36).chain(std::iter::once(40)) {
        if let Some((bag, tier)) = player
            .player_inventory_stack(slot)
            .and_then(|s| stack_bag(&s))
        {
            queue(world, player.id(), bag, tier, 0);
            return;
        }
    }
    if let Some(player) = player.as_player() {
        player.action_bar("Open a new backpack in your hand first.");
    }
}
fn defaults(carrier: &str, equippable: bool) -> Result<Vec<u8>, RegistrationError> {
    let mut components = HashMap::from([("minecraft:max_stack_size".to_string(), Value::Int(1))]);
    if equippable {
        components.insert(
            "minecraft:equippable".into(),
            Value::Compound(HashMap::from([
                ("slot".into(), Value::String("chest".into())),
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
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        let entities = entities::require()?;
        entities.require_extension(EntitiesExtension::Movement)?;
        entities.require_extension(EntitiesExtension::Player)?;
        entities.require_extension(EntitiesExtension::PlayerInventory)?;
        interaction::require()?.require_extension(InteractionExtension::ImmediateItemUse)?;
        items::require_defaults()?;
        player_actions::require()?;
        let menus = inventory_menu::require_managed()?;
        menus.require_limits()?;
        let _ = HOST.set(Host {
            entities,
            menus,
            saved: saved_data::require()?,
        });
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
        let _ = KEY.set(host.saved.register(reg, "backpacks")?);
        let _ = KIND.set(
            host.menus
                .register(reg, changed, action, valid, accepts, route)?,
        );
        let item_defaults =
            items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
        let bag_defaults = defaults("minecraft:paper", true)?;
        let upgrade_defaults = defaults("minecraft:paper", false)?;
        for (id, name, _, _) in TIERS {
            item_defaults.add_item(
                reg,
                &Item {
                    id: &format!("{NS}{id}"),
                    display_name: name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/bundle",
                },
                &bag_defaults,
            )?;
        }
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
        content::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_tick(reg, tick)?;
        interaction::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use_item(reg, use_item)?;
        player_actions::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .add(
                reg,
                "sophisticatedbackpacks:open_backpack",
                "key.sophisticatedbackpacks.open_backpack",
                "key.keyboard.b",
                player_actions::ACTION_PRESSED,
                key_action,
            )?;
        moddedmc_api::info("sophisticated_backpacks ready");
        Ok(())
    }
}
moddedmc_api::export_mod!(Backpacks);

#[cfg(test)]
mod tests {
    use super::*;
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
            entity: 2,
            tier: 0,
            page: 0,
            menu: 1,
            slots: 27,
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
}
