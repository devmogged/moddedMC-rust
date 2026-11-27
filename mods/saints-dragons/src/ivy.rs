//! Ivy's released dialogue tree, recruited ownership, and plushie recall.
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
    items::{Item, ItemDefaults},
    saved_data::{self, Key, SavedData},
};
use serde::{Deserialize, Serialize};

use crate::{
    EFFECTS, ENTITIES, MOB_AI, MOB_HEALTH, MOBS, RESOURCES, STACKS, codex, flight, ivy_inventory,
    taming,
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

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SAVES.set(saved_data::require()?);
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
    /// An `open_inventory` node: only Ivy's owner can open her storage.
    inventory: bool,
}

struct PendingTrade {
    player: [u8; 16],
    path: String,
    node: String,
    resume_after: Option<u64>,
}

static TRADES: LazyLock<Mutex<HashMap<[u8; 16], PendingTrade>>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Fight {
    last_owner_hurt: i32,
    last_self_hurt: i32,
    reactive_until: u64,
    target: Option<i32>,
    next_swing: u64,
    armor: Option<(f64, f64)>,
}

static FIGHTS: LazyLock<Mutex<HashMap<[u8; 16], Fight>>> = LazyLock::new(Mutex::default);

static SESSIONS: LazyLock<Mutex<HashMap<[u8; 16], Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);

