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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct GlueBox {
    from: [f64; 3],
    to: [f64; 3],
}

impl GlueBox {
    /// Canonical native or released-template glue geometry, never arbitrary entity data.
    pub(crate) fn checked(from: [f64; 3], to: [f64; 3]) -> Option<Self> {
        from.into_iter()
            .zip(to)
            .all(|(a, b)| {
                a.is_finite()
                    && b.is_finite()
                    && a.abs() <= 30_000_001.0
                    && b.abs() <= 30_000_001.0
                    && a < b
                    && b - a <= MAX_SELECTION_DISTANCE as f64
            })
            .then_some(Self { from, to })
    }

    pub(crate) fn center(self) -> [f64; 3] {
        [
            f64::midpoint(self.from[0], self.to[0]),
            self.from[1],
            f64::midpoint(self.from[2], self.to[2]),
        ]
    }

    pub(crate) fn bounds(self) -> ([f64; 3], [f64; 3]) {
        (self.from, self.to)
    }

    pub(crate) fn within(self, size: [i32; 3]) -> bool {
        (0..3).all(|i| self.from[i] >= 0.0 && self.to[i] <= f64::from(size[i]))
    }

    pub(crate) fn is_multi(self) -> bool {
        let average = (0..3).map(|i| self.to[i] - self.from[i]).sum::<f64>() / 3.0;
        (average - 1.0).abs() >= 1.0e-5
    }

    fn crop(self, from: [f64; 3], to: [f64; 3]) -> Option<Self> {
        let intersection = Self::checked(
            std::array::from_fn(|i| self.from[i].max(from[i])),
            std::array::from_fn(|i| self.to[i].min(to[i])),
        )?;
        // SuperGlueEntity.collectCropped rejects zero thickness and a
        // single-block average extent (vanilla AABB.getSize).
        intersection.is_multi().then_some(intersection)
    }

    pub(crate) fn from_marker(entity: moddedmc_api::entities::Entity<'_>) -> Option<Self> {
        if entity.type_id() != "marker" {
            return None;
        }
        let saved = fastnbt::from_bytes::<Self>(&entity.data(ID)?).ok()?;
        let box_ = Self::checked(saved.from, saved.to)?;
        let position = entity.view()?.position;
        box_.center()
            .into_iter()
            .zip(position)
            .all(|(a, b)| (a - b).abs() <= 1.0e-7)
            .then_some(box_)
    }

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
        let position = self.center();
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

/// Capture only actual loaded native glue markers intersecting the chosen rectangle.
/// The marker point may be outside the source volume, so search the released reach.
pub(crate) fn schematic_boxes(world: World<'_>, min: Pos, size: [i32; 3]) -> Option<Vec<GlueBox>> {
    if size.into_iter().any(|n| !(1..=151).contains(&n))
        || size.into_iter().map(i64::from).product::<i64>() > 65_536
    {
        return None;
    }
    let entities = ENTITIES.get()?;
    entities
        .require_extension(moddedmc_api::entities::EntitiesExtension::Carriers)
        .ok()?;
    let from = coords(min).map(f64::from);
    let to = std::array::from_fn(|i| from[i] + f64::from(size[i]));
    let distance = MAX_SELECTION_DISTANCE as f64;
    let mut result = Vec::new();
    for id in entities.entities_matching(
        world,
        from.map(|n| n - distance),
        to.map(|n| n + distance),
        -1,
        0,
    ) {
        if let Some(cropped) = entities
            .with_entity(world, id, GlueBox::from_marker)
            .flatten()
            .and_then(|box_| box_.crop(from, to))
        {
            // Bounded typed authoring payload, not silently truncated.
            if result.len() >= 256 {
                return None;
            }
            result.push(cropped.local(min));
        }
    }
    result.sort_by(|a, b| {
        a.from
            .into_iter()
            .chain(a.to)
            .zip(b.from.into_iter().chain(b.to))
            .map(|(one, two)| one.total_cmp(&two))
            .find(|comparison| !comparison.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Some(result)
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

pub fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    if !context.player.is_some_and(|player| player.may_build()) {
        return UseResult::Fail;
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
