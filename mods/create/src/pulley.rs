//! Create 6.0.10's PulleyBlockEntity and PulleyContraption.

use std::collections::{HashSet, VecDeque};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_displays::BlockDisplay,
    content::{self, Block, BlockUpdate, Content, ShapeBox, State, UNLOADED_STATE, World},
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{
    AXES, BLOCK_DISPLAYS, CONTENT, STONE, StateIds, collider,
    contraption::{
        BlockMovement, BlockMovementChecks, Blocks, ContraptionDisplays, MAX_ASSEMBLY_DATA_BYTES,
        StructureTransform,
    },
    elevator::{self, ElevatorMotion},
    kinetics::{Kind, Kinetics, actuator_speed, offset},
};

const ID: &str = "create:rope_pulley";
const ROPE: &str = "create:rope";
const MAGNET: &str = "create:pulley_magnet";
const MAXED_ROPE_DEPTH: f32 = 200.0;
const DOWN: u8 = 0;
const UP: u8 = 1;

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let states = [0, 2].map(|axis| State {
        properties: if axis == 0 { "axis=x" } else { "axis=z" },
        physical: STONE,
        model: "create:block/rope_pulley/block",
        rotating_model: "",
        x: 0,
        y: if axis == 0 { 90 } else { 0 },
        orientation: crate::relay_orientation(axis),
        shape: &[],
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Rope Pulley",
            entity: ID,
            item_model: "create:item/rope_pulley",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    let pole = ShapeBox {
        min: [6, 0, 6],
        max: [10, 16, 10],
    };
    let magnet = [
        pole,
        ShapeBox {
            min: [3, -3, 3],
            max: [13, 2, 13],
        },
    ];
    for (id, name, model, shape) in [
        (
            ROPE,
            "Rope",
            "create:block/rope_pulley/rope",
            std::slice::from_ref(&pole),
        ),
        (
            MAGNET,
            "Pulley Magnet",
            "create:block/rope_pulley/pulley_magnet",
            magnet.as_slice(),
        ),
    ] {
        let states = [false, true].map(|wet| State {
            properties: if wet {
                "waterlogged=true"
            } else {
                "waterlogged=false"
            },
            physical: if wet {
                "minecraft:oak_stairs[waterlogged=true]"
            } else {
                STONE
            },
            model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape,
        });
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: "",
                states: &states,
            },
            None,
        )?;
    }
    Ok(())
}

pub fn add_states(content: Content, ids: &mut StateIds) {
    for axis in [0, 2] {
        ids.add(
            content,
            ID,
            &format!("axis={}", AXES[usize::from(axis)]),
            Some(Kind::Pulley(axis)),
        );
    }
    for id in [ROPE, MAGNET] {
        for wet in [false, true] {
            ids.add(content, id, &format!("waterlogged={wet}"), None);
        }
    }
}

pub fn placed_state(axis: u8) -> Option<u32> {
    CONTENT
        .get()?
        .state(&format!("{ID}[axis={}]", AXES[usize::from(axis)]))
}

fn below(pos: Pos, distance: i32) -> Pos {
    offset(pos, [0, -distance, 0])
}

fn state_at(world: World<'_>, pos: Pos) -> u32 {
    let mut state = [UNLOADED_STATE];
    world.read(&[pos], &mut state);
    state[0]
}

fn is_rope(states: &StateIds, state: u32) -> bool {
    states
        .by_id
        .get(&state)
        .is_some_and(|entry| matches!(entry.block, ROPE | MAGNET))
}

fn rope_state(id: &str, wet: bool) -> Option<u32> {
    CONTENT.get()?.state(&format!("{id}[waterlogged={wet}]"))
}