pub fn register(items: ItemDefaults, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let saves = SAVES.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = MEMORY_KEY.set(saves.register(reg, "ivy_memory")?);
    ivy_inventory::register(reg)?;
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
    lang.get(&content.translate)
        .map_or(content.text.as_str(), String::as_str)
        .replace("{name}", name)
        .replace("%1$s", name)
        .replace("%s", name)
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

fn gift(world: World<'_>, viewer: Entity<'_>, ivy: Entity<'_>) -> bool {
    let (Some(mobs), Some(stacks), Some(view)) = (MOBS.get(), STACKS.get(), viewer.view()) else {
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
    fastnbt::to_bytes(&stack)
        .ok()
        .and_then(|data| stacks.spawn(world, view.position, [0.0, 0.08, 0.0], &data))
        .is_some()
}

fn effects(
    world: World<'_>,
    viewer: Entity<'_>,
    ivy: Entity<'_>,
    kind: &str,
    flags: &HashSet<String>,
    memory: &mut Memory,
) {
    match kind {
        "use_player_name" | "name_input" => memory.known = true,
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
                && gift(world, viewer, ivy) =>
        {
            memory.flags.insert("ivy_plushie_received".into());
        }
        _ => {}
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
    let tree = dialogue(path)?;
    let node = tree.states.get(state.unwrap_or(&tree.start_at))?;
    let flags = flags(world, viewer, ivy, &memory);
    effects(world, viewer, ivy, &node.kind, &flags, &mut memory);
    save_memory(world, viewer, &memory);
    let lang = language();
    let name = player.name();
    let nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let mut actions = Vec::new();
    let mut buttons = Vec::new();
    for choice in node
        .choices
        .iter()
        .filter(|choice| eligible(choice, &flags))
    {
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
    if buttons.is_empty() {
        buttons.push(MenuButton {
            label: "Done".into(),
            action: format!("{ACTION}done"),
            tooltip: String::new(),
        });
    }
    let body = match &node.text {
        Some(NodeText::One(line)) => text(line, lang, name),
        Some(NodeText::Many(lines)) => lines
            .iter()
            .map(|line| text(line, lang, name))
            .collect::<Vec<_>>()
            .join("\n"),
        None if !node.texts.is_empty() => text(
            &node.texts[crate::ai::random(node.texts.len() as u64) as usize],
            lang,
            name,
        ),
        None => String::new(),
    };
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
    if click.sneaking && taming::is_owner(ivy, viewer) {
        if click.main_hand {
            taming::cycle_ivy_order(ivy, viewer);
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
    let Some((nonce, index)) = action.split_once('/') else {
        return true;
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
                || !viewer.view().zip(ivy.view()).is_some_and(|(a, b)| {
                    flight::length_squared(flight::offset(a.position, b.position))
                        <= RADIUS * RADIUS
                })
            {
                return;
            }
            let mut memory = memory(world, viewer);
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
            let (path, node) = action
                .next
                .strip_prefix("saintsdragons:ivy/")
                .and_then(|reference| reference.split_once('#'))
                .unwrap_or((&session.path, &action.next));
            if session.trade {
                save_memory(world, viewer, &memory);
                let already_trading = TRADES
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains_key(&session.ivy);
                if !already_trading && open_trades(viewer, ivy) {
                    TRADES
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(
                            session.ivy,
                            PendingTrade {
                                player: owner,
                                path: path.to_owned(),
                                node: node.to_owned(),
                                resume_after: None,
                            },
                        );
                }
                return;
            }
            if session.inventory {
                save_memory(world, viewer, &memory);
                ivy_inventory::open(world, viewer, ivy);
                return;
            }
            show(world, viewer, ivy, path, Some(node), memory);
        });
    });
    true
}

const TRADES_ROLLED: &str = "saintsdragons:ivy_trades_rolled";

/// `IvyTheDragonMerchant.getOffers`: rolled the first time, then kept by her villager carrier.
fn open_trades(viewer: Entity<'_>, ivy: Entity<'_>) -> bool {
    let Some(mobs) = MOBS.get() else {
        return false;
    };
    let offers = if ivy.data(TRADES_ROLLED).is_some() {
        Vec::new()
    } else {
        crate::ivy_trades::roll().unwrap_or_default()
    };
    let opened = mobs.open_trades(ivy, viewer, &offers);
    if opened
        && !offers.is_empty()
        && let Ok(flag) = fastnbt::to_bytes(&Value::Compound(Compound::new()))
    {
        ivy.set_data(TRADES_ROLLED, &flag);
    }
    opened
}

/// `IvyTheDragonMerchant.tickDialogueTradeResume`: resume the chosen node three
/// ticks after the merchant closes, once, with the original player and Ivy.
pub fn tick_pending_trades(world: World<'_>) {
    let (Some(mobs), Some(entities)) = (MOBS.get(), ENTITIES.get()) else {
        return;
    };
    let pending: Vec<_> = TRADES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .keys()
        .copied()
        .collect();
    for uuid in pending {
        if let Some(entity_id) = mobs.by_uuid(world, &uuid) {
            entities.with_entity(world, entity_id, |ivy| tick_trade(world, ivy));
        }
    }
}

pub fn tick_trade(world: World<'_>, ivy: Entity<'_>) {
    let (Some(mobs), Some(entities), Some(ivy_id)) = (
        MOBS.get(),
        ENTITIES.get(),
        MOBS.get().and_then(|m| m.uuid(ivy)),
    ) else {
        return;
    };
    let now = moddedmc_api::tick_count();
    let pending = {
        let mut trades = TRADES.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(pending) = trades.get_mut(&ivy_id) else {
            return;
        };
        let viewer_id = mobs.by_uuid(world, &pending.player);
        if viewer_id.is_none() {
            trades.remove(&ivy_id);
            return;
        }
        if mobs.trading_player(ivy).is_some() {
            pending.resume_after = None;
            return;
        }
        let resume_at = pending.resume_after.get_or_insert(now + 3);
        if now < *resume_at {
            return;
        }
        trades.remove(&ivy_id)
    };
    let Some(pending) = pending else { return };
    let Some(player_id) = mobs.by_uuid(world, &pending.player) else {
        return;
    };
    entities.with_entity(world, player_id, |viewer| {
        if mobs.kind(ivy) != Some(KIND)
            || ivy.flags() & ENTITY_ALIVE == 0
            || viewer.flags() & ENTITY_ALIVE == 0
            || mobs.game_mode(viewer) == Some(3)
            || !viewer.view().zip(ivy.view()).is_some_and(|(a, b)| {
                flight::length_squared(flight::offset(a.position, b.position)) <= RADIUS * RADIUS
            })
        {
            return;
        }
        show(
            world,
            viewer,
            ivy,
            &pending.path,
            Some(&pending.node),
            memory(world, viewer),
        );
    });
}

/// Ivy defends her owner when ordered to follow. The released companion uses
/// `lastHurtByMobTimestamp` to select an attacker, then closes for a melee hit.
pub fn tick_combat(world: World<'_>, ivy: Entity<'_>) {
    let (Some(mobs), Some(entities), Some(ai), Some(id)) = (
        MOBS.get(),
        ENTITIES.get(),
        MOB_AI.get(),
        MOBS.get().and_then(|m| m.uuid(ivy)),
    ) else {
        return;
    };
    // Evaluate equipped defense at most once per second per Ivy. A saved-data
    // read costs much more than a mob AI tick, and armor changes are infrequent.
    let now = moddedmc_api::tick_count();
    let armor = now.is_multiple_of(20).then(|| armor_stats(world, ivy));
    let owner = taming::owner(ivy);
    let following = owner.is_some() && taming::order_name(ivy) == "follow";
    let (target, next_swing) = {
        let mut fights = FIGHTS.lock().unwrap_or_else(PoisonError::into_inner);
        let fight = fights.entry(id).or_default();
        if let Some(armor) = armor
            && fight.armor != Some(armor)
        {
            if let Some(health) = MOB_HEALTH.get() {
                health.set_attribute(ivy, "minecraft:armor", armor.0);
                health.set_attribute(ivy, "minecraft:armor_toughness", armor.1);
            }
            fight.armor = Some(armor);
        }
        if !following && now >= fight.reactive_until {
            fight.target = None;
        } else if let Some(owner) = owner.and_then(|owner| mobs.by_uuid(world, &owner)) {
            if let Some((attacker, stamp)) = entities
                .with_entity(world, owner, |player| ai.last_hurt_by(player))
                .flatten()
                && stamp > fight.last_owner_hurt
            {
                fight.last_owner_hurt = stamp;
                fight.target = Some(attacker);
            }
        } else {
            fight.target = None;
        }
        // Ivy also retaliates when struck herself, regardless of who hit the
        // owner. In Java she does this via her own hurt-by target selector.
        if let Some((attacker, stamp)) = ai.last_hurt_by(ivy)
            && stamp > fight.last_self_hurt
        {
            fight.last_self_hurt = stamp;
            fight.reactive_until = now + 200;
            fight.target = Some(attacker);
        }
        (fight.target, fight.next_swing)
    };
    let reactive = FIGHTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .is_some_and(|fight| fight.reactive_until > now);
    if !following && !reactive {
        ai.set_target(world, ivy, None);
        return;
    }
    let Some(target) = target else { return };
    let valid = entities
        .with_entity(world, target, |victim| {
            let (Some(a), Some(b)) = (ivy.view(), victim.view()) else {
                return None;
            };
            if victim.flags() & ENTITY_ALIVE == 0
                || victim.id() == ivy.id()
                || mobs.uuid(victim) == owner
                || taming::owner(victim).is_some_and(|friend| Some(friend) == owner)
            {
                return None;
            }
            let distance = flight::length_squared(flight::offset(a.position, b.position));
            (distance <= 32.0 * 32.0).then_some((b.position, distance))
        })
        .flatten();
    let Some((position, distance)) = valid else {
        FIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(id)
            .or_default()
            .target = None;
        ai.set_target(world, ivy, None);
        return;
    };
    ai.set_target(world, ivy, Some(target));
    ai.look_at(ivy, position);
    if distance > 3.0 * 3.0 {
        ai.walk_to(ivy, position, 1.15);
    } else if moddedmc_api::tick_count() >= next_swing {
        ai.stop(ivy);
        let weapon = ivy_inventory::equipped(world, ivy, 4);
        let (damage, fire) = melee_stats(weapon.as_deref());
        if ai.attack(world, ivy, target, damage) {
            if fire > 0 {
                entities.with_entity(world, target, |victim| {
                    mobs.set_on_fire(victim, fire * 80);
                });
            }
            FIGHTS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(id)
                .or_default()
                .next_swing = moddedmc_api::tick_count() + 12;
        }
    }
}

fn stack_value(bytes: &[u8]) -> Option<Compound> {
    fastnbt::from_bytes(bytes).ok()
}

fn stack_id(stack: &Compound) -> Option<&str> {
    match stack.get("id")? {
        Value::String(name) => Some(name),
        _ => None,
    }
}

fn armor_stats(world: World<'_>, ivy: Entity<'_>) -> (f64, f64) {
    let mut armor = 0.0;
    let mut toughness = 0.0;
    let Some(gear) = ivy_inventory::gear(world, ivy) else {
        return (0.0, 0.0);
    };
    for (slot, points) in [
        (0, [1., 2., 2., 2., 3., 3.]),
        (1, [3., 5., 6., 5., 8., 8.]),
        (2, [2., 4., 5., 3., 6., 6.]),
        (3, [1., 1., 2., 1., 3., 3.]),
    ] {
        let Some(stack) = gear[slot].as_deref().and_then(stack_value) else {
            continue;
        };
        let Some(name) = stack_id(&stack) else {
            continue;
        };
        if let Some(index) = [
            "leather_",
            "chainmail_",
            "iron_",
            "golden_",
            "diamond_",
            "netherite_",
        ]
        .iter()
        .position(|material| name.starts_with(&format!("minecraft:{material}")))
        {
            armor += points[index];
            toughness += match index {
                4 => 2.,
                5 => 3.,
                _ => 0.,
            };
        }
    }
    (armor, toughness)
}

/// Vanilla MAINHAND base damage plus Sharpness and Fire Aspect from Ivy's weapon slot.
fn melee_stats(weapon: Option<&[u8]>) -> (f32, u32) {
    let Some(item) = weapon.and_then(stack_value) else {
        return (4.0, 0);
    };
    let Some(name) = stack_id(&item) else {
        return (4.0, 0);
    };
    let material = [
        "wooden_",
        "golden_",
        "stone_",
        "iron_",
        "diamond_",
        "netherite_",
    ]
    .iter()
    .position(|material| name.starts_with(&format!("minecraft:{material}")));
    let mut damage = match (material, name) {
        (Some(index), name) if name.ends_with("_sword") => [4., 4., 5., 6., 7., 8.][index],
        (Some(index), name) if name.ends_with("_axe") => [7., 7., 9., 9., 9., 10.][index],
        (_, "minecraft:trident") => 9.,
        (_, "minecraft:mace") => 6.,
        _ => 4.,
    };
    let enchantments = item
        .get("components")
        .and_then(|value| match value {
            Value::Compound(components) => components.get("minecraft:enchantments"),
            _ => None,
        })
        .and_then(|value| match value {
            Value::Compound(levels) => Some(levels),
            _ => None,
        });
    let level = |key: &str| -> u32 {
        enchantments
            .and_then(|levels| levels.get(key))
            .and_then(|level| match level {
                Value::Int(v) => u32::try_from(*v).ok(),
                _ => None,
            })
            .unwrap_or(0)
    };
    if let Some(sharpness) = level("minecraft:sharpness").checked_sub(1) {
        damage += 1.0 + sharpness as f32 * 0.5;
    }
    (damage, level("minecraft:fire_aspect"))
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

pub fn use_item(click: &mut UseItem<'_>) -> UseResult {
    let (Some(viewer), Some(mobs), Some(entities)) = (click.player, MOBS.get(), ENTITIES.get())
    else {
        return UseResult::Fail;
    };
    let Some(owner) = mobs.uuid(viewer) else {
        return UseResult::Fail;
    };
    let Some(mut stack) = click
        .stack
        .read()
        .and_then(|nbt| fastnbt::from_bytes::<Compound>(&nbt).ok())
    else {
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
    let Some((id, uuid)) = ivy.and_then(|uuid| Some((mobs.by_uuid(click.world, &uuid)?, uuid)))
    else {
        speak(
            viewer,
            "message.saintsdragons.ivy_plushie.not_loaded",
            "Ivy is too far away for the plushie's magic to reach.",
        );
        return UseResult::Fail;
    };
    let result = entities.with_entity(click.world, id, |ivy| {
        if mobs.kind(ivy) != Some(KIND)
            || ivy.flags() & ENTITY_ALIVE == 0
            || !taming::is_owner(ivy, viewer)
        {
            return false;
        }
        let (Some(from), Some(to), Some(body)) = (ivy.view(), viewer.view(), ivy.body()) else {
            return false;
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
            return false;
        };
        let Some(custom) = custom_data(&mut stack) else {
            return false;
        };
        custom.insert("BoundOwnerUUID".into(), uuid_value(owner));
        custom.insert("BoundIvyUUID".into(), uuid_value(uuid));
        if !fastnbt::to_bytes(&stack).is_ok_and(|nbt| click.stack.write(&nbt)) {
            return false;
        }
        ivy.stop_riding();
        ivy.set_position(at);
        ivy.reset_fall_distance();
        ivy.change(&EntityChange {
            mask: SET_MOTION,
            motion: [0.0; 3],
            ..EntityChange::default()
        });
        if let Some(effects) = EFFECTS.get() {
            for pos in [from.position, at] {
                effects.play_sound(
                    click.world,
                    pos,
                    "minecraft:entity.enderman.teleport",
                    SOUND_NEUTRAL,
                    0.8,
                    1.1,
                );
                effects.particles(
                    click.world,
                    "minecraft:portal",
                    flight::add(pos, [0.0, 1.0, 0.0]),
                    [0.45, 0.75, 0.45],
                    0.08,
                    32,
                );
            }
        }
        true
    }) == Some(true);
    if result {
        click.cooldown(40);
        UseResult::Success
    } else {
        speak(
            viewer,
            "message.saintsdragons.ivy_plushie.no_safe_position",
            "The plushie's magic fizzles out.",
        );
        UseResult::Fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_released_ivy_dialogue_decodes() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/data/saintsdragons/dialogues/ivy");
        let mut count = 0;
        for file in path.read_dir().unwrap().map(Result::unwrap) {
            let bytes = std::fs::read(file.path()).unwrap();
            let tree: Dialogue = serde_json::from_slice(&bytes)
                .unwrap_or_else(|error| panic!("{}: {error}", file.path().display()));
            assert!(tree.states.contains_key(&tree.start_at));
            count += 1;
        }
        assert_eq!(count, 25);
    }
}
