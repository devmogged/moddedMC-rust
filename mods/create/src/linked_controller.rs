//! Transient input entries for Create's Linked Controller.
#[path = "linked_controller_editor.rs"]
pub(crate) mod editor;
use fastnbt::Value;
use moddedmc_api::interaction::{self, PlayerStackData, UseOnBlock, UseResult};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::World,
    entities::Entity,
    items::Item,
    mobs::{self, Mobs, MobsExtension},
    player_actions::{self, ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED},
};
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};

use crate::redstone_link::Frequency;

pub(crate) type Key = (Frequency, Frequency);

const TIMEOUT: u8 = 30;
static STACK_DATA: OnceLock<PlayerStackData> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static NONCE: AtomicU64 = AtomicU64::new(1);
const PREFIX: &str = "create:controller_bind/";

#[derive(serde::Serialize, serde::Deserialize)]
struct Configuration {
    nonce: u64,
    samples: Vec<Value>,
}

fn configuration(stack: &Value) -> Configuration {
    let decoded = crate::filtering::compound(stack)
        .and_then(|c| crate::filtering::compound(c.get("components")?))
        .and_then(|c| crate::filtering::compound(c.get("minecraft:custom_data")?))
        .and_then(|c| match c.get("moddedmc:data")? {
            Value::ByteArray(raw) => fastnbt::from_bytes::<Configuration>(
                &raw.iter().map(|b| *b as u8).collect::<Vec<_>>(),
            )
            .ok(),
            _ => None,
        });
    decoded
        .filter(|c| c.samples.len() == 12)
        .unwrap_or_else(|| Configuration {
            nonce: 0,
            samples: vec![Value::Compound(HashMap::new()); 12],
        })
}

/// Export the same ordered samples used by the controller's own action handler.
pub(crate) fn frequency_samples(stack: &Value) -> Option<[Value; 12]> {
    if crate::processing_recipes::item_id(stack) != Some(ID) {
        return None;
    }
    configuration(stack).samples.try_into().ok()
}

struct Binding {
    expected: Vec<u8>,
    frequencies: [Value; 2],
    nonce: u64,
    expires: u64,
}
static BINDINGS: Mutex<Option<HashMap<String, Binding>>> = Mutex::new(None);
pub(crate) const ID: &str = "create:linked_controller";
const ACTIONS: [(&str, &str); 6] = [
    ("create:controller_forward", "key.keyboard.w"),
    ("create:controller_back", "key.keyboard.s"),
    ("create:controller_left", "key.keyboard.a"),
    ("create:controller_right", "key.keyboard.d"),
    ("create:controller_jump", "key.keyboard.space"),
    ("create:controller_sneak", "key.keyboard.left.shift"),
];

pub(crate) fn require() -> Result<(), moddedmc_api::InterfaceUnavailable> {
    let _ = STACK_DATA.set(interaction::require_player_stack_data()?);
    editor::require()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = MOBS.set(mobs);
    moddedmc_api::effects::require()?.require_player_sound()?;
    player_actions::require().map(|_| ())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    editor::register(registry)?;
    crate::ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: ID,
                display_name: "Linked Controller",
                carrier: "minecraft:spyglass",
                model: "create:item/linked_controller",
            },
        )?;
    let actions = player_actions::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, key) in ACTIONS {
        actions.add(
            registry,
            id,
            id,
            key,
            ACTION_PRESSED | ACTION_HELD | ACTION_RELEASED,
            action,
        )?;
    }
    Ok(())
}

fn can_control(player: Entity<'_>) -> bool {
    player.flags() & moddedmc_api::abi::ENTITY_ALIVE != 0
        && MOBS
            .get()
            .and_then(|mobs| mobs.game_mode(player))
            .is_some_and(|mode| mode != 3)
}

fn held_slot(player: Entity<'_>) -> Option<u32> {
    player
        .player_selected_slot()
        .into_iter()
        .chain([40])
        .find(|&slot| player.player_inventory_item(slot).as_deref() == Some(ID))
}

