//! Track casing interactions, collision and presentation.
mod render;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, BlockUpdate, Content, ContentEvent, World},
    entities::Entity,
    interaction::{self, BlockUseResult, UseBlock},
    player_transactions::{self, BlockEntityEdit, SlotEdit},
    services::{self, create_tracks::Tracks},
    stacks, tags,
};

type Compound = std::collections::HashMap<String, Value>;

const COLLISION: &str = "railways:casing_collision";
const CASING: &str = "RailwaysCasing";
const ALTERNATE: &str = "RailwaysAlternateCasing";
const RADIUS: i32 = 2;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    tags::require()?;
    content::require()?.require_external_nbt_events()?;
    moddedmc_api::block_displays::require()?;
    moddedmc_api::block_displays::require_static_offsets()?;
    player_transactions::require()?.require_block_drop()?;
    player_transactions::require_durable_block_overflow_give()?;
    Ok(())
}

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

fn track_shape(name: &str) -> Option<(&str, &str)> {
    let (id, properties) = name.strip_suffix(']')?.split_once('[')?;
    if !(id == "create:track" || id.starts_with("railways:track_")) || id.ends_with("monorail") {
        return None;
    }
    let shape = properties
        .split(',')
        .find_map(|pair| pair.strip_prefix("shape="))?;
    Some((id, shape))
}

fn offsets(name: &str) -> Option<Vec<(i32, i32)>> {
    let (id, shape) = track_shape(name)?;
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

fn material(data: &Compound) -> Option<&str> {
    match data.get(CASING)? {
        Value::String(material) => Some(material),
        _ => None,
    }
}

fn alternate(data: &Compound) -> bool {
    data.get(ALTERNATE) == Some(&Value::Byte(1))
}

fn active(data: &Compound) -> bool {
    material(data).is_some() && !alternate(data)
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

fn refresh_track(world: World<'_>, content: Content, position: Pos, cased: bool) {
    let Some(state) = state_at(world, position) else {
        return;
    };
    let Some(name) = content.describe_state(state) else {
        return;
    };
    let Some((id, properties)) = name.strip_suffix(']').and_then(|name| name.split_once('['))
    else {
        return;
    };
    let mut properties: Vec<_> = properties.split(',').collect();
    let present = properties.contains(&"cased=true");
    if present == cased {
        return;
    }
    if cased {
        properties.push("cased=true");
    } else {
        properties.retain(|property| *property != "cased=true");
    }
    if let Some(next) = content.state(&format!("{id}[{}]", properties.join(","))) {
        world.compare_state(position, state, next);
    }
}

pub(super) fn events(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(content) = content::require() else {
        return;
    };
    for event in events {
        if event.reason == content::UNLOADED {
            render::remove(world, event.position);
            continue;
        }
        let prev_name = if event.previous != event.state {
            content.describe_state(event.previous)
        } else {
            None
        };
        if let Some(offsets) = prev_name.as_deref().and_then(offsets) {
            refresh(world, content, event.position, &offsets, false);
        }
        let Some(offsets) = content
            .describe_state(event.state)
            .and_then(|name| offsets(&name))
        else {
            if prev_name
                .as_deref()
                .is_some_and(|name| track_shape(name).is_some())
            {
                render::remove(world, event.position);
            }
            continue;
        };
        let saved = world
            .entity_snapshot(event.position)
            .and_then(|saved| fastnbt::from_bytes::<Compound>(&saved.nbt).ok());
        let cased = saved.as_ref().is_some_and(active);
        refresh_track(world, content, event.position, cased);
        refresh_render(world, content, event.position, saved.as_ref());
        if cased {
            refresh(world, content, event.position, &offsets, true);
        }
    }
}

pub(super) fn use_block(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    let content = content::require().ok()?;
    let state = content.describe_state(context.state)?;
    let offsets = offsets(&state)?;
    let player = context.player.filter(|player| player.may_build())?;
    let selected = player.player_selected_slot()?;
    let hand = if context.main_hand { selected } else { 40 };
    let world = context.world;
    let position = context.position;
    let saved = world.entity_snapshot(position)?;
    let mut data: Compound = fastnbt::from_bytes(&saved.nbt).ok()?;
    let current = match data.get(CASING) {
        Some(Value::String(item)) => Some(item.clone()),
        _ => None,
    };
    let success = if context.with_item {
        let Some(old_stack) = context.stack.read() else {
            // Railways-owned tracks must explicitly request the default empty-hand
            // callback; passing here skips it and prevents casing removal.
            return (context.main_hand && current.is_some())
                .then_some(BlockUseResult::TryEmptyHand);
        };
        let mut stack: Compound = fastnbt::from_bytes(&old_stack).ok()?;
        let Value::String(item) = stack.get("id")? else {
            return None;
        };
        if !is_casing(content, item) {
            return None;
        }
        if current.as_ref() == Some(item) {
            let ascending = state.split([',', ']', '[']).any(|property| {
                matches!(property, "shape=ae" | "shape=aw" | "shape=an" | "shape=as")
            });
            let alternate = !ascending && active(&data);
            data.insert(ALTERNATE.into(), Value::Byte(i8::from(alternate)));
            world.compare_entity(position, &saved, &fastnbt::to_bytes(&data).ok()?)
        } else {
            data.insert(CASING.into(), Value::String(item.clone()));
            let replacement = fastnbt::to_bytes(&data).ok()?;
            if context.creative {
                world.compare_entity(position, &saved, &replacement)
            } else {
                let Value::Int(count) = stack.get_mut("count")? else {
                    return None;
                };
                if *count < 1 {
                    return Some(BlockUseResult::Fail);
                }
                *count -= 1;
                let remaining = if *count == 0 {
                    Vec::new()
                } else {
                    fastnbt::to_bytes(&stack).ok()?
                };
                if let Some(current) = current {
                    replace_casing(
                        world,
                        player,
                        SlotEdit {
                            slot: hand,
                            expected: &old_stack,
                            replacement: &remaining,
                        },
                        BlockEntityEdit {
                            position,
                            expected: &saved,
                            replacement: &replacement,
                        },
                        &current,
                    )?
                } else {
                    context.compare_hand_block(&old_stack, &remaining, &saved, &replacement)
                }
            }
        }
    } else {
        let current = current?;
        if player.player_inventory_stack(hand).is_some() {
            return None;
        }
        data.remove(CASING);
        data.remove(ALTERNATE);
        let replacement = fastnbt::to_bytes(&data).ok()?;
        if context.creative {
            world.compare_entity(position, &saved, &replacement)
        } else {
            player_transactions::require_durable_block_overflow_give()
                .ok()?
                .give_block(
                    world,
                    player,
                    &item_stack(&current, 1)?,
                    BlockEntityEdit {
                        position,
                        expected: &saved,
                        replacement: &replacement,
                    },
                )
        }
    };
    if success {
        let cased = active(&data);
        refresh_track(world, content, position, cased);
        refresh_render(world, content, position, Some(&data));
        refresh(world, content, position, &offsets, cased);
    }
    Some(if success {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    })
}

fn refresh_render(world: World<'_>, content: Content, pos: Pos, data: Option<&Compound>) {
    if let Some(track) = state_at(world, pos) {
        render::refresh(
            world,
            content,
            pos,
            track,
            data.and_then(material),
            data.is_some_and(alternate),
        );
    }
}

fn is_casing(content: Content, item: &str) -> bool {
    let Some(state) = content.state(item) else {
        return false;
    };
    let Ok(tags) = tags::require() else {
        return false;
    };
    content.block_item(state).as_deref() == Some(item)
        && !tags.contains("block", "railways:track_casing_blacklist", item)
        && (content
            .state(&format!("{item}[type=bottom,waterlogged=false]"))
            .is_some()
            || tags.contains("block", "railways:track_casing_whitelist", item))
}

fn item_stack(item: &str, count: i32) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(item.into())),
        ("count".into(), Value::Int(count)),
    ]))
    .ok()
}

