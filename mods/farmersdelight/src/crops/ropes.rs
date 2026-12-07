use super::{
    BlockUseResult, Content, ContentEvent, Crop, FLUIDS, HANGING, Pos, RegistrationError, Registry,
    States, TAGS, TOMATO, UseBlock, World, at, grow, offset, states, update,
};
use moddedmc_api::{
    abi::CollisionBox,
    content::{Block, NeighborShape, Placement, State},
};
use rand::Rng;
use serde::Deserialize;
use std::sync::{Mutex, PoisonError};

pub(crate) const ID: &str = "farmersdelight:rope";
const ROPE_TAG: &str = "farmersdelight:ropes";
static EXTENDING: Mutex<()> = Mutex::new(());
const WET: usize = 16;
const BELL: usize = 32;
const SIDES: [(i32, i32, u8, u8); 4] = [(0, -1, 2, 3), (1, 0, 5, 4), (0, 1, 3, 2), (-1, 0, 4, 5)];

fn properties(bits: usize) -> String {
    format!(
        "east={},north={},south={},tied_to_bell={},waterlogged={},west={}",
        bits & 2 != 0,
        bits & 1 != 0,
        bits & 4 != 0,
        bits & BELL != 0,
        bits & WET != 0,
        bits & 8 != 0,
    )
}

pub(super) fn selector(bits: usize) -> String {
    format!("{ID}[{}]", properties(bits))
}

fn variant(state: u32, ids: &States) -> Option<usize> {
    ids.rope.iter().position(|id| *id == Some(state))
}

pub(super) fn waterlogged(state: u32, ids: &States) -> bool {
    variant(state, ids).is_some_and(|bits| bits & WET != 0)
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let variants = std::array::from_fn::<_, 64, _>(properties);
    let models = std::array::from_fn::<_, 64, _>(|bits| {
        let geometry = (bits & 15) | ((bits & BELL) >> 1);
        if geometry == 0 {
            "farmersdelight:block/rope_post".to_owned()
        } else {
            format!("farmersdelight:block/rope_connected_{geometry:02x}")
        }
    });
    let states = std::array::from_fn::<_, 64, _>(|bits| State {
        properties: &variants[bits],
        physical: if bits & WET == 0 {
            "minecraft:weeping_vines_plant"
        } else {
            "minecraft:glow_lichen[north=true,waterlogged=true]"
        },
        model: &models[bits],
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
    )?;
    content.allow_sneak_use(registry, ID)?;
    for bits in 0..64 {
        let bounds = |min: [f64; 3], max: [f64; 3]| CollisionBox {
            min: min.map(|n| n / 16.),
            max: max.map(|n| n / 16.),
        };
        let mut outline = vec![bounds([7., 0., 7.], [9., 16., 9.])];
        let sides = [
            bounds([7., 0., 0.], [9., 16., 7.]),
            bounds([9., 0., 7.], [16., 16., 9.]),
            bounds([7., 0., 9.], [9., 16., 16.]),
            bounds([0., 0., 7.], [7., 16., 9.]),
        ];
        outline.extend(
            sides
                .into_iter()
                .enumerate()
                .filter_map(|(i, side)| (bits & (1 << i) != 0).then_some(side)),
        );
        content.set_state_shapes(registry, &selector(bits), &[], &outline, None)?;
    }
    Ok(())
}

fn block_name(state: u32) -> Option<String> {
    super::super::CONTENT
        .get()?
        .describe_state(state)
        .map(|name| name.split('[').next().unwrap_or(&name).to_owned())
}

fn ties(state: u32, sturdy: bool) -> bool {
    let Some(name) = block_name(state) else {
        return false;
    };
    let in_tag = |tag| {
        TAGS.get()
            .is_some_and(|tags| tags.contains("block", tag, &name))
    };
    name == ID
        || name == "minecraft:iron_bars"
        || name == "minecraft:glass_pane"
        || name.ends_with("_stained_glass_pane")
        || in_tag("c:glass_panes")
        || in_tag("minecraft:walls")
        || (sturdy
            && !in_tag("minecraft:leaves")
            && !in_tag("minecraft:shulker_boxes")
            && !matches!(
                name.as_str(),
                "minecraft:barrier"
                    | "minecraft:carved_pumpkin"
                    | "minecraft:jack_o_lantern"
                    | "minecraft:melon"
                    | "minecraft:pumpkin"
            ))
}

fn placement_state(world: World<'_>, pos: Pos, ids: &States, horizontal: bool) -> Option<u32> {
    let water = FLUIDS
        .get()?
        .inspect(world, pos)
        .is_some_and(|fluid| fluid.source && fluid.fluid.as_deref() == Some("minecraft:water"));
    let mut bits = if water { WET } else { 0 };
    if at(world, offset(pos, 0, 1, 0))
        .and_then(block_name)
        .as_deref()
        == Some("minecraft:bell")
    {
        bits |= BELL;
    }
    for (i, (x, z, _, opposite)) in SIDES.into_iter().enumerate() {
        let neighbor = offset(pos, x, 0, z);
        if at(world, neighbor)
            .is_some_and(|state| ties(state, horizontal && world.face_sturdy(neighbor, opposite)))
        {
            bits |= 1 << i;
        }
    }
    ids.rope[bits]
}

pub(crate) fn place(placement: Placement<'_>) -> Option<u32> {
    placement_state(
        placement.world,
        placement.position,
        states()?,
        placement.face >= 2,
    )
}

pub(crate) fn neighbor_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let ids = states()?;
    let mut bits = variant(query.state, ids)?;
    if query.direction == 1 {
        bits &= !BELL;
        if block_name(query.neighbor_state).as_deref() == Some("minecraft:bell") {
            bits |= BELL;
        }
    } else if let Some(i) = SIDES.iter().position(|side| side.2 == query.direction) {
        bits &= !(1 << i);
        if ties(query.neighbor_state, false) {
            bits |= 1 << i;
        }
    }
    ids.rope[bits]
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
        return BlockUseResult::TryEmptyHand;
    }
    if !args.player.is_some_and(|player| player.may_build()) {
        return BlockUseResult::Consume;
    }
    let _placement = EXTENDING.lock().unwrap_or_else(PoisonError::into_inner);
    if at(args.world, args.position) != Some(args.state) {
        return BlockUseResult::Consume;
    }
    let mut pos = args.position;
    let face = if args.sneaking { args.face } else { 0 };
    let (dx, dy, dz) = match face {
        0 => (0, -1, 0),
        1 => (0, 1, 0),
        2 => (0, 0, -1),
        3 => (0, 0, 1),
        4 => (-1, 0, 0),
        5 => (1, 0, 0),
        _ => return BlockUseResult::Consume,
    };
    loop {
        pos = offset(pos, dx, dy, dz);
        let Some(state) = at(args.world, pos) else {
            return BlockUseResult::Consume;
        };
        if ids.rope.contains(&Some(state)) {
            if face != 0 {
                return BlockUseResult::Consume;
            }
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
        if !replaceable || !args.place_held_block(pos, face) {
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
        && let Some(rope) = placement_state(world, event.position, ids, false)
    {
        world.write(&[update(event.position, rope)]);
    }
}