fn action(world: World<'_>, player: Entity<'_>, id: &str, phase: u8) {
    if !with_inputs(world, |inputs| inputs.enabled.contains(&player.id())) {
        return;
    }
    let Some(slot) = ACTIONS.iter().position(|(name, _)| *name == id) else {
        return;
    };
    let mounted = with_inputs(world, |inputs| inputs.lecterns.get(&player.id()).copied());
    let held = || {
        held_slot(player)
            .and_then(|slot| player.player_inventory_stack(slot))
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
            .filter(|stack| crate::processing_recipes::item_id(stack) == Some(ID))
    };
    if !can_control(player) {
        with_inputs(world, |inputs| inputs.disable(player.id()));
        return;
    }
    let Some(stack) = (match mounted {
        Some(pos) if crate::lectern_controller::in_range(player, pos) => {
            crate::lectern_controller::controller(world, pos)
        }
        Some(_) => None,
        None => held(),
    }) else {
        with_inputs(world, |inputs| inputs.disable(player.id()));
        return;
    };
    let Some(view) = player.view() else {
        return;
    };
    let [x, y, z] = view.position.map(|n| n.floor() as i32);
    // Released input packets transmit from the player's block position even
    // when the frequency samples are held by a lectern.
    let pos = Pos { x, y, z };
    if let Some(effects) = crate::EFFECTS.get()
        && let Some(pitch) = match phase {
            ACTION_PRESSED => Some(0.75),
            ACTION_RELEASED => Some(0.5),
            _ => None,
        }
    {
        effects.play_player_sound(
            player,
            [x, y, z].map(|n| f64::from(n) + 0.5),
            "minecraft:entity.item_frame.add_item",
            moddedmc_api::effects::SOUND_BLOCKS,
            0.35,
            pitch,
        );
    }
    let configuration = configuration(&stack);
    let key = (
        Frequency::of(&configuration.samples[slot * 2]),
        Frequency::of(&configuration.samples[slot * 2 + 1]),
    );
    let old = with_inputs(world, |inputs| {
        if phase == ACTION_RELEASED {
            inputs.release(player.id(), &key);
            None
        } else {
            inputs.press(player.id(), pos, key.clone())
        }
    });
    crate::with_world(world, |kinetics| {
        if let Some(old) = old.filter(|old| *old != pos) {
            crate::redstone_link::update_network(world, &mut kinetics.redstone_links, old, &key);
        }
        crate::redstone_link::update_network(world, &mut kinetics.redstone_links, pos, &key);
    });
}

pub(crate) fn bind(context: &mut UseOnBlock<'_>) -> Option<UseResult> {
    if context.sneaking {
        return None;
    }
    let frequencies = crate::with_world(context.world, |kinetics| {
        kinetics
            .redstone_links
            .get(&context.position)
            .map(|link| link.clipboard_frequencies())
    })?;
    let Some(player) = context
        .player
        .filter(|p| p.may_build())
        .and_then(|p| p.as_player())
    else {
        return Some(UseResult::Fail);
    };
    let Some(stack) = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return Some(UseResult::Fail);
    };
    let mut config = configuration(&stack);
    config.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let Ok(expected) = fastnbt::to_bytes(&config) else {
        return Some(UseResult::Fail);
    };
    if !context.stack.set_data(&expected) {
        return Some(UseResult::Fail);
    }
    {
        let mut guard = BINDINGS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sessions = guard.get_or_insert_with(HashMap::new);
        let now = moddedmc_api::tick_count();
        sessions.retain(|_, s| s.expires > now);
        sessions.insert(
            player.name().into(),
            Binding {
                expected,
                frequencies,
                nonce: config.nonce,
                expires: now.saturating_add(1200),
            },
        );
    }
    player.show_menu(&moddedmc_api::Menu {
        title: "Bind Linked Controller".into(),
        body: "Choose the button to bind to this Redstone Link.".into(),
        buttons: ["Forward", "Back", "Left", "Right", "Jump", "Sneak"]
            .iter()
            .enumerate()
            .map(|(slot, label)| moddedmc_api::MenuButton {
                label: (*label).into(),
                tooltip: String::new(),
                action: format!("{PREFIX}{}/{slot}", config.nonce),
            })
            .collect(),
    });
    context.cooldown(2);
    Some(UseResult::Success)
}

