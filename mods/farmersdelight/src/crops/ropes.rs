use super::{
    BlockUseResult, Content, ContentEvent, Crop, EFFECTS, FLUIDS, HANGING, Pos, RegistrationError,
    Registry, STACKS, States, TAGS, TOMATO, UseBlock, World, at, grow, offset, states, update,
};
use moddedmc_api::{
    InterfaceUnavailable,
    abi::CollisionBox,
    block_output::CellEdit,
    block_physics,
    content::{Block, NeighborShape, Placement, State, placement},
    interaction::PlayerDestroyed,
    multi_entity_cas,
    player_transactions::{self, InventorySnapshot, SlotEdit},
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

pub(super) fn start() -> Result<(), InterfaceUnavailable> {
    placement::require()?;
    block_physics::require()?.require_connection_overrides()?;
    multi_entity_cas::require_player_removal()?;
    player_transactions::require_archive_transfers()?;
    moddedmc_api::effects::require()?.require_block_break_sound()?;
    Ok(())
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
    let invalid = RegistrationError::InvalidDefinition;
    let physics = block_physics::require().map_err(|_| invalid)?;
    physics.set(registry, ID, 0.2, 0.2, false, "minecraft:brown_carpet")?;
    let placement = placement::require().map_err(|_| invalid)?;
    // RopeBlock's support box is (7,0,7)-(9,1,9). Only the bottom center
    // supports an attachment, independently of the empty collision shape.
    const DOWN_CENTER: u8 = 1 << 6;
    // RopeBlock extends IronBarsBlock. Vanilla bars, panes and walls attach
    // to it from every horizontal side, even with an empty collision shape.
    const ALL_SIDES: u8 = 0b1111;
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
        let state = selector(bits);
        content.set_state_shapes(registry, &state, &[], &outline, None)?;
        placement.set_face_support(registry, &state, DOWN_CENTER)?;
        physics.set_connection_overrides(
            registry, &state, ALL_SIDES, ALL_SIDES, ALL_SIDES, ALL_SIDES,
        )?;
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
        // tieToRopeAndWalls tests instanceof IronBarsBlock. The target
        // game also uses that class for waxed and weathering copper bars.
        || matches!(
            name.as_str(),
            "minecraft:iron_bars"
                | "minecraft:copper_bars"
                | "minecraft:exposed_copper_bars"
                | "minecraft:weathered_copper_bars"
                | "minecraft:oxidized_copper_bars"
                | "minecraft:waxed_copper_bars"
                | "minecraft:waxed_exposed_copper_bars"
                | "minecraft:waxed_weathered_copper_bars"
                | "minecraft:waxed_oxidized_copper_bars"
        )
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
        return if args.sneaking && crate::config::get().settings.enable_rope_reeling {
            reel(args, ids).unwrap_or(BlockUseResult::Pass)
        } else {
            ring_bell(args, ids)
        };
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

fn ring_bell(args: &UseBlock<'_>, ids: &States) -> BlockUseResult {
    for dy in 1..=24 {
        let pos = offset(args.position, 0, dy, 0);
        let Some(state) = at(args.world, pos) else {
            break;
        };
        if ids.rope.contains(&Some(state)) {
            continue;
        }
        let Some(name) = super::super::CONTENT
            .get()
            .and_then(|content| content.describe_state(state))
        else {
            break;
        };
        let Some(properties) = name.strip_prefix("minecraft:bell[") else {
            break;
        };
        let direction = properties
            .trim_end_matches(']')
            .split(',')
            .find_map(|property| property.strip_prefix("facing="));
        let clockwise = match direction {
            Some("north") => 5,
            Some("east") => 3,
            Some("south") => 4,
            Some("west") => 2,
            _ => return BlockUseResult::Pass,
        };
        args.world.ring_bell(pos, state, clockwise);
        return BlockUseResult::Success;
    }
    BlockUseResult::Pass
}

fn reel(args: &UseBlock<'_>, ids: &States) -> Option<BlockUseResult> {
    let player = args.player.filter(|player| player.may_build())?;
    let _placement = EXTENDING.lock().unwrap_or_else(PoisonError::into_inner);
    if at(args.world, args.position) != Some(args.state) {
        return None;
    }
    let min_y = args.world.min_y()?;
    let mut last = args.position;
    let mut state = args.state;
    while last.y > min_y {
        let below = offset(last, 0, -1, 0);
        let next = at(args.world, below)?;
        if !ids.rope.contains(&Some(next)) {
            break;
        }
        last = below;
        state = next;
    }
    let snapshot = args.world.entity_snapshot(last)?;
    if snapshot.state != state {
        return None;
    }
    let replacement = if waterlogged(state, ids) {
        super::super::CONTENT
            .get()?
            .state("minecraft:water[level=0]")?
    } else {
        ids.air
    };
    let inventory = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(player)?;
    let (slot, after) = if args.creative {
        let slot = usize::from(inventory.selected);
        (slot, inventory.slots.get(slot)?.clone())
    } else {
        reel_slot(&inventory)?
    };
    let slots = [SlotEdit {
        slot: slot as u32,
        expected: inventory.slots.get(slot)?,
        replacement: &after,
    }];
    let cells = [CellEdit {
        position: last,
        state,
        incarnation: snapshot.incarnation,
        expected: Some(&snapshot.nbt),
        replacement_state: replacement,
        replacement: None,
    }];
    if !multi_entity_cas::require_player_removal()
        .ok()?
        .remove(args.world, player, &slots, &cells)
    {
        return None;
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_block_break_sound(
            args.world,
            [
                last.x as f64 + 0.5,
                last.y as f64 + 0.5,
                last.z as f64 + 0.5,
            ],
            state,
            moddedmc_api::abi::SOUND_BLOCKS,
            1.0,
            0.8,
        );
    }
    Some(BlockUseResult::Success)
}

fn reel_slot(inventory: &InventorySnapshot) -> Option<(usize, Vec<u8>)> {
    let stacks = STACKS.get()?;
    let rope = fastnbt::to_bytes(&serde_json::json!({"id": ID, "count": 1})).ok()?;
    let selected = usize::from(inventory.selected);
    let order = [selected, 40]
        .into_iter()
        .chain((0..36).filter(|slot| *slot != selected));
    for slot in order {
        let bytes = inventory.slots.get(slot)?;
        if bytes.is_empty() {
            continue;
        }
        let mut stack: std::collections::HashMap<String, fastnbt::Value> =
            fastnbt::from_bytes(bytes).ok()?;
        if stack.get("id") != Some(&fastnbt::Value::String(ID.to_owned())) {
            continue;
        }
        let info = stacks.info(bytes)?;
        if info.count >= info.max_count
            || stacks.matches_components(bytes, &rope, true, true) != Some(true)
        {
            continue;
        }
        stack.insert(
            "count".to_owned(),
            fastnbt::Value::Int(i32::try_from(info.count + 1).ok()?),
        );
        return Some((slot, fastnbt::to_bytes(&stack).ok()?));
    }
    let slot = inventory.slots.get(..36)?.iter().position(Vec::is_empty)?;
    Some((slot, rope))
}

fn supports_climb(state: u32, ids: &States) -> bool {
    if state == ids.air {
        return false;
    }
    if !crate::config::get()
        .farming
        .enable_tomato_vine_climbing_tagged_ropes
    {
        return ids.rope.contains(&Some(state));
    }
    super::super::CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
        .zip(TAGS.get())
        .is_some_and(|(name, tags)| {
            tags.contains("block", ROPE_TAG, name.split('[').next().unwrap_or(&name))
        })
}

fn climb_plan(
    observed: Option<u32>,
    next: u32,
    supports: impl FnOnce(u32) -> bool,
    same_below: impl FnOnce() -> bool,
) -> Option<(u32, u32)> {
    let expected = observed?;
    if expected == moddedmc_api::abi::UNLOADED_STATE
        || !supports(expected)
        || same_below()
        || next == moddedmc_api::abi::UNLOADED_STATE
    {
        return None;
    }
    Some((expected, next))
}

pub(super) fn climb(world: World<'_>, pos: Pos, kind: usize, ids: &States) {
    let above = offset(pos, 0, 1, 0);
    let plan = climb_plan(
        at(world, above),
        ids.by_age[HANGING][0],
        |state| supports_climb(state, ids),
        // The release counts consecutive blocks of the same crop type below this segment.
        || {
            (1..=2).all(|dy| {
                at(world, offset(pos, 0, -dy, 0))
                    .and_then(|state| ids.crops.get(&state))
                    .is_some_and(|crop| crop.kind == kind)
            })
        },
    );
    if let Some((expected, next)) = plan {
        // A rope with a different state or a different block may now occupy this cell.
        world.compare_transition(update(above, next), expected, None);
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

pub(super) fn feed(
    world: World<'_>,
    mut pos: Pos,
    mut expected: u32,
    mut crop: Crop,
    ids: &States,
) -> bool {
    if !can_feed(world, pos, crop, ids) {
        return false;
    }
    if crop.kind == TOMATO && crop.alternate {
        return grow(world, pos, expected, crop, 0, ids);
    }
    let mut rng = rand::rng();
    loop {
        let amount = rng.random_range(2..=5) / 2;
        if crop.age + amount <= 3 {
            grow(world, pos, expected, crop, amount, ids);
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
        expected = state;
    }
    true
}

pub(super) fn restore_after_break(world: World<'_>, event: &ContentEvent, ids: &States) {
    // The release's debug switch also restores rope after commands and other
    // non-player replacements. The host queues the event: only replace the
    // exact resulting state, never a different state written since then.
    if crate::config::get().debug.enable_tomato_rope_permanence
        && ids
            .crops
            .get(&event.previous)
            .is_some_and(|crop| crop.kind == HANGING)
        && !ids
            .crops
            .get(&event.state)
            .is_some_and(|crop| crop.kind == HANGING)
    {
        restore(world, event.position, event.state, ids);
    }
}

fn restore(world: World<'_>, pos: Pos, expected: u32, ids: &States) {
    if at(world, pos) != Some(expected) {
        return;
    }
    let configured = &crate::config::get().farming.default_tomato_vine_rope;
    let rope = if configured == ID {
        placement_state(world, pos, ids, false)
    } else {
        super::super::CONTENT
            .get()
            .and_then(|content| content.state(configured))
            .or_else(|| placement_state(world, pos, ids, false))
    };
    if let Some(rope) = rope {
        world.compare_transition(update(pos, rope), expected, None);
    }
}

// The release always returns the configured rope on player harvest,
// independently of the debug permanence switch for other replacements.
pub(super) fn player_destroyed(ctx: &PlayerDestroyed<'_>) {
    if let Some(ids) = states()
        && ids.crops.get(&ctx.state).is_some_and(|crop| {
            crop.kind == HANGING || (crop.kind == TOMATO && crop.alternate && !ctx.creative)
        })
    {
        restore(ctx.world, ctx.position, ids.air, ids);
    }
}

#[cfg(test)]
mod tests {
    use super::climb_plan;

    const UNLOADED: u32 = moddedmc_api::abi::UNLOADED_STATE;

    #[test]
    fn climb_plan_rejects_missing_or_unsupported_rope_before_height_read() {
        for observed in [None, Some(UNLOADED)] {
            assert_eq!(
                climb_plan(
                    observed,
                    9,
                    |_| panic!("unloaded target must not query support"),
                    || panic!("unloaded target must not query height"),
                ),
                None
            );
        }
        assert_eq!(
            climb_plan(
                Some(3),
                9,
                |state| {
                    assert_eq!(state, 3);
                    false
                },
                || panic!("unsupported target must not query height"),
            ),
            None
        );
    }

    #[test]
    fn climb_plan_carries_observed_eligible_state_after_height_check() {
        for observed in [3, 17] {
            let stage = std::cell::Cell::new(0);
            assert_eq!(
                climb_plan(
                    Some(observed),
                    9,
                    |state| {
                        assert_eq!(state, observed);
                        assert_eq!(stage.replace(1), 0);
                        true
                    },
                    || {
                        assert_eq!(stage.replace(2), 1);
                        false
                    },
                ),
                Some((observed, 9))
            );
            assert_eq!(stage.get(), 2);
        }
    }

    #[test]
    fn climb_plan_refuses_height_cap_and_unresolved_hanging_state() {
        assert!(climb_plan(Some(3), 9, |_| true, || true).is_none());
        assert!(climb_plan(Some(3), UNLOADED, |_| true, || false).is_none());
    }
}
