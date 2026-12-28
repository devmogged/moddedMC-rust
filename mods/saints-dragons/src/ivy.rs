//! Ivy's released dialogue tree, recruited ownership, and plushie recall.
mod ladder;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Menu, MenuButton, Player, RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, Entity, EntityChange, SET_MOTION},
    interaction::{UseItem, UseMob, UseResult},
    inventory_menu::{self, Access, Change, MenuKind, Validated, Validity, ValiditySlots},
    items::{Item, ItemDefaults},
    mob_ai::goal_phase,
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

use crate::{
    EFFECTS, ENTITIES, INTERACTION, MOB_AI, MOBS, RESOURCES, STACKS, codex, flight, taming,
};

pub const KIND: &str = "saintsdragons:ivy_oleander";
pub const SPECIES: &str = "ivy_oleander";
pub const EGG: &str = "ivy_the_merchant";
pub const NAME: &str = "Ivy the Merchant";
pub const PLUSHIE: &str = "saintsdragons:ivy_octopus_plushie";
pub const PLUSHIE_NAME: &str = "Ivy's Octopus Plushie";

const ACTION: &str = "saintsdragons:ivy/";
const RADIUS: f64 = 8.0;

type Compound = HashMap<String, Value>;

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Memory {
    flags: HashSet<String>,
    impression: String,
    known: bool,
    name: String,
    recruited: Option<[u8; 16]>,
}

#[derive(Deserialize, Serialize)]
struct PlayerMemory {
    player: [u8; 16],
    memory: Memory,
}

static SAVES: OnceLock<SavedData> = OnceLock::new();
static MEMORY_KEY: OnceLock<Key> = OnceLock::new();
static MEMORY_WRITE: Mutex<()> = Mutex::new(());
static INVENTORY_KEY: OnceLock<Key> = OnceLock::new();
static INVENTORY_MENUS: OnceLock<Validated> = OnceLock::new();
static INVENTORY_KIND: OnceLock<MenuKind> = OnceLock::new();
static INVENTORY_WRITE: Mutex<()> = Mutex::new(());
static TRANSFER: OnceLock<moddedmc_api::mobs::MobTransfer> = OnceLock::new();

// IvyInventoryMenu: four armor slots, one weapon, and 27 storage slots.
// A vanilla four-row screen has four padding slots.
const INVENTORY_SIZE: usize = 36;
const STORAGE_START: usize = 9;

#[derive(Deserialize, Serialize)]
struct Inventory {
    ivy: [u8; 16],
    slots: Vec<Option<Vec<u8>>>,
    #[serde(default)]
    revision: u32,
}

fn inventories(world: World<'_>) -> Option<Vec<Inventory>> {
    match SAVES.get()?.read(&world, *INVENTORY_KEY.get()?) {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(Vec::new()),
    }
}

fn inventory_record(world: World<'_>, uuid: [u8; 16]) -> Option<Inventory> {
    Some(
        inventories(world)?
            .into_iter()
            .find(|record| record.ivy == uuid)
            .unwrap_or_else(|| Inventory {
                ivy: uuid,
                slots: vec![None; INVENTORY_SIZE],
                revision: 0,
            }),
    )
}

fn inventory(world: World<'_>, uuid: [u8; 16]) -> Option<Vec<Option<Vec<u8>>>> {
    Some(inventory_record(world, uuid)?.slots)
}

/// StegonautBuffAbility.hasBoundStegonautBinder checks Ivy's actual saved inventory.
pub fn has_bound_binder(world: World<'_>, ivy: Entity<'_>) -> bool {
    MOBS.get()
        .and_then(|mobs| inventory(world, mobs.uuid(ivy)?))
        .is_some_and(|slots| {
            slots
                .iter()
                .flatten()
                .any(|stack| crate::combat_stegonaut::bound_binder(stack))
        })
}

// A new revision invalidates the old native view when Ivy consumes a stack.
fn inventory_id(id: i32, revision: u32) -> u64 {
    (u64::from(revision) << 32) | u64::from(id as u32)
}

fn can_access(ivy: Entity<'_>, viewer: Entity<'_>) -> bool {
    MOBS.get().is_some_and(|mobs| mobs.kind(ivy) == Some(KIND))
        && ivy.flags() & ENTITY_ALIVE != 0
        && !downed_state(ivy).active()
        && taming::is_owner(ivy, viewer)
        && ivy.view().zip(viewer.view()).is_some_and(|(a, b)| {
            flight::length_squared(flight::offset(a.position, b.position)) < RADIUS * RADIUS
        })
}

fn open_inventory(world: World<'_>, viewer: Entity<'_>, ivy: Entity<'_>) -> bool {
    let (Some(menus), Some(&kind), Some(player), Some(uuid)) = (
        INVENTORY_MENUS.get(),
        INVENTORY_KIND.get(),
        viewer.as_player(),
        MOBS.get().and_then(|mobs| mobs.uuid(ivy)),
    ) else {
        return false;
    };
    if !can_access(ivy, viewer) {
        return false;
    }
    let Some(mut record) = inventory_record(world, uuid) else {
        return false;
    };
    if cfg!(feature = "original-assets") {
        // Slot five is reserved, never transferred or persisted. The live carrier
        // identifies the preview and exposes synchronized health to the client.
        let marker = HashMap::from([
            ("id", Value::String("minecraft:paper".into())),
            ("count", Value::Int(1)),
            (
                "components",
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([(
                        "moddedmc:screen_state".into(),
                        Value::Compound(HashMap::from([
                            ("entity".into(), Value::Int(ivy.id())),
                            (
                                "uuid".into(),
                                Value::String(format!("{:032x}", u128::from_be_bytes(uuid))),
                            ),
                        ])),
                    )])),
                )])),
            ),
        ]);
        record.slots[5] = fastnbt::to_bytes(&marker).ok();
    }
    let mut access = [Access {
        take: true,
        insert: true,
    }; INVENTORY_SIZE];
    for slot in &mut access[5..STORAGE_START] {
        *slot = Access {
            take: false,
            insert: false,
        };
    }
    menus.open(
        &player,
        kind,
        inventory_id(ivy.id(), record.revision),
        if cfg!(feature = "original-assets") {
            "moddedmc:screen/saintsdragons:ivy_inventory"
        } else {
            NAME
        },
        ValiditySlots {
            world,
            access: &access,
            context: &uuid,
        },
        || Some(record.slots),
    )
}

fn valid_inventory(view: Validity<'_>) -> bool {
    let (Some(mobs), Some(entities), Ok(id)) = (
        MOBS.get(),
        ENTITIES.get(),
        i32::try_from(view.inventory as u32),
    ) else {
        return false;
    };
    let mut valid = false;
    view.player.with_entity_context(|world, viewer| {
        if world.dimension_id() != view.world.dimension_id() {
            return;
        }
        valid = entities.with_entity(world, id, |ivy| {
            mobs.uuid(ivy).is_some_and(|uuid| {
                uuid == view.context
                    && inventory_record(world, uuid)
                        .is_some_and(|record| view.inventory == inventory_id(id, record.revision))
            }) && can_access(ivy, viewer)
        }) == Some(true);
    });
    valid
}

fn component(stack: &[u8], name: &str) -> Option<Value> {
    let bytes = STACKS.get()?.component(stack, name)?;
    fastnbt::from_bytes::<Compound>(&bytes)
        .ok()?
        .remove("value")
}

fn attribute(stack: &[u8], name: &str, slot: &str, base: f64) -> Option<f64> {
    let value = component(stack, "minecraft:attribute_modifiers")?;
    attribute_from(value, name, slot, base)
}

fn attribute_from(value: Value, name: &str, slot: &str, base: f64) -> Option<f64> {
    let Value::List(modifiers) = value else {
        return None;
    };
    let mut additions = 0.0;
    let mut multiplied_base = 0.0;
    let mut total = 1.0;
    let mut found = false;
    for modifier in modifiers {
        let Value::Compound(m) = modifier else {
            continue;
        };
        if !matches!(m.get("type"), Some(Value::String(s)) if s.trim_start_matches("minecraft:") == name)
        {
            continue;
        }
        if matches!(m.get("slot"), Some(Value::String(s)) if s != slot && s != "any" && !(s == "armor" && slot != "mainhand") && !(s == "hand" && slot == "mainhand"))
        {
            continue;
        }
        let amount = match m.get("amount") {
            Some(Value::Double(n)) => *n,
            Some(Value::Float(n)) => f64::from(*n),
            _ => continue,
        };
        match m.get("operation") {
            Some(Value::String(s)) if s == "add_value" => additions += amount,
            Some(Value::String(s)) if s == "add_multiplied_base" => multiplied_base += amount,
            Some(Value::String(s)) if s == "add_multiplied_total" => total *= 1.0 + amount,
            _ => continue,
        }
        found = true;
    }
    found.then_some((base + additions + base * multiplied_base) * total)
}

const ARMOR_SLOTS: [&str; 4] = ["head", "chest", "legs", "feet"];

fn accepts(slot: usize, stack: &[u8]) -> bool {
    if slot >= STORAGE_START {
        return true;
    }
    if slot >= 5
        || !STACKS
            .get()
            .and_then(|s| s.info(stack))
            .is_some_and(|s| s.count == 1)
    {
        return false;
    }
    if slot == 4 {
        return attribute(stack, "attack_damage", "mainhand", 1.0).is_some();
    }
    // The effective equippable component includes vanilla and modded armor.
    matches!(component(stack, "minecraft:equippable"), Some(Value::Compound(c))
        if matches!(c.get("slot"), Some(Value::String(s)) if s == ARMOR_SLOTS[slot]))
        && attribute(stack, "armor", ARMOR_SLOTS[slot], 0.0).is_some()
}

fn change_inventory(mut change: Change<'_>) {
    let (Some(mobs), Some(entities), Some(&key), Ok(id)) = (
        MOBS.get(),
        ENTITIES.get(),
        INVENTORY_KEY.get(),
        i32::try_from(change.inventory as u32),
    ) else {
        return;
    };
    if change.slots().len() != INVENTORY_SIZE || change.overflow().len() != 0 {
        return;
    }
    let Some(uuid) = entities
        .with_entity(change.world, id, |ivy| {
            if mobs.kind(ivy) != Some(KIND)
                || ivy.flags() & ENTITY_ALIVE == 0
                || taming::owner(ivy) != Some(change.player_uuid)
            {
                return None;
            }
            mobs.uuid(ivy)
        })
        .flatten()
    else {
        return;
    };
    let mut slots: Vec<_> = change
        .slots()
        .map(|slot| slot.map(<[u8]>::to_vec))
        .collect();
    // The inaccessible presentation slot is not part of the saved inventory.
    slots[5] = None;
    if !slots
        .iter()
        .enumerate()
        .all(|(i, stack)| stack.as_deref().is_none_or(|s| accepts(i, s)))
    {
        return;
    }
    let _lock = INVENTORY_WRITE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let Some(mut records) = inventories(change.world) else {
        return;
    };
    let revision = records
        .iter()
        .find(|record| record.ivy == uuid)
        .map_or(0, |record| record.revision);
    if change.inventory != inventory_id(id, revision) {
        return;
    }
    records.retain(|record| record.ivy != uuid);
    records.push(Inventory {
        ivy: uuid,
        slots,
        revision,
    });
    // shortcut: transactions can only commit saved_data, not entity NBT. Keep the
    // inventory keyed by Ivy's persistent UUID until the host offers entity commits.
    if let Ok(bytes) = serde_json::to_vec(&records)
        && change.commit(key, &bytes)
        && let Some(state) = FIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&id)
    {
        state.armor_synced = false;
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = TRANSFER.set(moddedmc_api::mobs::require_transfer()?);
    let _ = SAVES.set(saved_data::require()?);
    let _ = INVENTORY_MENUS.set(inventory_menu::require_validity()?);
    moddedmc_api::effects::require()?.require_active_effects()?;
    Ok(())
}

#[derive(Deserialize)]
struct Dialogue {
    start_at: String,
    states: HashMap<String, Node>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Node {
    text: Option<NodeText>,
    texts: Vec<Text>,
    choices: Vec<Choice>,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum NodeText {
    One(Text),
    Many(Vec<Text>),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Text {
    translate: String,
    text: String,
    with: Vec<Text>,
    italic: Option<bool>,
    bold: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Choice {
    text: Text,
    next: String,
    requires_flag: String,
    requires_all_flags: Vec<String>,
    hidden_if_flag: String,
    hidden_if_all_flags: Vec<String>,
    set_flag: String,
    impression: String,
}

struct Action {
    next: String,
    flag: String,
    impression: String,
}

struct Session {
    ivy: [u8; 16],
    path: String,
    dimension: String,
    nonce: u64,
    expires: u64,
    actions: Vec<Action>,
    /// An `open_trade` node: a choice opens Ivy's trades.
    trade: bool,
    inventory: bool,
    name_input: bool,
}

static SESSIONS: LazyLock<Mutex<HashMap<[u8; 16], Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);

struct TradeResume {
    ivy: [u8; 16],
    dimension: String,
    path: String,
    node: String,
    due: Option<u64>,
}

impl TradeResume {
    fn still_trading(&self, merchant: [u8; 16]) -> bool {
        self.ivy == merchant && self.due.is_none()
    }

    fn close(&mut self, merchant: [u8; 16], dimension: Option<&str>, tick: u64) {
        if self.still_trading(merchant) && dimension == Some(self.dimension.as_str()) {
            self.due = Some(tick + 3);
        }
    }
}

static TRADE_RESUMES: LazyLock<Mutex<HashMap<[u8; 16], TradeResume>>> =
    LazyLock::new(Mutex::default);
static HAS_TRADE_RESUMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// IvyTheDragonMerchant.scheduleDialogueResumeAfterTrade.
pub fn merchant_close(world: World<'_>, viewer: Entity<'_>, ivy: Entity<'_>) {
    let Some((owner, merchant)) = MOBS
        .get()
        .and_then(|mobs| Some((mobs.uuid(viewer)?, mobs.uuid(ivy)?)))
    else {
        return;
    };
    let mut pending = TRADE_RESUMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(resume) = pending.get_mut(&owner) {
        resume.close(merchant, world.dimension_id(), moddedmc_api::tick_count());
    }
    drop(pending);
    FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(ivy.id())
        .or_default()
        .chatter_trade_stop = 29;
}

/// IvyTheDragonMerchant.tickDialogueTradeResume: wait for the trade close to reach the client.
pub fn trade_resume_tick(world: World<'_>) {
    if !HAS_TRADE_RESUMES.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return;
    };
    let tick = moddedmc_api::tick_count();
    let ready = {
        let mut pending = TRADE_RESUMES.lock().unwrap_or_else(PoisonError::into_inner);
        let owners: Vec<_> = pending
            .iter()
            .filter(|(_, resume)| {
                world.dimension_id() == Some(resume.dimension.as_str())
                    && resume.due.is_some_and(|due| due <= tick)
            })
            .map(|(owner, _)| *owner)
            .collect();
        let ready = owners
            .into_iter()
            .filter_map(|owner| pending.remove(&owner).map(|resume| (owner, resume)))
            .collect::<Vec<_>>();
        if pending.is_empty() {
            HAS_TRADE_RESUMES.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        ready
    };
    for (owner, resume) in ready {
        let (Some(viewer), Some(ivy)) = (
            mobs.by_uuid(world, &owner),
            mobs.by_uuid(world, &resume.ivy),
        ) else {
            continue;
        };
        entities.with_entity(world, viewer, |viewer| {
            entities.with_entity(world, ivy, |ivy| {
                if mobs.kind(ivy) == Some(KIND)
                    && ivy.flags() & ENTITY_ALIVE != 0
                    && !downed_state(ivy).active()
                    && viewer.view().zip(ivy.view()).is_some_and(|(a, b)| {
                        flight::length_squared(flight::offset(a.position, b.position))
                            <= RADIUS * RADIUS
                    })
                {
                    show(
                        world,
                        viewer,
                        ivy,
                        &resume.path,
                        Some(&resume.node),
                        memory(world, viewer),
                    );
                }
            });
        });
    }
}

pub fn register(items: ItemDefaults, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let saves = SAVES.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = MEMORY_KEY.set(saves.register(reg, "ivy_memory")?);
    let _ = INVENTORY_KEY.set(saves.register(reg, "ivy_inventory")?);
    let menus = INVENTORY_MENUS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let _ = INVENTORY_KIND.set(menus.register(reg, change_inventory, valid_inventory)?);
    let components = Value::Compound(HashMap::from([
        ("minecraft:max_stack_size".into(), Value::Int(1)),
        ("minecraft:rarity".into(), Value::String("rare".into())),
    ]));
    let defaults = fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String("minecraft:paper".into())),
        ("components", components),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items.add_item(
        reg,
        &Item {
            id: PLUSHIE,
            display_name: PLUSHIE_NAME,
            carrier: "minecraft:paper",
            model: if cfg!(feature = "original-assets") {
                "saintsdragons:item/ivy_octopus_plushie"
            } else {
                "minecraft:item/nautilus_shell"
            },
        },
        &defaults,
    )
}

fn memories(world: World<'_>) -> Option<Vec<PlayerMemory>> {
    let (saves, key) = (SAVES.get()?, *MEMORY_KEY.get()?);
    match saves.read(&world, key) {
        Some(bytes) => serde_json::from_slice(&bytes).ok(),
        None => Some(Vec::new()),
    }
}

fn memory(world: World<'_>, player: Entity<'_>) -> Memory {
    MOBS.get()
        .and_then(|mobs| mobs.uuid(player))
        .and_then(|id| {
            memories(world)?
                .into_iter()
                .find(|entry| entry.player == id)
        })
        .map_or_else(Memory::default, |entry| entry.memory)
}

fn save_memory(world: World<'_>, player: Entity<'_>, memory: &Memory) {
    let _guard = MEMORY_WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let (Some(saves), Some(&key), Some(id), Some(mut entries)) = (
        SAVES.get(),
        MEMORY_KEY.get(),
        MOBS.get().and_then(|mobs| mobs.uuid(player)),
        memories(world),
    ) else {
        return;
    };
    if let Some(entry) = entries.iter_mut().find(|entry| entry.player == id) {
        if entry.memory == *memory {
            return;
        }
        entry.memory = memory.clone();
    } else {
        entries.push(PlayerMemory {
            player: id,
            memory: memory.clone(),
        });
    }
    if let Ok(bytes) = serde_json::to_vec(&entries) {
        saves.write(&world, key, &bytes);
    }
}

fn language() -> &'static HashMap<String, String> {
    static ENGLISH: OnceLock<HashMap<String, String>> = OnceLock::new();
    ENGLISH.get_or_init(|| {
        RESOURCES
            .get()
            .and_then(|res| res.read("saintsdragons:dialogues/ivy_en.json"))
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    })
}

fn dialogue(path: &str) -> Option<Dialogue> {
    let bytes = RESOURCES
        .get()?
        .read(&format!("saintsdragons:dialogues/ivy/{path}.json"))?;
    serde_json::from_slice(&bytes).ok()
}

fn text(content: &Text, lang: &HashMap<String, String>, name: &str) -> String {
    let template = lang
        .get(&content.translate)
        .map_or(content.text.as_str(), String::as_str)
        .replace("{name}", name);
    let args: Vec<_> = content
        .with
        .iter()
        .map(|arg| text(arg, lang, name))
        .collect();
    let mut next = 0;
    let mut out = String::new();
    let mut remaining = template.as_str();
    while let Some((prefix, suffix)) = remaining.split_once('%') {
        out.push_str(prefix);
        if let Some(rest) = suffix.strip_prefix('%') {
            out.push('%');
            remaining = rest;
        } else if let Some(rest) = suffix.strip_prefix('s') {
            out.push_str(args.get(next).map_or(name, String::as_str));
            next += 1;
            remaining = rest;
        } else if let Some((index, rest)) = suffix.split_once("$s")
            && let Ok(index) = index.parse::<usize>()
            && index > 0
        {
            out.push_str(args.get(index - 1).map_or(name, String::as_str));
            remaining = rest;
        } else {
            out.push('%');
            remaining = suffix;
        }
    }
    out.push_str(remaining);
    out
}

/// Preserve the original translation tree beside the English fallback.
fn localized_text(content: &Text, lang: &HashMap<String, String>, name: &str) -> serde_json::Value {
    serde_json::json!({
        "key": content.translate,
        "fallback": text(content, lang, name),
        "name": name,
        "args": content.with.iter().map(|arg| localized_text(arg, lang, name)).collect::<Vec<_>>(),
        "italic": content.italic,
        "bold": content.bold,
    })
}

fn speak(player: Entity<'_>, key: &str, fallback: &str) {
    let lang = language();
    if let Some(mobs) = MOBS.get() {
        mobs.message(player, lang.get(key).map_or(fallback, String::as_str), true);
    }
}

fn flags(
    world: World<'_>,
    viewer: Entity<'_>,
    ivy: Entity<'_>,
    memory: &Memory,
) -> HashSet<String> {
    let mut flags = memory.flags.clone();
    if let Some(id) = world.dimension_id() {
        flags.insert(format!("dimension:{id}"));
    }
    if taming::is_owner(ivy, viewer) {
        flags.insert("ivy_recruited".to_owned());
        flags.insert(format!("ivy_command_{}", taming::order_name(ivy)));
    }
    if let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(viewer)) {
        flags.extend(codex::dialogue_flags(world, owner));
    }
    flags
}

