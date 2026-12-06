//! The invisible collision slabs alongside cased tracks.
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::{self, BlockUpdate, Content, ContentEvent, World},
    interaction::{self, BlockUseResult, UseBlock},
    services::{self, create_tracks::Tracks},
};

type Compound = std::collections::HashMap<String, Value>;

const COLLISION: &str = "railways:casing_collision";
const CASING: &str = "RailwaysCasing";
const ALTERNATE: &str = "RailwaysAlternateCasing";
const RADIUS: i32 = 2;

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
    tracks: Tracks,
) -> Result<(), RegistrationError> {
    content.on_random_tick(registry, &[COLLISION], orphan_tick)?;
    // SAFETY: both callbacks preserve the host's synchronous borrowed handles.
    if !unsafe { tracks.add_track_fixture(track_use, track_events) } {
        return Err(RegistrationError::InvalidDefinition);
    }
    Ok(())
}

unsafe extern "C" fn track_use(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    event: *const abi::UseBlock,
) -> i32 {
    // SAFETY: Create forwards the same live host block-use borrows.
    unsafe {
        interaction::dispatch_block_use(world, player, stack, event, |context| {
            use_block(context).unwrap_or(BlockUseResult::Pass)
        })
    }
}

unsafe extern "C" fn track_events(
    raw: abi::WorldRef,
    _: u64,
    batch: *const abi::ContentEvent,
    count: usize,
) {
    if count == 0 || batch.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: Create forwards the same live world and event slice from its tick.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                events(world, std::slice::from_raw_parts(batch, count));
            })
        }
    });
}

fn state_at(world: World<'_>, position: Pos) -> Option<u32> {
    let mut state = [content::UNLOADED_STATE];
    (world.read(&[position], &mut state) && state[0] != content::UNLOADED_STATE).then_some(state[0])
}

fn offset(position: Pos, x: i32, z: i32) -> Pos {
    Pos {
        x: position.x + x,
        z: position.z + z,
        ..position
    }
}

fn offsets(name: &str) -> Option<Vec<(i32, i32)>> {
    let (id, properties) = name.strip_suffix(']')?.split_once('[')?;
    if !(id == "create:track" || id.starts_with("railways:track_")) || id.ends_with("monorail") {
        return None;
    }
    let shape = properties
        .split(',')
        .find_map(|pair| pair.strip_prefix("shape="))?;
    let wide = id.ends_with("_wide");
    let radius = if wide { RADIUS } else { 1 };
    let offsets = match shape {
        "xo" | "te" | "tw" | "ae" | "aw" => (1..=radius).flat_map(|i| [(0, i), (0, -i)]).collect(),
        "zo" | "tn" | "ts" | "an" | "as" => (1..=radius).flat_map(|i| [(i, 0), (-i, 0)]).collect(),
        "pd" | "nd" => {
            let sign = if shape == "pd" { 1 } else { -1 };
            let mut diagonal = vec![(sign, 0), (sign, -1), (0, 1), (-sign, 1)];
            if wide {
                diagonal.extend([(2 * sign, -1), (-sign, 2)]);
            }
            diagonal
        }
        "cr_o" => (-radius..=radius)
            .flat_map(|x| (-radius..=radius).map(move |z| (x, z)))
            .filter(|&offset| offset != (0, 0))
            .collect(),
        _ => return None,
    };
    Some(offsets)
}

fn active(data: &Compound) -> bool {
    matches!(data.get(CASING), Some(Value::String(_)))
        && data.get(ALTERNATE) != Some(&Value::Byte(1))
}

fn place_collision(world: World<'_>, content: Content, position: Pos) {
    let Some(before) = state_at(world, position) else {
        return;
    };
    let fluid = world.fluid_id(position);
    let water = fluid.as_deref() == Some("minecraft:water");
    if !world
        .block_movement_properties(position)
        .is_some_and(|props| props.replaceable)
        || !matches!(
            fluid.as_deref(),
            Some("minecraft:empty" | "minecraft:water")
        )
    {
        return;
    }
    if let Some(state) = content.state(&format!("{COLLISION}[waterlogged={water}]")) {
        world.compare_transition(
            BlockUpdate {
                position,
                state,
                flags: content::UPDATE_ALL,
            },
            before,
            None,
        );
    }
}

