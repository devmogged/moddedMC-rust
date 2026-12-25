//! Create 6.0.10's stationary drill and contraption block breaking.

use std::sync::OnceLock;

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_break_progress::{BlockBreakProgress, BreakerId},
    content::{self, Block, Content, ShapeBox, State, World},
    effects::{SOUND_BLOCKS, SOUND_NEUTRAL},
    entities::{ENTITY_ITEM, Entity},
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, STACKS, STONE, StateIds, TAGS,
    belt_tunnel::{read, shift},
    collider::Frame,
    kinetics::{Be, FACES, Kind, Kinetics, face_axis, positive},
    plough, saw,
};

pub const ID: &str = "create:mechanical_drill";
const ROTATIONS: [(i16, i16); 6] = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)];
const ACTIVE_AREA_OFFSET: f64 = 0.65_f32 as f64;

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let properties: Vec<_> = DIRECTIONS
        .into_iter()
        .flat_map(|face| [false, true].map(move |wet| format!("facing={face},waterlogged={wet}")))
        .collect();
    let shapes: [[ShapeBox; 1]; 6] = std::array::from_fn(|face| {
        let axis = usize::from(face_axis(face as u8));
        let mut shape = ShapeBox {
            min: [0; 3],
            max: [16; 3],
        };
        if positive(face as u8) {
            shape.max[axis] = 12;
        } else {
            shape.min[axis] = 4;
        }
        [shape]
    });
    let states: Vec<_> = properties
        .iter()
        .enumerate()
        .map(|(i, properties)| {
            let face = i / 2;
            let (x, y) = ROTATIONS[face];
            State {
                properties,
                physical: STONE,
                model: "create:block/mechanical_drill/block",
                rotating_model: "create:block/mechanical_drill/head",
                x,
                y,
                orientation: crate::relay_orientation(face_axis(face as u8)),
                shape: &shapes[face],
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Mechanical Drill",
            entity: ID,
            item_model: "create:item/mechanical_drill",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub fn add_states(content: Content, states: &mut StateIds) {
    for (face, direction) in DIRECTIONS.into_iter().enumerate() {
        for wet in [false, true] {
            states.add(
                content,
                ID,
                &format!("facing={direction},waterlogged={wet}"),
                Some(Kind::Drill(face as u8)),
            );
        }
    }
}

fn block_pos([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}

fn breakable_block(world: World<'_>, position: Pos, state: u32) -> Option<(f32, String)> {
    let mut block = CONTENT.get()?.describe_state(state)?;
    if let Some(properties) = block.find('[') {
        block.truncate(properties);
    }
    let hardness = world.destroy_speed(position)?;
    let tags = TAGS.get()?;
    if hardness < 0.0
        || matches!(
            block.as_str(),
            "minecraft:air"
                | "minecraft:cave_air"
                | "minecraft:void_air"
                | "minecraft:water"
                | "minecraft:lava"
        )
        || tags.contains("block", "create:non_breakable", &block)
    {
        return None;
    }
    Some((hardness, block))
}

fn moving_breakable(world: World<'_>, position: Pos, saw: bool) -> Option<(f32, String)> {
    let (hardness, block) = breakable_block(world, position, read(world, position))?;
    if TAGS.get()?.contains("block", "create:tracks", &block)
        || world.collision_shape(position)?.is_empty()
        || (saw && !saw::is_sawable(&block))
    {
        return None;
    }
    Some((hardness, block))
}

pub(crate) fn can_break_moving(world: World<'_>, pos: Pos, saw: bool) -> bool {
    moving_breakable(world, pos, saw).is_some()
}

pub(crate) static BREAK_PROGRESS: OnceLock<BlockBreakProgress> = OnceLock::new();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Overlay(Option<(BreakerId, Pos)>);

impl Overlay {
    fn show(&mut self, world: World<'_>, target: Pos, progress: i32) {
        if let Some(api) = BREAK_PROGRESS.get() {
            let (id, _) = *self.0.get_or_insert_with(|| (api.allocate(), target));
            api.set_stage(world, id, target, progress as i8);
        }
    }

    pub(crate) fn clear(&mut self, world: World<'_>) {
        if let Some((id, target)) = self.0.take()
            && let Some(api) = BREAK_PROGRESS.get()
        {
            api.set_stage(world, id, target, -1);
        }
    }
}

fn hit(world: World<'_>, pos: Pos, state: u32, source: u8) {
    if let Some(effects) = EFFECTS.get() {
        let center = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5);
        effects.play_block_hit_sound(world, center, state, source, 0.25, 1.0);
    }
}

const IDLE: i32 = -1;
const LAZY_TICK_RATE: u64 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub(crate) struct Stationary {
    progress: i32,
    next_tick: i32,
    #[serde(skip)]
    pub(crate) overlay: Overlay,
}

impl Stationary {
    pub(crate) fn wake(&mut self) {
        self.next_tick = 1;
    }

    fn tick(&mut self, world: World<'_>, pos: Pos, kind: Kind, speed: f32, lazy_tick: bool) {
        if self.next_tick < 0 && lazy_tick {
            self.wake();
        }
        if speed == 0.0 || self.next_tick < 0 {
            return;
        }
        if self.next_tick > 0 {
            self.next_tick -= 1;
            return;
        }
        let (facing, saw) = match kind {
            Kind::Drill(facing) => (facing, false),
            Kind::Saw(block) if block.horizontal() => (block.facing, true),
            _ => return,
        };
        let target = shift(pos, facing);
        let state = read(world, target);
        if state == content::UNLOADED_STATE {
            return;
        }
        let Some((hardness, block)) = breakable_block(world, target, state)
            .filter(|(_, block)| !saw || saw::is_sawable(block))
        else {
            self.overlay.clear(world);
            self.progress = 0;
            self.next_tick = IDLE;
            return;
        };

        let break_speed = (speed / 100.0).abs();
        self.progress = self.progress.clamp(0, 9);
        self.progress += ((break_speed / hardness) as i32).clamp(1, 10 - self.progress);
        hit(world, pos, state, SOUND_BLOCKS);
        if self.progress < 10 {
            self.overlay.show(world, target, self.progress);
            self.next_tick = (hardness / break_speed) as i32;
            return;
        }

        finish_stationary_break(world, target, &block, saw, facing);
        self.overlay.clear(world);
        self.progress = 0;
        self.next_tick = IDLE;
    }
}

fn finish_stationary_break(world: World<'_>, target: Pos, block: &str, saw: bool, facing: u8) {
    if !saw && !block.starts_with("minecraft:") {
        let Some(properties) = world.block_movement_properties(target) else {
            // Do not roll or destroy a target that is no longer loaded.
            return;
        };
        if properties.has_block_entity {
            // The owning block may return its inventory inside the drop.
            world.destroy(target, true);
            return;
        }
    }
    // Vanilla and ordinary mod blocks retain centered, zero-velocity hopper drops.
    if break_and_drop(world, target, [0.0; 3]) && saw {
        saw::cut_tree(world, target, facing, block);
    }
}

fn destroy_and_drops(world: World<'_>, pos: Pos) -> Option<Vec<Vec<u8>>> {
    let drops = world.block_drops(pos, None)?;
    world.destroy(pos, false).then_some(drops)
}

pub(crate) fn break_and_drop(world: World<'_>, pos: Pos, motion: [f64; 3]) -> bool {
    let Some(drops) = destroy_and_drops(world, pos) else {
        return false;
    };
    if let Some(&stacks) = STACKS.get() {
        let center = [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5);
        for drop in drops {
            stacks.spawn(world, center, motion, &drop);
        }
    }
    true
}

pub(crate) fn tick(world: World<'_>, kinetics: &mut Kinetics, time: u64) {
    let lazy_tick = time.is_multiple_of(LAZY_TICK_RATE);
    let positions = kinetics.take_positions_of(crate::kinetics::KindBucket::DrillOrSaw);
    for &pos in &positions {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let kind = be.kind;
        let speed = be.get_speed();
        if !matches!(kind, Kind::Saw(block) if !block.horizontal()) {
            let breaker = be.block_breaking.get_or_insert_with(Default::default);
            let previous = *breaker;
            breaker.tick(world, pos, kind, speed, lazy_tick);
            be.dirty |= previous != *breaker;
        }
        if let Kind::Saw(block) = kind {
            let display = kinetics.saw_blades.entry(pos).or_default();
            saw::show_blade(world, pos, block, speed, display);
            crate::saw_processing::tick(world, kinetics, pos, block, speed);
        }
    }
    kinetics.recycle_positions(positions);
}

pub(crate) fn entity_inside(world: World<'_>, pos: Pos, entity: Entity<'_>, damage_type: &str) {
    if entity
        .view()
        .is_none_or(|view| view.kind & ENTITY_ITEM != 0)
    {
        return;
    }
    let Some(body) = entity.body() else {
        return;
    };
    // DrillBlock checks a full block box deflated by 0.1, including the exposed drill head.
    let coords = [pos.x, pos.y, pos.z].map(f64::from);
    if !(0..3).all(|i| body.max[i] > coords[i] + 0.1 && body.min[i] < coords[i] + 0.9) {
        return;
    }
    let speed = crate::with_world(world, |kinetics| kinetics.get(pos).map(Be::get_speed))
        .unwrap_or_default()
        .abs();
    if speed != 0.0 {
        let damage = ((speed / 16.0).min(2.0) + (speed / 32.0).min(4.0) + (speed / 64.0).min(4.0))
            .clamp(1.0, 10.0);
        entity.hurt(damage_type, damage);
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct BreakProgress {
    progress: i32,
    ticks_until_next_progress: i32,
    #[serde(skip)]
    overlay: Overlay,
}

impl BreakProgress {
    /// The number of intervening ticks is truncated before the next progress increment.
    fn tick(&mut self, world: World<'_>, target: Pos, hardness: f32, speed: f32) -> bool {
        if self.ticks_until_next_progress > 0 {
            self.ticks_until_next_progress -= 1;
            return false;
        }
        self.progress = self.progress.clamp(0, 9);
        self.progress += ((speed / hardness) as i32).clamp(1, 10 - self.progress);
        hit(world, target, read(world, target), SOUND_NEUTRAL);
        if self.progress == 10 {
            self.overlay.clear(world);
            *self = Self::default();
            return true;
        }
        self.overlay.show(world, target, self.progress);
        self.ticks_until_next_progress = (hardness / speed) as i32;
        false
    }
}

pub enum Tick {
    Travel,
    Stalled,
    Broke {
        drops: Vec<crate::contraption::ActorOutput>,
        settling: bool,
    },
}

/// An NBT compound, not a tuple: a list cannot mix the target list and a byte.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct ColumnSettle {
    last_pos: [i32; 3],
    waiting_ticks: u8,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct BlockBreakingMovementBehaviour {
    pub(crate) local: [i32; 3],
    facing: u8,
    #[serde(default)]
    pub(crate) saw: bool,
    #[serde(default)]
    plough: bool,
    #[serde(skip)]
    pub(crate) moving: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_pos: Option<[i32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    breaking_pos: Option<[i32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settling_column: Option<ColumnSettle>,
    speed: f32,
    breaker: BreakProgress,
}

impl BlockBreakingMovementBehaviour {
    pub(crate) fn block_id(&self) -> &'static str {
        if self.plough {
            crate::plough::ID
        } else if self.saw {
            crate::saw::ID
        } else {
            ID
        }
    }

    pub(crate) fn clear_overlay(&mut self, world: World<'_>) {
        self.breaker.overlay.clear(world);
    }

    pub(crate) fn disable(&mut self, world: World<'_>) {
        self.moving = false;
        self.cancel_break(world);
    }

    fn cancel_break(&mut self, world: World<'_>) {
        self.clear_overlay(world);
        self.breaking_pos = None;
        self.settling_column = None;
        self.breaker = BreakProgress::default();
    }

    pub fn new(local: [i32; 3], facing: u8, saw: bool) -> Self {
        Self {
            local,
            facing,
            saw,
            plough: false,
            moving: false,
            last_pos: None,
            breaking_pos: None,
            settling_column: None,
            speed: 0.0,
            breaker: BreakProgress::default(),
        }
    }

    pub(crate) fn plough(local: [i32; 3], facing: u8) -> Self {
        Self {
            plough: true,
            ..Self::new(local, facing, false)
        }
    }

    fn breakable(&self, world: World<'_>, pos: Pos) -> Option<(f32, String)> {
        if self.plough {
            plough::breakable(world, pos)
        } else {
            moving_breakable(world, pos, self.saw)
        }
    }

    pub fn tick(&mut self, world: World<'_>, previous: Frame, next: Frame) -> Tick {
        self.moving = false;
        let Some(step) = FACES.get(usize::from(self.facing)) else {
            return Tick::Travel;
        };
        let step = step.map(f64::from);
        let offset = if self.plough {
            plough::ACTIVE_AREA_OFFSET
        } else {
            ACTIVE_AREA_OFFSET
        };
        let point = std::array::from_fn(|i| f64::from(self.local[i]) + 0.5 + offset * step[i]);
        let (before, after) = (previous.to_world(point), next.to_world(point));
        let motion: [f64; 3] = std::array::from_fn(|i| after[i] - before[i]);
        let local_motion = next.to_local(before);
        let advance: f64 = (0..3).map(|i| (point[i] - local_motion[i]) * step[i]).sum();
        if advance < -1.0e-9 {
            self.cancel_break(world);
            self.last_pos = None;
            return Tick::Travel;
        }
        let speed = motion
            .into_iter()
            .map(|component| component * component)
            .sum::<f64>()
            .sqrt();
        if speed == 0.0 {
            return Tick::Travel;
        }

        self.moving = true;
        if let Some(mut column) = self.settling_column {
            if column.waiting_ticks > 1 {
                column.waiting_ticks -= 1;
                self.settling_column = Some(column);
                return Tick::Stalled;
            }
            self.settling_column = None;
            let aim = block_pos(column.last_pos);
            let can_resume = self.breakable(world, aim).is_some();
            if self.plough {
                plough::visit(world, aim, motion, speed);
            }
            if can_resume {
                self.breaking_pos = Some(column.last_pos);
                self.speed = block_breaking_speed(speed);
                return Tick::Stalled;
            }
        }
        let grid = after.map(|n| n.floor() as i32);
        if self.saw {
            let center = next.to_world(self.local.map(|n| f64::from(n) + 0.5));
            let [dx, dy, dz] = std::array::from_fn(|i| (after[i] - center[i]).abs());
            if dy >= dx.max(dz) {
                self.cancel_break(world);
                self.last_pos = Some(grid);
                return Tick::Travel;
            }
        }
        if self.breaking_pos.is_none() && self.last_pos.replace(grid) != Some(grid) {
            let pos = block_pos(grid);
            if self.breakable(world, pos).is_some() {
                self.breaking_pos = Some(grid);
                self.speed = block_breaking_speed(speed);
            }
            if self.plough {
                plough::visit(world, pos, motion, speed);
            }
        }
        let Some(target) = self.breaking_pos.map(block_pos) else {
            return Tick::Travel;
        };
        let Some((hardness, block)) = self.breakable(world, target) else {
            self.cancel_break(world);
            return Tick::Travel;
        };
        if !self.breaker.tick(world, target, hardness, self.speed) {
            return Tick::Stalled;
        }
        self.breaking_pos = None;
        // BlockBreakingMovementBehaviour.tickBreaker (Create 6.0.10)
        // finishes the overlay at the aim but breaks the topmost FallingBlock.
        // The subclass callback takes the old aim and the selected block's state.
        let (broken_pos, broken_block) = falling_column_target(world, target, block);
        // The Saw overrides onBlockBroken without calling the superclass.
        // Drill and Plough keep the original aim and revisit it after settling.
        let settling = !self.saw && falling_block(&broken_block);
        let snow = if self.plough && broken_block == "minecraft:snow" {
            plough::snow_drops(world, broken_pos)
        } else {
            Vec::new()
        };
        let Some(mut drops) = destroy_and_drops(world, broken_pos) else {
            return Tick::Travel;
        };
        if settling {
            self.settling_column = Some(ColumnSettle {
                last_pos: [target.x, target.y, target.z],
                waiting_ticks: 10,
            });
        }
        drops.extend(snow);
        use crate::contraption::{ActorMotion, ActorOutput};
        let relative_motion = std::array::from_fn(|i| point[i] - local_motion[i]);
        let mut broken = vec![ActorOutput::moving(
            ActorMotion {
                at: after,
                delta: motion,
            },
            drops,
        )];
        if self.saw && !saw::is_leaf(&broken_block) {
            broken.extend(
                saw::tree_positions(world, target, &broken_block).filter_map(|pos| {
                    let drops = destroy_and_drops(world, pos)?;
                    Some(ActorOutput::cut_tree(pos, after, relative_motion, drops))
                }),
            );
        }
        Tick::Broke {
            drops: broken,
            settling,
        }
    }
}

fn falling_column_target(world: World<'_>, target: Pos, initial: String) -> (Pos, String) {
    let (mut top, mut block) = (target, initial);
    for _ in 0..384 {
        let Some(y) = top.y.checked_add(1) else { break };
        let above = Pos { y, ..top };
        let Some((_, id)) =
            moving_breakable(world, above, false).filter(|(_, id)| falling_block(id))
        else {
            break;
        };
        top = above;
        block = id;
    }
    (top, block)
}

// Stock 26.3's vanilla FallingBlock family plus exact authored add-on descendants.
// brushable suspicious blocks do not inherit FallingBlock in Create's source.
fn falling_block(id: &str) -> bool {
    let Some(path) = id.strip_prefix("minecraft:") else {
        // Native gravity also includes non-FallingBlock behavior, such as
        // Alex's Guano Layer. Ported packs explicitly name Java descendants.
        return TAGS
            .get()
            .is_some_and(|tags| tags.contains("block", "moddedmc:java_falling_blocks", id));
    };
    matches!(
        path,
        "sand" | "red_sand" | "gravel" | "anvil" | "chipped_anvil" | "damaged_anvil" | "dragon_egg"
    ) || path.strip_suffix("_concrete_powder").is_some_and(|color| {
        matches!(
            color,
            "white"
                | "orange"
                | "magenta"
                | "light_blue"
                | "yellow"
                | "lime"
                | "pink"
                | "gray"
                | "light_gray"
                | "cyan"
                | "purple"
                | "blue"
                | "brown"
                | "green"
                | "red"
                | "black"
        )
    })
}

fn block_breaking_speed(speed: f64) -> f32 {
    let animation_speed = if speed < 1.0 / 512.0 {
        0
    } else {
        (speed * 1000.0 + 100.0) as i32 / 100 * 100
    };
    (animation_speed as f32 / 500.0).clamp(1.0 / 128.0, 16.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_drill_saves_the_remaining_column_wait_and_aim() {
        let mut drill = BlockBreakingMovementBehaviour::new([1, 1, 0], 5, false);
        drill.settling_column = Some(ColumnSettle {
            last_pos: [2583, 102, 2580],
            waiting_ticks: 8,
        });
        let image = fastnbt::to_bytes(&drill).expect("mounted drill must save while settling");
        let restored: BlockBreakingMovementBehaviour = fastnbt::from_bytes(&image).unwrap();
        let column = restored.settling_column.unwrap();
        assert_eq!(column.last_pos, [2583, 102, 2580]);
        assert_eq!(column.waiting_ticks, 8);
    }
}