fn eligible(choice: &Choice, flags: &HashSet<String>) -> bool {
    (choice.requires_flag.is_empty() || flags.contains(&choice.requires_flag))
        && choice
            .requires_all_flags
            .iter()
            .all(|flag| flags.contains(flag))
        && !flags.contains(&choice.hidden_if_flag)
        && (choice.hidden_if_all_flags.is_empty()
            || !choice
                .hidden_if_all_flags
                .iter()
                .all(|flag| flags.contains(flag)))
}

fn uuid_value(id: [u8; 16]) -> Value {
    Value::IntArray(IntArray::new(
        id.as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(i32::from_be_bytes)
            .collect(),
    ))
}

fn parse_uuid(value: &Value) -> Option<[u8; 16]> {
    let Value::IntArray(words) = value else {
        return None;
    };
    if words.len() != 4 {
        return None;
    }
    let bytes: Vec<_> = words.iter().flat_map(|word| word.to_be_bytes()).collect();
    bytes.try_into().ok()
}

/// DialogueSessionRegistry.applyNodeAction: give the bound plushie to the owner.
fn gift(viewer: Entity<'_>, ivy: Entity<'_>) -> bool {
    let (Some(mobs), Some(interaction)) = (MOBS.get(), INTERACTION.get()) else {
        return false;
    };
    let (Some(owner), Some(ivy)) = (mobs.uuid(viewer), mobs.uuid(ivy)) else {
        return false;
    };
    let stack = HashMap::from([
        ("id", Value::String(PLUSHIE.into())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(HashMap::from([
                    ("BoundIvyUUID".into(), uuid_value(ivy)),
                    ("BoundOwnerUUID".into(), uuid_value(owner)),
                ])),
            )])),
        ),
    ]);
    fastnbt::to_bytes(&stack).is_ok_and(|data| interaction.give(viewer, &data))
}

fn effects(
    viewer: Entity<'_>,
    ivy: Entity<'_>,
    kind: &str,
    flags: &HashSet<String>,
    memory: &mut Memory,
) {
    match kind {
        "use_player_name" => {
            if let Some(player) = viewer.as_player() {
                memory.name = player.name().to_owned();
                memory.known = true;
            }
        }
        "recruit_ivy" if flags.contains("has_tamed_cindervane") && !taming::is_tamed(ivy) => {
            if let Some((owner, id)) = MOBS
                .get()
                .and_then(|mobs| Some((mobs.uuid(viewer)?, mobs.uuid(ivy)?)))
            {
                taming::inherit_owner(ivy, owner);
                memory.recruited = Some(id);
            }
        }
        "give_ivy_plushie"
            if taming::is_owner(ivy, viewer)
                && !memory.flags.contains("ivy_plushie_received")
                && gift(viewer, ivy) =>
        {
            memory.flags.insert("ivy_plushie_received".into());
        }
        _ => {}
    }
}

/// Java 21 Character.isWhitespace on valid Unicode scalar input. Unlike
/// Rust's Unicode whitespace, this excludes the three nonbreaking spaces
/// and U+0085, and includes the four ASCII information separators.
fn java_name_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{d}'
            | '\u{1c}'..='\u{20}'
            | '\u{1680}'
            | '\u{2000}'..='\u{2006}'
            | '\u{2008}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

fn java_name_blank(name: &str) -> bool {
    name.chars().all(java_name_whitespace)
}

/// DialogueSessionRegistry.sanitizeName: discard ISO controls, retain up
/// to fifty non-Character.isWhitespace code points, then apply Java's
/// trim and default ASCII whitespace collapse. Once ISO controls are
/// discarded, only the ordinary ASCII space participates in that collapse.
fn chosen_name(raw: &str, username: &str) -> String {
    let mut result = String::new();
    let mut count = 0;
    let mut space = false;
    for c in raw.chars() {
        if matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            continue;
        }
        if c == ' ' {
            space = !result.is_empty();
        } else {
            if space {
                result.push(' ');
                space = false;
            }
            result.push(c);
            if !java_name_whitespace(c) {
                count += 1;
                if count == 50 {
                    break;
                }
            }
        }
    }
    if java_name_blank(&result) {
        username.to_owned()
    } else {
        result
    }
}

#[cfg(test)]
mod chosen_name_tests {
    use super::{chosen_name, java_name_blank, java_name_whitespace};

    #[test]
    fn java_name_whitespace_keeps_the_pinned_separator_distinctions() {
        for c in [
            '\t', '\n', '\u{1c}', '\u{1f}', ' ', '\u{1680}', '\u{2000}', '\u{2006}',
            '\u{2008}', '\u{200a}', '\u{2028}', '\u{2029}', '\u{205f}', '\u{3000}',
        ] {
            assert!(java_name_whitespace(c), "U+{:04X}", u32::from(c));
        }
        for c in ['\u{85}', '\u{a0}', '\u{2007}', '\u{202f}', '\u{200b}', 'A'] {
            assert!(!java_name_whitespace(c), "U+{:04X}", u32::from(c));
        }
        assert!(java_name_blank(""));
        assert!(java_name_blank(" \u{2003}\u{2029}\u{1c}"));
        assert!(!java_name_blank("\u{a0}"));
        assert!(!java_name_blank("\u{2007}"));
        assert!(!java_name_blank("\u{202f}"));
    }

    #[test]
    fn chosen_name_trims_and_collapses_ascii_after_discarding_iso_controls() {
        assert_eq!(chosen_name(" \tA  B\u{85}\n  C\u{1f} ", "player"), "A B C");
        assert_eq!(chosen_name(" A\tB ", "player"), "AB");
        assert_eq!(chosen_name(" \u{7f}\u{85}\u{9f} ", "player"), "player");
        assert_eq!(
            chosen_name("  \u{2003} A  \u{2003}  ", "player"),
            "\u{2003} A \u{2003}"
        );
        assert_eq!(chosen_name(" \u{2003}\u{2029} ", "player"), "player");
        for name in ["\u{a0}", "\u{2007}", "\u{202f}", "A\u{2003}B", "A\u{a0}B"] {
            assert_eq!(chosen_name(name, "player"), name);
        }
    }

    #[test]
    fn chosen_name_caps_non_whitespace_code_points_not_utf16_or_bytes() {
        let prefix = "\u{1f642}".repeat(49);
        assert_eq!(
            chosen_name(&format!("{prefix}\u{2003}xy"), "player"),
            format!("{prefix}\u{2003}x")
        );
        assert_eq!(
            chosen_name(&format!("{prefix}\u{a0}x"), "player"),
            format!("{prefix}\u{a0}")
        );
        assert_eq!(
            chosen_name(&format!("{prefix}  xy"), "player"),
            format!("{prefix} x")
        );
    }
}

fn show(
    world: World<'_>,
    viewer: Entity<'_>,
    ivy: Entity<'_>,
    path: &str,
    state: Option<&str>,
    mut memory: Memory,
) -> Option<()> {
    let (player, mobs) = (viewer.as_player()?, MOBS.get()?);
    let owner = mobs.uuid(viewer)?;
    let dragon = mobs.uuid(ivy)?;
    TRADE_RESUMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&owner);
    let tree = dialogue(path)?;
    let node = tree.states.get(state.unwrap_or(&tree.start_at))?;
    let flags = flags(world, viewer, ivy, &memory);
    effects(viewer, ivy, &node.kind, &flags, &mut memory);
    save_memory(world, viewer, &memory);
    let lang = language();
    let name = if memory.name.is_empty() {
        player.name()
    } else {
        &memory.name
    };
    let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let mut actions = Vec::new();
    let mut buttons = Vec::new();
    let mut choice_texts = Vec::new();
    for choice in node
        .choices
        .iter()
        .filter(|choice| eligible(choice, &flags))
    {
        choice_texts.push(localized_text(&choice.text, lang, name));
        buttons.push(MenuButton {
            label: text(&choice.text, lang, name),
            action: format!("{ACTION}{nonce}/{}", actions.len()),
            tooltip: String::new(),
        });
        actions.push(Action {
            next: choice.next.clone(),
            flag: choice.set_flag.clone(),
            impression: choice.impression.clone(),
        });
    }
    let terminal = buttons.is_empty();
    if terminal {
        buttons.push(MenuButton {
            label: "Done".into(),
            action: format!("{ACTION}{nonce}/0"),
            tooltip: String::new(),
        });
        actions.push(Action {
            next: String::new(),
            flag: String::new(),
            impression: String::new(),
        });
    }
    let body_lines: Vec<&Text> = match &node.text {
        Some(NodeText::One(line)) => vec![line],
        Some(NodeText::Many(lines)) => lines.iter().collect(),
        None if !node.texts.is_empty() => {
            vec![&node.texts[crate::ai::random(node.texts.len() as u64) as usize]]
        }
        None => Vec::new(),
    };
    let body = body_lines
        .iter()
        .map(|line| text(line, lang, name))
        .collect::<Vec<_>>()
        .join("\n");
    let name_input = node.kind == "name_input";
    if cfg!(feature = "original-assets") {
        let mut state = serde_json::json!({
            "speaker": "Ivy Oleander", "body": body, "name_input": name_input,
            "speaker_id": ivy.id(), "terminal": terminal,
            "body_localized": body_lines.iter().map(|line| localized_text(line, lang, name)).collect::<Vec<_>>(),
        });
        let mut allowed = HashMap::new();
        let mut free_text_actions = Vec::new();
        let mut choices = Vec::new();
        for (index, button) in buttons.iter().enumerate() {
            allowed.insert(button.action.clone(), false);
            state[format!("choice_{index}")] = serde_json::json!(button.action);
            let mut row = serde_json::json!({
                "label": button.label, "action": button.action,
                "close": actions[index].next.is_empty() || node.kind == "open_trade" || node.kind == "open_inventory",
            });
            if let Some(localized) = choice_texts.get(index) {
                row["label_localized"] = localized.clone();
            }
            if name_input && index == 0 {
                let action = format!("{}/name", button.action);
                allowed.insert(action.clone(), true);
                free_text_actions.push(action.clone());
                state["name_action"] = serde_json::json!(action);
                row["typed_action"] = serde_json::json!(action);
            }
            choices.push(row);
        }
        state["choices"] = serde_json::json!(choices);
        buttons.push(MenuButton {
            label: String::new(),
            action: "moddedmc:pack_screen".into(),
            tooltip: serde_json::json!({
                "id": "saintsdragons:ivy_dialogue", "state": state, "actions": allowed,
                "free_text_actions": free_text_actions, "close_action": format!("{ACTION}{nonce}/close"),
            })
            .to_string(),
        });
    }
    let tick = moddedmc_api::tick_count();
    let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    sessions.retain(|_, session| session.expires > tick);
    sessions.insert(
        owner,
        Session {
            ivy: dragon,
            path: path.into(),
            nonce,
            actions,
            dimension: world.dimension_id()?.to_owned(),
            expires: tick + 1200,
            trade: node.kind == "open_trade",
            inventory: node.kind == "open_inventory",
            name_input,
        },
    );
    drop(sessions);
    player.show_menu(&Menu {
        title: NAME.into(),
        body,
        buttons,
    });
    Some(())
}

pub fn use_on_mob(click: &UseMob<'_>) -> UseResult {
    let (Some(viewer), Some(ivy)) = (click.player, click.mob) else {
        return UseResult::Pass;
    };
    if click.stack.read().is_some_and(|stack| named_tag(&stack)) {
        // The original refuses a named tag before every other interaction.
        chatter_speak(click.world, ivy, "rename_refusal", None, 90, 120);
        return UseResult::Consume;
    }
    if ivy.flags() & ENTITY_ALIVE == 0 {
        return UseResult::Pass;
    }
    let mut downed = downed_state(ivy);
    if downed.active() {
        if downed.downed
            && !downed.hit_pending
            && taming::is_owner(ivy, viewer)
            && viewer.view().zip(ivy.view()).is_some_and(|(a, b)| {
                flight::length_squared(flight::offset(a.position, b.position)) <= 9.0
            })
        {
            downed.interact();
            if let Some(mobs) = MOBS.get() {
                mobs.message(
                    viewer,
                    &format!("Reviving Ivy... {}/60", downed.downed_revive_progress),
                    true,
                );
            }
            if downed.downed_revive_progress >= 60 {
                revive(click.world, ivy, &mut downed);
            }
            save_downed(ivy, &downed);
        }
        return UseResult::Consume;
    }
    if underwater(click.world, ivy) {
        chatter_speak(click.world, ivy, "underwater", Some(viewer), 90, 80);
        return UseResult::Consume;
    }
    if chatter_busy(ivy, moddedmc_api::tick_count())
        || FIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&ivy.id())
            .is_some_and(|state| state.stance || state.chatter_trade_stop > 0)
    {
        return UseResult::Consume;
    }
    if click.sneaking && taming::is_owner(ivy, viewer) {
        if click.main_hand {
            taming::cycle_ivy_order(ivy, viewer);
            let pool = match taming::order_name(ivy) {
                "follow" => "command_follow",
                "stay" => "command_stay",
                _ => "command_wander",
            };
            chatter_speak(click.world, ivy, pool, Some(viewer), 90, 80);
        }
        return UseResult::Consume;
    }
    crate::advancements::award(viewer, "meet_ivy", "meet_ivy");
    let memory = memory(click.world, viewer);
    let path = if !memory.known && !taming::is_tamed(ivy) {
        "first_meeting"
    } else if taming::is_owner(ivy, viewer) {
        "recruited_greeting"
    } else if taming::is_tamed(ivy) {
        "recruited_visitor_greeting"
    } else {
        match memory.impression.as_str() {
            "rude" => "known_greeting_rude",
            "trespasser" => "known_greeting_trespasser",
            "wares" => "known_greeting_wares",
            _ => "known_greeting",
        }
    };
    if show(click.world, viewer, ivy, path, None, memory).is_some() {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

pub fn click(player: &Player<'_>, action: &str) -> bool {
    let Some(action) = action.strip_prefix(ACTION) else {
        return false;
    };
    let mut parts = action.splitn(3, '/');
    let (Some(nonce), Some(index)) = (parts.next(), parts.next()) else {
        return true;
    };
    if index == "close" && parts.next().is_none() {
        if let Ok(nonce) = nonce.parse::<u64>() {
            player.with_entity_context(|_, viewer| {
                let Some(owner) = MOBS.get().and_then(|mobs| mobs.uuid(viewer)) else {
                    return;
                };
                let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
                if sessions
                    .get(&owner)
                    .is_some_and(|session| session.nonce == nonce)
                {
                    sessions.remove(&owner);
                }
            });
        }
        return true;
    }
    let typed = match parts.next() {
        None => None,
        Some(suffix) => match suffix.strip_prefix("name/") {
            Some(value)
                if value.encode_utf16().count() <= 128 && !value.chars().any(char::is_control) =>
            {
                Some(value)
            }
            _ => return true,
        },
    };
    let (Ok(nonce), Ok(index)) = (nonce.parse::<u64>(), index.parse::<usize>()) else {
        return true;
    };
    player.with_entity_context(|world, viewer| {
        let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
            return;
        };
        let Some(owner) = mobs.uuid(viewer) else {
            return;
        };
        let selected = {
            let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
            if sessions.get(&owner).is_none_or(|session| {
                session.nonce != nonce
                    || session.expires <= moddedmc_api::tick_count()
                    || index >= session.actions.len()
                    || typed.is_some() && (!session.name_input || index != 0)
                    || world.dimension_id() != Some(session.dimension.as_str())
            }) {
                return;
            }
            sessions.remove(&owner)
        };
        let Some(mut session) = selected else { return };
        let action = session.actions.swap_remove(index);
        let Some(id) = mobs.by_uuid(world, &session.ivy) else {
            return;
        };
        entities.with_entity(world, id, |ivy| {
            if mobs.kind(ivy) != Some(KIND)
                || ivy.flags() & ENTITY_ALIVE == 0
                || downed_state(ivy).active()
                || !viewer.view().zip(ivy.view()).is_some_and(|(a, b)| {
                    flight::length_squared(flight::offset(a.position, b.position))
                        <= RADIUS * RADIUS
                })
            {
                return;
            }
            let mut memory = memory(world, viewer);
            if session.name_input {
                memory.name = chosen_name(typed.unwrap_or_default(), player.name());
                memory.known = true;
            }
            if !action.flag.is_empty() && action.flag != "ivy_plushie_received" {
                memory.flags.insert(action.flag);
            }
            if !action.impression.is_empty() {
                memory.impression = action.impression;
            }
            if ["work_dragons", "work_gardening", "work_expert"]
                .into_iter()
                .all(|flag| memory.flags.contains(flag))
            {
                memory.flags.insert("known_work_done".into());
            }
            if action.next.is_empty() {
                save_memory(world, viewer, &memory);
                return;
            }
            let (path, node) = action
                .next
                .strip_prefix("saintsdragons:ivy/")
                .and_then(|reference| reference.split_once('#'))
                .unwrap_or((&session.path, &action.next));
            if session.trade {
                save_memory(world, viewer, &memory);
                if open_trades(world, viewer, ivy) {
                    HAS_TRADE_RESUMES.store(true, std::sync::atomic::Ordering::Relaxed);
                    TRADE_RESUMES
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(
                            owner,
                            TradeResume {
                                ivy: session.ivy,
                                dimension: session.dimension.clone(),
                                path: path.into(),
                                node: node.into(),
                                due: None,
                            },
                        );
                }
                return;
            }
            if session.inventory {
                save_memory(world, viewer, &memory);
                open_inventory(world, viewer, ivy);
                return;
            }
            show(world, viewer, ivy, path, Some(node), memory);
        });
    });
    true
}

const TRADES_ROLLED: &str = "saintsdragons:ivy_trades_rolled";