pub(crate) fn click(player: &moddedmc_api::Player<'_>, action: &str) {
    let Some((nonce, slot)) = action
        .strip_prefix(PREFIX)
        .and_then(|action| action.split_once('/'))
    else {
        return;
    };
    let (Ok(nonce), Ok(slot)) = (nonce.parse::<u64>(), slot.parse::<usize>()) else {
        return;
    };
    if slot >= 6 {
        return;
    }
    let binding = {
        let mut guard = BINDINGS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(sessions) = guard.as_mut() else {
            return;
        };
        if !sessions
            .get(player.name())
            .is_some_and(|s| s.nonce == nonce && s.expires > moddedmc_api::tick_count())
        {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    let Ok(mut config) = fastnbt::from_bytes::<Configuration>(&binding.expected) else {
        return;
    };
    config.samples[slot * 2..slot * 2 + 2].clone_from_slice(&binding.frequencies);
    config.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let Ok(new) = fastnbt::to_bytes(&config) else {
        return;
    };
    let changed = STACK_DATA
        .get()
        .is_some_and(|data| data.replace(player, ID, &binding.expected, &new));
    player.action_bar(if changed {
        "Controller frequency bound"
    } else {
        "Controller no longer available"
    });
}

pub(crate) fn use_item(
    context: &mut moddedmc_api::interaction::ItemUse<'_>,
) -> moddedmc_api::interaction::ItemUseResult {
    use moddedmc_api::interaction::{ItemUsePhase, ItemUseResult};
    if context.phase != ItemUsePhase::Start {
        return ItemUseResult::Handled;
    }
    let Some(player) = context.player else {
        return ItemUseResult::Handled;
    };
    if !can_control(player) {
        return ItemUseResult::Handled;
    }
    if player.flags() & moddedmc_api::entities::ENTITY_SNEAKING != 0 {
        if context.main_hand && player.may_build() {
            with_inputs(context.world, |inputs| inputs.disable(player.id()));
            editor::request(context.world, player, context.stack.read());
        }
        return ItemUseResult::Handled;
    }
    let enabled = with_inputs(context.world, |inputs| {
        if inputs.enabled.contains(&player.id()) {
            inputs.disable(player.id());
            false
        } else {
            inputs.enabled.insert(player.id());
            true
        }
    });
    context.action_bar(if enabled {
        "Linked Controller active"
    } else {
        "Linked Controller inactive"
    });
    ItemUseResult::Handled
}

static INPUTS: Mutex<Option<HashMap<usize, Inputs>>> = Mutex::new(None);

pub(crate) fn with_inputs<T>(world: World<'_>, f: impl FnOnce(&mut Inputs) -> T) -> T {
    let mut worlds = INPUTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(worlds
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default())
}

#[derive(Clone)]
pub(crate) struct Input {
    pub(crate) player: i32,
    pub(crate) position: Pos,
    pub(crate) key: Key,
    remaining: u8,
}

#[derive(Default)]
pub(crate) struct Inputs {
    entries: Vec<Input>,
    enabled: HashSet<i32>,
    lecterns: HashMap<i32, Pos>,
}

pub(crate) fn activate_lectern(world: World<'_>, player: i32, pos: Pos) {
    with_inputs(world, |inputs| {
        if inputs.lecterns.get(&player) == Some(&pos) {
            inputs.disable(player);
        } else if !inputs.lecterns.contains_key(&player)
            && !inputs.lecterns.values().any(|p| *p == pos)
        {
            inputs.lecterns.insert(player, pos);
            inputs.enabled.insert(player);
        }
    });
}

pub(crate) fn remove_lectern(world: World<'_>, pos: Pos) {
    with_inputs(world, |inputs| {
        let users: Vec<_> = inputs
            .lecterns
            .iter()
            .filter_map(|(id, p)| (*p == pos).then_some(*id))
            .collect();
        for id in users {
            inputs.disable(id);
        }
    });
}

pub(crate) fn validate_sessions(world: World<'_>) {
    let sessions = with_inputs(world, |inputs| {
        inputs
            .enabled
            .iter()
            .map(|&id| (id, inputs.lecterns.get(&id).copied()))
            .collect::<Vec<_>>()
    });
    for (player, pos) in sessions {
        let valid = crate::ENTITIES
            .get()
            .and_then(|entities| {
                entities.with_entity(world, player, |entity| {
                    entity.as_player().is_some()
                        && can_control(entity)
                        && match pos {
                            Some(pos) => crate::lectern_controller::in_range(entity, pos),
                            None => held_slot(entity).is_some(),
                        }
                })
            })
            .unwrap_or(false)
            && pos.is_none_or(|pos| crate::lectern_controller::controller(world, pos).is_some());
        if !valid {
            with_inputs(world, |inputs| inputs.disable(player));
        }
    }
}

impl Inputs {
    fn disable(&mut self, player: i32) {
        self.enabled.remove(&player);
        self.lecterns.remove(&player);
        for entry in &mut self.entries {
            if entry.player == player {
                entry.remaining = 0;
            }
        }
    }
    pub(crate) fn press(&mut self, player: i32, position: Pos, key: Key) -> Option<Pos> {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.player == player && e.key == key)
        {
            let old = entry.position;
            entry.position = position;
            entry.remaining = TIMEOUT;
            return Some(old);
        }
        self.entries.push(Input {
            player,
            position,
            key,
            remaining: TIMEOUT,
        });
        None
    }

    pub(crate) fn release(&mut self, player: i32, key: &Key) {
        for entry in &mut self.entries {
            if entry.player == player && entry.key == *key {
                entry.remaining = 0;
            }
        }
    }

    pub(crate) fn active(&self) -> impl Iterator<Item = &Input> {
        self.entries.iter().filter(|entry| entry.remaining > 0)
    }

    pub(crate) fn tick(&mut self) -> Vec<Input> {
        let mut expired = Vec::new();
        self.entries.retain_mut(|entry| {
            entry.remaining = entry.remaining.saturating_sub(1);
            if entry.remaining == 0 {
                expired.push(entry.clone());
                false
            } else {
                true
            }
        });
        expired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: &str) -> Key {
        let stack = Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
        ]));
        (
            Frequency::of(&stack),
            Frequency::of(&Value::Compound(HashMap::new())),
        )
    }

    #[test]
    fn held_refreshes_and_expires_after_thirty_ticks() {
        let mut inputs = Inputs::default();
        let key = key("minecraft:stone");
        let first = Pos { x: 0, y: 64, z: 0 };
        let second = Pos { x: 1, y: 64, z: 0 };
        assert_eq!(inputs.press(1, first, key.clone()), None);
        for _ in 0..29 {
            assert!(inputs.tick().is_empty());
        }
        assert_eq!(inputs.press(1, second, key.clone()), Some(first));
        for _ in 0..29 {
            assert!(inputs.tick().is_empty());
        }
        let expired = inputs.tick();
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].position, second);
        assert_eq!(inputs.active().count(), 0);
    }

    #[test]
    fn releasing_one_player_does_not_release_another() {
        let mut inputs = Inputs::default();
        let key = key("minecraft:stone");
        inputs.press(1, Pos::default(), key.clone());
        inputs.press(2, Pos::default(), key.clone());
        inputs.release(1, &key);
        assert_eq!(inputs.active().count(), 1);
        assert_eq!(inputs.tick()[0].player, 1);
        assert_eq!(inputs.active().next().unwrap().player, 2);
    }
}
