//! Create 6.0.10's SuperGlueEntity and SuperGlueSelectionHelper.

use std::collections::{HashMap, HashSet, VecDeque};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::CARRIER_MARKER,
    content::World,
    interaction::{UseOnBlock, UseResult},
    items::Item,
};
use serde::{Deserialize, Serialize};

use crate::{
    ENTITIES, ITEMS,
    contraption::{BlockMovement, BlockMovementChecks, StructureTransform},
    kinetics::{FACES, offset},
    states,
};

pub const ID: &str = "create:super_glue";
const MAX_SELECTION_DISTANCE: i64 = 25;

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
    items.add_item(
        registry,
        &Item {
            id: ID,
            display_name: "Super Glue",
            carrier: "minecraft:shears",
            model: "create:item/super_glue",
        },
    )?;
    items.item_durability(registry, ID, crate::release_tool_properties::SUPER_GLUE)
}

fn coords(pos: Pos) -> [i32; 3] {
    [pos.x, pos.y, pos.z]
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct GlueBox {
    from: [f64; 3],
    to: [f64; 3],
}

impl GlueBox {
    fn span(a: Pos, b: Pos) -> Self {
        let (a, b) = (coords(a), coords(b));
        Self {
            from: std::array::from_fn(|i| f64::from(a[i].min(b[i]))),
            to: std::array::from_fn(|i| f64::from(a[i].max(b[i])) + 1.0),
        }
    }

    fn contains(self, pos: Pos) -> bool {
        coords(pos).into_iter().enumerate().all(|(i, n)| {
            let center = f64::from(n) + 0.5;
            self.from[i] <= center && center < self.to[i]
        })
    }

    fn include(&mut self, pos: Pos) {
        for (i, n) in coords(pos).map(f64::from).into_iter().enumerate() {
            self.from[i] = self.from[i].min(n);
            self.to[i] = self.to[i].max(n + 1.0);
        }
    }

    pub(crate) fn local(self, anchor: Pos) -> Self {
        let anchor = coords(anchor).map(f64::from);
        Self {
            from: std::array::from_fn(|i| self.from[i] - anchor[i]),
            to: std::array::from_fn(|i| self.to[i] - anchor[i]),
        }
    }

    fn spawn(self, world: World<'_>) -> Option<i32> {
        let position = [
            f64::midpoint(self.from[0], self.to[0]),
            self.from[1],
            f64::midpoint(self.from[2], self.to[2]),
        ];
        let data = fastnbt::to_bytes(&self).ok()?;
        ENTITIES
            .get()?
            .spawn_carrier(world, CARRIER_MARKER, position, ID, &data)
    }

    fn transformed(self, transform: StructureTransform) -> Self {
        let a = transform.apply(self.from.map(|n| n as i32));
        let b = transform.apply(self.to.map(|n| (n - 1.0) as i32));
        Self::span(a, b)
    }

    pub fn place(self, world: World<'_>, transform: StructureTransform) -> Option<i32> {
        self.transformed(transform).spawn(world)
    }
}

#[derive(Default)]
pub struct GlueScan {
    sections: HashSet<[i32; 3]>,
    markers: HashMap<i32, GlueBox>,
    used: HashSet<i32>,
}

impl GlueScan {
    pub fn is_glued(&mut self, world: Option<World<'_>>, pos: Pos, adjacent: Pos) -> bool {
        let (Some(world), Some(entities)) = (world, ENTITIES.get()) else {
            return false;
        };
        let section = coords(pos).map(|n| n.div_euclid(16));
        if self.sections.insert(section) {
            // Markers have point bounds. Include every origin of a selection touching this section.
            let min = section.map(|n| f64::from(n * 16 - MAX_SELECTION_DISTANCE as i32));
            let max = section.map(|n| f64::from(n * 16 + 16 + MAX_SELECTION_DISTANCE as i32));
            for id in entities.entities_matching(world, min, max, -1, 0) {
                if self.markers.contains_key(&id) {
                    continue;
                }
                if let Some(box_) = entities
                    .with_entity(world, id, |entity| {
                        if entity.type_id() != "marker" {
                            return None;
                        }
                        fastnbt::from_bytes::<GlueBox>(&entity.data(ID)?).ok()
                    })
                    .flatten()
                {
                    self.markers.insert(id, box_);
                }
            }
        }
        if let Some((&id, _)) = self
            .markers
            .iter()
            .filter(|(_, glue)| glue.contains(pos) && glue.contains(adjacent))
            .min_by_key(|&(id, _)| (!self.used.contains(id), *id))
        {
            self.used.insert(id);
            true
        } else {
            false
        }
    }

    pub fn capture(
        self,
        anchor: Pos,
        positions: impl Iterator<Item = Pos> + Clone,
    ) -> (Vec<GlueBox>, Vec<i32>) {
        let mut used: Vec<_> = self.used.into_iter().collect();
        used.sort_unstable();
        let boxes = used
            .iter()
            .filter_map(|id| {
                let original = self.markers[id];
                let mut inside = positions.clone().filter(|pos| original.contains(*pos));
                let first = inside.next()?;
                let mut cropped = GlueBox::span(first, inside.next()?);
                for pos in inside {
                    cropped.include(pos);
                }
                Some(cropped.local(anchor))
            })
            .collect();
        (boxes, used)
    }
}

pub fn discard(world: World<'_>, id: i32) {
    if let Some(entities) = ENTITIES.get() {
        entities.with_entity(world, id, |entity| entity.discard());
    }
}

fn search_glue_group(world: World<'_>, checks: &BlockMovementChecks, start: Pos, end: Pos) -> bool {
    let area = GlueBox::span(start, end);
    let mut visited = HashSet::from([start]);
    let mut frontier = VecDeque::from([start]);
    while let Some(current) = frontier.pop_front() {
        if current == end {
            return true;
        }
        let Some(BlockMovement::Movable(block)) = checks.classify(world, current) else {
            continue;
        };
        for (face, step) in FACES.into_iter().enumerate() {
            let adjacent = offset(current, step);
            if !area.contains(adjacent) || visited.contains(&adjacent) {
                continue;
            }
            if let Some(BlockMovement::Movable(neighbor)) = checks.classify(world, adjacent)
                && !block.is_not_supportive(face as u8)
                && !neighbor.is_not_supportive(face as u8 ^ 1)
            {
                visited.insert(adjacent);
                frontier.push_back(adjacent);
            }
        }
    }
    false
}

#[derive(Deserialize, Serialize)]
struct Selection {
    world: usize,
    from: [i32; 3],
}

pub fn targets_door(
    context: &moddedmc_api::interaction::UseBlock<'_>,
    content: moddedmc_api::content::Content,
) -> bool {
    context.with_item
        && content
            .describe_state(context.state)
            .is_some_and(|selector| {
                selector.split_once('[').is_some_and(|(block, _)| {
                    crate::train_trapdoor::is_trapdoor(block) || crate::sliding_door::is_door(block)
                })
            })
        && context
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<fastnbt::Value>(&bytes).ok())
            .as_ref()
            .and_then(crate::processing_recipes::item_id)
            == Some(ID)
}