pub const COMBAT: u64 = 170;
/// DialogueTalkGoal and TradingStillGoal: stand still while a dialogue or trade is open.
pub const TALK: u64 = 171;
pub const SWIM_BREATHE: u64 = 172;
pub const SWIM_TARGET: u64 = 173;
pub const SWIM_FOLLOW: u64 = 174;
pub const STAY: u64 = 175;
pub const FOLLOW: u64 = 176;
pub const BOARD_OWNER: u64 = 177;
pub const LADDER: u64 = 178;
pub const TRADE_STILL: u64 = 179;

/// TradingStillGoal owns just MOVE and holds Ivy in place until the menu closes.
pub fn trade_still_goal(phase: u32, ivy: Entity<'_>) -> bool {
    if !matches!(
        phase,
        goal_phase::CAN_START | goal_phase::CONTINUE | goal_phase::START | goal_phase::TICK
    ) {
        return false;
    }
    let (Some(ai), Some(uuid)) = (MOB_AI.get(), MOBS.get().and_then(|mobs| mobs.uuid(ivy))) else {
        return false;
    };
    if downed_state(ivy).active()
        || !TRADE_RESUMES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|session| session.still_trading(uuid))
    {
        return false;
    }
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        ai.stop(ivy);
        ivy.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..Default::default()
        });
    }
    true
}

/// DialogueTalkGoal stops navigation and faces the current speaker.
pub fn talk_goal(phase: u32, world: World<'_>, ivy: Entity<'_>) -> bool {
    let (Some(ai), Some(mobs), Some(entities)) = (MOB_AI.get(), MOBS.get(), ENTITIES.get()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(ivy);
        return false;
    }
    if !matches!(
        phase,
        goal_phase::CAN_START | goal_phase::CONTINUE | goal_phase::TICK
    ) || ai.target(ivy).is_some()
        || downed_state(ivy).active()
    {
        return false;
    }
    let (Some(uuid), Some(view)) = (mobs.uuid(ivy), ivy.view()) else {
        return false;
    };
    let now = moddedmc_api::tick_count();
    let speaker = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let owner = sessions
            .iter()
            .find(|(_, session)| session.ivy == uuid && session.expires > now)
            .map(|(owner, _)| *owner);
        let at = owner.and_then(|owner| {
            let id = mobs.by_uuid(world, &owner)?;
            entities
                .with_entity(world, id, |player| player.view().map(|v| v.position))
                .flatten()
        });
        if let Some(owner) = owner
            && at.is_none_or(|at| {
                flight::length_squared(flight::offset(at, view.position)) > RADIUS * RADIUS
            })
        {
            sessions.remove(&owner);
        }
        at
    };
    let Some(at) = speaker else {
        return false;
    };
    if phase == goal_phase::TICK {
        ai.stop(ivy);
        ai.look_at(ivy, [at[0], at[1] + 1.62, at[2]]);
    }
    true
}

const DOWNED: &str = "saintsdragons:ivy_downed";

/// IvyTheDragonMerchant's saved downed state and revival counters.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
struct DownedState {
    downed: bool,
    hit_pending: bool,
    downed_bleed_ticks: i32,
    downed_finish_hits: i32,
    downed_revive_progress: i32,
    grace: i32,
    arise: i32,
    totem_pending: bool,
}

impl DownedState {
    fn active(&self) -> bool {
        self.downed || self.arise > 0
    }

    /// The final damage callback runs before the host writes the new health.
    /// Do not mistake the old health for a heal in a concurrent mob tick.
    fn acknowledge_hit(&mut self, health: f32) -> bool {
        if self.hit_pending {
            if health > 1.0 {
                return false;
            }
            self.hit_pending = false;
        }
        true
    }

    fn interact(&mut self) {
        self.grace = 8;
        self.downed_revive_progress = (self.downed_revive_progress + 5).min(60);
    }

    // IvyTheDragonMerchant.reviveFromDowned. A failed health write must
    // not release the downed state or run any of the successful cleanups.
    fn try_revive(&mut self, max: f32, set_health: impl FnOnce(f32) -> bool) -> bool {
        if !self.downed
            || self.hit_pending
            || !max.is_finite()
            || max <= 0.0
            || !set_health((max * 0.35).max(6.0).min(max))
        {
            return false;
        }
        *self = Self {
            arise: 30,
            ..Self::default()
        };
        true
    }

    fn finish_hit(&mut self) {
        self.downed_finish_hits += 1;
        self.downed_bleed_ticks = (self.downed_bleed_ticks - 100).max(0);
    }

    fn tick(&mut self) -> bool {
        if self.downed {
            if self.grace > 0 {
                self.grace -= 1;
            } else if self.downed_revive_progress > 0 {
                self.downed_revive_progress -= 1;
            }
            if self.downed_bleed_ticks <= 0 || self.downed_finish_hits >= 3 {
                return true;
            }
            self.downed_bleed_ticks -= 1;
        } else if self.arise > 0 {
            self.arise -= 1;
        }
        false
    }
}

fn downed_state(ivy: Entity<'_>) -> DownedState {
    ivy.data(DOWNED)
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
        .unwrap_or_default()
}

fn save_downed(ivy: Entity<'_>, state: &DownedState) {
    if let Ok(bytes) = fastnbt::to_bytes(state) {
        ivy.set_data(DOWNED, &bytes);
    }
}

fn revive(world: World<'_>, ivy: Entity<'_>, state: &mut DownedState) {
    if let (Some(vitals), Some((_, max))) = (
        crate::MOB_HEALTH.get(),
        MOBS.get().and_then(|mobs| mobs.health(ivy)),
    ) && state.try_revive(max, |health| vitals.set(ivy, health))
    {
        clear_chatter(world, ivy);
        ivy.remove_effect("minecraft:slowness");
        if let Some(ai) = MOB_AI.get() {
            ai.stop(ivy);
            ai.set_target(world, ivy, None);
        }
    }
}

/// IvyTheDragonMerchant.heal replaces the pending heal with the revive health.
pub fn heal(world: World<'_>, ivy: Entity<'_>, amount: f32) -> bool {
    let mut state = downed_state(ivy);
    if state.hit_pending {
        return false;
    }
    if state.downed && amount > 0.0 {
        revive(world, ivy, &mut state);
        if !state.downed {
            save_downed(ivy, &state);
        }
        // The downed heal is replaced, not stacked. A refused host health
        // write leaves the downed actor intact, rather than applying a second heal.
        return false;
    }
    true
}

pub fn hurt(world: World<'_>, ivy: Entity<'_>, damage_type: &str, amount: f32) -> bool {
    let mut state = downed_state(ivy);
    if !state.downed {
        return !reactive_hurt(world, ivy, amount);
    }
    if !state.downed
        || matches!(
            damage_type,
            "minecraft:out_of_world" | "minecraft:generic_kill"
        )
    {
        return true;
    }
    if state.hit_pending {
        return false;
    }
    let mob_attacker =
        MOB_AI
            .get()
            .and_then(|ai| ai.damage_source())
            .is_some_and(|(causing, direct)| {
                [causing, direct]
                    .into_iter()
                    .filter(|id| *id >= 0)
                    .any(|id| {
                        ENTITIES
                            .get()
                            .and_then(|entities| {
                                entities.with_entity(world, id, |entity| {
                                    entity.view().is_some_and(|view| {
                                        view.kind & moddedmc_api::entities::ENTITY_LIVING != 0
                                            && view.kind & moddedmc_api::entities::ENTITY_PLAYER
                                                == 0
                                    })
                                })
                            })
                            .unwrap_or(false)
                    })
            });
    if amount > 0.0 && !mob_attacker {
        state.finish_hit();
        save_downed(ivy, &state);
    }
    false
}

/// IvyTheDragonMerchant.consumeOneInventoryItem: consume the first matching storage stack.
fn consume_matching(
    slots: &mut [Option<Vec<u8>>],
    matches: impl Fn(&Compound, &[u8]) -> bool,
) -> bool {
    for slot in slots.iter_mut().skip(STORAGE_START) {
        let Some(bytes) = slot.as_deref() else {
            continue;
        };
        let Ok(mut stack) = fastnbt::from_bytes::<Compound>(bytes) else {
            continue;
        };
        if !matches(&stack, bytes) {
            continue;
        }
        match stack.get("count") {
            Some(Value::Int(1)) => *slot = None,
            Some(Value::Int(count)) if *count > 1 => {
                stack.insert("count".into(), Value::Int(count - 1));
                let Ok(bytes) = fastnbt::to_bytes(&stack) else {
                    return false;
                };
                *slot = Some(bytes);
            }
            _ => continue,
        }
        return true;
    }
    false
}

fn consume_totem(slots: &mut [Option<Vec<u8>>]) -> bool {
    consume_matching(
        slots,
        |stack, _| matches!(stack.get("id"), Some(Value::String(id)) if id == "minecraft:totem_of_undying"),
    )
}

fn consume_inventory(
    world: World<'_>,
    ivy: Entity<'_>,
    consume: impl FnOnce(&mut [Option<Vec<u8>>]) -> bool,
) -> Option<()> {
    let uuid = MOBS.get()?.uuid(ivy)?;
    let _lock = INVENTORY_WRITE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut records = inventories(world)?;
    let record = records.iter_mut().find(|record| record.ivy == uuid)?;
    if !consume(&mut record.slots) {
        return None;
    }
    record.revision = record.revision.checked_add(1)?;
    let bytes = serde_json::to_vec(&records).ok()?;
    SAVES
        .get()?
        .write(&world, *INVENTORY_KEY.get()?, &bytes)
        .then_some(())
}

fn use_totem(world: World<'_>, ivy: Entity<'_>) -> Option<()> {
    consume_inventory(world, ivy, consume_totem)
}

fn named_tag(bytes: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(bytes).is_ok_and(|stack| {
        matches!(stack.get("id"), Some(Value::String(id)) if id == "minecraft:name_tag")
            && matches!(stack.get("components"), Some(Value::Compound(components)) if components.contains_key("minecraft:custom_name"))
    })
}

/// IvyTheDragonMerchant.isCookedRecoveryFood: cooked edible items only.
fn cooked_food(stack: &Compound, bytes: &[u8]) -> bool {
    let Some(Value::String(id)) = stack.get("id") else {
        return false;
    };
    let Some((_, path)) = id.split_once(':') else {
        return false;
    };
    path.contains("cooked") && component(bytes, "minecraft:food").is_some()
}

fn has_recovery_food(world: World<'_>, ivy: Entity<'_>) -> bool {
    MOBS.get()
        .and_then(|mobs| inventory(world, mobs.uuid(ivy)?))
        .is_some_and(|slots| {
            slots.iter().skip(STORAGE_START).flatten().any(|bytes| {
                fastnbt::from_bytes::<Compound>(bytes).is_ok_and(|stack| cooked_food(&stack, bytes))
            })
        })
}

fn has_storage_item(world: World<'_>, ivy: Entity<'_>, id: &str) -> bool {
    MOBS.get()
        .and_then(|mobs| inventory(world, mobs.uuid(ivy)?))
        .is_some_and(|slots| {
            slots.iter().skip(STORAGE_START).flatten().any(|bytes| {
                fastnbt::from_bytes::<Compound>(bytes).is_ok_and(
                    |stack| matches!(stack.get("id"), Some(Value::String(item)) if item == id),
                )
            })
        })
}

fn harmful_effects(ivy: Entity<'_>) -> Vec<String> {
    EFFECTS
        .get()
        .and_then(|effects| effects.active_effects(ivy))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(category, id)| (category == 1).then_some(id))
        .collect()
}

fn bucket_stack() -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String("minecraft:bucket".into())),
        ("count".into(), Value::Int(1)),
    ]))
    .ok()
}

/// Replace the consumed milk with its empty bucket. When an externally stacked
/// milk item leaves no storage space, drop the remainder after the save commits.
fn consume_milk(slots: &mut [Option<Vec<u8>>], bucket: &[u8]) -> Option<bool> {
    let index = slots
        .iter()
        .enumerate()
        .skip(STORAGE_START)
        .find_map(|(i, slot)| {
            let stack = fastnbt::from_bytes::<Compound>(slot.as_deref()?).ok()?;
            matches!(stack.get("id"), Some(Value::String(id)) if id == "minecraft:milk_bucket")
                .then_some(i)
        })?;
    let mut stack = fastnbt::from_bytes::<Compound>(slots[index].as_deref()?).ok()?;
    match stack.get("count") {
        Some(Value::Int(1)) => {
            slots[index] = Some(bucket.to_vec());
            return Some(false);
        }
        Some(Value::Int(count)) if *count > 1 => {
            stack.insert("count".into(), Value::Int(count - 1));
            slots[index] = Some(fastnbt::to_bytes(&stack).ok()?);
        }
        _ => return None,
    }
    for slot in slots.iter_mut().skip(STORAGE_START) {
        if slot.is_none() {
            *slot = Some(bucket.to_vec());
            return Some(false);
        }
        let Some(bytes) = slot.as_deref() else {
            continue;
        };
        let Ok(mut stack) = fastnbt::from_bytes::<Compound>(bytes) else {
            continue;
        };
        if matches!(stack.get("id"), Some(Value::String(id)) if id == "minecraft:bucket")
            && !matches!(stack.get("components"), Some(Value::Compound(c)) if !c.is_empty())
            && let Some(Value::Int(count)) = stack.get("count")
            && (1..16).contains(count)
        {
            stack.insert("count".into(), Value::Int(count + 1));
            *slot = Some(fastnbt::to_bytes(&stack).ok()?);
            return Some(false);
        }
    }
    Some(true)
}

fn drink_milk(world: World<'_>, ivy: Entity<'_>) {
    if !taming::is_tamed(ivy) {
        for effect in harmful_effects(ivy) {
            ivy.remove_effect(&effect);
        }
        return;
    }
    let Some(bucket) = bucket_stack() else { return };
    let mut drop = false;
    if consume_inventory(world, ivy, |slots| {
        let Some(remainder) = consume_milk(slots, &bucket) else {
            return false;
        };
        drop = remainder;
        true
    })
    .is_none()
    {
        return;
    }
    if drop && let (Some(stacks), Some(view)) = (STACKS.get(), ivy.view()) {
        stacks.spawn(world, view.position, [0.0; 3], &bucket);
    }
    for effect in harmful_effects(ivy) {
        ivy.remove_effect(&effect);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecoveryKind {
    Food,
    Milk,
}

fn needs_recovery_food(health: f32, max_health: f32, recruited: bool, combat: bool) -> bool {
    health > 0.0
        && if combat && !recruited {
            health <= max_health * 0.45
        } else {
            health < if combat { 12.0 } else { 20.0 }
        }
}

fn can_recover_with_food(world: World<'_>, ivy: Entity<'_>, combat: bool) -> bool {
    let recruited = taming::is_tamed(ivy);
    MOBS.get()
        .and_then(|mobs| mobs.health(ivy))
        .is_some_and(|(health, max)| needs_recovery_food(health, max, recruited, combat))
        && (!recruited || has_recovery_food(world, ivy))
}

fn recovery_kind(
    world: World<'_>,
    ivy: Entity<'_>,
    food: impl FnOnce() -> bool,
) -> Option<RecoveryKind> {
    if (!taming::is_tamed(ivy) || has_storage_item(world, ivy, "minecraft:milk_bucket"))
        && !harmful_effects(ivy).is_empty()
    {
        return Some(RecoveryKind::Milk);
    }
    food().then_some(RecoveryKind::Food)
}

fn consume_recovery(world: World<'_>, ivy: Entity<'_>, kind: RecoveryKind) {
    // A damage callback may have downed the actor since this action was selected.
    // Do not start its inventory debit after that state became active.
    if downed_state(ivy).active() {
        return;
    }
    match kind {
        RecoveryKind::Milk => drink_milk(world, ivy),
        RecoveryKind::Food => {
            if (!taming::is_tamed(ivy)
                || consume_inventory(world, ivy, |slots| consume_matching(slots, cooked_food))
                    .is_some())
                && let Some(mobs) = MOBS.get()
            {
                mobs.heal(ivy, 8.0);
            }
        }
    }
}

/// IvyTheDragonMerchant.tickPassiveUse: 20 ticks, consume on tick 14, 100 tick cooldown.
fn passive_recovery(world: World<'_>, ivy: Entity<'_>, blocked: bool) {
    if !taming::is_tamed(ivy) || ivy.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let now = moddedmc_api::tick_count();
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(ivy)) else {
        return;
    };
    let (start, ready, kind, clutch_until) = {
        let states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(state) = states.get(&ivy.id()) else {
            return;
        };
        if state.recovering() {
            return;
        }
        (
            state.recovery_start,
            state.recovery_ready,
            state.recovery_kind,
            state.clutch_clip_until,
        )
    };
    // Java's water clutch occupies the passive-use controller and returns
    // before recovery food or milk is considered.
    if now < clutch_until {
        return;
    }
    if start.is_none() && (blocked || now < ready) {
        return;
    }
    let busy = blocked
        || downed_state(ivy).active()
        || SESSIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|session| session.ivy == uuid && session.expires > now)
        || TRADE_RESUMES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|session| session.ivy == uuid);
    if let Some(start) = start {
        let age = now.saturating_sub(start);
        if busy || age >= 20 {
            if let Some(state) = FIGHTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_mut(&ivy.id())
            {
                state.recovery_start = None;
                state.recovery_kind = None;
            }
        } else if age == 14
            && let Some(kind) = kind
        {
            consume_recovery(world, ivy, kind);
        }
    } else if !busy
        && let Some(kind) = recovery_kind(world, ivy, || can_recover_with_food(world, ivy, false))
        && let Some(state) = FIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&ivy.id())
    {
        state.recovery_start = Some(now);
        state.recovery_kind = Some(kind);
        state.recovery_ready = now + 100;
    }
}

/// IvyTheDragonMerchant.tryUseInventoryTotem: vanilla effects after the final hit commits.
fn totem_effects(world: World<'_>, ivy: Entity<'_>) {
    ivy.remove_all_effects();
    ivy.add_effect("minecraft:regeneration", 900, 1, false, true);
    ivy.add_effect("minecraft:absorption", 100, 1, false, true);
    ivy.add_effect("minecraft:fire_resistance", 800, 0, false, true);
    ivy.broadcast_event(35);
    if let (Some(effects), Some(view)) = (EFFECTS.get(), ivy.view()) {
        effects.play_sound(
            world,
            view.position,
            "minecraft:item.totem.use",
            SOUND_NEUTRAL,
            1.0,
            1.0,
        );
    }
}

/// IvyTheDragonMerchant.actuallyHurt: consume an inventory totem before entering downed.
pub fn hurt_final(
    world: World<'_>,
    ivy: Entity<'_>,
    damage_type: &str,
    amount: f32,
    lethal: bool,
    absorption: f32,
) -> f32 {
    if !lethal
        || matches!(
            damage_type,
            "minecraft:out_of_world" | "minecraft:generic_kill"
        )
        || crate::TAGS.get().is_some_and(|tags| {
            tags.contains(
                "damage_type",
                "minecraft:bypasses_invulnerability",
                damage_type,
            )
        })
    {
        return amount;
    }
    let Some((health, _)) = MOBS.get().and_then(|mobs| mobs.health(ivy)) else {
        return amount;
    };
    if use_totem(world, ivy).is_some() {
        let mut state = downed_state(ivy);
        state.totem_pending = true;
        save_downed(ivy, &state);
        if health < 1.0
            && let Some(vitals) = crate::MOB_HEALTH.get()
        {
            vitals.set(ivy, 1.0);
        }
        return (health - 1.0).max(0.0) + absorption;
    }
    if !taming::is_tamed(ivy) {
        return amount;
    }
    save_downed(
        ivy,
        &DownedState {
            downed: true,
            hit_pending: true,
            downed_bleed_ticks: 1800,
            ..DownedState::default()
        },
    );
    // The active pending state already blocks combat. Clear the mod action only
    // in downed_tick after the host health write is acknowledged.
    chatter_speak(world, ivy, "downed", None, 1800, 0);
    if let Some(ai) = MOB_AI.get() {
        ai.stop(ivy);
        ai.set_target(world, ivy, None);
    }
    if health < 1.0
        && let Some(vitals) = crate::MOB_HEALTH.get()
    {
        vitals.set(ivy, 1.0);
    }
    (health - 1.0).max(0.0) + absorption
}

