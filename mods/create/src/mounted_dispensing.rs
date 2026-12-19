//! Create 6.0.10 DropperMovementBehaviour and default mounted dispensing.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{Pos, containers::NO_FACE, content::World, effects::SOUND_BLOCKS};
use serde::{Deserialize, Serialize};

use crate::{
    CONTAINERS, DIRECTIONS, EFFECTS, STACKS,
    belt_inventory::{count, with_count},
    collider::Frame,
    contraption::{Blocks, PaletteEntry},
    filtering::same_item,
    kinetics::{FACES, offset},
    portable_storage,
    processing_recipes::item_id,
};

type Tag = HashMap<String, Value>;

pub(crate) fn is_dispensing_storage(id: &str) -> bool {
    matches!(id, "minecraft:dispenser" | "minecraft:dropper")
}

/// The nine private slots are not part of GetAllItems. Refuse a still-powered
/// native block rather than transferring a pending stationary dispenser tick.
pub(crate) fn capture(world: World<'_>, pos: Pos, entry: &PaletteEntry) -> Option<Tag> {
    if entry.properties.get("triggered").map(String::as_str) != Some("false") {
        return None;
    }
    let mut tag: Tag = fastnbt::from_bytes(&world.block_entity(pos)?).ok()?;
    if !matches!(tag.get("id"), Some(Value::String(id)) if id == &entry.name)
        || [
            "LootTable",
            "LootTableSeed",
            "PumpkinCustomData",
            "BukkitValues",
        ]
        .into_iter()
        .any(|key| tag.contains_key(key))
    {
        return None;
    }
    if let Some(value) = tag.get("Items") {
        let Value::List(items) = value else {
            return None;
        };
        let mut occupied = [false; 9];
        for item in items {
            let seen = occupied.get_mut(slot(item)?)?;
            if std::mem::replace(seen, true) || item_id(item).is_none() || count(item) <= 0 {
                return None;
            }
        }
    }
    for key in ["x", "y", "z"] {
        tag.remove(key);
    }
    Some(tag)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Actor {
    index: u32,
    first_movement: bool,
}

impl Actor {
    pub(crate) fn new(index: u32) -> Self {
        Self {
            index,
            first_movement: true,
        }
    }

    pub(crate) fn tick(
        &mut self,
        world: World<'_>,
        body: &mut Blocks,
        before: Frame,
        after: Frame,
    ) {
        let index = self.index as usize;
        let Some(block) = body.block_list.get(index) else {
            return;
        };
        let Some(entry) = body.palette.get(block.palette_index()) else {
            return;
        };
        if !is_dispensing_storage(&entry.name) || body.disabled_actors.disables(&entry.name) {
            return;
        }
        let dropper = entry.name == "minecraft:dropper";
        let Some(face) = entry.properties.get("facing").and_then(|name| {
            DIRECTIONS
                .iter()
                .position(|direction| name.as_str() == *direction)
        }) else {
            return;
        };
        let local = block.local_pos().map(|n| f64::from(n) + 0.5);
        let old = before.to_world(local);
        let new = after.to_world(local);
        let motion = std::array::from_fn(|i| new[i] - old[i]);
        let at = new.map(|n| n.floor() as i32);
        if old.map(|n| n.floor() as i32) == at
            && !(self.first_movement && motion.iter().any(|n| n.abs() > 1.0e-9))
        {
            return;
        }
        self.first_movement = false;
        let [x, y, z] = at;
        let origin = Pos { x, y, z };
        let normal = after.to_world_direction(FACES[face].map(f64::from));
        let _ = visit(world, body, index, dropper, origin, normal, motion);
    }
}

fn slot(item: &Value) -> Option<usize> {
    let Value::Compound(fields) = item else {
        return None;
    };
    let Value::Byte(n) = fields.get("Slot")? else {
        return None;
    };
    usize::try_from(*n).ok().filter(|&n| n < 9)
}

fn private_items(body: &Blocks, index: usize) -> Option<&Vec<Value>> {
    match body.block_list.get(index)?.nbt.as_ref()?.get("Items")? {
        Value::List(items) => Some(items),
        _ => None,
    }
}

fn private_items_mut(body: &mut Blocks, index: usize) -> Option<&mut Vec<Value>> {
    match body
        .block_list
        .get_mut(index)?
        .nbt
        .as_mut()?
        .get_mut("Items")?
    {
        Value::List(items) => Some(items),
        _ => None,
    }
}

fn stack_without_slot(item: &Value, amount: i32) -> Value {
    let mut item = with_count(item, amount);
    if let Value::Compound(tag) = &mut item {
        tag.remove("Slot");
    }
    item
}

fn closest_face(normal: [f64; 3]) -> usize {
    let mut face = 0;
    let mut largest = f64::NEG_INFINITY;
    for (i, direction) in FACES.iter().enumerate() {
        let dot = (0..3)
            .map(|axis| f64::from(direction[axis]) * normal[axis])
            .sum();
        if dot > largest {
            largest = dot;
            face = i;
        }
    }
    face
}

/// Only known ordinary native tool families fall back for Dispensers here.
/// Wrapped special actions need their own release-semantic dispatcher, not a
/// ground drop that silently consumes a bucket, glow ink, bone meal, etc.
fn default_dispenser_stack(item: &Value) -> bool {
    matches!(item_id(item).and_then(|id| id.strip_prefix("minecraft:")),
        Some(path) if ["_hoe", "_pickaxe", "_axe", "_shovel"].iter().any(|suffix| path.ends_with(suffix)))
}

fn visit(
    world: World<'_>,
    body: &mut Blocks,
    index: usize,
    dropper: bool,
    origin: Pos,
    normal: [f64; 3],
    motion: [f64; 3],
) -> Option<()> {
    let stacks = STACKS.get()?;
    let mut private: Vec<(usize, Value)> = private_items(body, index)
        .into_iter()
        .flatten()
        .filter_map(|item| Some((slot(item)?, item.clone())))
        .collect();
    private.sort_unstable_by_key(|(slot, _)| *slot);
    let mut candidates = Vec::with_capacity(private.len());
    for (slot_id, mut raw) in private {
        let amount = count(&raw);
        let sample = stack_without_slot(&raw, 1);
        if amount <= 0 || (!dropper && !default_dispenser_stack(&sample)) {
            continue;
        }
        let info = stacks.info(&fastnbt::to_bytes(&sample).ok()?)?;
        if amount == 1 && info.max_count > 1 {
            // The last stackable item is a filter/exemplar. Top up with only
            // precisely matching components, from real accessible body cargo.
            let Some(refill) = portable_storage::extract_mounted(
                body,
                info.max_count as i32 - 1,
                false,
                Some(&|item: &Value| same_item(&sample, item, true)),
            ) else {
                continue;
            };
            raw = with_count(&raw, 1 + count(&refill));
            let items = private_items_mut(body, index)?;
            let item = items.iter_mut().find(|item| slot(item) == Some(slot_id))?;
            *item = raw.clone();
        }
        candidates.push((slot_id, raw));
    }
    let (slot_id, raw) = match candidates.len() {
        0 => {
            sound(world, origin, "minecraft:block.dispenser.fail");
            return Some(());
        }
        1 => candidates.pop()?,
        n => candidates.swap_remove(usize::try_from(world.random_int(n as i32)?).ok()?),
    };
    let item = fastnbt::to_bytes(&stack_without_slot(&raw, 1)).ok()?;
    if !deliver(world, origin, normal, motion, &item) {
        return Some(());
    }
    let private = private_items_mut(body, index)?;
    let i = private
        .iter()
        .position(|item| slot(item) == Some(slot_id))?;
    let remaining = count(&raw) - 1;
    if remaining == 0 {
        private.remove(i);
    } else {
        private[i] = with_count(&raw, remaining);
    }
    Some(())
}

fn deliver(world: World<'_>, pos: Pos, normal: [f64; 3], motion: [f64; 3], stack: &[u8]) -> bool {
    let Some(containers) = CONTAINERS.get() else {
        return false;
    };
    let face = closest_face(normal);
    let receiver = offset(pos, FACES[face]);
    if world.block_state(receiver).is_none() {
        return false;
    }
    if containers.at(world, receiver, NO_FACE).is_some() {
        // A present-but-full/side-blocked container never falls back to
        // spawning the item (and only a completed insert pays the source).
        return containers
            .at(world, receiver, face as u8 ^ 1)
            .and_then(|container| container.insert_stacked(stack, false))
            .is_some_and(|remainder| remainder.is_empty());
    }

    let center = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
    let mouth = std::array::from_fn(|i| center[i] + normal[i]);
    let mut at = mouth;
    at[1] -= if face < 2 { 0.125 } else { 0.15625 };
    let speed = 0.2 + 0.1 * world.random_double().unwrap_or(0.5);
    let velocity = std::array::from_fn(|i| {
        normal[i] * speed + motion[i] + 0.045 * world.random_gaussian().unwrap_or(0.0)
    });
    if !STACKS
        .get()
        .is_some_and(|api| api.spawn(world, at, velocity, stack).is_some())
    {
        return false;
    }
    sound(world, pos, "minecraft:block.dispenser.dispense");
    if let Some(effects) = EFFECTS.get() {
        effects.particles(world, "minecraft:smoke", mouth, [0.10; 3], 0.04, 10);
    }
    true
}

fn sound(world: World<'_>, pos: Pos, sound: &str) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
            sound,
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
}