/// Identify only a known distinct non-Glue main hand and its exact offhand Glue.
fn offhand_matches(main: Option<&str>, borrowed: &[u8], offhand: Option<&[u8]>) -> bool {
    main.is_some_and(|item| item != ID) && !borrowed.is_empty() && offhand == Some(borrowed)
}

fn distinct_offhand_glue(
    context: &UseOnBlock<'_>,
    player: moddedmc_api::entities::Entity<'_>,
) -> bool {
    if context.item != ID
        || context.creative
        || context.sneaking
        || context.stack.count() != 1
        || player.player_inventory_item(40).as_deref() != Some(ID)
    {
        return false;
    }
    let Some(selected) = player.player_selected_slot().filter(|&slot| slot < 9) else {
        return false;
    };
    let Some(borrowed) = context.stack.read() else {
        return false;
    };
    let main = player.player_inventory_item(selected);
    let offhand = player.player_inventory_stack(40);
    offhand_matches(main.as_deref(), &borrowed, offhand.as_deref())
}

/// Released SuperGlueItem cancels the clicked block's use, not the item use,
/// unless the selected face is glueable Chassis. Ordinary distinct offhand
/// Glue can suppress block use but cannot run the main-hand-only selection. The prior
/// selected-main-hand admission and its other boundaries remain unchanged.
pub(crate) fn pre_use(context: &UseOnBlock<'_>) -> Option<UseResult> {
    let player = context.player?;
    if player.may_build() && distinct_offhand_glue(context, player) {
        return (!crate::chassis::glueable_face(context.world, context.position, context.face)?)
            .then_some(UseResult::SkipBlockUse);
    }
    if context.item != ID
        || context.creative
        || context.sneaking
        || context.stack.count() != 1
        || !player.may_build()
    {
        return None;
    }
    let selected = player.player_selected_slot().filter(|&slot| slot < 9)?;
    let borrowed = context.stack.read()?;
    if player.player_inventory_item(40).as_deref() == Some(ID)
        || player.player_inventory_stack(selected)? != borrowed
    {
        return None;
    }
    if crate::chassis::glueable_face(context.world, context.position, context.face)?
        || !matches!(
            states()?
                .contraption_blocks
                .classify(context.world, context.position),
            Some(BlockMovement::Movable(_))
        )
    {
        return None;
    }
    Some(UseResult::SkipBlockUse)
}