fn interrupt_downed_activity(id: i32) {
    if let Some(fight) = FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&id)
    {
        fight.interrupt_for_downing();
    }
}

// The released downed target-clear scan uses Ivy's full body inflated by 32.
// Keep the existing target-only action and reject invalid query bounds.
fn downed_target_candidates(
    min: [f64; 3],
    max: [f64; 3],
    ivy: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i]) {
        return Vec::new();
    }
    let min = min.map(|v| v - 32.0);
    let max = max.map(|v| v + 32.0);
    if min.iter().chain(&max).any(|v| !v.is_finite()) {
        return Vec::new();
    }
    query(min, max, ivy, moddedmc_api::abi::ENTITY_NON_LIVING)
}

/// IvyTheDragonMerchant.tickDownedState, including the stock-client animation and revive timer.
pub fn downed_tick(world: World<'_>, ivy: Entity<'_>) {
    let mut state = downed_state(ivy);
    water_clutch(world, ivy, state.downed);
    if state.hit_pending {
        let Some((health, _)) = MOBS.get().and_then(|mobs| mobs.health(ivy)) else {
            return;
        };
        if !state.acknowledge_hit(health) {
            return;
        }
        save_downed(ivy, &state);
    }
    if state.totem_pending {
        // Apply absorption after the host has deducted the lethal hit's old absorption.
        state.totem_pending = false;
        save_downed(ivy, &state);
        totem_effects(world, ivy);
    }
    if !state.active() {
        return;
    }
    if let Some(ai) = MOB_AI.get() {
        ai.stop(ivy);
        ai.set_target(world, ivy, None);
    }
    if let Some(view) = ivy.view() {
        ivy.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0, view.motion[1].min(0.0), 0.0],
            ..EntityChange::default()
        });
    }
    ivy.reset_fall_distance();
    if state.downed {
        interrupt_downed_activity(ivy.id());
        if MOBS
            .get()
            .and_then(|mobs| mobs.health(ivy))
            .is_some_and(|(health, _)| health > 1.0)
        {
            revive(world, ivy, &mut state);
            save_downed(ivy, &state);
            return;
        }
        if moddedmc_api::tick_count().is_multiple_of(10)
            && let (Some(ai), Some(entities), Some(body)) =
                (MOB_AI.get(), ENTITIES.get(), ivy.body())
        {
            let query = |min, max, except, exclude| {
                entities.entities_matching(world, min, max, except, exclude)
            };
            for id in downed_target_candidates(body.min, body.max, ivy.id(), query) {
                entities.with_entity(world, id, |other| {
                    if ai.target(other) == Some(ivy.id()) {
                        ai.set_target(world, other, None);
                        ai.stop(other);
                    }
                });
            }
        }
        // shortcut: clearing last-hurt/brain memories needs host calls.
        // The heal callback above handles actual healing; this tick also
        // recognizes health restored directly through entity data.
    }
    let arising = state.arise == 1;
    if state.tick() {
        clear_chatter(world, ivy);
        save_downed(ivy, &DownedState::default());
        ivy.hurt("minecraft:generic_kill", f32::MAX);
    } else {
        save_downed(ivy, &state);
        if arising
            && combat_allowed(world, ivy)
            && let (Some(ai), Some(mobs), Some(entities), Some(owner)) =
                (MOB_AI.get(), MOBS.get(), ENTITIES.get(), taming::owner(ivy))
            && let Some(id) = mobs.by_uuid(world, &owner)
            && let Some(attacker) = entities
                .with_entity(world, id, |owner| {
                    [mobs.last_hurt_by_mob(owner), mobs.last_hurt_mob(owner)]
                        .into_iter()
                        .flatten()
                        .map(|(id, _)| id)
                        .find(|&id| target_position(world, ivy, id).is_some())
                })
                .flatten()
        {
            ai.set_target(world, ivy, Some(attacker));
        }
    }
}

pub fn downed_clip(ivy: Entity<'_>) -> Option<&'static str> {
    let state = downed_state(ivy);
    if state.downed {
        Some("about_to_die")
    } else if state.arise > 0 {
        Some("arise")
    } else {
        None
    }
}

/// IvyTheDragonMerchant.canDance: refuse while downed, riding, wet, in dialogue or combat.
pub fn can_dance(world: World<'_>, ivy: Entity<'_>) -> bool {
    let Some(uuid) = MOBS.get().and_then(|mobs| mobs.uuid(ivy)) else {
        return false;
    };
    !downed_state(ivy).active()
        && ivy.vehicle().is_none()
        && ivy.flags()
            & (moddedmc_api::abi::ENTITY_IN_WATER | moddedmc_api::abi::ENTITY_ON_CLIMBABLE)
            == 0
        && combat_clip(ivy.id(), false).is_none()
        && ivy
            .view()
            .is_some_and(|view| !crate::eggs::water_at(world, flight::cell(view.position)))
        && !SESSIONS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|session| session.ivy == uuid && session.expires > moddedmc_api::tick_count())
        && !TRADE_RESUMES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|trade| trade.ivy == uuid)
}

#[derive(Clone, Copy)]
struct Hit {
    tick: u64,
    damage: f32,
    range: f64,
    knockback: f64,
    lift: f64,
    sword: bool,
    reset: bool,
    nudge: f64,
}

impl Hit {
    const fn with_nudge(mut self, strength: f64) -> Self {
        self.nudge = strength;
        self
    }
}

#[derive(Clone, Copy)]
struct Move {
    clip: &'static str,
    duration: u64,
    hits: &'static [Hit],
    cooldown: u64,
}

const fn hit(
    tick: u64,
    damage: f32,
    range: f64,
    knockback: f64,
    lift: f64,
    sword: bool,
    reset: bool,
) -> Hit {
    Hit {
        tick,
        damage,
        range,
        knockback,
        lift,
        sword,
        reset,
        nudge: 0.0,
    }
}

// IvyCombatBrain.AttackType: the released melee animation/impact schedule.
const BOXING: [Move; 5] = [
    Move {
        clip: "orthodox_left_jab",
        duration: 10,
        hits: &[hit(4, 2.5, 2.35, 0.015, 0.0, false, false)],
        cooldown: 5,
    },
    Move {
        clip: "orthodox_right_hook",
        duration: 13,
        hits: &[hit(5, 6.0, 2.45, 0.28, 0.08, false, false)],
        cooldown: 15,
    },
    Move {
        clip: "orthodox_left_jab_right_cross",
        duration: 20,
        hits: &[
            hit(5, 2.0, 2.55, 0.02, 0.0, false, true),
            hit(13, 4.0, 2.95, 0.16, 0.04, false, true).with_nudge(1.0),
        ],
        cooldown: 5,
    },
    Move {
        clip: "orthodox_jab_jab_hook",
        duration: 25,
        hits: &[
            hit(5, 1.8, 2.45, 0.0, 0.0, false, true),
            hit(11, 1.8, 2.45, 0.0, 0.0, false, true),
            hit(19, 5.5, 3.05, 0.24, 0.06, false, true).with_nudge(0.55),
        ],
        cooldown: 5,
    },
    Move {
        clip: "orthodox_right_hook_uppercut",
        duration: 25,
        hits: &[
            hit(8, 4.0, 2.55, 0.015, 0.0, false, true),
            hit(16, 6.0, 3.05, 0.12, 0.50, false, true).with_nudge(0.55),
        ],
        cooldown: 15,
    },
];

const SWORD: [Move; 6] = [
    Move {
        clip: "sword_quick_stab",
        duration: 8,
        hits: &[hit(4, 2.5, 2.35, 0.015, 0.0, true, false)],
        cooldown: 20,
    },
    Move {
        clip: "sword_swing",
        duration: 12,
        hits: &[hit(6, 6.0, 2.45, 0.28, 0.08, true, false)],
        cooldown: 20,
    },
    Move {
        clip: "orthodox_sword_left_jab_right_swing",
        duration: 20,
        hits: &[
            hit(5, 2.0, 2.55, 0.02, 0.0, false, true),
            hit(13, 4.0, 3.50, 0.16, 0.04, true, true).with_nudge(1.25),
        ],
        cooldown: 20,
    },
    Move {
        clip: "orthodox_sword_jab_jab_swing",
        duration: 25,
        hits: &[
            hit(5, 1.8, 2.45, 0.0, 0.0, false, true),
            hit(11, 1.8, 2.45, 0.0, 0.0, false, true),
            hit(19, 5.5, 3.60, 0.24, 0.06, true, true).with_nudge(0.80),
        ],
        cooldown: 20,
    },
    Move {
        clip: "sword_swing_slash",
        duration: 19,
        hits: &[
            hit(6, 4.0, 2.55, 0.015, 0.0, true, true),
            hit(16, 6.0, 3.60, 0.12, 0.50, true, true).with_nudge(0.80),
        ],
        cooldown: 20,
    },
    Move {
        clip: "sword_slash_stab_stab",
        duration: 27,
        hits: &[
            hit(6, 4.5, 3.1, 0.10, 0.0, true, true).with_nudge(0.25),
            hit(14, 3.5, 2.85, 0.02, 0.0, true, true).with_nudge(0.2),
            hit(22, 3.5, 2.85, 0.12, 0.0, true, true).with_nudge(0.3),
        ],
        cooldown: 30,
    },
];

// IvyCombatBrain.DASH_FORWARD_RIGHT_CROSS and its sword variant.
const DASH: [Move; 2] = [
    Move {
        clip: "orthodox_dash_forward_right_cross",
        duration: 20,
        hits: &[hit(8, 5.0, 3.2, 0.28, 0.04, false, true).with_nudge(0.2)],
        cooldown: 30,
    },
    Move {
        clip: "sword_dash_forward_spin_slash",
        duration: 19,
        hits: &[hit(13, 5.0, 3.2, 0.28, 0.04, true, true).with_nudge(0.2)],
        cooldown: 30,
    },
];

#[derive(Default)]
struct DashRead {
    previous: Option<[f64; 3]>,
    moving: u32,
    projectile_retreat: bool,
    skirmishing: bool,
}

impl DashRead {
    /// IvyCombatBrain.updateTargetStillness and readDashCross.
    fn retreating(&mut self, from: [f64; 3], at: [f64; 3]) -> bool {
        let Some(previous) = self.previous else {
            self.previous = Some(at);
            return false;
        };
        let delta = flight::offset(at, previous);
        let speed = delta[0].hypot(delta[2]);
        self.previous = Some(at);
        if speed <= 0.05 {
            self.moving = 0;
            self.projectile_retreat = false;
            self.skirmishing = false;
            return false;
        }
        self.moving = self.moving.saturating_add(1);
        let away = flight::offset(at, from);
        let old = flight::offset(previous, from);
        let distance_sq = flight::length_squared(away);
        let dot = (away[0] * delta[0] + away[2] * delta[2]) / (distance_sq.sqrt() * speed);
        let previous_distance_sq = flight::length_squared(old);
        self.projectile_retreat = dot >= 0.45 && distance_sq > previous_distance_sq + 0.015;
        self.skirmishing = self.projectile_retreat
            || (self.moving >= 10
                && distance_sq.sqrt() >= 3.8
                && distance_sq.sqrt() >= previous_distance_sq.sqrt() - 0.2);
        self.moving >= 10
            && distance_sq > 2.45_f64.powi(2)
            && distance_sq <= 4.65_f64.powi(2)
            && dot >= 0.45
            && distance_sq > old[0].powi(2) + old[2].powi(2) + 0.015
    }
}

fn forward_impulse(
    from: [f64; 3],
    at: [f64; 3],
    motion: [f64; 3],
    strength: f64,
    lift: f64,
) -> [f64; 3] {
    let toward = flight::offset(at, from);
    let length = flight::length_squared(toward).sqrt();
    if length < 0.0001 {
        return motion;
    }
    [
        toward[0] / length * strength,
        motion[1] + lift,
        toward[2] / length * strength,
    ]
}

#[derive(Default)]
struct Fight {
    chatter: Option<Chatter>,
    chatter_cooldown: Option<u64>,
    chatter_target: Option<i32>,
    chatter_trade_stop: u32,
    armor_synced: bool,
    self_hurt: Option<(i32, i64)>,
    owner_hurt: Option<(i32, i64)>,
    owner_attack: Option<(i32, i64)>,
    recovery_start: Option<u64>,
    recovery_kind: Option<RecoveryKind>,
    recovery_ready: u64,
    clutch: WaterClutch,
    clutch_clip_until: u64,
    retreat: Option<Retreat>,
    retreat_ready: u64,
    projectile_ready: u64,
    projectile_punish_until: u64,
    owner_synced: bool,
    target: Option<i32>,
    impact_target: Option<i32>,
    start: u64,
    ready: u64,
    hook_ready: u64,
    combo_ready: u64,
    dash_ready: u64,
    dodge_ready: u64,
    dodging: bool,
    committed_pillager: Option<i32>,
    commit_ready: u64,
    dash_read: DashRead,
    move_: Option<Move>,
    sword_damage: Option<f32>,
    stance: bool,
    entering_until: u64,
}

impl Fight {
    /// IvyCombatBrain.clear cancels pending impacts and combat recovery.
    /// The independent retreat recovery cooldown is not an attack timer.
    fn clear_boxing(&mut self) {
        self.move_ = None;
        self.impact_target = None;
        self.retreat = None;
        self.stance = false;
        self.target = None;
        self.start = 0;
        self.entering_until = 0;
        self.ready = 0;
        self.hook_ready = 0;
        self.combo_ready = 0;
        self.dash_ready = 0;
        self.dodge_ready = 0;
        self.projectile_ready = 0;
        self.projectile_punish_until = 0;
        self.commit_ready = 0;
        self.committed_pillager = None;
        self.dodging = false;
        self.dash_read = DashRead::default();
        self.sword_damage = None;
    }

    fn interrupt_for_downing(&mut self) {
        self.clear_boxing();
        // IvyTheDragonMerchant.cancelPassiveUse cancels the action, not its
        // cooldown or the separate task that cleans up already placed water.
        self.recovery_start = None;
        self.recovery_kind = None;
        self.clutch_clip_until = 0;
    }

    fn recovering(&self) -> bool {
        self.retreat
            .as_ref()
            .is_some_and(|retreat| retreat.start.is_some())
    }

    fn apply_committed_impact(&mut self, hit: impl FnOnce(i32) -> bool) {
        if let Some(target) = self.impact_target
            && !hit(target)
        {
            self.impact_target = None;
        }
    }
}

static FIGHTS: LazyLock<Mutex<HashMap<i32, Fight>>> = LazyLock::new(Mutex::default);

const THROW: [Move; 2] = [
    Move {
        clip: "orthodox_throw_projectiles",
        duration: 26,
        hits: &[],
        cooldown: 100,
    },
    Move {
        clip: "sword_throw_projectiles",
        duration: 26,
        hits: &[],
        cooldown: 100,
    },
];

fn visible_target(world: World<'_>, ivy: Entity<'_>, target: Entity<'_>) -> bool {
    let eye = |entity: Entity<'_>| {
        let mut p = entity.view()?.position;
        let body = entity.body()?;
        p[1] = body.min[1] + (body.max[1] - body.min[1]) * 0.85;
        Some(p)
    };
    eye(ivy).zip(eye(target)).is_some_and(|(from, to)| {
        world
            .raycast(from, to, Some(ivy.id()))
            .is_some_and(|(block, _)| block.is_none())
    })
}

fn can_throw(
    world: World<'_>,
    ivy: Entity<'_>,
    state: &Fight,
    id: i32,
    distance: f64,
    now: u64,
) -> bool {
    now >= state.ready
        && now >= state.projectile_ready
        && (5.0..=16.0).contains(&distance)
        && (!taming::is_tamed(ivy) || has_storage_item(world, ivy, crate::venom_arrow::ID))
        && ENTITIES.get().and_then(|entities| {
            entities.with_entity(world, id, |target| {
                let kind = target.type_id().trim_start_matches("minecraft:");
                visible_target(world, ivy, target)
                    && (matches!(kind, "pillager" | "evoker" | "witch" | "vex")
                        || if target.as_player().is_some() {
                            state.dash_read.projectile_retreat
                        } else {
                            now < state.projectile_punish_until || state.dash_read.skirmishing
                        })
            })
        }) == Some(true)
}

/// IvyCombatBrain.throwVenomArrowAtTarget: two arrows, predict four ticks of
/// horizontal movement, use the arrow's released velocity multiplier.
fn throw_venom(world: World<'_>, ivy: Entity<'_>, id: i32) {
    let (Some(entities), Some(view), Some(body)) = (ENTITIES.get(), ivy.view(), ivy.body()) else {
        return;
    };
    let Some((origin, velocity)) = entities
        .with_entity(world, id, |target| {
            if !enemy(world, ivy, target) || !visible_target(world, ivy, target) {
                return None;
            }
            let (target_view, target_body) = (target.view()?, target.body()?);
            let yaw = f64::from(view.yaw).to_radians();
            let pitch = f64::from(view.pitch).to_radians();
            let look = [
                -yaw.sin() * pitch.cos(),
                -pitch.sin(),
                yaw.cos() * pitch.cos(),
            ];
            let origin = flight::add(
                flight::add(
                    view.position,
                    [0.0, (body.max[1] - body.min[1]) * 0.62, 0.0],
                ),
                look.map(|x| x * 0.55),
            );
            let aim = flight::add(
                target_view.position,
                [
                    target_view.motion[0] * 4.0,
                    (target_body.max[1] - target_body.min[1]) * 0.55,
                    target_view.motion[2] * 4.0,
                ],
            );
            let delta = flight::offset(aim, origin);
            let length = flight::length_squared(delta).sqrt();
            let direction = if length < 0.01 {
                look
            } else {
                delta.map(|x| x / length)
            };
            // Vanilla's triangular uncertainty at inaccuracy 2.0.
            let velocity = direction.map(|x| {
                let jitter =
                    (crate::ai::random(10001) as f64 - crate::ai::random(10001) as f64) / 10000.0;
                (x + jitter * 0.0172275 * 2.0) * 1.55 * 1.35
            });
            Some((origin, velocity))
        })
        .flatten()
    else {
        return;
    };
    let Some(projectile) = entities.spawn_projectile(
        world,
        crate::venom_arrow::ID,
        ivy.id(),
        None,
        origin,
        velocity,
    ) else {
        return;
    };
    if taming::is_tamed(ivy) && consume_inventory(world, ivy, |slots| consume_matching(slots, |stack, _|
        matches!(stack.get("id"), Some(Value::String(id)) if id == crate::venom_arrow::ID)
    )).is_none() {
        entities.with_entity(world, projectile, |arrow| arrow.discard());
    }
}

struct Chatter {
    key: String,
    name: String,
    remaining: u32,
}

impl Chatter {
    /// Java skips tickIdleChatter entirely while downed or arising.
    fn tick(&mut self, paused: bool) -> bool {
        if !paused {
            self.remaining = self.remaining.saturating_sub(1);
        }
        self.remaining != 0
    }
}