fn extension_range(world: World<'_>, pos: Pos) -> i32 {
    let limit = crate::server_settings::contraption_limits().rope_length;
    if let Some(bottom) = world.min_y() {
        return limit.min(pos.y.saturating_sub(bottom).saturating_sub(1).max(0));
    }
    // Compatibility with older hosts that only expose loaded cells.
    let (mut low, mut high) = (
        0,
        limit.min(pos.y.saturating_sub(i32::MIN).saturating_sub(1)),
    );
    while low < high {
        let span = high - low;
        let middle = low + span / 2 + span % 2;
        if state_at(world, below(pos, middle + 1)) == UNLOADED_STATE {
            high = middle - 1;
        } else {
            low = middle;
        }
    }
    low
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct PulleyData {
    running: bool,
    waiting: bool,
    initial_offset: i32,
    offset: f32,
    extension_range: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sequenced_offset_limit: Option<f64>,
    blocks: Blocks,
    #[serde(skip_serializing_if = "Option::is_none")]
    elevator: Option<ElevatorMotion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mirror_parent: Option<[i32; 3]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    rope_mirrors: Vec<[i32; 3]>,
}

struct MirrorRope {
    owner: Pos,
    // A cell appears here only if it is a real existing cable segment.
    cable: Vec<(Pos, bool)>,
}

#[derive(Clone, Debug, Default)]
pub struct RopePulley {
    pub data: PulleyData,
    pub(crate) movement_mode: crate::movement_mode::Mode,
    displays: ContraptionDisplays,
    cable_displays: [i32; 2],
    assemble_next_tick: bool,
    previous_speed: f32,
    previous_elevator_speed: f32,
}

impl RopePulley {
    pub(crate) fn restore_mode(&mut self, mode: crate::movement_mode::Mode, rpm: f32) {
        self.movement_mode = mode;
        if self.data.waiting {
            self.previous_speed = rpm;
        }
    }

    pub(crate) fn set_mode(&mut self, mode: crate::movement_mode::Mode) {
        if self.movement_mode != mode {
            self.movement_mode = mode;
            self.data.waiting = false;
        }
    }

    pub(crate) fn is_in_elevator_column(&self, pos: Pos, facing: u8) -> bool {
        self.data
            .elevator
            .as_ref()
            .is_some_and(|motion| motion.is_in_column(pos, facing))
    }

    pub(crate) fn sync_elevator_floors(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        changed: &[Pos],
    ) -> bool {
        self.floor_motion_mut()
            .is_some_and(|motion| motion.sync_floors(world, states, changed))
    }

    pub(crate) fn floor_motion_mut(&mut self) -> Option<&mut ElevatorMotion> {
        self.data.elevator.as_mut().filter(|_| self.data.running)
    }

    pub(crate) fn can_use_floor_control(
        &self,
        pulley: Pos,
        display: i32,
        player: &moddedmc_api::Player<'_>,
    ) -> bool {
        const MAX_FLOOR_REQUEST_DISTANCE: f64 = 50.0;
        if !self.displays.has_console(display) {
            return false;
        }
        let [x, y, z] = [pulley.x, pulley.y - 1, pulley.z].map(f64::from);
        let p = player.position();
        (p.x - x - 0.5).powi(2)
            + (p.y - y + f64::from(self.data.offset)).powi(2)
            + (p.z - z - 0.5).powi(2)
            <= MAX_FLOOR_REQUEST_DISTANCE.powi(2)
    }

    pub(crate) fn mounted_blocks(&mut self) -> Option<&mut Blocks> {
        self.data.running.then_some(&mut self.data.blocks)
    }

    /// At partial tick 0.5 the released interpolation is the current rope offset.
    pub(crate) fn threshold_reading(
        &self,
        world: World<'_>,
        pos: Pos,
    ) -> Option<moddedmc_api::services::create_threshold_observables::Reading> {
        let (min, _) = moddedmc_api::worldgen_lookup::require()
            .ok()?
            .height_bounds(world)?;
        (min < pos.y).then(
            || moddedmc_api::services::create_threshold_observables::Reading {
                min,
                current: pos
                    .y
                    .saturating_sub(
                        self.data
                            .offset
                            .clamp(0.0, self.data.extension_range.max(0) as f32)
                            as i32,
                    )
                    .max(min),
                max: pos.y,
            },
        )
    }

    fn assemble(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        pos: Pos,
        speed: f32,
        kinetics: &mut Kinetics,
    ) -> bool {
        let range = extension_range(world, pos);
        let is_elevator = matches!(kinetics.kind(pos), Some(Kind::Elevator(_)));
        let initial = if is_elevator {
            (1..=range)
                .take_while(|&distance| {
                    let pos = below(pos, distance);
                    states.replaceable.contains(&state_at(world, pos))
                        || world
                            .collision_shape(pos)
                            .is_some_and(|shape| shape.is_empty())
                })
                .count() as i32
        } else {
            (1..=range)
                .take_while(|&distance| is_rope(states, state_at(world, below(pos, distance))))
                .count() as i32
        };
        if !is_elevator && ((initial == 0 && speed < 0.0) || (initial >= range && speed > 0.0)) {
            return false;
        }
        let checks = &states.contraption_blocks;
        let anchor = below(pos, initial + 1);
        let mut blocks = match checks.classify(world, anchor) {
            Some(BlockMovement::Movable(entry)) => {
                let anchors = (0..=initial).map(|distance| below(pos, distance)).collect();
                let frontier = VecDeque::from([(anchor, entry)]);
                let Some((blocks, _)) =
                    checks.collect_attached(world, anchor, frontier, anchors, None)
                else {
                    return false;
                };
                blocks
            }
            Some(BlockMovement::Air) => Blocks::default(),
            Some(BlockMovement::Immovable) if speed < 0.0 => Blocks::default(),
            _ => return false,
        };
        let elevator = if is_elevator {
            let Some(motion) = ElevatorMotion::from_blocks(&blocks, anchor) else {
                return false;
            };
            if kinetics
                .iter_kind(crate::kinetics::KindBucket::Elevator)
                .any(|other| {
                    kinetics
                        .get(other)
                        .and_then(|be| be.pulley.as_ref())
                        .and_then(|pulley| pulley.data.elevator.as_ref())
                        .is_some_and(|other| motion.same_column(other))
                })
            {
                return false;
            }
            Some(motion)
        } else {
            None
        };
        if blocks.capture_entities(world, anchor, kinetics).is_none() {
            return false;
        }
        if is_elevator {
            blocks.prepare_elevator_controls();
        }
        let sources: HashSet<_> = blocks
            .positions(anchor)
            .chain((1..=initial).map(|distance| below(pos, distance)))
            .collect();
        let direction = if speed > 0.0 { DOWN } else { UP };
        if !is_elevator
            && blocks.is_colliding_with_world(
                world,
                below(anchor, if speed > 0.0 { 1 } else { -1 }),
                direction,
                &sources,
                None,
            )
        {
            return false;
        }
        let Some((air, water)) = checks.state("minecraft:air").zip(
            CONTENT
                .get()
                .and_then(|content| content.state("minecraft:water")),
        ) else {
            return false;
        };
        let Some(removals) = blocks.removals(anchor, checks) else {
            return false;
        };
        let rope_length = if is_elevator { 0 } else { initial };
        let mut remove: Vec<_> = (1..=rope_length)
            .rev()
            .map(|distance| {
                let position = below(pos, distance);
                let wet = world
                    .fluid_id(position)
                    .is_some_and(|id| id == "minecraft:water");
                BlockUpdate {
                    position,
                    state: if wet { water } else { air },
                    flags: content::UPDATE_MOVED | content::UPDATE_CLIENTS,
                }
            })
            .chain(removals)
            .collect();
        let mirrors = if is_elevator {
            Vec::new()
        } else {
            Self::capture_rope_mirrors(world, states, kinetics, &blocks, anchor, pos, initial)
        };
        remove.extend(mirrors.iter().flat_map(|mirror| {
            mirror.cable.iter().map(|&(position, wet)| BlockUpdate {
                position,
                state: if wet { water } else { air },
                flags: content::UPDATE_MOVED | content::UPDATE_CLIENTS,
            })
        }));
        let mut data = PulleyData {
            running: true,
            waiting: false,
            offset: initial as f32,
            initial_offset: initial,
            extension_range: range,
            sequenced_offset_limit: self.data.sequenced_offset_limit,
            blocks,
            elevator,
            mirror_parent: None,
            rope_mirrors: mirrors
                .iter()
                .map(|m| [m.owner.x, m.owner.y, m.owner.z])
                .collect(),
        };
        if !fastnbt::to_bytes(&data).is_ok_and(|bytes| bytes.len() <= MAX_ASSEMBLY_DATA_BYTES)
            || (!remove.is_empty() && world.write(&remove) != remove.len())
        {
            return false;
        }
        data.blocks.detach_seats(world, anchor);
        data.blocks.detach_glue(world);
        crate::contraption::detach_moved_inventories(world, &remove, kinetics);
        if let Some(motion) = &mut data.elevator {
            Self::start_mirrors(&data.blocks, anchor, pos, kinetics);
            motion.gather_all(world, states, pos.y + motion.contact_y - 1, range);
            motion.trigger_contact(world, states, motion.target, true);
            motion.report_floor(world, states, motion.target, &mut kinetics.display_links);
        }
        for mirror in mirrors {
            if let Some(be) = kinetics.get_mut(mirror.owner)
                && let Some(pulley) = &mut be.pulley
            {
                pulley.data.mirror_parent = Some([pos.x, pos.y, pos.z]);
                be.dirty = true;
            }
        }
        self.data = data;
        true
    }

    fn capture_rope_mirrors(
        world: World<'_>,
        states: &StateIds,
        kinetics: &Kinetics,
        blocks: &Blocks,
        anchor: Pos,
        pos: Pos,
        initial: i32,
    ) -> Vec<MirrorRope> {
        let occupied: HashSet<_> = blocks.positions(anchor).collect();
        let water = CONTENT
            .get()
            .and_then(|content| content.state("minecraft:water"));
        let mut mirrors: Vec<_> = occupied
            .iter()
            .filter(|block| block.y == anchor.y && !occupied.contains(&offset(**block, [0, 1, 0])))
            .filter_map(|block| {
                let owner = Pos { y: pos.y, ..*block };
                if owner == pos
                    || occupied.contains(&owner)
                    || !matches!(kinetics.kind(owner), Some(Kind::Pulley(_)))
                    || !matches!(states.kind(state_at(world, owner)), Some(Kind::Pulley(_)))
                    || !kinetics.get(owner)?.pulley.as_ref().is_some_and(|pulley| {
                        !pulley.data.running && pulley.data.mirror_parent.is_none()
                    })
                {
                    return None;
                }
                let mut cable = Vec::new();
                let mut ended = false;
                for distance in 1..=initial {
                    let at = below(owner, distance);
                    if occupied.contains(&at) {
                        return None;
                    }
                    let state = state_at(world, at);
                    if is_rope(states, state) {
                        if ended {
                            return None;
                        }
                        cable.push((at, world.fluid_id(at)? == "minecraft:water"));
                    } else {
                        // Only claim a clear, loaded column. An unrelated or
                        // discontinuous cable stays wholly outside this motion.
                        if !states.contraption_blocks.is_air(state) && Some(state) != water {
                            return None;
                        }
                        ended = true;
                    }
                }
                cable.reverse();
                Some(MirrorRope { owner, cable })
            })
            .collect();
        mirrors.sort_unstable_by_key(|m| (m.owner.x, m.owner.z));
        mirrors
    }

    fn start_mirrors(blocks: &Blocks, anchor: Pos, pos: Pos, kinetics: &mut Kinetics) {
        let occupied: HashSet<_> = blocks.positions(anchor).collect();
        for block in occupied.iter().filter(|block| block.y == anchor.y) {
            if occupied.contains(&offset(*block, [0, 1, 0])) {
                continue;
            }
            let other = Pos { y: pos.y, ..*block };
            if other != pos
                && let Some(be) = kinetics.get_mut(other)
                && matches!(be.kind, Kind::Elevator(_))
                && let Some(pulley) = &mut be.pulley
                && !pulley.data.running
                && pulley.data.mirror_parent.is_none()
            {
                pulley.data.mirror_parent = Some([pos.x, pos.y, pos.z]);
                be.dirty = true;
            }
        }
    }

    fn grid_offset(&self, offset: f32) -> i32 {
        ((offset + 0.5).floor() as i32).clamp(0, self.data.extension_range)
    }

    fn disassemble(
        &mut self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        pos: Pos,
        removed: bool,
        kinetics: &Kinetics,
    ) -> bool {
        if !self.data.running {
            return true;
        }
        let length = self.grid_offset(self.data.offset);
        let rope = if removed || self.data.elevator.is_some() {
            0
        } else {
            length
        };
        let mut cable = Vec::new();
        if !Self::settlement_cable(world, checks, pos, rope, &mut cable) {
            return false;
        }
        // A follower owns only its cable, never the platform or its cargo.
        // An unloaded follower keeps the settlement pending rather than
        // silently losing its rope. A removed follower must not grow one.
        for &[x, y, z] in &self.data.rope_mirrors {
            let follower = Pos { x, y, z };
            let state = state_at(world, follower);
            if state == UNLOADED_STATE {
                return false;
            }
            if y != pos.y || follower == pos {
                return false;
            }
            if !crate::states()
                .is_some_and(|states| matches!(states.kind(state), Some(Kind::Pulley(_))))
            {
                continue;
            }
            let Some(pulley) = kinetics.get(follower).and_then(|be| be.pulley.as_ref()) else {
                return false;
            };
            if pulley.data.mirror_parent == Some([pos.x, pos.y, pos.z])
                && !Self::settlement_cable(world, checks, follower, length, &mut cable)
            {
                return false;
            }
        }
        let transform = StructureTransform {
            incline: None,
            anchor: below(pos, length + 1),
            axis: 1,
            angle: 0.0,
        };
        if !self.data.blocks.place_with_auxiliary(
            world,
            checks,
            transform,
            None,
            collider::Frame::translated(below(pos, 1), [0.0, -f64::from(self.data.offset), 0.0]),
            &cable,
        ) {
            return false;
        }
        self.clear_displays(world, pos);
        // Rope pulleys retain their last grid offset. ElevatorPulleyBlockEntity
        // instead resets offset to -1, which the observable clamps to zero.
        let offset = if self.data.elevator.is_some() {
            0.0
        } else {
            length as f32
        };
        self.data = PulleyData {
            offset,
            extension_range: self.data.extension_range,
            ..PulleyData::default()
        };
        true
    }

    fn try_settle(
        &mut self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        pos: Pos,
        kinetics: &Kinetics,
    ) -> bool {
        if !self
            .movement_mode
            .linear(self.data.offset, self.data.initial_offset)
        {
            self.data.waiting = true;
            return false;
        }
        self.disassemble(world, checks, pos, false, kinetics)
    }

    fn hold(&mut self, world: World<'_>, pos: Pos) -> bool {
        let translation = [0.0, -f64::from(self.data.offset), 0.0];
        collider::collide_entities(
            world,
            &mut self.data.blocks,
            below(pos, 1),
            translation,
            translation,
        );
        let changed = self.update_moving_contacts(world, pos, true);
        self.show(world, pos);
        changed
    }

    fn settlement_cable(
        world: World<'_>,
        checks: &BlockMovementChecks,
        column: Pos,
        length: i32,
        output: &mut Vec<BlockUpdate>,
    ) -> bool {
        let water = CONTENT
            .get()
            .and_then(|content| content.state("minecraft:water"));
        for distance in (1..=length).rev() {
            let position = below(column, distance);
            let current = state_at(world, position);
            let wet = Some(current) == water;
            if !checks.is_air(current) && !wet {
                return false;
            }
            let Some(state) = rope_state(if distance == length { MAGNET } else { ROPE }, wet)
            else {
                return false;
            };
            output.push(BlockUpdate {
                position,
                state,
                flags: content::UPDATE_MOVED | content::UPDATE_CLIENTS,
            });
        }
        true
    }

    fn update_moving_contacts(&mut self, world: World<'_>, pos: Pos, cancelled: bool) -> bool {
        self.data.blocks.tick_moving_contacts(
            world,
            crate::mounted_contacts::Owner::RopePulley(pos),
            collider::Frame::translated(below(pos, 1), [0.0, -f64::from(self.data.offset), 0.0]),
            cancelled,
        )
    }

    pub fn clear_displays(&mut self, world: World<'_>, pos: Pos) {
        if self.data.elevator.is_none() && self.data.mirror_parent.is_none() {
            crate::mounted_contacts::clear_owner(
                world,
                crate::mounted_contacts::Owner::RopePulley(pos),
            );
        }
        self.data.blocks.clear_break_progress(world);
        self.displays.clear(world);
        if let Some(displays) = BLOCK_DISPLAYS.get() {
            for id in self.cable_displays.iter_mut() {
                if *id != 0 {
                    displays.remove(world, std::mem::take(id));
                }
            }
        }
    }

    fn show(&mut self, world: World<'_>, pos: Pos) {
        let transform = StructureTransform {
            incline: None,
            anchor: below(pos, 1),
            axis: 1,
            angle: 0.0,
        };
        self.displays.show(
            world,
            &self.data.blocks,
            transform,
            [0.0, -self.data.offset, 0.0],
        );
        self.show_cable(world, pos, self.data.offset);
    }

    fn show_cable(&mut self, world: World<'_>, pos: Pos, offset: f32) {
        let Some(displays) = BLOCK_DISPLAYS.get() else {
            return;
        };
        let length = (offset - 1.0).max(0.0);
        for ((block, y, scale), id) in [(MAGNET, offset, 1.0), (ROPE, length, length)]
            .into_iter()
            .zip(&mut self.cable_displays)
        {
            let shown = BlockDisplay {
                position: [pos.x, pos.y, pos.z].map(|coord| f64::from(coord) + 0.5),
                translation: [-0.5, -0.5 - y, -0.5],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0, scale.max(0.001), 1.0],
                transform_interpolation: 1,
                position_interpolation: 0,
                brightness: -1,
            };
            if (*id == 0 || !displays.update(world, *id, &shown))
                && let Some(state) = rope_state(block, false)
            {
                *id = displays.spawn(world, state, &shown).unwrap_or(0);
            }
        }
    }

    fn tick_elevator(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        pos: Pos,
        rpm: f32,
        links: &mut crate::display_link::Active,
    ) -> bool {
        let Some(motion) = &mut self.data.elevator else {
            return false;
        };
        let before = self.data.offset;
        let previous_target = motion.target;
        motion.update_calls(world, states);
        let top = pos.y + motion.contact_y - 1;
        let target_y = motion.reachable_target();
        let target = target_y.map_or(before.trunc(), |y| (top - y) as f32);
        let diff = target - before;
        let speed = elevator::movement_speed(rpm, diff, self.previous_elevator_speed);
        self.previous_elevator_speed = speed;
        motion.arrived = diff.abs() < 0.5;
        let delta = if motion.arrived {
            if diff.abs() > 1.0 / 128.0 {
                diff * 0.25
            } else {
                diff
            }
        } else {
            speed
        };
        let next = (before + delta).clamp(0.0, self.data.extension_range as f32);
        let (stalled, storage_changed) = self.data.blocks.tick_breakers(
            world,
            collider::Frame::translated(below(pos, 1), [0.0, -f64::from(before), 0.0]),
            collider::Frame::translated(below(pos, 1), [0.0, -f64::from(next), 0.0]),
        );
        if !stalled && next != before {
            let direction = if next < before { UP } else { DOWN };
            let shift = next.ceil() as i32 - i32::from(direction == UP);
            if !self.data.blocks.is_colliding_with_world(
                world,
                below(pos, shift + 1),
                direction,
                &HashSet::new(),
                None,
            ) {
                self.data.offset = next;
                collider::collide_elevator(
                    world,
                    &mut self.data.blocks,
                    below(pos, 1),
                    [0.0, -f64::from(before), 0.0],
                    [0.0, -f64::from(next), 0.0],
                );
            }
        }
        let floor_y = (f64::from(top) + 0.5 - f64::from(self.data.offset)).floor() as i32;
        let arrival_floor = target_y.unwrap_or(floor_y);
        if motion.arrived {
            motion.trigger_contact(world, states, arrival_floor, true);
        }
        let floor_changed = motion.report_floor(world, states, floor_y, links);
        let bell_changed = self.data.blocks.tick_bells(
            world,
            collider::Frame::translated(below(pos, 1), [0.0, -f64::from(before), 0.0]),
            collider::Frame::translated(below(pos, 1), [0.0, -f64::from(self.data.offset), 0.0]),
            Some(!motion.arrived),
        );
        let crossed_block = (0.5 - before).floor() != (0.5 - self.data.offset).floor();
        motion.door_moved |= crossed_block;
        let doors_changed = if self.displays.has_doors(&self.data.blocks) {
            let mode = if motion.arrived
                || (!stalled && (self.data.offset - before).abs() < 1.0 / 128.0)
            {
                motion.door_control(world, states, arrival_floor)
            } else {
                crate::door_control::DoorControl::None
            };
            let frame = collider::Frame::translated(
                below(pos, 1),
                [0.0, -f64::from(self.data.offset), 0.0],
            );
            self.displays.control_doors(
                world,
                &mut self.data.blocks,
                frame,
                mode,
                !motion.door_moved,
            )
        } else {
            false
        };
        let dirty = doors_changed
            || bell_changed
            || floor_changed
            || storage_changed
            || stalled
            || before != self.data.offset
            || previous_target != motion.target;
        self.show(world, pos);
        dirty
    }

    fn tick(
        &mut self,
        world: World<'_>,
        states: &StateIds,
        pos: Pos,
        rpm: f32,
        kinetics: &mut Kinetics,
    ) -> bool {
        let migrated = if let Some(motion) = &mut self.data.elevator
            && motion.needs_survey()
        {
            motion.gather_all(
                world,
                states,
                pos.y + motion.contact_y - 1,
                self.data.extension_range,
            )
        } else {
            false
        };
        let used = if let Some(motion) = &self.data.elevator {
            self.displays
                .apply_elevator_clicks(world, &mut self.data.blocks, pos, motion)
        } else {
            self.displays.apply_clicks(world, &mut self.data.blocks)
        };
        if matches!(kinetics.kind(pos), Some(Kind::Elevator(_))) {
            if let Some([x, y, z]) = self.data.mirror_parent {
                let parent = Pos { x, y, z };
                if let Some(pulley) = kinetics.get_mut(parent).and_then(|be| be.pulley.as_ref())
                    && pulley.data.elevator.is_some()
                {
                    self.show_cable(world, pos, pulley.data.offset);
                    return false;
                }
                self.clear_displays(world, pos);
                if state_at(world, parent) != UNLOADED_STATE {
                    self.data.mirror_parent = None;
                    self.data.offset = 0.0;
                    return true;
                }
                return false;
            }
            let clicked = std::mem::take(&mut self.assemble_next_tick);
            if !self.data.running {
                return clicked
                    && rpm != 0.0
                    && self.assemble(world, states, pos, actuator_speed(rpm), kinetics);
            }
            if clicked && self.disassemble(world, &states.contraption_blocks, pos, false, kinetics)
            {
                self.previous_elevator_speed = 0.0;
                return true;
            }
            return self.tick_elevator(world, states, pos, rpm, &mut kinetics.display_links)
                || used
                || migrated;
        }
        if let Some([x, y, z]) = self.data.mirror_parent {
            let parent = Pos { x, y, z };
            self.previous_speed = rpm;
            self.assemble_next_tick = false;
            if parent != pos && y == pos.y {
                let state = state_at(world, parent);
                if state == UNLOADED_STATE {
                    self.clear_displays(world, pos);
                    return false;
                }
                if matches!(states.kind(state), Some(Kind::Pulley(_))) {
                    let Some(pulley) = kinetics.get(parent).and_then(|be| be.pulley.as_ref())
                    else {
                        self.clear_displays(world, pos);
                        return false;
                    };
                    if pulley.data.running
                        && pulley.data.rope_mirrors.contains(&[pos.x, pos.y, pos.z])
                    {
                        self.data.offset = pulley.data.offset;
                        self.data.extension_range = pulley.data.extension_range;
                        self.show_cable(world, pos, self.data.offset);
                        return false;
                    }
                }
            }
            self.clear_displays(world, pos);
            self.data.mirror_parent = None;
            self.data.extension_range = extension_range(world, pos);
            self.data.offset = (1..=self.data.extension_range)
                .take_while(|&distance| is_rope(states, state_at(world, below(pos, distance))))
                .count() as f32;
            return true;
        }
        let previous = std::mem::replace(&mut self.previous_speed, rpm);
        let speed = actuator_speed(rpm);
        let speed_changed = previous != rpm;
        if speed_changed {
            self.data.waiting = false;
        }
        let queued = std::mem::take(&mut self.assemble_next_tick) || speed_changed;
        if !self.data.running {
            return queued && rpm != 0.0 && self.assemble(world, states, pos, speed, kinetics);
        }
        let checks = &states.contraption_blocks;
        if self.data.waiting {
            return self.hold(world, pos) || used;
        }
        if speed == 0.0 {
            if self.try_settle(world, checks, pos, kinetics) {
                return true;
            }
            if self.data.waiting {
                self.hold(world, pos);
                return true;
            }
            let contact_changed = self.update_moving_contacts(world, pos, true);
            self.show(world, pos);
            return used || contact_changed || speed_changed;
        }
        let speed = crate::sequenced_gearshift::limit_step(self.data.sequenced_offset_limit, speed);
        crate::sequenced_gearshift::spend_step(&mut self.data.sequenced_offset_limit, speed);
        if speed == 0.0 {
            let contact_changed = self.update_moving_contacts(world, pos, false);
            self.show(world, pos);
            return used || contact_changed;
        }
        let next = self.data.offset + speed;
        let direction = if speed < 0.0 { UP } else { DOWN };
        if self.data.blocks.block_list.is_empty()
            && speed > 0.0
            && next as i32 != self.data.offset as i32
        {
            let under = below(pos, next as i32 + 1);
            if !checks.is_air(state_at(world, under))
                && self.disassemble(world, checks, pos, false, kinetics)
            {
                self.assemble_next_tick = true;
                return true;
            }
        }
        let before = self.data.offset;
        let extent = self.data.extension_range as f32;
        let next = next.clamp(0.0, extent);
        let (stalled, _) = self.data.blocks.tick_breakers(
            world,
            collider::Frame::translated(below(pos, 1), [0.0, -f64::from(before), 0.0]),
            collider::Frame::translated(below(pos, 1), [0.0, -f64::from(next), 0.0]),
        );
        let shift = -(-next).floor() as i32 - i32::from(direction == UP);
        let collision = !stalled
            && self.data.blocks.is_colliding_with_world(
                world,
                below(pos, shift + 1),
                direction,
                &HashSet::new(),
                None,
            );
        if stalled {
            self.data.offset = before;
        } else if collision {
            self.data.offset =
                self.grid_offset(self.grid_offset(self.data.offset) as f32 - speed) as f32;
        } else {
            self.data.offset = next;
        }
        if before < MAXED_ROPE_DEPTH && self.data.offset >= MAXED_ROPE_DEPTH {
            crate::advancements::award_kinetic_placer(kinetics, world, pos, "create:pulley_maxed");
        }
        collider::collide_entities(
            world,
            &mut self.data.blocks,
            below(pos, 1),
            [0.0, -f64::from(before), 0.0],
            [0.0, -f64::from(self.data.offset), 0.0],
        );
        self.update_moving_contacts(world, pos, stalled || collision);
        if !stalled
            && (collision || next == 0.0 || next == extent)
            && self.try_settle(world, checks, pos, kinetics)
        {
            return true;
        }
        self.show(world, pos);
        true
    }
}