fn replace_casing(
    world: World<'_>,
    player: Entity<'_>,
    hand: SlotEdit<'_>,
    block: BlockEntityEdit<'_>,
    current: &str,
) -> Option<bool> {
    let transactions = player_transactions::require().ok()?;
    let next = item_stack(current, 1)?;
    if hand.replacement.is_empty() {
        return Some(transactions.compare(
            world,
            player,
            &[SlotEdit {
                replacement: &next,
                ..hand
            }],
            Some(block),
        ));
    }
    let max_count = stacks::require().ok()?.info(&next)?.max_count;
    let output = (0..36)
        .filter(|&slot| slot != hand.slot)
        .find_map(|slot| {
            let expected = player.player_inventory_stack(slot)?;
            let saved: Compound = fastnbt::from_bytes(&expected).ok()?;
            let Value::Int(count) = saved.get("count")? else {
                return None;
            };
            if u32::try_from(*count).ok()? >= max_count
                || saved.get("id") != Some(&Value::String(current.into()))
                || saved.contains_key("components")
            {
                return None;
            }
            Some((slot, expected, item_stack(current, count + 1)?))
        })
        .or_else(|| {
            (0..36)
                .filter(|&slot| slot != hand.slot)
                .find(|&slot| player.player_inventory_stack(slot).is_none())
                .map(|slot| (slot, Vec::new(), next.clone()))
        });
    Some(if let Some((slot, expected, replacement)) = output {
        transactions.compare(
            world,
            player,
            &[
                hand,
                SlotEdit {
                    slot,
                    expected: &expected,
                    replacement: &replacement,
                },
            ],
            Some(block),
        )
    } else {
        transactions.compare_block_drop(world, player, hand, block, &next)
    })
}