fn chatter_name(world: World<'_>, ivy: Entity<'_>, viewer: Option<Entity<'_>>) -> String {
    fn name(world: World<'_>, viewer: Entity<'_>) -> String {
        let name = memory(world, viewer).name;
        if java_name_blank(&name) {
            viewer
                .as_player()
                .map_or_else(String::new, |player| player.name().to_owned())
        } else {
            name
        }
    }
    if let Some(viewer) = viewer.filter(|viewer| viewer.as_player().is_some()) {
        return name(world, viewer);
    }
    taming::owner(ivy)
        .and_then(|owner| MOBS.get()?.by_uuid(world, &owner))
        .and_then(|id| {
            ENTITIES.get()?.with_entity(world, id, |owner| {
                owner
                    .as_player()
                    .map_or_else(String::new, |_| name(world, owner))
            })
        })
        .unwrap_or_default()
}

fn chatter_speak(
    world: World<'_>,
    ivy: Entity<'_>,
    pool: &str,
    viewer: Option<Entity<'_>>,
    duration: u32,
    cooldown: u64,
) {
    let key = crate::ivy_chatter::choose(pool).unwrap_or_default();
    let name = chatter_name(world, ivy, viewer);
    if let Some(effects) = EFFECTS.get() {
        effects.entity_chatter(
            world,
            ivy.id(),
            &key,
            &name,
            "saintsdragons:ivy_voice_blip",
            duration,
        );
    }
    let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = states.entry(ivy.id()).or_default();
    state.chatter = Some(Chatter {
        key,
        name,
        remaining: duration,
    });
    let previous = state
        .chatter_cooldown
        .get_or_insert_with(|| 600 + crate::ai::random(801));
    *previous = if pool == "idle" {
        cooldown
    } else {
        (*previous).max(cooldown)
    };
}

fn clear_chatter(world: World<'_>, ivy: Entity<'_>) {
    if let Some(state) = FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&ivy.id())
    {
        state.chatter = None;
    }
    if let Some(effects) = EFFECTS.get() {
        effects.entity_chatter(world, ivy.id(), "", "", "", 0);
    }
}

// The expiry tick belongs to the current line, not to the next idle cooldown.
fn idle_chatter_ready(cooldown: &mut u64, eligible: bool) -> bool {
    if !eligible {
        *cooldown = (*cooldown).max(80);
        false
    } else if *cooldown > 0 {
        *cooldown -= 1;
        false
    } else {
        true
    }
}

pub(crate) fn can_land_wander(world: World<'_>, ivy: Entity<'_>) -> bool {
    ivy.flags() & ENTITY_ALIVE != 0
        && ivy.vehicle().is_none()
        && !underwater(world, ivy)
        && !chatter_busy(ivy, moddedmc_api::tick_count())
        && !FIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&ivy.id())
            .is_some_and(|state| state.stance)
}

pub(crate) fn underwater(world: World<'_>, ivy: Entity<'_>) -> bool {
    let Some((body, eyes, _)) = ivy.water_contact() else {
        return false;
    };
    eyes || (body
        && !ivy.view().is_some_and(|view| {
            let feet = flight::cell(view.position);
            view.on_ground
                && crate::eggs::water_at(world, feet)
                && !crate::eggs::water_at(
                    world,
                    moddedmc_api::Pos {
                        y: feet.y + 1,
                        ..feet
                    },
                )
                && !crate::eggs::water_at(
                    world,
                    moddedmc_api::Pos {
                        y: feet.y - 1,
                        ..feet
                    },
                )
        }))
}

fn swim_speed(follow: bool, distance_squared: f64) -> f64 {
    if follow {
        if distance_squared > 20.25 { 0.26 } else { 0.18 }
    } else if distance_squared > 225.0 {
        0.42
    } else {
        0.30
    }
}

fn swim_surface_y(feet_y: f64, water_depth_up: u32) -> f64 {
    feet_y + (f64::from(water_depth_up) + 0.35).max(1.0)
}

/// IvySwimGoal: surface for air, pursue a combat target or swim behind the owner.
pub(crate) fn swim_goal(phase: u32, key: u64, world: World<'_>, ivy: Entity<'_>) -> bool {
    let (Some(ai), Some(view)) = (MOB_AI.get(), ivy.view()) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(ivy);
        crate::swim_route::forget(ivy.id());
        ivy.change(&EntityChange {
            mask: SET_MOTION,
            motion: view.motion.map(|component| component * 0.8),
            ..Default::default()
        });
        return false;
    }
    if ivy.flags() & ENTITY_ALIVE == 0
        || !underwater(world, ivy)
        || downed_state(ivy).active()
        || ivy.vehicle().is_some()
        || MOBS
            .get()
            .is_some_and(|mobs| !mobs.passengers(ivy).is_empty())
        || chatter_busy(ivy, moddedmc_api::tick_count())
    {
        return false;
    }
    // Ivy inherits the vanilla 300-tick maximum air supply.
    let low_air = ivy.air_supply().is_some_and(|air| air < 220);
    let surface = || {
        let mut pos = flight::cell(view.position);
        let start_y = pos.y;
        while crate::eggs::water_at(world, pos) {
            pos.y += 1;
        }
        [
            view.position[0],
            swim_surface_y(view.position[1], start_y.abs_diff(pos.y)),
            view.position[2],
        ]
    };
    let tick = phase == goal_phase::TICK;
    let (target, speed, turn, arrival) = if key == SWIM_BREATHE {
        if !low_air {
            return false;
        }
        (
            if tick { surface() } else { view.position },
            0.22,
            12.0,
            Some(0.75),
        )
    } else {
        let follow = key == SWIM_FOLLOW;
        let id = if follow {
            if taming::order_name(ivy) != "follow" || ai.target(ivy).is_some() {
                return false;
            }
            taming::owner(ivy).and_then(|owner| MOBS.get()?.by_uuid(world, &owner))
        } else {
            ai.target(ivy)
        };
        let Some((other, eye, wet)) = id.and_then(|id| {
            ENTITIES
                .get()?
                .with_entity(world, id, |entity| {
                    if entity.flags() & ENTITY_ALIVE == 0 {
                        return None;
                    }
                    Some((
                        entity.view()?,
                        entity.eye_height().unwrap_or(1.0),
                        entity.water_contact().is_some_and(|(water, _, _)| water),
                    ))
                })
                .flatten()
        }) else {
            return false;
        };
        let distance = flight::length_squared(flight::offset(other.position, view.position));
        if follow
            && !low_air
            && (if phase == goal_phase::CAN_START {
                distance < 6.25
            } else {
                distance <= 2.25
            })
        {
            return false;
        }
        let mut target = other.position;
        if follow {
            let yaw = f64::from(other.yaw).to_radians();
            target[0] += yaw.sin() * 1.5;
            target[2] -= yaw.cos() * 1.5;
            target[1] += if wet { eye * 0.35 } else { 0.2 };
            if tick && low_air {
                target[1] = target[1].max(surface()[1]);
            }
        } else {
            target[1] += eye * 0.5;
        }
        if tick {
            ai.look_at(
                ivy,
                [
                    other.position[0],
                    other.position[1] + eye,
                    other.position[2],
                ],
            );
        }
        (
            target,
            swim_speed(follow, distance),
            8.0,
            follow.then_some(1.75),
        )
    };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => true,
        goal_phase::START => {
            ai.stop(ivy);
            false
        }
        goal_phase::TICK => {
            if let Some(arrival) = arrival {
                crate::swim_route::ivy_swim_live(world, ivy, view, target, speed, turn, arrival);
            } else {
                crate::swim_route::ivy_swim(world, ivy, view, target, speed, turn, 0.2);
            }
            false
        }
        _ => false,
    }
}

fn chatter_busy(ivy: Entity<'_>, now: u64) -> bool {
    MOBS.get()
        .and_then(|mobs| mobs.uuid(ivy))
        .is_some_and(|uuid| {
            SESSIONS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .values()
                .any(|session| session.ivy == uuid && session.expires > now)
                || TRADE_RESUMES
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .values()
                    .any(|session| session.ivy == uuid)
        })
}

fn companion_movement_allowed(ivy: Entity<'_>, order: &str) -> bool {
    ivy.flags() & ENTITY_ALIVE != 0
        && taming::is_tamed(ivy)
        && taming::order_name(ivy) == order
        && ivy.vehicle().is_none()
        && !downed_state(ivy).active()
        && !chatter_busy(ivy, moddedmc_api::tick_count())
        && MOB_AI.get().is_some_and(|ai| ai.target(ivy).is_none())
        && FIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&ivy.id())
            .is_none_or(|fight| !fight.stance && fight.recovery_start.is_none())
}

fn owner_id(world: World<'_>, ivy: Entity<'_>) -> Option<i32> {
    MOBS.get()?.by_uuid(world, &taming::owner(ivy)?)
}

fn owner_vehicle_kind(vehicle: Entity<'_>) -> bool {
    let kind = vehicle.type_id();
    MOBS.get()
        .is_some_and(|mobs| mobs.kind(vehicle) == Some(crate::CINDERVANE))
        || kind.strip_prefix("minecraft:").is_some_and(|name| {
            name == "boat"
                || name == "chest_boat"
                || name.ends_with("_boat")
                || name.ends_with("_raft")
        })
}

fn owner_vehicle(world: World<'_>, ivy: Entity<'_>) -> Option<i32> {
    let (mobs, entities) = (MOBS.get()?, ENTITIES.get()?);
    let owner = owner_id(world, ivy)?;
    let (vehicle, uuid) = entities
        .with_entity(world, owner, |player| {
            if player.as_player().is_none() || player.flags() & ENTITY_ALIVE == 0 {
                return None;
            }
            Some((player.vehicle()?, mobs.uuid(player)?))
        })
        .flatten()?;
    entities
        .with_entity(world, vehicle, |entity| {
            let cindervane = mobs.kind(entity) == Some(crate::CINDERVANE);
            (owner_vehicle_kind(entity)
                && (!cindervane || taming::owner(entity) == Some(uuid))
                && entity.flags() & ENTITY_ALIVE != 0)
                .then_some(vehicle)
        })
        .flatten()
}

fn owner_vehicle_dismount(world: World<'_>, ivy: Entity<'_>) {
    let (Some(vehicle), Some(entities), Some(owner)) =
        (ivy.vehicle(), ENTITIES.get(), owner_id(world, ivy))
    else {
        return;
    };
    if entities.with_entity(world, vehicle, owner_vehicle_kind) != Some(true) {
        return;
    }
    if entities.with_entity(world, owner, |player| {
        player.as_player().is_some() && player.vehicle() != Some(vehicle)
    }) == Some(true)
    {
        ivy.stop_riding();
    }
}

fn follow_tuning(distance: f64) -> (f64, f64) {
    if distance > 18.0 {
        (1.3, 0.28)
    } else {
        (1.0, 0.18)
    }
}

/// IvyCompanionController's ground follow, stay and shared vehicle goals.
pub(crate) fn companion_goal(phase: u32, key: u64, world: World<'_>, ivy: Entity<'_>) -> bool {
    if key == LADDER {
        return ladder::goal(phase, world, ivy);
    }
    let (Some(ai), Some(entities), Some(mobs), Some(view)) =
        (MOB_AI.get(), ENTITIES.get(), MOBS.get(), ivy.view())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(ivy);
        if key == BOARD_OWNER {
            crate::swim_route::forget(ivy.id());
        }
        return false;
    }
    if !companion_movement_allowed(ivy, if key == STAY { "stay" } else { "follow" }) {
        return false;
    }
    if key == STAY {
        if matches!(phase, goal_phase::START | goal_phase::TICK) {
            ai.stop(ivy);
            ivy.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0, view.motion[1], 0.0],
                ..Default::default()
            });
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if key == BOARD_OWNER {
        let Some(vehicle) = owner_vehicle(world, ivy) else {
            return false;
        };
        let Some(target) = entities
            .with_entity(world, vehicle, |entity| {
                if mobs.passengers(entity).len() >= 2 {
                    return None;
                }
                entity.view()
            })
            .flatten()
        else {
            return false;
        };
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return true;
        }
        if phase == goal_phase::START {
            ai.stop(ivy);
            return false;
        }
        if phase == goal_phase::TICK {
            ai.look_at(ivy, target.position);
            if flight::length_squared(flight::offset(target.position, view.position)) <= 5.0 {
                ai.stop(ivy);
                crate::swim_route::forget(ivy.id());
                entities.with_entity(world, vehicle, |entity| {
                    if mobs.kind(entity) == Some(crate::CINDERVANE) {
                        taming::configure_seats(entity, crate::CINDERVANE, false);
                        mobs.mount_stable_seat(entity, ivy, 1);
                    } else {
                        ivy.start_riding(vehicle, true);
                    }
                });
            } else if underwater(world, ivy) {
                crate::swim_route::ivy_swim(world, ivy, view, target.position, 0.28, 10.0, 1.5);
            } else {
                ai.walk_to(ivy, target.position, 1.3);
            }
        }
        return false;
    }
    if underwater(world, ivy) {
        return false;
    }
    let Some(owner) = owner_id(world, ivy).and_then(|id| {
        entities
            .with_entity(world, id, |entity| {
                if entity.flags() & ENTITY_ALIVE == 0 {
                    return None;
                }
                entity.view()
            })
            .flatten()
    }) else {
        return false;
    };
    let delta = flight::offset(owner.position, view.position);
    let distance = flight::length_squared(delta);
    match phase {
        goal_phase::CAN_START => distance >= 10.0,
        goal_phase::CONTINUE => distance > 5.0,
        goal_phase::TICK => {
            ai.look_at(ivy, owner.position);
            let (speed, direct_speed) = follow_tuning(distance);
            let pathing = ai.walk_to(ivy, owner.position, speed);
            let failed_path = distance > 9.0
                && (!pathing || ivy.navigation_state().is_some_and(|state| state.done));
            let horizontal = delta[0].hypot(delta[2]);
            if (delta[1] < -1.5 || owner.motion[1] < -0.35 || failed_path) && horizontal >= 0.01 {
                ai.stop(ivy);
                let [x, z] = [delta[0] / horizontal, delta[2] / horizontal];
                ivy.change(&EntityChange {
                    mask: SET_MOTION | moddedmc_api::entities::SET_YAW,
                    motion: [
                        view.motion[0] * 0.35 + x * direct_speed,
                        view.motion[1],
                        view.motion[2] * 0.35 + z * direct_speed,
                    ],
                    yaw: (z.atan2(x).to_degrees() - 90.0) as f32,
                    ..Default::default()
                });
            }
            false
        }
        _ => false,
    }
}

fn chatter_tick(world: World<'_>, ivy: Entity<'_>) {
    let now = moddedmc_api::tick_count();
    let raw_target = MOB_AI.get().and_then(|ai| ai.target(ivy));
    let target = raw_target.filter(|&id| {
        ENTITIES
            .get()
            .and_then(|entities| {
                entities.with_entity(world, id, |entity| {
                    entity.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0
                })
            })
            .unwrap_or(false)
    });
    let downed = downed_state(ivy);
    let alive = ivy.flags() & ENTITY_ALIVE != 0;
    let owner_near = taming::owner(ivy)
        .and_then(|owner| MOBS.get()?.by_uuid(world, &owner))
        .and_then(|id| {
            ENTITIES.get()?.with_entity(world, id, |owner| {
                taming::is_owner(ivy, owner)
                    && owner.view().zip(ivy.view()).is_some_and(|(a, b)| {
                        flight::length_squared(flight::offset(a.position, b.position)) <= 100.0
                    })
            })
        })
        .unwrap_or(false);
    let busy = chatter_busy(ivy, now);
    let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = states.entry(ivy.id()).or_default();
    if !downed.active() {
        state.chatter_trade_stop = state.chatter_trade_stop.saturating_sub(1);
    }
    let busy = busy || state.chatter_trade_stop > 0;
    let changed = state.chatter_target != target;
    if !downed.active() {
        state.chatter_target = target;
    }
    // Combat chatter is chosen before the idle timer runs, and consumes that
    // tick even when it replaces a still-visible line.
    if alive && !busy && !downed.active() && target.is_some() && changed {
        drop(states);
        chatter_speak(world, ivy, "combat", None, 89, 0);
        return;
    }
    if let Some(chatter) = &mut state.chatter {
        if !alive || !chatter.tick(downed.active()) {
            state.chatter = None;
            if let Some(effects) = EFFECTS.get() {
                effects.entity_chatter(world, ivy.id(), "", "", "", 0);
            }
        } else if now.is_multiple_of(10)
            && let Some(effects) = EFFECTS.get()
        {
            effects.entity_chatter(
                world,
                ivy.id(),
                &chatter.key,
                &chatter.name,
                "saintsdragons:ivy_voice_blip",
                chatter.remaining,
            );
        }
        return;
    }
    let mut idle = false;
    if !downed.active() {
        let cooldown = state
            .chatter_cooldown
            .get_or_insert_with(|| 600 + crate::ai::random(801));
        if idle_chatter_ready(
            cooldown,
            owner_near
                && !busy
                && raw_target.is_none()
                && !state.stance
                && state.recovery_start.is_none()
                && alive,
        ) {
            idle = true;
        }
    }
    drop(states);
    if idle {
        chatter_speak(world, ivy, "idle", None, 90, 600 + crate::ai::random(801));
    }
}

fn block_name(world: World<'_>, pos: moddedmc_api::Pos) -> Option<String> {
    let mut states = [moddedmc_api::content::UNLOADED_STATE];
    if !world.read(&[pos], &mut states) {
        return None;
    }
    crate::CONTENT.get()?.describe_state(states[0])
}

/// IvyTheDragonMerchant.findWaterClutchPlacement: stop at the first solid shape
/// and only place a source in empty air directly above it.
fn clutch_placement(world: World<'_>, feet: moddedmc_api::Pos) -> Option<moddedmc_api::Pos> {
    for distance in 1..=5 {
        let support = moddedmc_api::Pos {
            y: feet.y - distance,
            ..feet
        };
        if world.collision_shape(support)?.is_empty() {
            continue;
        }
        let placement = moddedmc_api::Pos {
            y: support.y + 1,
            ..support
        };
        return (matches!(
            block_name(world, placement)?.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) && world.fluid_id(placement).as_deref() == Some("minecraft:empty"))
        .then_some(placement);
    }
    None
}

#[derive(Default)]
struct WaterClutch {
    cooldown: u8,
    water: Option<(moddedmc_api::Pos, u8)>,
}

impl WaterClutch {
    fn placed(&mut self, position: moddedmc_api::Pos) {
        self.cooldown = 80;
        self.water = Some((position, 22));
    }

    fn tick(&mut self, downed: bool) -> (bool, Option<moddedmc_api::Pos>) {
        if downed {
            return (false, None);
        }
        self.cooldown = self.cooldown.saturating_sub(1);
        let clear = self.water.as_mut().and_then(|(position, remaining)| {
            *remaining -= 1;
            (*remaining == 0).then_some(*position)
        });
        if clear.is_some() {
            self.water = None;
        }
        (self.cooldown == 0, clear)
    }
}