pub fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    if !context.player.is_some_and(|player| player.may_build()) {
        return UseResult::Fail;
    }
    if context
        .player
        .is_some_and(|player| distinct_offhand_glue(context, player))
    {
        // The release's selection input reads only the main hand.
        return UseResult::Pass;
    }
    if context.sneaking {
        return if context.stack.set_data(&[]) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    let (world, end) = (context.world, context.position);
    let Some(states) = states() else {
        return UseResult::Fail;
    };
    let checks = &states.contraption_blocks;
    let Some(selection) = context
        .stack
        .data()
        .as_deref()
        .and_then(|bytes| fastnbt::from_bytes::<Selection>(bytes).ok())
        .filter(|selection| selection.world == world.id())
    else {
        if !matches!(checks.classify(world, end), Some(BlockMovement::Movable(_))) {
            return UseResult::Fail;
        }
        return if fastnbt::to_bytes(&Selection {
            world: world.id(),
            from: coords(end),
        })
        .is_ok_and(|data| context.stack.set_data(&data))
        {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    };
    let [x, y, z] = selection.from;
    let start = Pos { x, y, z };
    if start == end {
        context.stack.set_data(&[]);
        return UseResult::Success;
    }
    let max = MAX_SELECTION_DISTANCE;
    let deltas = coords(end)
        .into_iter()
        .zip(selection.from)
        .map(|(a, b)| i64::from(a) - i64::from(b));
    if deltas.clone().any(|d| d.abs() >= max)
        || deltas.map(|d| d * d).sum::<i64>() >= max * max
        || !search_glue_group(world, checks, start, end)
    {
        return UseResult::Fail;
    }
    let Some(id) = GlueBox::span(start, end).spawn(world) else {
        return UseResult::Fail;
    };
    if !(context.creative
        || context
            .stack
            .read()
            .and_then(|stack| crate::STACKS.get()?.damage(&stack, 1))
            .is_some_and(|nbt| context.stack.write(&nbt)))
    {
        discard(world, id);
        return UseResult::Fail;
    }
    if context.stack.count() > 0 {
        context.stack.set_data(&[]);
    }
    UseResult::Success
}

// Ordinary committed main-hand block placement only. The released hook
// removes the newly placed cell from the player's outline ray before gluing.
// A committed native observer cannot cancel placements. Admit only a ray
// whose preceding cells are actual loaded dry air and whose two adjacent
// cells have exact, ordinary full-unit outlines and colliders. No placement
// helper, partial outline, arbitrary entity NBT or invalid-ray cancellation
// is reconstructed.
struct AutomaticRay {
    approach: Vec<Pos>,
    entry_face: u8,
    support: Pos,
    support_face: u8,
}

// Reject voxel-edge/corner ties, eye-inside and reach-end ambiguity. The
// interior margin also separates admitted geometry from native and released
// floating-point ray rounding. This is not an approximate nearest-cell ray.
fn automatic_ray(
    eye: [f64; 3],
    direction: [f64; 3],
    reach: f64,
    placed: Pos,
) -> Option<AutomaticRay> {
    const MARGIN: f64 = 1.0 / 64.0;
    if !(0.0 < reach && reach <= 8.0)
        || !eye.iter().all(|v| v.is_finite() && v.abs() < 30_000_000.0)
        || !direction.iter().all(|v| v.is_finite())
    {
        return None;
    }
    if eye.iter().any(|v| {
        let fraction = *v - v.floor();
        fraction <= MARGIN || fraction >= 1.0 - MARGIN
    }) {
        return None;
    }
    let mut cell = eye.map(|v| v.floor() as i32);
    let pos = |[x, y, z]: [i32; 3]| Pos { x, y, z };
    if pos(cell) == placed {
        return None;
    }
    let mut approach = Vec::new();
    let mut entry = None;
    let mut last = 0.0;
    for _ in 0..32 {
        let current = pos(cell);
        let crossing: [f64; 3] = std::array::from_fn(|axis| {
            let speed = direction[axis];
            if speed.abs() < 1.0e-12 {
                f64::INFINITY
            } else {
                (f64::from(cell[axis] + i32::from(speed > 0.0)) - eye[axis]) / speed
            }
        });
        let axis = (0..3).min_by(|&a, &b| crossing[a].total_cmp(&crossing[b]))?;
        let t = crossing[axis];
        if !t.is_finite() || t <= last || direction[axis].abs() * (reach - t) <= MARGIN {
            return None;
        }
        for other in (0..3).filter(|&other| other != axis) {
            let at = eye[other] + direction[other] * t;
            let fraction = at - at.floor();
            if fraction <= MARGIN || fraction >= 1.0 - MARGIN {
                return None;
            }
        }
        let positive = direction[axis] > 0.0;
        cell[axis] += if positive { 1 } else { -1 };
        // Face on the cell entered by the ray, in native direction order.
        let face = match (axis, positive) {
            (0, true) => 4,
            (0, false) => 5,
            (1, true) => 0,
            (1, false) => 1,
            (2, true) => 2,
            (2, false) => 3,
            _ => return None,
        };
        if current == placed {
            return Some(AutomaticRay {
                approach,
                entry_face: entry?,
                support: pos(cell),
                support_face: face,
            });
        }
        approach.push(current);
        entry = Some(face);
        last = t;
    }
    None
}

fn full_dry_movable(
    world: World<'_>,
    pos: Pos,
    face: u8,
    selection: moddedmc_api::content::SelectionShape,
) -> Option<()> {
    let unit = moddedmc_api::abi::CollisionBox {
        min: [0.0; 3],
        max: [1.0; 3],
    };
    let properties = world.block_movement_properties(pos)?;
    if properties.replaceable
        || properties.has_block_entity
        || properties.piston_reaction != moddedmc_api::abi::PISTON_REACTION_NORMAL
        || world.fluid_id(pos)?.as_str() != "minecraft:empty"
        || world.block_entity(pos).is_some()
        || !matches!(selection.read(world, pos)?.as_slice(), [shape] if *shape == unit)
        || !matches!(world.collision_shape(pos)?.as_slice(), [shape] if *shape == unit)
        || !world.face_sturdy(pos, face)
    {
        return None;
    }
    let BlockMovement::Movable(entry) = states()?.contraption_blocks.classify(world, pos)? else {
        return None;
    };
    (entry.name.starts_with("minecraft:") && !entry.is_not_supportive(face)).then_some(())
}

pub(crate) fn automatic_placement(
    world: World<'_>,
    actor: moddedmc_api::entities::Entity<'_>,
    placed: Pos,
    state: u32,
    main_hand: bool,
) {
    let _ = automatic_placement_inner(world, actor, placed, state, main_hand);
}

fn automatic_placement_inner(
    world: World<'_>,
    actor: moddedmc_api::entities::Entity<'_>,
    placed: Pos,
    state: u32,
    main_hand: bool,
) -> Option<()> {
    if !main_hand
        || !actor.may_build()
        || moddedmc_api::mobs::require().ok()?.game_mode(actor)? != 0
        || actor.player_inventory_item(40).as_deref() != Some(ID)
        || (0..9).any(|slot| {
            actor.player_inventory_item(slot).as_deref() == Some("create:wand_of_symmetry")
        })
        || world.block_state(placed)? != state
    {
        return None;
    }
    let content = *crate::CONTENT.get()?;
    let selected = actor.player_selected_slot().filter(|&slot| slot < 9)?;
    let main_id = actor.player_inventory_item(selected)?;
    let main = actor.player_inventory_stack(selected)?;
    let stacks = *crate::STACKS.get()?;
    // The post-placement main hand still contains this ordinary block item.
    // Exhausted or replaced hands cannot establish this narrow preimage.
    if !main_id.starts_with("minecraft:")
        || content.block_item(state)? != main_id
        || !stacks.info(&main)?.block
    {
        return None;
    }
    let expected = actor.player_inventory_stack(40)?;
    let stack = fastnbt::from_bytes::<fastnbt::Value>(&expected).ok()?;
    let fastnbt::Value::Compound(root) = &stack else {
        return None;
    };
    let custom_data = match root.get("components") {
        None => false,
        Some(fastnbt::Value::Compound(components)) => {
            components.contains_key("minecraft:custom_data")
        }
        _ => return None,
    };
    if custom_data
        || crate::processing_recipes::item_id(&stack) != Some(ID)
        || stacks.info(&expected)?.count != 1
    {
        return None;
    }
    let view = actor.view()?;
    let mut eye = view.position;
    eye[1] += actor.eye_height()?;
    let (pitch, yaw) = (
        f64::from(view.pitch).to_radians(),
        -f64::from(view.yaw).to_radians(),
    );
    let direction = [
        yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    let reach = actor.attribute_value("minecraft:block_interaction_range")?;
    let ray = automatic_ray(eye, direction, reach, placed)?;
    let selection = moddedmc_api::content::require_selection_shape().ok()?;
    for pos in ray.approach {
        let name = content.describe_state(world.block_state(pos)?)?;
        if !matches!(
            name.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) || world.fluid_id(pos)?.as_str() != "minecraft:empty"
        {
            return None;
        }
    }
    // Both the real outline hit in the post-placement world and the masked
    // ray's exact next cell must agree. A full-unit adjacent outline has no
    // closer interaction override or context-dependent partial to infer.
    let end = std::array::from_fn(|axis| eye[axis] + direction[axis] * reach);
    let hit = world.outline(eye, end)?;
    if !hit.hit || hit.inside || hit.block != placed || hit.face != ray.entry_face {
        return None;
    }
    full_dry_movable(world, placed, ray.support_face ^ 1, selection)?;
    full_dry_movable(world, ray.support, ray.support_face, selection)?;
    if GlueScan::default().is_glued(Some(world), ray.support, placed) {
        return None;
    }
    let payment = stacks.damage(&expected, 1)?;
    let transactions = moddedmc_api::player_transactions::require().ok()?;
    let id = GlueBox::span(ray.support, placed).spawn(world)?;
    // Same existing marker/real item ownership discipline as manual glue:
    // discard the new marker when the canonical slot compare refuses.
    let edits = [
        moddedmc_api::player_transactions::SlotEdit {
            slot: selected,
            expected: &main,
            replacement: &main,
        },
        moddedmc_api::player_transactions::SlotEdit {
            slot: 40,
            expected: &expected,
            replacement: &payment,
        },
    ];
    if !transactions.compare(world, actor, &edits, None) {
        discard(world, id);
        return None;
    }
    Some(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod automatic_tests {
    use super::*;

    #[test]
    fn only_distinct_known_offhand_can_match_the_borrowed_glue() {
        let glue = b"marked glue";
        assert!(offhand_matches(Some("minecraft:stick"), glue, Some(glue)));
        assert!(!offhand_matches(None, glue, Some(glue)));
        assert!(!offhand_matches(Some(ID), glue, Some(glue)));
        assert!(!offhand_matches(Some("minecraft:stick"), glue, None));
        assert!(!offhand_matches(
            Some("minecraft:stick"),
            glue,
            Some(b"different glue"),
        ));
        assert!(!offhand_matches(Some("minecraft:stick"), b"", Some(b"")));
    }

    #[test]
    fn full_interior_rays_recover_the_exact_adjacent_support_face() {
        let placed = Pos { x: 4, y: 151, z: 5 };
        for (eye, direction, support, face) in [
            (
                [4.5, 151.62, 8.5],
                [0.0, 0.0, -1.0],
                Pos { x: 4, y: 151, z: 4 },
                3,
            ),
            (
                [1.5, 151.62, 5.5],
                [1.0, 0.0, 0.0],
                Pos { x: 5, y: 151, z: 5 },
                4,
            ),
            (
                [4.5, 155.5, 5.5],
                [0.0, -1.0, 0.0],
                Pos { x: 4, y: 150, z: 5 },
                1,
            ),
        ] {
            let ray = automatic_ray(eye, direction, 5.0, placed).unwrap();
            assert_eq!(ray.support, support);
            assert_eq!(ray.support_face, face);
            assert_eq!(ray.entry_face, face);
            assert!(!ray.approach.contains(&placed));
        }
    }

    #[test]
    fn unsupported_edge_inside_and_short_rays_never_select_a_support() {
        let placed = Pos { x: 4, y: 151, z: 5 };
        assert!(automatic_ray([4.0, 151.62, 8.5], [0.0, 0.0, -1.0], 5.0, placed).is_none());
        assert!(automatic_ray([4.5, 151.62, 5.5], [0.0, 0.0, -1.0], 5.0, placed).is_none());
        assert!(automatic_ray([4.5, 151.62, 8.5], [0.0, 0.0, -1.0], 3.5, placed).is_none());
        assert!(automatic_ray([4.5, 151.62, 8.5], [0.0, 0.0, 1.0], 5.0, placed).is_none());
    }
}
