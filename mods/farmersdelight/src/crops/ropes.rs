use super::{
    BlockUseResult, Content, ContentEvent, Crop, FLUIDS, HANGING, Pos, RegistrationError, Registry,
    States, TAGS, TOMATO, UseBlock, World, at, grow, offset, states, update,
};
use moddedmc_api::content::{Block, Placement, State};
use rand::Rng;
use serde::Deserialize;
use std::sync::{Mutex, PoisonError};

pub(crate) const ID: &str = "farmersdelight:rope";
const ROPE_TAG: &str = "farmersdelight:ropes";
static EXTENDING: Mutex<()> = Mutex::new(());

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let variants = [
        ("waterlogged=false", "minecraft:weeping_vines_plant"),
        (
            "waterlogged=true",
            "minecraft:glow_lichen[north=true,waterlogged=true]",
        ),
    ];
    let states = variants.map(|(properties, physical)| State {
        properties,
        physical,
        model: "farmersdelight:block/rope_post",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0., 0., 0., 1.],
        shape: &[],
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Rope",
            entity: "",
            item_model: "farmersdelight:item/rope",
            states: &states,
        },
        Some(crate::place_block),
    )
}

fn placement_state(world: World<'_>, pos: Pos, ids: &States) -> Option<u32> {
    let water = FLUIDS
        .get()?
        .inspect(world, pos)
        .is_some_and(|fluid| fluid.source && fluid.fluid.as_deref() == Some("minecraft:water"));
    ids.rope[usize::from(water)]
}

pub(crate) fn place(placement: Placement<'_>) -> Option<u32> {
    placement_state(placement.world, placement.position, states()?)
}

pub(super) fn extend(args: &mut UseBlock<'_>, ids: &States) -> BlockUseResult {
    if !args.with_item {
        return BlockUseResult::Pass;
    }
    #[derive(Deserialize)]
    struct Held {
        id: String,
    }
    let held = args
        .stack
        .read()
        .and_then(|stack| fastnbt::from_bytes::<Held>(&stack).ok());
    if held.is_none_or(|held| held.id != ID) {
        return BlockUseResult::Pass;
    }
    let _placement = EXTENDING.lock().unwrap_or_else(PoisonError::into_inner);
    if at(args.world, args.position) != Some(args.state) {
        return BlockUseResult::Consume;
    }
    let mut pos = args.position;
    loop {
        pos = offset(pos, 0, -1, 0);
        let Some(state) = at(args.world, pos) else {
            return BlockUseResult::Consume;
        };
        if ids.rope.contains(&Some(state)) {
            continue;
        }
        let replaceable = FLUIDS
            .get()
            .and_then(|fluids| fluids.inspect(args.world, pos))
            .is_some_and(|fluid| {
                fluid.state == state
                    && fluid.replaceable
                    && fluid
                        .fluid
                        .as_deref()
                        .is_none_or(|id| id == "minecraft:water")
            });
        if !replaceable || !args.place_held_block(pos, 0) {
            return BlockUseResult::Consume;
        }
        if !args.creative {
            args.stack.shrink(1);
        }
        return BlockUseResult::Success;
    }
}

fn supports_climb(state: u32, ids: &States) -> bool {
    if state == ids.air {
        return false;
    }
    ids.rope.contains(&Some(state))
        || super::super::CONTENT
            .get()
            .and_then(|content| content.describe_state(state))
            .zip(TAGS.get())
            .is_some_and(|(name, tags)| {
                tags.contains("block", ROPE_TAG, name.split('[').next().unwrap_or(&name))
            })
}

pub(super) fn climb(world: World<'_>, pos: Pos, kind: usize, ids: &States) {
    let above = offset(pos, 0, 1, 0);
    if !at(world, above).is_some_and(|state| supports_climb(state, ids)) {
        return;
    }
    // The release counts consecutive blocks of the same crop type below this segment.
    let same_below = (1..=2).all(|dy| {
        at(world, offset(pos, 0, -dy, 0))
            .and_then(|state| ids.crops.get(&state))
            .is_some_and(|crop| crop.kind == kind)
    });
    if !same_below {
        world.write(&[update(above, ids.by_age[HANGING][0])]);
    }
}

fn can_feed(world: World<'_>, pos: Pos, crop: Crop, ids: &States) -> bool {
    if crop.age < 3 {
        return true;
    }
    for dy in 1..=2 {
        let Some(state) = at(world, offset(pos, 0, dy, 0)) else {
            return false;
        };
        if supports_climb(state, ids) {
            return true;
        }
        match ids.crops.get(&state) {
            Some(crop) if crop.kind == HANGING && crop.age < 3 => return true,
            Some(crop) if crop.kind == HANGING => {}
            _ => return false,
        }
    }
    false
}

pub(super) fn feed(world: World<'_>, mut pos: Pos, mut crop: Crop, ids: &States) -> bool {
    if !can_feed(world, pos, crop, ids) {
        return false;
    }
    if crop.kind == TOMATO && crop.alternate {
        return grow(world, pos, crop, 0, ids);
    }
    let mut rng = rand::rng();
    loop {
        let amount = rng.random_range(2..=5) / 2;
        if crop.age + amount <= 3 {
            grow(world, pos, crop, amount, ids);
            if rng.random_bool(0.3) {
                climb(world, pos, crop.kind, ids);
            }
            break;
        }
        let above = offset(pos, 0, 1, 0);
        let Some(state) = at(world, above) else { break };
        if supports_climb(state, ids) {
            climb(world, pos, crop.kind, ids);
            break;
        }
        let Some(&next) = ids
            .crops
            .get(&state)
            .filter(|next| next.kind == HANGING && can_feed(world, pos, **next, ids))
        else {
            break;
        };
        crop = next;
        pos = above;
    }
    true
}

pub(super) fn restore_after_break(world: World<'_>, event: &ContentEvent, ids: &States) {
    // This callback runs after replacement. Leave an already placed block intact.
    if event.state == ids.air
        && ids
            .crops
            .get(&event.previous)
            .is_some_and(|crop| crop.kind == HANGING)
        && at(world, event.position) == Some(ids.air)
        && let Some(rope) = placement_state(world, event.position, ids)
    {
        world.write(&[update(event.position, rope)]);
    }
}