/// The ambient goal executes in server_ai_step before the living entity travels.
fn water_clutch(world: World<'_>, ivy: Entity<'_>, downed: bool) {
    let now = moddedmc_api::tick_count();
    let (ready, clear) = {
        let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
        states.entry(ivy.id()).or_default().clutch.tick(downed)
    };
    let Some(content) = crate::CONTENT.get() else {
        return;
    };
    if let Some(pos) = clear
        && block_name(world, pos)
            .is_some_and(|name| name.split('[').next() == Some("minecraft:water"))
        && let Some(air) = content.state("minecraft:air")
    {
        world.write(&[moddedmc_api::content::BlockUpdate {
            position: pos,
            state: air,
            flags: 11,
        }]);
    }
    let Some(view) = ivy.view() else { return };
    if !ready
        || view.on_ground
        || view.motion[1] > -0.55
        || ivy
            .water_contact()
            .is_some_and(|(water, eyes, lava)| water || eyes || lava)
        || ivy.flags() & ENTITY_ALIVE == 0
        || !taming::is_tamed(ivy)
        || !EFFECTS
            .get()
            .and_then(|e| e.fall_distance(ivy))
            .is_some_and(|d| d >= 5.0)
        || !has_storage_item(world, ivy, "minecraft:water_bucket")
    {
        return;
    }
    let mut feet = view.position;
    if let Some(body) = ivy.body() {
        feet[1] = body.min[1];
    }
    let feet = flight::cell(feet);
    if ivy.water_contact().is_none() && world.fluid_id(feet).as_deref() != Some("minecraft:empty") {
        return;
    }
    let (Some(pos), Some(water)) = (
        clutch_placement(world, feet),
        content.state("minecraft:water[level=0]"),
    ) else {
        return;
    };
    if world.write(&[moddedmc_api::content::BlockUpdate {
        position: pos,
        state: water,
        flags: 11,
    }]) != 1
    {
        return;
    }
    ivy.reset_fall_distance();
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            "minecraft:item.bucket.empty",
            SOUND_NEUTRAL,
            0.85,
            0.95 + crate::ai::random(100) as f32 / 1000.0,
        );
    }
    let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = states.entry(ivy.id()).or_default();
    state.clutch.placed(pos);
    state.clutch_clip_until = now + 14;
    state.recovery_start = None;
    state.recovery_kind = None;
}

/// IvyCombatBrain.tickRetreatRecovery: wait for safe space and landing before
/// committing to the 47-tick recovery animation.
struct Retreat {
    kind: RecoveryKind,
    ticks: u64,
    backstep_started: Option<u64>,
    backstep_cooldown: u8,
    waiting_for_landing: bool,
    start: Option<u64>,
}

impl Retreat {
    fn dodging(&self, now: u64) -> bool {
        self.backstep_started
            .is_some_and(|start| now.saturating_sub(start) < 9)
    }

    fn advance_backstep(&mut self, now: u64) -> bool {
        self.ticks += 1;
        if self.backstep_cooldown > 0 {
            self.backstep_cooldown -= 1;
            return false;
        }
        self.backstep_started = Some(now);
        self.backstep_cooldown = 10;
        true
    }
}

fn retreat_has_space(distance: f64, ticks: u64) -> bool {
    distance >= 5.25 || (ticks >= 28 && distance >= 4.0)
}

fn advance_combat_recovery(
    state: &mut Fight,
    now: u64,
    consume: impl FnOnce(RecoveryKind),
) -> bool {
    let Some(retreat) = state.retreat.as_ref() else {
        return false;
    };
    let Some(start) = retreat.start else {
        return false;
    };
    let age = now.saturating_sub(start);
    if age == 42 {
        consume(retreat.kind);
    }
    if age >= 47 {
        state.retreat = None;
    }
    true
}

fn retreat_recovery_tick(
    world: World<'_>,
    ivy: Entity<'_>,
    state: &mut Fight,
    now: u64,
    at: [f64; 3],
    view: moddedmc_api::entities::EntityView,
    distance: f64,
) -> bool {
    let Some(ai) = MOB_AI.get() else {
        return false;
    };
    if advance_combat_recovery(state, now, |kind| consume_recovery(world, ivy, kind)) {
        ai.stop(ivy);
        return true;
    }
    let urgent_food = state.retreat.is_none() && can_recover_with_food(world, ivy, true);
    if state.retreat.is_none()
        && (urgent_food
            || (now >= state.retreat_ready && now >= state.entering_until && state.move_.is_none()))
        && let Some(kind) = recovery_kind(world, ivy, || urgent_food)
    {
        // Urgent food overrides an ongoing attack and the retreat cooldown.
        state.move_ = None;
        state.impact_target = None;
        state.retreat = Some(Retreat {
            kind,
            ticks: 0,
            backstep_started: None,
            backstep_cooldown: 0,
            waiting_for_landing: false,
            start: None,
        });
        state.retreat_ready = now + 120;
    }
    let Some(retreat) = state.retreat.as_mut() else {
        return false;
    };
    ai.stop(ivy);
    // Each dodge occupies nine ticks; do not start eating in mid-dodge.
    if retreat.dodging(now) {
        return true;
    }
    if retreat.waiting_for_landing || retreat_has_space(distance, retreat.ticks) {
        retreat.waiting_for_landing = !view.on_ground;
        if view.on_ground {
            retreat.start = Some(now);
            ivy.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0, view.motion[1], 0.0],
                ..EntityChange::default()
            });
        }
        return true;
    }
    if retreat.advance_backstep(now) {
        let mut away = flight::offset(view.position, at);
        if away[0] * away[0] + away[2] * away[2] < 1.0e-4 {
            let (sin, cos) = f64::from(view.yaw).to_radians().sin_cos();
            away = [-sin, 0.0, cos];
        }
        let end = flight::add(view.position, away);
        ivy.change(&EntityChange {
            mask: SET_MOTION,
            motion: forward_impulse(view.position, end, view.motion, 1.55, 0.08),
            ..EntityChange::default()
        });
    }
    true
}

pub fn forget(id: i32) {
    ladder::forget(id);
    FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

pub(crate) fn ladder_clip(id: i32, motion: [f64; 3]) -> Option<&'static str> {
    ladder::clip(id, motion)
}

fn combat_allowed(world: World<'_>, ivy: Entity<'_>) -> bool {
    !downed_state(ivy).active()
        && taming::order_name(ivy) != "stay"
        && ivy.vehicle().is_none()
        && !underwater(world, ivy)
}

pub(crate) fn enemy(world: World<'_>, ivy: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(mobs), Some(view)) = (MOBS.get(), target.view()) else {
        return false;
    };
    view.kind & moddedmc_api::entities::ENTITY_LIVING != 0
        && target.flags() & ENTITY_ALIVE != 0
        && !friendly(world, ivy, target)
        && (target.as_player().is_none()
            || (taming::is_tamed(ivy) && !matches!(mobs.game_mode(target), Some(1 | 3))))
}

fn friendly(world: World<'_>, ivy: Entity<'_>, target: Entity<'_>) -> bool {
    ivy_friendly(
        target.type_id(),
        target.id() == ivy.id(),
        || taming::owner(ivy).is_some_and(|owner| crate::allies::trusts(world, owner, target)),
        || MOBS.get().is_some_and(|mobs| mobs.allied(ivy, target)),
    )
}

// IvyTheDragonMerchant.java:1909-1916: owner trust and native alliances,
// without the Cindervane-specific kin exception used by the dragon AI.
fn ivy_friendly(
    target_type: &str,
    same_entity: bool,
    trusted: impl FnOnce() -> bool,
    allied: impl FnOnce() -> bool,
) -> bool {
    same_entity
        || trusted()
        || matches!(
            target_type.trim_start_matches("minecraft:"),
            "iron_golem" | "villager" | "wandering_trader"
        )
        || allied()
}

fn clear_friendly_reaction(world: World<'_>, ivy: Entity<'_>, attacker: i32) {
    let Some(ai) = MOB_AI.get() else { return };
    if ai.target(ivy) == Some(attacker) {
        ai.set_target(world, ivy, None);
    }
    let invalid = ai.target(ivy).is_none_or(|id| {
        ENTITIES.get().and_then(|entities| {
            entities.with_entity(world, id, |target| enemy(world, ivy, target))
        }) != Some(true)
    });
    // Consume the native hurt timestamp even when a different hostile target
    // remains valid. Friendly damage must never become a deferred retaliation.
    let self_hurt = MOBS
        .get()
        .and_then(|mobs| mobs.last_hurt_by_mob(ivy))
        .filter(|(id, _)| *id == attacker);
    let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    if self_hurt.is_some() {
        states.entry(ivy.id()).or_default().self_hurt = self_hurt;
    }
    if invalid
        && let Some(state) = states.get_mut(&ivy.id())
        && state.stance
    {
        state.clear_boxing();
        state.retreat_ready = 0;
        drop(states);
        ai.stop(ivy);
    }
}

// The pinned reactive Evoker lookup uses Ivy's complete body expanded by 16.
// Keep the existing candidate type/visibility/priority predicates.
fn reactive_evoker_candidates(
    min: [f64; 3],
    max: [f64; 3],
    ivy: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i]) {
        return Vec::new();
    }
    let min = min.map(|v| v - 16.0);
    let max = max.map(|v| v + 16.0);
    if min.iter().chain(&max).any(|v| !v.is_finite()) {
        return Vec::new();
    }
    query(min, max, ivy, moddedmc_api::abi::ENTITY_NON_LIVING)
}

/// IvyCombatBrain.resolveReactiveTarget: prioritize nearby evokers and a committed pillager.
fn reactive_target(world: World<'_>, ivy: Entity<'_>, attacker: Entity<'_>) -> Option<i32> {
    if !enemy(world, ivy, attacker) {
        return None;
    }
    let kind = attacker.type_id();
    if attacker.as_player().is_some() || kind.trim_start_matches("minecraft:") == "evoker" {
        return Some(attacker.id());
    }
    let entities = ENTITIES.get()?;
    let body = ivy.body()?;
    let from = ivy.view()?.position;
    let query =
        |min, max, except, exclude| entities.entities_matching(world, min, max, except, exclude);
    let candidates = reactive_evoker_candidates(body.min, body.max, ivy.id(), query);
    let evoker = candidates
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    if target.type_id().trim_start_matches("minecraft:") != "evoker"
                        || !enemy(world, ivy, target)
                    {
                        return None;
                    }
                    let distance =
                        flight::length_squared(flight::offset(target.view()?.position, from));
                    (distance <= 36.0 || visible_target(world, ivy, target))
                        .then_some((distance, id))
                })
                .flatten()
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, id)) = evoker {
        return Some(id);
    }
    let committed = FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(ivy.id())
        .or_default()
        .committed_pillager;
    if let Some(id) = committed
        && entities.with_entity(world, id, |target| enemy(world, ivy, target)) == Some(true)
    {
        return Some(id);
    }
    FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(ivy.id())
        .or_default()
        .committed_pillager =
        (kind.trim_start_matches("minecraft:") == "pillager").then_some(attacker.id());
    Some(attacker.id())
}

fn begin_reactive_stance(world: World<'_>, ivy: Entity<'_>, target: i32, now: u64) {
    let Some(ai) = MOB_AI.get() else { return };
    ai.set_target(world, ivy, Some(target));
    let sword = equipped_weapon(world, ivy);
    let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = states.entry(ivy.id()).or_default();
    state.target = Some(target);
    if !state.stance {
        state.stance = true;
        state.sword_damage = sword;
        state.move_ = None;
        state.impact_target = None;
        state.retreat = None;
        state.dodging = false;
        state.ready = now + if sword.is_some() { 17 } else { 10 };
        state.entering_until = state.ready;
    }
}

/// IvyTheDragonMerchant.isBlockedHostileDamage, including Zombie subclasses.
fn blocks_hostile(kind: &str) -> bool {
    matches!(
        kind.trim_start_matches("minecraft:"),
        "zombie"
            | "husk"
            | "drowned"
            | "zombie_villager"
            | "pillager"
            | "vindicator"
            | "evoker"
            | "vex"
            | "witch"
    )
}

/// Pre-hit vetoes must occur before mitigation; friendly reactions run after it.
fn reactive_hurt(world: World<'_>, ivy: Entity<'_>, amount: f32) -> bool {
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return false;
    };
    let Some((causing, _)) = ai.damage_source() else {
        return false;
    };
    entities
        .with_entity(world, causing, |attacker| {
            if attacker
                .view()
                .is_none_or(|v| v.kind & moddedmc_api::entities::ENTITY_LIVING == 0)
            {
                return false;
            }
            if attacker.as_player().is_some() || friendly(world, ivy, attacker) {
                return false;
            }
            let now = moddedmc_api::tick_count();
            let blocked = blocks_hostile(attacker.type_id());
            let (recovering, ready) = {
                let states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
                states.get(&ivy.id()).map_or((false, true), |state| {
                    (
                        state.retreat.as_ref().is_some_and(|r| r.start.is_some()),
                        now >= state.dodge_ready
                            && state.move_.is_none()
                            && now >= state.entering_until,
                    )
                })
            };
            if recovering {
                // Java excludes boxing recovery from both blocked-hit immunity
                // and reactive dodges.
                return false;
            }
            if !blocked && (amount <= 0.0 || !ready) {
                return false;
            }
            if downed_state(ivy).active() {
                return blocked;
            }
            let Some(target) = reactive_target(world, ivy, attacker) else {
                return blocked;
            };
            begin_reactive_stance(world, ivy, target, now);
            let Some(at) = target_position(world, ivy, target) else {
                return blocked;
            };
            ai.look_at(ivy, at);
            let (entering, dodging) = {
                let states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
                let state = &states[&ivy.id()];
                (
                    now < state.entering_until,
                    state.dodging && state.move_.is_some(),
                )
            };
            if entering || (blocked && dodging) {
                return blocked;
            }
            start_reactive_dodge(world, ivy, at, now, if blocked { 55 } else { 45 });
            true
        })
        .unwrap_or(false)
}

fn start_reactive_dodge(world: World<'_>, ivy: Entity<'_>, at: [f64; 3], now: u64, chance: u64) {
    let Some(view) = ivy.view() else { return };
    let mut away = flight::offset(view.position, at);
    if away[0].powi(2) + away[2].powi(2) < 1.0e-4 {
        let yaw = f64::from(view.yaw).to_radians();
        away = [-yaw.sin(), 0.0, yaw.cos()];
    }
    let close = flight::length_squared(flight::offset(view.position, at)) <= 3.25 * 3.25;
    let radial = away.map(|v| v / flight::length_squared(away).sqrt());
    let counter = close && crate::ai::random(100) < chance;
    let sword_damage = equipped_weapon(world, ivy);
    let sword = sword_damage.is_some();
    let (action, motion) = if counter {
        let left = crate::ai::random(2) == 0;
        let side = if left { 1.0 } else { -1.0 };
        let step = [
            -radial[2] * side * 0.44 - radial[0] * 0.18,
            -radial[1] * 0.18,
            radial[0] * side * 0.44 - radial[2] * 0.18,
        ];
        let scale = 0.54 / flight::length_squared(step).sqrt();
        let action = match (sword, left) {
            (false, true) => Move {
                clip: "dodge_left_liver_shot",
                duration: 13,
                hits: const { &[hit(9, 5.0, 2.55, 0.09, 0.0, false, true)] },
                cooldown: 0,
            },
            (false, false) => Move {
                clip: "dodge_right_liver_shot",
                duration: 13,
                hits: const { &[hit(9, 5.0, 2.55, 0.09, 0.0, false, true)] },
                cooldown: 0,
            },
            (true, true) => Move {
                clip: "sword_dodge_left_parry",
                duration: 14,
                hits: const { &[hit(11, 5.0, 2.55, 0.09, 0.0, true, true)] },
                cooldown: 0,
            },
            (true, false) => Move {
                clip: "sword_dodge_right_parry",
                duration: 14,
                hits: const { &[hit(8, 5.0, 2.55, 0.09, 0.0, true, true)] },
                cooldown: 0,
            },
        };
        (
            action,
            [step[0] * scale, view.motion[1] + 0.08, step[2] * scale],
        )
    } else {
        let dodge = crate::ai::random(if close { 3 } else { 2 }) as usize;
        let clips = if sword {
            [
                "sword_dodge_left",
                "sword_dodge_right",
                "sword_dodge_backwards",
            ]
        } else {
            ["dodge_left", "dodge_right", "dodge_backwards"]
        };
        let horizontal = away[0].hypot(away[2]);
        let side = if dodge == 0 { 0.42 } else { -0.42 };
        let impulse = if dodge == 2 {
            radial.map(|v| v * 0.48)
        } else {
            [
                -away[2] / horizontal * side,
                0.0,
                away[0] / horizontal * side,
            ]
        };
        (
            Move {
                clip: clips[dodge],
                duration: 9,
                hits: &[],
                cooldown: 0,
            },
            flight::add(view.motion, [impulse[0], 0.08, impulse[2]]),
        )
    };
    ivy.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..EntityChange::default()
    });
    let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = states.entry(ivy.id()).or_default();
    state.sword_damage = sword_damage;
    state.move_ = Some(action);
    state.impact_target = state.target;
    state.dodging = true;
    state.start = now;
    state.dodge_ready = now + if counter { 26 } else { 20 };
}

fn friendly_hit(world: World<'_>, ivy: Entity<'_>, attacker: Entity<'_>) -> bool {
    if attacker.as_player().is_some() {
        !enemy(world, ivy, attacker)
    } else {
        attacker
            .view()
            .is_some_and(|view| view.kind & moddedmc_api::entities::ENTITY_LIVING != 0)
            && friendly(world, ivy, attacker)
    }
}

/// Java clears a friendly reaction even when super.hurt returns false.
pub fn damage_rejected(world: World<'_>, ivy: Entity<'_>, _kind: &str, _amount: f32) {
    if downed_state(ivy).downed {
        return;
    }
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return;
    };
    let Some((causing, _)) = ai.damage_source() else {
        return;
    };
    entities.with_entity(world, causing, |attacker| {
        if friendly_hit(world, ivy, attacker) {
            clear_friendly_reaction(world, ivy, causing);
        }
    });
}

/// IvyTheDragonMerchant.hurt: owner chatter precedes friendly clearing; hostile
/// retaliation runs only once native damage has succeeded.
pub fn damage_accepted(world: World<'_>, ivy: Entity<'_>) {
    let (Some(ai), Some(entities)) = (MOB_AI.get(), ENTITIES.get()) else {
        return;
    };
    let Some((causing, _)) = ai.damage_source() else {
        return;
    };
    entities.with_entity(world, causing, |attacker| {
        let alive = ivy.flags() & ENTITY_ALIVE != 0;
        if attacker.as_player().is_some() && alive && taming::is_owner(ivy, attacker) {
            chatter_speak(world, ivy, "owner_hurt", Some(attacker), 90, 120);
        }
        if friendly_hit(world, ivy, attacker) {
            clear_friendly_reaction(world, ivy, causing);
            return;
        }
        if !alive || downed_state(ivy).active() {
            return;
        }
        if let Some(target) = reactive_target(world, ivy, attacker) {
            let now = moddedmc_api::tick_count();
            begin_reactive_stance(world, ivy, target, now);
            let self_hurt = MOBS.get().and_then(|mobs| mobs.last_hurt_by_mob(ivy));
            let non_player = entities
                .with_entity(world, target, |target| target.as_player().is_none())
                == Some(true);
            let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
            let state = states.entry(ivy.id()).or_default();
            state.self_hurt = self_hurt;
            if non_player {
                state.projectile_punish_until = now + 35;
            }
        }
    });
}

fn target_position(world: World<'_>, ivy: Entity<'_>, id: i32) -> Option<[f64; 3]> {
    let from = ivy.view()?.position;
    ENTITIES.get()?.with_entity(world, id, |target| {
        let at = target.view()?.position;
        (enemy(world, ivy, target)
            && flight::length_squared(flight::offset(at, from)) <= 32.0 * 32.0)
            .then_some(at)
    })?
}

