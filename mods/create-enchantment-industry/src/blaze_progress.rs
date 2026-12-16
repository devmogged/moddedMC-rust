//! Dragons Plus AdvancementBehaviour tracks the player who placed a machine.
use crate::{
    blaze_automation::Machine, content::MOBS, effective_enchantments, release_triggers::*,
};
use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    entities::{self, Entity},
    mobs::Mobs,
};
use std::collections::HashMap;

type Tag = HashMap<String, Value>;

pub fn placed(world: World<'_>, player: Entity<'_>, pos: Pos, state: u32) {
    if !crate::blaze_fuel::is_state(state) || player.is_simulated_player() {
        return;
    }
    let Some(uuid) = MOBS.get().and_then(|m| m.uuid(player)) else {
        return;
    };
    let Some(old) = world.entity_snapshot(pos).filter(|s| s.state == state) else {
        return;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
        return;
    };
    let words = uuid
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(i32::from_be_bytes)
        .collect();
    data.insert("Owner".into(), Value::IntArray(IntArray::new(words)));
    data.remove("StatsCounter");
    if let Ok(bytes) = fastnbt::to_bytes(&data) {
        world.compare_entity(pos, &old, &bytes);
    }
}

fn owner(data: &Tag) -> Option<[u8; 16]> {
    let Value::IntArray(words) = data.get("Owner")? else {
        return None;
    };
    (words.len() == 4).then(|| std::array::from_fn(|i| words[i / 4].to_be_bytes()[i % 4]))
}

fn treasure(result: &Tag) -> bool {
    let Some(Value::Compound(components)) = result.get("components") else {
        return false;
    };
    let Some(entries) = effective_enchantments::entries() else {
        return false;
    };
    ["minecraft:enchantments", "minecraft:stored_enchantments"]
        .iter()
        .any(|key| {
            let Some(Value::Compound(levels)) = components.get(*key) else {
                return false;
            };
            levels
                .keys()
                .any(|id| effective_enchantments::get(&entries, id).is_some_and(|e| e.treasure()))
        })
}

pub(super) struct Credit {
    player: i32,
    uuid: [u8; 16],
    stats: Vec<(&'static str, i32)>,
    events: Vec<&'static str>,
}

impl Credit {
    fn with_owner(&self, world: World<'_>, action: impl FnOnce(&Mobs, Entity<'_>)) {
        if let (Some(mobs), Ok(entities)) = (MOBS.get(), entities::require()) {
            entities.with_entity(world, self.player, |player| {
                if !player.is_simulated_player() && mobs.uuid(player) == Some(self.uuid) {
                    action(mobs, player);
                }
            });
        }
    }

    pub(super) fn completed(self, world: World<'_>) {
        self.with_owner(world, |mobs, player| {
            for &(id, count) in &self.stats {
                if mobs.increment_custom_stat(player, id, count).is_some() {
                    mobs.fire_custom_stat_criterion(player, id, id);
                }
            }
            for id in &self.events {
                mobs.fire_criterion_trigger(player, id, "{}");
            }
        });
    }

    pub(super) fn failed_strike(self, world: World<'_>) {
        self.with_owner(world, |mobs, player| {
            mobs.fire_criterion_trigger(player, OSHA_VIOLATION, "{}");
        });
    }
}

// Offline completions accumulate per stat. A later award of that same stat
// flushes the counter. One-shot events only fire for a present owner.
fn record(data: &mut Tag, id: &'static str, online: bool) -> i32 {
    let mut count = 1i32;
    let mut counters = match data.remove("StatsCounter") {
        Some(Value::List(rows)) => rows,
        _ => Vec::new(),
    };
    counters.retain(|row| {
        if let Value::Compound(entry) = row
            && matches!(entry.get("type"), Some(Value::String(v)) if v == "minecraft:custom")
            && matches!(entry.get("value"), Some(Value::String(v)) if v == id)
            && let Some(Value::Int(n)) = entry.get("count")
        {
            count = count.saturating_add((*n).max(0));
            return false;
        }
        true
    });
    if !online {
        counters.push(fastnbt::nbt!({"type":"minecraft:custom","value":id,"count":count}));
    }
    if !counters.is_empty() {
        data.insert("StatsCounter".into(), Value::List(counters));
    }
    count
}

pub(super) fn stage(
    world: World<'_>,
    machine: Machine,
    old: &EntitySnapshot,
    data: &mut Tag,
) -> Option<Credit> {
    let uuid = owner(data)?;
    let prior: Tag = fastnbt::from_bytes(&old.nbt).ok()?;
    let key = if machine == Machine::Forger {
        "ActiveForging"
    } else {
        "ActiveEnchanting"
    };
    let Value::Compound(active) = prior.get(key)? else {
        return None;
    };
    let flag = |name| active.get(name) == Some(&Value::Byte(1));
    let special = flag("Special");
    let player = MOBS.get()?.by_uuid(world, &uuid);
    let mut events = Vec::new();
    let (stat, extra) = match machine {
        Machine::Enchanter => {
            let Some(Value::Compound(result)) = data.get("HeldItem") else {
                return None;
            };
            let template = matches!(result.get("id"), Some(Value::String(id)) if matches!(id.as_str(),
                "create_enchantment_industry:enchanting_template" | "create_enchantment_industry:super_enchanting_template"));
            events.push(if template {
                SIGIL_FORGING
            } else {
                BLAZING_ENCHANTMENT
            });
            if special && treasure(result) {
                events.push(PROBABILITY_SPIKE);
            }
            (ENCHANT, special)
        }
        Machine::Forger => {
            if special && flag("OverCap") {
                events.push(TRANSCENDENT_OVERCLOCK);
            }
            if special && flag("Conflicting") {
                events.push(PARADOX_FUSION);
            }
            events.push(
                match active.get("Operation").or_else(|| prior.get("ForgingMode")) {
                    Some(Value::Int(1)) => SIGIL_CASTING,
                    Some(Value::Int(2)) => MAGIC_UNBINDING,
                    _ => BLAZING_FUSION,
                },
            );
            (FORGE, special)
        }
        Machine::Classic => {
            if flag("Transcendent") {
                events.push(TRANSCENDENT_OVERCLOCK);
            }
            (CLASSIC_ENCHANT, flag("Transcendent"))
        }
    };
    let mut stats = vec![(stat, record(data, stat, player.is_some()))];
    if extra {
        stats.push((SUPER_ENCHANT, record(data, SUPER_ENCHANT, player.is_some())));
    }
    Some(Credit {
        player: player?,
        uuid,
        stats,
        events,
    })
}
