use std::{
    cell::RefCell,
    hash::{BuildHasher, RandomState},
};

use moddedmc_api::{
    Pos,
    content::{self, ContentEvent, World},
    effects::{self, SOUND_BLOCKS},
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
    stacks,
};
use serde::Deserialize;

pub(super) const ID: &str = "railways:generic_crossing";

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Materials {
    primary_material: Option<String>,
    secondary_material: Option<String>,
}

#[derive(Deserialize)]
struct HeldItem {
    id: String,
}

struct SuppressedDrop {
    dimension: String,
    position: Pos,
    tick: i64,
}

thread_local! {
    static SUPPRESSED_DROP: RefCell<Option<SuppressedDrop>> = const { RefCell::new(None) };
}

fn is_crossing(state: u32) -> bool {
    content::require()
        .ok()
        .and_then(|content| content.describe_state(state))
        .is_some_and(|name| name.split('[').next() == Some(ID))
}

fn suppress_drop(world: World<'_>, position: Pos) {
    let suppression = world
        .dimension_id()
        .zip(world.game_time())
        .map(|(dimension, tick)| SuppressedDrop {
            dimension: dimension.to_owned(),
            position,
            tick,
        });
    SUPPRESSED_DROP.set(suppression);
}

fn suppressed(world: World<'_>, position: Pos) -> bool {
    SUPPRESSED_DROP.with_borrow_mut(|current| {
        if current.as_ref().is_some_and(|entry| {
            entry.position == position
                && world.dimension_id() == Some(entry.dimension.as_str())
                && world.game_time() == Some(entry.tick)
        }) {
            current.take();
            true
        } else {
            false
        }
    })
}

fn track_stack(material: Option<&str>) -> Option<Vec<u8>> {
    let item = material
        .and_then(|id| id.strip_prefix("railways:"))
        .filter(|key| {
            super::materials::STANDARD
                .iter()
                .any(|material| material.key == *key)
        })
        .map_or_else(
            || "create:track".to_owned(),
            |key| format!("railways:track_{key}"),
        );
    fastnbt::to_bytes(&fastnbt::nbt!({ "id": item, "count": 1i32 })).ok()
}

fn saved_items(world: World<'_>, position: Pos) -> Option<[Vec<u8>; 2]> {
    let materials: Materials = fastnbt::from_bytes(&world.entity(position)?).ok()?;
    Some([
        track_stack(materials.primary_material.as_deref())?,
        track_stack(materials.secondary_material.as_deref())?,
    ])
}

pub(super) fn player_will_destroy(context: &PlayerWillDestroy<'_>) {
    if is_crossing(context.state) {
        if context.creative {
            suppress_drop(context.world, context.position);
        } else {
            suppressed(context.world, context.position);
        }
    }
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    if matches!(
        event.reason,
        content::UNLOADED | content::MOVED_STATE_CHANGED
    ) || !is_crossing(event.previous)
        || is_crossing(event.state)
        || suppressed(world, event.position)
    {
        return;
    }
    let (Ok(stacks), Some(items)) = (stacks::require(), saved_items(world, event.position)) else {
        return;
    };
    let center = [event.position.x, event.position.y, event.position.z].map(|v| f64::from(v) + 0.5);
    for item in items {
        stacks.spawn(world, center, [0.0, 0.125, 0.0], &item);
    }
}

pub(super) fn use_block(context: &mut UseBlock<'_>) -> BlockUseResult {
    if !context.with_item || !is_crossing(context.state) {
        return BlockUseResult::Pass;
    }
    let wrench = context
        .stack
        .read()
        .and_then(|stack| fastnbt::from_bytes::<HeldItem>(&stack).ok())
        .is_some_and(|stack| stack.id == "create:wrench");
    if !wrench {
        return BlockUseResult::Pass;
    }
    if !context.sneaking {
        return BlockUseResult::Success;
    }
    let (Some(_), Some(items)) = (
        context.player.filter(|player| player.may_build()),
        saved_items(context.world, context.position),
    ) else {
        return BlockUseResult::Fail;
    };
    suppress_drop(context.world, context.position);
    let removed = context.world.destroy(context.position, false);
    suppressed(context.world, context.position);
    if !removed {
        return BlockUseResult::Fail;
    }
    let pos = context.position;
    let coords = [pos.x, pos.y, pos.z];
    let center = coords.map(|v| f64::from(v) + 0.5);
    if !context.creative {
        for item in items {
            if !context.give(&item)
                && let Ok(stacks) = stacks::require()
            {
                stacks.spawn(context.world, center, [0.0, 0.125, 0.0], &item);
            }
        }
    }
    if let Ok(effects) = effects::require() {
        let sample = (RandomState::new().hash_one(coords) >> 48) as u16;
        let pitch = 0.75 * (0.5 + 0.5 * f32::from(sample) / 65_536.0);
        for sound in [
            "minecraft:entity.item.pickup",
            "minecraft:block.netherite_block.hit",
        ] {
            effects.play_sound(context.world, center, sound, SOUND_BLOCKS, 0.25, pitch);
        }
    }
    BlockUseResult::Success
}