// IvyTheDragonMerchant.registerGoals: ordered hostile targets, then nearest
// visible member of that type. Zombies include the ordinary zombie subclasses.
fn hostile_priority(kind: &str) -> Option<u8> {
    match kind.trim_start_matches("minecraft:") {
        "evoker" => Some(0),
        "pillager" => Some(1),
        "vex" => Some(2),
        "vindicator" => Some(3),
        "witch" => Some(4),
        "zombie" | "husk" | "drowned" | "zombie_villager" => Some(5),
        _ => None,
    }
}

fn nearest_hostile(world: World<'_>, ivy: Entity<'_>) -> Option<i32> {
    let (entities, from) = (ENTITIES.get()?, ivy.view()?.position);
    entities
        .entities_in(
            world,
            from.map(|v| v - 32.0),
            from.map(|v| v + 32.0),
            ivy.id(),
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |target| {
                    let priority = hostile_priority(target.type_id())?;
                    let distance =
                        flight::length_squared(flight::offset(target.view()?.position, from));
                    (distance <= 32.0 * 32.0
                        && enemy(world, ivy, target)
                        && visible_target(world, ivy, target))
                    .then_some((priority, distance, id))
                })
                .flatten()
        })
        .min_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        })
        .map(|(_, _, id)| id)
}

/// IvyCompanionController.OwnerDefenseGoal: react to a new attacker of Ivy or her owner.
pub fn target_tick(world: World<'_>, ivy: Entity<'_>) {
    owner_vehicle_dismount(world, ivy);
    chatter_tick(world, ivy);
    let (Some(ai), Some(mobs), Some(entities)) = (MOB_AI.get(), MOBS.get(), ENTITIES.get()) else {
        return;
    };
    let own_hurt = mobs.last_hurt_by_mob(ivy);
    let (owner_hurt, owner_attack) = taming::owner(ivy)
        .and_then(|owner| mobs.by_uuid(world, &owner))
        .and_then(|id| {
            entities.with_entity(world, id, |owner| {
                if owner.flags() & moddedmc_api::entities::ENTITY_ALIVE != 0 {
                    (mobs.last_hurt_by_mob(owner), mobs.last_hurt_mob(owner))
                } else {
                    (None, None)
                }
            })
        })
        .unwrap_or_default();
    let (own, defense, offense, sync_armor) = {
        let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
        let state = states.entry(ivy.id()).or_default();
        let own = own_hurt.filter(|hit| state.self_hurt != Some(*hit));
        state.self_hurt = own_hurt;
        let defense = owner_hurt.filter(|hit| state.owner_synced && state.owner_hurt != Some(*hit));
        state.owner_hurt = owner_hurt;
        let offense =
            owner_attack.filter(|hit| state.owner_synced && state.owner_attack != Some(*hit));
        state.owner_attack = owner_attack;
        state.owner_synced = true;
        let sync = !state.armor_synced;
        state.armor_synced = true;
        (own, defense, offense, sync)
    };
    if sync_armor {
        update_armor(world, ivy);
    }
    if !combat_allowed(world, ivy) {
        if ai.target(ivy).is_some() {
            ai.set_target(world, ivy, None);
        }
        passive_recovery(world, ivy, false);
        return;
    }
    if ai
        .target(ivy)
        .is_some_and(|id| target_position(world, ivy, id).is_none())
    {
        ai.set_target(world, ivy, None);
    }
    let follow = taming::order_name(ivy) == "follow";
    for id in own
        .map(|hit| hit.0)
        .into_iter()
        .chain(defense.filter(|_| follow).map(|hit| hit.0))
        .chain(offense.filter(|_| follow).map(|hit| hit.0))
    {
        if target_position(world, ivy, id).is_some() {
            ai.set_target(world, ivy, Some(id));
            if own.is_some_and(|hit| hit.0 == id)
                && entities.with_entity(world, id, |attacker| attacker.as_player().is_none())
                    == Some(true)
            {
                FIGHTS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .entry(ivy.id())
                    .or_default()
                    .projectile_punish_until = moddedmc_api::tick_count() + 35;
            }
            break;
        }
    }
    if ai.target(ivy).is_none()
        && (moddedmc_api::tick_count() + ivy.id() as u64).is_multiple_of(10)
        && let Some(id) = nearest_hostile(world, ivy)
    {
        ai.set_target(world, ivy, Some(id));
    }
    passive_recovery(world, ivy, ai.target(ivy).is_some());
}

fn choose_move(
    sword: bool,
    distance: f64,
    still: bool,
    combo: bool,
    hook: bool,
    rng: impl Fn(u64) -> u64,
) -> usize {
    if distance < 2.15 && combo {
        return if sword {
            [2, 3, 5][rng(3) as usize]
        } else {
            2 + rng(2) as usize
        };
    }
    if combo && hook && distance <= 2.45 && rng(100) < 40 {
        return 4;
    }
    let mut weights = if sword {
        [
            if still { 25 } else { 45 },
            if still { 25 } else { 30 },
            if still { 35 } else { 22 },
            if still { 25 } else { 16 },
            0,
            if still { 28 } else { 18 },
        ]
    } else {
        [
            if still { 25 } else { 50 },
            if still { 30 } else { 35 },
            if still { 45 } else { 25 },
            if still { 30 } else { 18 },
            0,
            0,
        ]
    };
    if !hook || distance > 2.15 {
        weights[1] = 0;
    }
    if !combo || distance < 1.65 {
        weights[2..].fill(0);
    }
    let mut roll = rng(weights.iter().sum());
    for i in [5, 3, 2, 1, 0] {
        if roll < weights[i] {
            return i;
        }
        roll -= weights[i];
    }
    0
}

fn equipped_weapon(world: World<'_>, ivy: Entity<'_>) -> Option<f32> {
    let uuid = MOBS.get()?.uuid(ivy)?;
    let slots = inventory(world, uuid)?;
    let stack = slots.get(4)?.as_deref()?;
    attribute(stack, "attack_damage", "mainhand", 1.0).map(|damage| damage.max(0.0) as f32)
}

/// IvyTheDragonMerchant's equipped weapon enchantments use the saved stack's effective levels.
fn weapon_enchantment(world: World<'_>, ivy: Entity<'_>, name: &str) -> u32 {
    let Some(slots) = MOBS
        .get()
        .and_then(|m| m.uuid(ivy))
        .and_then(|uuid| inventory(world, uuid))
    else {
        return 0;
    };
    let Some(Value::Compound(levels)) = slots
        .get(4)
        .and_then(Option::as_deref)
        .and_then(|stack| component(stack, "minecraft:enchantments"))
    else {
        return 0;
    };
    match levels.get(name) {
        Some(Value::Int(level)) => (*level).max(0) as u32,
        _ => 0,
    }
}

/// Java Mending chooses randomly from every damaged enchanted inventory stack,
/// repairing two durability per XP (integer division when accounting for XP).
fn apply_mending(world: World<'_>, ivy: Entity<'_>, xp: u32) -> u32 {
    if !taming::is_tamed(ivy) || xp == 0 {
        return xp;
    }
    let mut remaining = xp;
    let saved = consume_inventory(world, ivy, |slots| {
        let mut candidates: Vec<_> = slots.iter().enumerate().filter_map(|(i, slot)| {
            let bytes = slot.as_deref()?;
            let Value::Int(damage) = component(bytes, "minecraft:damage")? else { return None };
            let Value::Compound(levels) = component(bytes, "minecraft:enchantments")? else { return None };
            (damage > 0 && matches!(levels.get("minecraft:mending"), Some(Value::Int(level)) if *level > 0))
                .then_some((i, damage))
        }).collect();
        let mut changed = false;
        while remaining > 0 && !candidates.is_empty() {
            let (i, damage) =
                candidates.swap_remove(crate::ai::random(candidates.len() as u64) as usize);
            let repair = (damage as u32).min(remaining.saturating_mul(2));
            let Some(bytes) = slots[i].as_deref() else {
                continue;
            };
            let Ok(mut stack) = fastnbt::from_bytes::<Compound>(bytes) else {
                continue;
            };
            let Value::Compound(components) = stack
                .entry("components".into())
                .or_insert_with(|| Value::Compound(Compound::new()))
            else {
                continue;
            };
            components.insert(
                "minecraft:damage".into(),
                Value::Int(damage - repair as i32),
            );
            let Ok(bytes) = fastnbt::to_bytes(&stack) else {
                continue;
            };
            slots[i] = Some(bytes);
            remaining -= repair / 2;
            changed = true;
        }
        changed
    });
    if saved.is_some() { remaining } else { xp }
}

// The released pickup checks every orb in Ivy's existing one-block inflated
// body. Keep nonliving candidates: the actual orb-value callback filters them.
fn experience_orb_candidates(
    min: [f64; 3],
    max: [f64; 3],
    ivy: i32,
    query: impl FnOnce([f64; 3], [f64; 3], i32, u32) -> Vec<i32>,
) -> Vec<i32> {
    if (0..3).any(|i| !min[i].is_finite() || !max[i].is_finite() || min[i] > max[i]) {
        return Vec::new();
    }
    let min = min.map(|v| v - 1.0);
    let max = max.map(|v| v + 1.0);
    if min.iter().chain(&max).any(|v| !v.is_finite()) {
        return Vec::new();
    }
    query(min, max, ivy, 0)
}

pub fn experience_tick(world: World<'_>, ivy: Entity<'_>) {
    if !taming::is_tamed(ivy) || ivy.age().unwrap_or(0) % 5 != 0 {
        return;
    }
    let (Some(entities), Some(effects), Some(mobs), Some(body)) =
        (ENTITIES.get(), EFFECTS.get(), MOBS.get(), ivy.body())
    else {
        return;
    };
    let candidates =
        experience_orb_candidates(body.min, body.max, ivy.id(), |min, max, except, exclude| {
            entities.entities_matching(world, min, max, except, exclude)
        });
    for id in candidates {
        entities.with_entity(world, id, |orb| {
            let xp = effects.experience_orb_value(orb);
            // Ivy leaves newly spawned orbs alone for their first three ticks.
            if xp == 0 || orb.age().is_none_or(|age| age <= 2) || orb.flags() & ENTITY_ALIVE == 0 {
                return;
            }
            let Some(view) = orb.view() else { return };
            let remaining = apply_mending(world, ivy, xp);
            if remaining == xp {
                return;
            }
            if orb.discard() {
                if remaining > 0 {
                    mobs.award_experience(world, view.position, remaining);
                }
                if let Some(view) = ivy.view() {
                    let pitch = 0.9
                        + (crate::ai::random(10001) as f32 - crate::ai::random(10001) as f32)
                            * 0.000035;
                    effects.play_sound(
                        world,
                        view.position,
                        "minecraft:entity.experience_orb.pickup",
                        SOUND_NEUTRAL,
                        0.1,
                        pitch,
                    );
                }
            }
        });
    }
}

/// Successful sword attacks wear the actual persisted equipment, preserving components.
fn wear_weapon(world: World<'_>, ivy: Entity<'_>) {
    consume_inventory(world, ivy, |slots| {
        let Some(slot) = slots.get_mut(4) else {
            return false;
        };
        let Some(bytes) = slot.as_deref() else {
            return false;
        };
        let Some(stacks) = STACKS.get() else {
            return false;
        };
        let amount = if fastnbt::from_bytes::<Compound>(bytes)
            .ok()
            .and_then(|stack| stack.get("id").cloned())
            .is_some_and(|id| matches!(id, Value::String(id) if id.ends_with("_axe")))
        {
            2
        } else {
            1
        };
        let Some(next) = stacks.damage(bytes, amount) else {
            return false;
        };
        if next == bytes {
            return false;
        }
        *slot = (!next.is_empty()).then_some(next);
        true
    });
}

pub fn wear_armor(world: World<'_>, ivy: Entity<'_>, damage_type: &str, amount: f32) {
    let Some(tags) = crate::TAGS.get() else {
        return;
    };
    if amount <= 0.0 || tags.contains("damage_type", "minecraft:bypasses_armor", damage_type) {
        return;
    }
    let Some(stacks) = STACKS.get() else {
        return;
    };
    let fire = tags.contains("damage_type", "minecraft:is_fire", damage_type);
    if consume_inventory(world, ivy, |slots| {
        let mut changed = false;
        for slot in slots.iter_mut().take(4) {
            let Some(bytes) = slot.as_deref() else {
                continue;
            };
            if fire
                && matches!(component(bytes, "minecraft:damage_resistant"), Some(Value::Compound(value))
                    if matches!(value.get("types"), Some(Value::String(types)) if types == "#minecraft:is_fire"))
            {
                continue;
            }
            let Some(next) = stacks.damage(bytes, (amount / 4.0).max(1.0) as i32) else {
                continue;
            };
            if next != bytes {
                *slot = (!next.is_empty()).then_some(next);
                changed = true;
            }
        }
        changed
    }).is_some() {
        update_armor(world, ivy);
    }
}

fn update_armor(world: World<'_>, ivy: Entity<'_>) {
    let (Some(health), Some(uuid)) = (
        crate::MOB_HEALTH.get(),
        MOBS.get().and_then(|m| m.uuid(ivy)),
    ) else {
        return;
    };
    let Some(slots) = inventory(world, uuid) else {
        return;
    };
    for name in ["armor", "armor_toughness"] {
        let value: f64 = ARMOR_SLOTS
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| attribute(slots.get(i)?.as_deref()?, name, slot, 0.0))
            .sum();
        health.set_attribute(ivy, &format!("minecraft:{name}"), value.max(0.0));
    }
}

// Java clears impactTargetId after a miss so later combo frames cannot hit.
fn impact(world: World<'_>, ivy: Entity<'_>, id: i32, hit: Hit, sword_damage: Option<f32>) -> bool {
    let (Some(ai), Some(mobs), Some(entities), Some(body), Some(from)) = (
        MOB_AI.get(),
        MOBS.get(),
        ENTITIES.get(),
        ivy.body(),
        ivy.view(),
    ) else {
        return false;
    };
    entities
        .with_entity(world, id, |target| {
            let (Some(other), Some(view)) = (target.body(), target.view()) else {
                return false;
            };
            let range = [hit.range, 1.15, hit.range];
            if !enemy(world, ivy, target)
                || !(0..3).all(|i| {
                    body.min[i] - range[i] < other.max[i] && body.max[i] + range[i] > other.min[i]
                })
            {
                return false;
            }
            if hit.nudge > 0.0 {
                ivy.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: forward_impulse(
                        from.position,
                        view.position,
                        from.motion,
                        hit.nudge,
                        0.02,
                    ),
                    ..EntityChange::default()
                });
            }
            if hit.reset {
                mobs.reset_hurt_cooldown(target);
            }
            let damage = if hit.sword {
                sword_damage.unwrap_or(4.0)
            } else {
                hit.damage
            };
            let damaged = ai.attack(world, ivy, id, damage);
            if damaged && hit.sword {
                let fire_aspect = weapon_enchantment(world, ivy, "minecraft:fire_aspect");
                if fire_aspect > 0 {
                    mobs.set_on_fire(target, fire_aspect.saturating_mul(80));
                }
                wear_weapon(world, ivy);
            }
            if damaged
                && target.flags() & ENTITY_ALIVE == 0
                && let Some(effects) = EFFECTS.get()
            {
                let xp = effects.mob_experience_reward(target);
                let remaining = apply_mending(world, ivy, xp);
                if remaining > 0 {
                    mobs.award_experience(world, view.position, remaining);
                }
            }
            let delta = flight::offset(view.position, from.position);
            if delta[0].hypot(delta[2]) > 0.01 {
                let knockback = hit.knockback
                    + if hit.sword {
                        f64::from(weapon_enchantment(world, ivy, "minecraft:knockback")) * 0.35
                    } else {
                        0.0
                    };
                target.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: flight::add(
                        view.motion,
                        [delta[0] * knockback, hit.lift, delta[2] * knockback],
                    ),
                    ..EntityChange::default()
                });
            }
            true
        })
        .unwrap_or(false)
}

/// IvyCombatBrain's melee stance, timed attacks and cooldowns.
pub fn combat_goal(phase: u32, world: World<'_>, ivy: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    if downed_state(ivy).active() && phase != goal_phase::STOP {
        if phase == goal_phase::TICK {
            ai.stop(ivy);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let target = ai.target(ivy).filter(|_| combat_allowed(world, ivy));
    let located = target.and_then(|id| Some((id, target_position(world, ivy, id)?)));
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            return located.is_some()
                || (FIGHTS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&ivy.id())
                    .is_some_and(Fight::recovering)
                    && combat_allowed(world, ivy));
        }
        goal_phase::STOP => {
            ai.stop(ivy);
            let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(state) = states.get_mut(&ivy.id()) {
                state.move_ = None;
                state.impact_target = None;
                state.retreat = None;
                state.stance = false;
                state.dodging = false;
                state.target = None;
                state.dash_read = DashRead::default();
            }
            return false;
        }
        goal_phase::TICK => {}
        _ => return false,
    }
    let now = moddedmc_api::tick_count();
    let (Some((id, at)), Some(view)) = (located, ivy.view()) else {
        let recovery = {
            let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
            if states.get(&ivy.id()).is_some_and(Fight::recovering) {
                states.remove(&ivy.id())
            } else {
                None
            }
        };
        if let Some(mut state) = recovery {
            if combat_allowed(world, ivy) {
                ai.stop(ivy);
                advance_combat_recovery(&mut state, now, |kind| consume_recovery(world, ivy, kind));
            }
            FIGHTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(ivy.id(), state);
        }
        return false;
    };
    ai.look_at(ivy, at);
    let distance = flight::length_squared(flight::offset(at, view.position)).sqrt();
    let mut state = {
        let mut states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
        states.remove(&ivy.id()).unwrap_or_default()
    };
    if state.target != Some(id) {
        state.target = Some(id);
        state.dash_read = DashRead::default();
    }
    if !state.stance {
        state.sword_damage = equipped_weapon(world, ivy);
        state.stance = true;
        state.move_ = None;
        state.impact_target = None;
        state.dodging = false;
        state.retreat = None;
        state.dash_read = DashRead::default();
        state.ready = now + if state.sword_damage.is_some() { 17 } else { 10 };
        state.entering_until = state.ready;
    }
    if retreat_recovery_tick(world, ivy, &mut state, now, at, view, distance) {
        // Recovery takes priority over attacks.
    } else if now < state.entering_until {
        // IvyCombatBrain.beginStance: stop navigation during the stance transition.
        ai.stop(ivy);
    } else if let Some(action) = state.move_ {
        ai.stop(ivy);
        let elapsed = now.saturating_sub(state.start);
        let sword_dash = action.clip == DASH[1].clip;
        if THROW.iter().any(|throw| throw.clip == action.clip) {
            if matches!(elapsed, 6 | 14)
                && let Some(target) = state.impact_target
            {
                throw_venom(world, ivy, target);
            }
            if elapsed == 19
                && let Some(at) = state
                    .impact_target
                    .and_then(|target| target_position(world, ivy, target))
            {
                ivy.change(&EntityChange {
                    mask: SET_MOTION,
                    motion: forward_impulse(view.position, at, view.motion, 0.82, 0.03),
                    ..EntityChange::default()
                });
                state.move_ = Some(DASH[usize::from(state.sword_damage.is_some())]);
                state.start = now;
                state.ready = now + 30;
            }
        }
        if ((action.clip == DASH[0].clip && elapsed == 3) || (sword_dash && elapsed == 4))
            && let Some(at) = state
                .impact_target
                .and_then(|target| target_position(world, ivy, target))
        {
            ivy.change(&EntityChange {
                mask: SET_MOTION,
                motion: forward_impulse(
                    view.position,
                    at,
                    view.motion,
                    if sword_dash { 0.85 } else { 1.15 },
                    if sword_dash { 0.03 } else { 0.02 },
                ),
                ..EntityChange::default()
            });
        }
        for &hit in action.hits.iter().filter(|hit| hit.tick == elapsed) {
            let sword_damage = state.sword_damage;
            state.apply_committed_impact(|target| impact(world, ivy, target, hit, sword_damage));
        }
        if elapsed == 15
            && (action.clip == BOXING[2].clip || action.clip == SWORD[2].clip)
            && let Some(at) = state
                .impact_target
                .and_then(|target| target_position(world, ivy, target))
        {
            ivy.change(&EntityChange {
                mask: SET_MOTION,
                motion: forward_impulse(at, view.position, view.motion, 1.25, 0.04),
                ..EntityChange::default()
            });
        }
        if elapsed >= action.duration {
            state.move_ = None;
            state.impact_target = None;
            state.dodging = false;
        }
    } else if distance > 2.45 {
        let retreat = state.dash_read.retreating(view.position, at);
        if can_throw(world, ivy, &state, id, distance, now) {
            ai.stop(ivy);
            state.sword_damage = equipped_weapon(world, ivy);
            state.move_ = Some(THROW[usize::from(state.sword_damage.is_some())]);
            state.impact_target = Some(id);
            state.start = now;
            state.projectile_ready = now + 100;
            state.combo_ready = now + 30;
        } else if state.dash_read.moving >= 10 && now >= state.commit_ready {
            state.commit_ready = now + 18;
            if retreat
                && now >= state.ready
                && now >= state.combo_ready
                && now >= state.dash_ready
                && crate::ai::random(100) < 65
            {
                ai.stop(ivy);
                state.sword_damage = equipped_weapon(world, ivy);
                state.move_ = Some(DASH[usize::from(state.sword_damage.is_some())]);
                state.impact_target = Some(id);
                state.start = now;
                state.ready = now + 30;
                state.combo_ready = now + 30;
                state.dash_ready = now + 45;
            } else {
                ai.walk_to(ivy, at, 1.0);
            }
        } else {
            ai.walk_to(ivy, at, 1.0);
        }
    } else {
        state.dash_read.retreating(view.position, at);
        ai.stop(ivy);
        if now >= state.ready {
            state.sword_damage = equipped_weapon(world, ivy);
            let sword = state.sword_damage.is_some();
            let still = ENTITIES
                .get()
                .and_then(|entities| {
                    entities.with_entity(world, id, |target| {
                        target
                            .view()
                            .is_some_and(|v| v.motion[0].powi(2) + v.motion[2].powi(2) <= 0.0025)
                    })
                })
                .unwrap_or(false);
            let index = choose_move(
                sword,
                distance,
                still,
                now >= state.combo_ready,
                now >= state.hook_ready,
                crate::ai::random,
            );
            let action = if sword { SWORD[index] } else { BOXING[index] };
            state.start = now;
            state.ready = now + action.duration.max(action.cooldown);
            if index == 1 || index == 4 {
                state.hook_ready = now + 15;
            }
            if index >= 2 {
                state.combo_ready = now + 30;
            }
            state.move_ = Some(action);
            state.impact_target = Some(id);
        }
    }
    FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(ivy.id(), state);
    // shortcut: equipment post-hit callbacks belong to the cargo task;
    // controlled arrows currently use a vanilla carrier and discard on block impact.
    false
}