fn orphan_tick(world: World<'_>, position: Pos, state: u32) {
    let Ok(content) = content::require() else {
        return;
    };
    for x in -RADIUS..=RADIUS {
        for z in -RADIUS..=RADIUS {
            if (x, z) == (0, 0) {
                continue;
            }
            let rail = offset(position, -x, -z);
            let Some(track_state) = state_at(world, rail) else {
                return;
            };
            if content
                .describe_state(track_state)
                .and_then(|name| offsets(&name))
                .is_some_and(|offsets| offsets.contains(&(x, z)))
                && world
                    .entity_snapshot(rail)
                    .and_then(|saved| fastnbt::from_bytes::<Compound>(&saved.nbt).ok())
                    .is_some_and(|data| active(&data))
            {
                return;
            }
        }
    }
    let replacement = if world.fluid_id(position).as_deref() == Some("minecraft:water") {
        "minecraft:water"
    } else {
        "minecraft:air"
    };
    if let Some(next) = content.state(replacement) {
        world.compare_transition(
            BlockUpdate {
                position,
                state: next,
                flags: content::UPDATE_ALL,
            },
            state,
            None,
        );
    }
}

fn refresh(world: World<'_>, content: Content, position: Pos, offsets: &[(i32, i32)], cased: bool) {
    for &(x, z) in offsets {
        let pos = offset(position, x, z);
        if cased {
            place_collision(world, content, pos);
        } else if let Some(state) = state_at(world, pos)
            && content
                .describe_state(state)
                .is_some_and(|name| name.starts_with("railways:casing_collision["))
        {
            orphan_tick(world, pos, state);
        }
    }
}

pub(super) fn events(world: World<'_>, events: &[ContentEvent]) {
    let Ok(content) = content::require() else {
        return;
    };
    for event in events {
        if event.reason == content::UNLOADED {
            continue;
        }
        if let Some(offsets) = content
            .describe_state(event.previous)
            .and_then(|name| offsets(&name))
            && event.previous != event.state
        {
            refresh(world, content, event.position, &offsets, false);
        }
        let Some(offsets) = content
            .describe_state(event.state)
            .and_then(|name| offsets(&name))
        else {
            continue;
        };
        if world
            .entity_snapshot(event.position)
            .and_then(|saved| fastnbt::from_bytes::<Compound>(&saved.nbt).ok())
            .is_some_and(|data| active(&data))
        {
            refresh(world, content, event.position, &offsets, true);
        }
    }
}

pub(super) fn use_block(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !context.with_item {
        return None;
    }
    let content = content::require().ok()?;
    let offsets = offsets(&content.describe_state(context.state)?)?;
    let old_stack = context.stack.read()?;
    let mut stack: Compound = fastnbt::from_bytes(&old_stack).ok()?;
    let Value::String(item) = stack.get("id")? else {
        return None;
    };
    let wrench = item == "create:wrench";
    let casing = item.ends_with("_slab")
        || matches!(item.as_str(), "minecraft:snow" | "minecraft:moss_carpet");
    if !wrench && !casing || !context.player.is_some_and(|player| player.may_build()) {
        return None;
    }
    let world = context.world;
    let position = context.position;
    let saved = world.entity_snapshot(position)?;
    let mut data: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
    if wrench {
        if !data.contains_key(CASING) {
            return None;
        }
        let alternate = active(&data);
        data.insert(ALTERNATE.into(), Value::Byte(i8::from(alternate)));
    } else {
        if data.contains_key(CASING) {
            return None;
        }
        data.insert(CASING.into(), Value::String(item.clone()));
    }
    let replacement = fastnbt::to_bytes(&data).ok()?;
    let success = if wrench || context.creative {
        world.compare_entity(position, &saved, &replacement)
    } else {
        let Value::Int(count) = stack.get_mut("count")? else {
            return None;
        };
        *count -= 1;
        let remaining = if *count == 0 {
            Vec::new()
        } else {
            fastnbt::to_bytes(&stack).ok()?
        };
        context.compare_hand_block(&old_stack, &remaining, &saved, &replacement)
    };
    if success {
        refresh(world, content, position, &offsets, active(&data));
    }
    Some(if success {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}