pub fn use_item_on(kinetics: &mut Kinetics, context: &UseBlock<'_>) -> BlockUseResult {
    let is_elevator = matches!(kinetics.kind(context.position), Some(Kind::Elevator(_)));
    if context.sneaking || !context.player.is_some_and(|player| player.may_build()) {
        return if is_elevator {
            BlockUseResult::Fail
        } else {
            BlockUseResult::TryEmptyHand
        };
    }
    if context.stack.read().is_some() {
        return BlockUseResult::TryEmptyHand;
    }
    let mut target = context.position;
    if is_elevator
        && let Some([x, y, z]) = kinetics
            .get_mut(target)
            .and_then(|be| be.pulley.as_ref())
            .and_then(|pulley| pulley.data.mirror_parent)
    {
        target = Pos { x, y, z };
    }
    if let Some(pulley) = kinetics.get_mut(target).and_then(|be| be.pulley.as_mut()) {
        pulley.assemble_next_tick = true;
    }
    BlockUseResult::Success
}

pub fn event(world: World<'_>, states: &StateIds, event: &content::ContentEvent) {
    if event.reason != content::STATE_CHANGED
        || !is_rope(states, event.previous)
        || is_rope(states, event.state)
    {
        return;
    }
    for direction in [-1, 1] {
        let pos = below(event.position, direction);
        if is_rope(states, state_at(world, pos)) {
            world.destroy(pos, true);
        }
    }
}

pub fn tick(world: World<'_>, states: &StateIds, kinetics: &mut Kinetics) {
    for (pos, mut pulley) in std::mem::take(&mut kinetics.dropped_pulleys) {
        let rope = below(pos, 1);
        if pulley.data.elevator.is_none()
            && pulley.data.mirror_parent.is_none()
            && is_rope(states, state_at(world, rope))
        {
            world.destroy(rope, true);
        }
        if !pulley.disassemble(world, &states.contraption_blocks, pos, true, kinetics) {
            pulley.clear_displays(world, pos);
            pulley.data.blocks.drop_contents(world, pos, |item| item);
        }
    }
    let positions = kinetics.take_positions_of_two(
        crate::kinetics::KindBucket::Pulley,
        crate::kinetics::KindBucket::Elevator,
    );
    for &pos in &positions {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let rpm = be.get_speed();
        let Some(mut pulley) = be.pulley.take() else {
            continue;
        };
        let dirty = pulley.tick(world, states, pos, rpm, kinetics);
        if let Some(be) = kinetics.get_mut(pos) {
            be.pulley = Some(pulley);
            be.dirty |= dirty;
        }
    }
    kinetics.recycle_positions(positions);
}