pub fn combat_clip(id: i32, moving: bool) -> Option<&'static str> {
    let states = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
    let state = states.get(&id)?;
    if moddedmc_api::tick_count() < state.clutch_clip_until {
        return Some("main_hand_interact");
    }
    if state.recovery_start.is_some() {
        return Some(if state.recovery_kind == Some(RecoveryKind::Milk) {
            "main_hand_drink"
        } else {
            "main_hand_eat"
        });
    }
    if !state.stance {
        return None;
    }
    if let Some(retreat) = &state.retreat
        && (retreat.start.is_some() || retreat.dodging(moddedmc_api::tick_count()))
    {
        return Some(
            match (
                state.sword_damage.is_some(),
                retreat.start.is_some(),
                retreat.kind,
            ) {
                (true, true, RecoveryKind::Food) => "sword_retreat_to_eat",
                (false, true, RecoveryKind::Food) => "orthodox_retreat_to_eat",
                (true, true, RecoveryKind::Milk) => "sword_retreat_to_drink",
                (false, true, RecoveryKind::Milk) => "orthodox_retreat_to_drink",
                (true, false, _) => "sword_dodge_backwards",
                (false, false, _) => "dodge_backwards",
            },
        );
    }
    if let Some(action) = state.move_ {
        return Some(action.clip);
    }
    Some(match (state.sword_damage.is_some(), moving) {
        (true, true) => "sword_walk",
        (true, false) => "sword_idle",
        (false, true) => "orthodox_walk",
        (false, false) => "orthodox_idle",
    })
}

/// `IvyTheDragonMerchant.tickRestocking`: roll on revision change or the deadline.
pub fn restock(world: World<'_>, ivy: Entity<'_>) -> bool {
    let Some(mobs) = MOBS.get() else {
        return false;
    };
    let now = world.game_time().unwrap_or_default();
    let Some(revision) = crate::ivy_trades::revision() else {
        return false;
    };
    let generation = revision as i64;
    let previous = ivy
        .data(TRADES_ROLLED)
        .and_then(|bytes| fastnbt::from_bytes::<Compound>(&bytes).ok());
    let current = previous.is_some_and(|state| {
        state.get("generation") == Some(&Value::Long(generation))
            && matches!(state.get("next_restock"), Some(Value::Long(next)) if *next > now)
    });
    if current {
        return true;
    }
    let Some(offers) = crate::ivy_trades::roll() else {
        return false;
    };
    if mobs.replace_trade_offers(ivy, &offers)
        && let Ok(flag) = fastnbt::to_bytes(&Value::Compound(
            [
                ("generation".into(), Value::Long(generation)),
                (
                    "next_restock".into(),
                    Value::Long(now.saturating_add(crate::config::restock_interval())),
                ),
            ]
            .into(),
        ))
    {
        return ivy.set_data(TRADES_ROLLED, &flag);
    }
    false
}

fn open_trades(world: World<'_>, viewer: Entity<'_>, ivy: Entity<'_>) -> bool {
    restock(world, ivy)
        && MOBS
            .get()
            .is_some_and(|mobs| mobs.open_trades(ivy, viewer, &[]))
}

fn custom_data(stack: &mut Compound) -> Option<&mut Compound> {
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    Some(custom)
}

// IvyOctopusPlushieItem.findLoadedIvy rejects invalid targets before summoning.
fn plushie_failure(result: Option<bool>) -> Option<(&'static str, &'static str)> {
    match result {
        Some(true) => None,
        Some(false) => Some((
            "message.saintsdragons.ivy_plushie.no_safe_position",
            "The plushie's magic fizzles out.",
        )),
        None => Some((
            "message.saintsdragons.ivy_plushie.not_loaded",
            "Ivy is too far away for the plushie's magic to reach.",
        )),
    }
}

pub fn use_item(click: &mut UseItem<'_>) -> UseResult {
    let (Some(viewer), Some(mobs), Some(entities)) = (click.player, MOBS.get(), ENTITIES.get())
    else {
        return UseResult::Fail;
    };
    let Some(owner) = mobs.uuid(viewer) else {
        return UseResult::Fail;
    };
    let Some(original) = click.stack.read() else {
        return UseResult::Fail;
    };
    let Ok(mut stack) = fastnbt::from_bytes::<Compound>(&original) else {
        return UseResult::Fail;
    };
    let Some(custom) = custom_data(&mut stack) else {
        return UseResult::Fail;
    };
    if custom
        .get("BoundOwnerUUID")
        .and_then(parse_uuid)
        .is_some_and(|id| id != owner)
    {
        speak(
            viewer,
            "message.saintsdragons.ivy_plushie.not_owner",
            "This plushie belongs to someone else's Ivy.",
        );
        return UseResult::Fail;
    }
    let ivy = custom
        .get("BoundIvyUUID")
        .and_then(parse_uuid)
        .or_else(|| memory(click.world, viewer).recruited);
    let Some(uuid) = ivy else {
        speak(
            viewer,
            "message.saintsdragons.ivy_plushie.not_loaded",
            "Ivy is too far away for the plushie's magic to reach.",
        );
        return UseResult::Fail;
    };
    let result = entities.with_entity_uuid(click.world, uuid, |source, ivy| {
        if mobs.kind(ivy) != Some(KIND)
            || ivy.flags() & ENTITY_ALIVE == 0
            || !taming::is_owner(ivy, viewer)
        {
            return None;
        }
        let (Some(from), Some(to), Some(body)) = (ivy.view(), viewer.view(), ivy.body()) else {
            return Some(false);
        };
        let Some(at) = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [0.0; 3],
        ]
        .into_iter()
        .flat_map(|[x, _, z]| [0.0, 0.5, 1.0, 2.0].map(move |y| [x, y, z]))
        .map(|offset| flight::add(to.position, offset))
        .find(|at| flight::clear_body(click.world, body, flight::offset(*at, from.position))) else {
            return Some(false);
        };
        let Some(custom) = custom_data(&mut stack) else {
            return Some(false);
        };
        custom.insert("BoundOwnerUUID".into(), uuid_value(owner));
        custom.insert("BoundIvyUUID".into(), uuid_value(uuid));
        if !fastnbt::to_bytes(&stack).is_ok_and(|nbt| click.stack.write(&nbt)) {
            return Some(false);
        }
        if source.id() == click.world.id() {
            ivy.stop_riding();
            ivy.set_position(at);
            ivy.reset_fall_distance();
            ivy.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..EntityChange::default()
            });
        } else if TRANSFER
            .get()
            .and_then(|transfer| transfer.transfer(ivy, click.world, at))
            .is_none()
        {
            click.stack.write(&original);
            return Some(false);
        }
        if let Some(effects) = EFFECTS.get() {
            for (world, pos) in [(source, from.position), (click.world, at)] {
                effects.play_sound(
                    world,
                    pos,
                    "minecraft:entity.enderman.teleport",
                    SOUND_NEUTRAL,
                    0.8,
                    1.1,
                );
                effects.particles(
                    world,
                    "minecraft:portal",
                    flight::add(pos, [0.0, 1.0, 0.0]),
                    [0.45, 0.75, 0.45],
                    0.08,
                    32,
                );
            }
        }
        Some(true)
    });
    if let Some((key, fallback)) = plushie_failure(result.flatten()) {
        speak(viewer, key, fallback);
        UseResult::Fail
    } else {
        click.cooldown(40);
        UseResult::Success
    }
}

#[cfg(test)]
mod downed_tests {
    use super::{BOXING, DownedState, Fight, RecoveryKind, Retreat, advance_combat_recovery};

    fn downed() -> DownedState {
        DownedState {
            downed: true,
            downed_bleed_ticks: 1800,
            ..DownedState::default()
        }
    }

    #[test]
    fn revive_uses_the_health_floor_and_consumes_the_transition_once() {
        for (max, expected) in [(4.0, 4.0), (16.0, 6.0), (20.0, 7.0), (40.0, 14.0)] {
            let mut state = downed();
            let mut restored = None;
            assert!(state.try_revive(max, |hp| {
                restored = Some(hp);
                true
            }));
            assert_eq!(restored, Some(expected));
            assert!(!state.downed);
            assert!(!state.try_revive(max, |_| panic!("already revived")));
            for ticks in (1..=30).rev() {
                assert!(state.active());
                assert_eq!(state.arise, ticks);
                assert!(!state.tick());
            }
            assert!(!state.active());
        }
    }

    #[test]
    fn unacknowledged_damage_and_failed_health_writes_preserve_recovery() {
        let mut state = downed();
        state.hit_pending = true;
        assert!(!state.acknowledge_hit(20.0));
        assert!(!state.try_revive(20.0, |_| panic!("damage not written")));
        assert!(state.acknowledge_hit(1.0));
        state.interact();
        state.finish_hit();
        for invalid in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(!state.try_revive(invalid, |_| panic!("invalid native max")));
        }
        assert!(!state.try_revive(20.0, |_| false));
        assert!(state.downed);
        assert_eq!(state.downed_finish_hits, 1);
        assert_eq!(state.downed_bleed_ticks, 1700);
        assert_eq!(state.downed_revive_progress, 5);
        assert_eq!(state.grace, 8);
        assert!(state.try_revive(20.0, |_| true));
        assert_eq!(state.downed_finish_hits, 0);
        assert_eq!(state.downed_bleed_ticks, 0);
        assert_eq!(state.downed_revive_progress, 0);
        assert_eq!(state.grace, 0);
    }

    #[test]
    fn owner_interaction_grace_lasts_eight_ticks_then_progress_decays() {
        let mut state = downed();
        state.interact();
        for _ in 0..8 {
            assert!(!state.tick());
            assert_eq!(state.downed_revive_progress, 5);
        }
        assert!(!state.tick());
        assert_eq!(state.downed_revive_progress, 4);
        for _ in 0..11 {
            state.interact();
        }
        assert_eq!(state.downed_revive_progress, 59);
        state.interact();
        assert_eq!(state.downed_revive_progress, 60);
        assert_eq!(state.grace, 8);
    }

    #[test]
    fn downing_cancels_a_pending_retreat_debit_without_refreshing_the_cooldown() {
        for kind in [RecoveryKind::Food, RecoveryKind::Milk] {
            for interrupted in [false, true] {
                let mut fight = Fight {
                    retreat: Some(Retreat {
                        kind,
                        ticks: 1,
                        backstep_started: None,
                        backstep_cooldown: 0,
                        waiting_for_landing: false,
                        start: Some(10),
                    }),
                    retreat_ready: 130,
                    ..Fight::default()
                };
                let mut debits = Vec::new();
                let mut status = DownedState::default();
                for age in 0..=48 {
                    // Ten ticks down and thirty ticks arising put the first
                    // combat update back on the old meal's debit tick.
                    if interrupted && age == 2 {
                        status = downed();
                        fight.interrupt_for_downing();
                    }
                    if interrupted && age == 12 {
                        assert!(status.try_revive(20.0, |health| health == 7.0));
                    }
                    if status.active() {
                        assert!(age < 42);
                        assert!(!status.tick());
                        continue;
                    }
                    advance_combat_recovery(&mut fight, 10 + age, |item| {
                        assert!(item == kind);
                        debits.push(age);
                    });
                }
                assert!(!fight.recovering());
                assert_eq!(fight.retreat_ready, 130);
                if interrupted {
                    assert!(debits.is_empty());
                } else {
                    assert_eq!(debits, [42]);
                }
            }
        }
    }

    #[test]
    fn downing_clears_attacks_and_passive_use_without_losing_cleanup_or_owner_memory() {
        let mut fight = Fight {
            move_: Some(BOXING[0]),
            stance: true,
            dodging: true,
            target: Some(9),
            impact_target: Some(9),
            committed_pillager: Some(9),
            projectile_ready: 90,
            owner_hurt: Some((12, 100)),
            clutch_clip_until: 25,
            ..Fight::default()
        };
        let position = moddedmc_api::Pos { x: 2, y: 3, z: 4 };
        fight.clutch.placed(position);
        fight.interrupt_for_downing();
        fight.interrupt_for_downing();
        fight.apply_committed_impact(|_| panic!("stale impact"));
        assert!(!fight.stance && !fight.dodging && fight.move_.is_none());
        assert!(fight.target.is_none() && fight.committed_pillager.is_none());
        assert_eq!(fight.projectile_ready, 0);
        assert_eq!(fight.owner_hurt, Some((12, 100)));
        assert_eq!(fight.clutch_clip_until, 0);
        assert_eq!(fight.clutch.water, Some((position, 22)));
        assert_eq!(fight.clutch.cooldown, 80);

        let mut passive = Fight {
            recovery_start: Some(11),
            recovery_kind: Some(RecoveryKind::Food),
            recovery_ready: 111,
            ..Fight::default()
        };
        passive.interrupt_for_downing();
        assert!(passive.recovery_start.is_none() && passive.recovery_kind.is_none());
        assert_eq!(passive.recovery_ready, 111);
    }
}

#[cfg(test)]
mod experience_query_tests {
    use super::experience_orb_candidates;

    #[test]
    fn ivy_xp_query_preserves_body_bounds_and_nonliving_candidates() {
        let ids = experience_orb_candidates(
            [12.0, 3.0, -8.0],
            [15.0, 6.0, -3.0],
            701,
            |min, max, except, exclude| {
                assert_eq!(min, [11.0, 2.0, -9.0]);
                assert_eq!(max, [16.0, 7.0, -2.0]);
                assert_eq!(except, 701);
                assert_eq!(exclude, 0);
                (1..=300).collect()
            },
        );
        assert_eq!(ids, (1..=300).collect::<Vec<_>>());
        assert_eq!(ids.last(), Some(&300));
    }

    #[test]
    fn malformed_ivy_xp_bounds_never_query() {
        for (min, max) in [
            ([f64::NAN, 0.0, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([0.0, 2.0, 0.0], [1.0; 3]),
        ] {
            assert!(
                experience_orb_candidates(min, max, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}

#[cfg(test)]
mod downed_target_query_tests {
    use super::downed_target_candidates;

    #[test]
    fn ivy_downed_query_preserves_body_bounds_and_complete_candidate_order() {
        let ids = downed_target_candidates(
            [12.0, 3.0, -8.0],
            [15.0, 6.0, -3.0],
            701,
            |min, max, except, exclude| {
                assert_eq!(min, [-20.0, -29.0, -40.0]);
                assert_eq!(max, [47.0, 38.0, 29.0]);
                assert_eq!(except, 701);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                (1..=300).collect()
            },
        );
        assert_eq!(ids, (1..=300).collect::<Vec<_>>());
        assert_eq!(ids.last(), Some(&300));
    }

    #[test]
    fn malformed_downed_ivy_body_bounds_never_query() {
        for (min, max) in [
            ([f64::NAN, 0.0, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([0.0, 2.0, 0.0], [1.0; 3]),
        ] {
            assert!(
                downed_target_candidates(min, max, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}

#[cfg(test)]
mod reactive_evoker_query_tests {
    use super::reactive_evoker_candidates;

    #[test]
    fn reactive_evoker_query_preserves_body_bounds_and_complete_candidate_order() {
        let ids = reactive_evoker_candidates(
            [12.0, 3.0, -8.0],
            [15.0, 6.0, -3.0],
            701,
            |min, max, except, exclude| {
                assert_eq!(min, [-4.0, -13.0, -24.0]);
                assert_eq!(max, [31.0, 22.0, 13.0]);
                assert_eq!(except, 701);
                assert_eq!(exclude, moddedmc_api::abi::ENTITY_NON_LIVING);
                (1..=300).collect()
            },
        );
        assert_eq!(ids, (1..=300).collect::<Vec<_>>());
        assert_eq!(ids.last(), Some(&300));
    }

    #[test]
    fn malformed_reactive_evoker_bounds_never_query() {
        for (min, max) in [
            ([f64::NAN, 0.0, 0.0], [1.0; 3]),
            ([0.0; 3], [1.0, f64::INFINITY, 1.0]),
            ([0.0, 0.0, f64::NEG_INFINITY], [1.0; 3]),
            ([0.0, 2.0, 0.0], [1.0; 3]),
        ] {
            assert!(
                reactive_evoker_candidates(min, max, 701, |_, _, _, _| {
                    panic!("invalid bounds must not query")
                })
                .is_empty()
            );
        }
    }
}
