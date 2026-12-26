//! Create 6.0.10's MechanicalBearingBlockEntity and BearingContraption.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::DayTime,
    content::{Block, Content, State, World},
    interaction::{BlockUseResult, UseBlock},
};
use serde::{Deserialize, Serialize};

use crate::{
    DIRECTIONS, STONE, StateIds, collider,
    contraption::{
        BlockMovement, BlockMovementChecks, Contraption, ContraptionDisplays,
        MAX_ASSEMBLY_DATA_BYTES, StructureTransform,
    },
    kinetics::{FACES, Kind, Kinetics, Level, face_axis, offset, positive},
};

const ID: &str = "create:mechanical_bearing";
const WINDMILL: &str = "create:windmill_bearing";
const CLOCKWORK: &str = "create:clockwork_bearing";
const MINIMUM_SAIL_COUNT: i32 = 8;
const MAXED_SAIL_COUNT: i32 = 128;
const WINDMILL_SAILS_PER_RPM: i32 = 8;
const ROTATIONS: [(i16, i16); 6] = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)];

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let properties = DIRECTIONS.map(|face| format!("facing={face}"));
    for (id, display_name, model, item_model) in [
        (
            ID,
            "Mechanical Bearing",
            "create:block/mechanical_bearing",
            "create:item/mechanical_bearing",
        ),
        (
            WINDMILL,
            "Windmill Bearing",
            "create:block/windmill_bearing",
            "create:item/windmill_bearing",
        ),
        (
            CLOCKWORK,
            "Clockwork Bearing",
            "create:block/clockwork_bearing",
            "create:item/clockwork_bearing",
        ),
    ] {
        let states = std::array::from_fn::<_, 6, _>(|i| {
            let (x, y) = ROTATIONS[i];
            State {
                properties: &properties[i],
                physical: STONE,
                model,
                rotating_model: "",
                x,
                y,
                orientation: crate::relay_orientation(face_axis(i as u8)),
                shape: &[],
            }
        });
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: id,
                item_model,
                states: &states,
            },
            Some(crate::placed_state),
        )?;
    }
    Ok(())
}

pub fn add_states(content: Content, states: &mut StateIds) {
    for (face, direction) in DIRECTIONS.iter().enumerate() {
        let properties = format!("facing={direction}");
        states.add(content, ID, &properties, Some(Kind::Bearing(face as u8)));
        states.add(
            content,
            WINDMILL,
            &properties,
            Some(Kind::Windmill(face as u8)),
        );
        states.add(
            content,
            CLOCKWORK,
            &properties,
            Some(Kind::Clockwork(face as u8)),
        );
    }
}

#[derive(Clone, Debug, Default)]
pub struct MechanicalBearing {
    pub data: BearingData,
    pub(crate) counter_clockwise: bool,
    displays: ContraptionDisplays,
    minute_displays: ContraptionDisplays,
    contact_origin: Option<Pos>,
    assemble_next_tick: bool,
    previous_speed: f32,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct BearingData {
    running: bool,
    angle: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) sequenced_angle_limit: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    contraption: Option<Contraption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clockwork: Option<ClockworkData>,
}

impl BearingData {
    pub(crate) fn mounted_blocks(&mut self) -> Option<&mut crate::contraption::Blocks> {
        self.running.then_some(())?;
        Some(&mut self.contraption.as_mut()?.blocks)
    }

    pub(crate) fn dock_bodies(&mut self) -> impl Iterator<Item = &mut crate::contraption::Blocks> {
        let running = self.running;
        self.contraption
            .iter_mut()
            .chain(
                self.clockwork
                    .iter_mut()
                    .filter_map(|clock| clock.minute_hand.as_mut()),
            )
            .filter(move |_| running)
            .map(|body| &mut body.blocks)
    }

    pub(crate) fn contains_campfire(&self) -> bool {
        self.contraption.iter()
            .chain(self.clockwork.iter().filter_map(|clock| clock.minute_hand.as_ref()))
            .any(|body| body.blocks.contains_campfire())
    }

    pub(crate) fn release_geometry(
        &self,
        axis: u8,
    ) -> Option<Vec<crate::mounted_campfires::MountedGeometry>> {
        let mut result = Vec::new();
        let body = self.contraption.as_ref()?;
        let origin = body.anchor()?;
        let transform = StructureTransform {
            incline: None, anchor: origin, axis, angle: self.data_release_angle(),
        };
        result.push(body.blocks.placed_geometry(transform, [0.0; 3])?);
        if let Some(minute) = self.clockwork.as_ref().and_then(|clock| clock.minute_hand.as_ref()) {
            let transform = StructureTransform { anchor: minute.anchor()?, ..transform };
            result.push(minute.blocks.placed_geometry(transform, [0.0; 3])?);
        }
        Some(result)
    }

    fn motion_image(&self) -> [u32; 2] {
        [self.angle.to_bits(),
            self.clockwork.as_ref().map_or(0.0, |clock| clock.minute_angle).to_bits()]
    }

    fn data_release_angle(&self) -> f32 {
        if self.clockwork.is_some() { 0.0 } else { self.angle }
    }

    pub(crate) fn valid_external_body(&self) -> bool {
        self.running
            && self.angle.is_finite()
            && self.clockwork.is_none()
            && self
                .contraption
                .as_ref()
                .is_some_and(|body| body.anchor().is_some())
    }
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "PascalCase")]
struct ClockworkData {
    minute_angle: f32,
    scroll_value: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    minute_hand: Option<Contraption>,
}

impl ClockworkData {
    fn assemble(
        world: World<'_>,
        checks: &BlockMovementChecks,
        controller: Pos,
        facing: u8,
        kinetics: &Kinetics,
        hour_hand: &Contraption,
    ) -> Option<Self> {
        let step = FACES[usize::from(facing)];
        let mut ignored: std::collections::HashSet<_> =
            hour_hand.blocks.positions(hour_hand.anchor()?).collect();
        ignored.insert(controller);
        let mut data = Self::default();
        for distance in 1..16 {
            let previous = offset(controller, step.map(|d| d * distance));
            let next = offset(previous, step);
            if !ignored.contains(&next) {
                if checks.classify(world, next)? != BlockMovement::Air {
                    data.minute_hand =
                        Some(checks.scan_ignoring(world, previous, facing, kinetics, &ignored)?);
                }
                break;
            }
        }
        Some(data)
    }

    fn targets(&self, time: DayTime, facing: u8) -> (f32, f32) {
        let ticks = (time.ticks % 24000) * if time.fixed_time { 24 } else { 1 } % 24000;
        let hours = (ticks / 1000 + 6) % 24;
        let minutes = (ticks % 1000) * 60 / 1000;
        let sign = if positive(facing) { -1.0 } else { 1.0 };
        let hour_12 = sign * 30.0 * (hours % 12) as f32;
        let minute = sign * 6.0 * minutes as f32;
        match self.scroll_value {
            1 => (minute, hour_12),
            2 => (sign * 15.0 * hours as f32, minute),
            _ => (hour_12, minute),
        }
    }
}

fn clockwork_angle(angle: f32, target: f32, speed: f32) -> f32 {
    let mut delta = (target - angle) % 360.0;
    if delta > 180.0 {
        delta -= 360.0;
    } else if delta < -180.0 {
        delta += 360.0;
    }
    (angle + delta.clamp(-speed, speed)) % 360.0
}

impl MechanicalBearing {
    /// Advance an externally controlled bearing using the same collision and
    /// moving-block machinery as the native kinetic bearing.
    pub(crate) fn controlled_rotate(
        &mut self,
        world: World<'_>,
        facing: u8,
        angle: f32,
    ) -> Option<f32> {
        let axis = face_axis(facing);
        let before = self.data.angle;
        let contraption = self.data.contraption.as_mut()?;
        let anchor = contraption.anchor()?;
        self.displays.apply_clicks(world, &mut contraption.blocks);
        self.data.angle = if contraption
            .blocks
            .tick_breakers(
                world,
                collider::Frame::rotating(anchor, axis, before),
                collider::Frame::rotating(anchor, axis, angle),
            )
            .0
        {
            before
        } else {
            angle
        };
        collider::collide_rotating(
            world,
            &mut contraption.blocks,
            anchor,
            axis,
            before,
            self.data.angle,
        );
        self.show(world, axis, None);
        Some(self.data.angle)
    }

    pub(crate) fn controlled_assemble(
        &mut self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        pos: Pos,
        facing: u8,
        kinetics: &mut Kinetics,
    ) -> bool {
        !self.data.running
            && self.assemble(world, checks, pos, facing, Kind::Bearing(facing), kinetics)
    }

    pub(crate) fn controlled_assemble_scanned(
        &mut self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        pos: Pos,
        facing: u8,
        kinetics: &mut Kinetics,
        contraption: Contraption,
    ) -> bool {
        !self.data.running && self.assemble_scanned(
            world, checks, (pos, facing, Kind::Bearing(facing)), kinetics, contraption,
        )
    }

    pub(crate) fn controlled_disassemble(
        &mut self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        facing: u8,
        angle: f32,
    ) -> bool {
        self.disassemble_at(world, checks, face_axis(facing), angle)
    }

    pub(crate) fn controlled_angle(&self) -> Option<f32> {
        self.data.valid_external_body().then_some(self.data.angle)
    }

    pub(crate) fn controlled_remove(
        &mut self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        pos: Pos,
        facing: u8,
    ) {
        if self.data.running && !self.disassemble(world, checks, face_axis(facing)) {
            self.clear_displays(world);
            if let Some(body) = self.data.contraption.take() {
                body.blocks.drop_contents(world, pos, |item| item);
            }
            self.data = BearingData::default();
        }
    }
    pub fn get_generated_speed(&self) -> i32 {
        self.data.contraption.as_ref().map_or(0, |contraption| {
            let speed = (contraption.sails / WINDMILL_SAILS_PER_RPM).clamp(1, 16);
            if self.counter_clockwise {
                -speed
            } else {
                speed
            }
        })
    }

    fn assemble(
        &mut self,
        world: World<'_>,
        blocks: &BlockMovementChecks,
        pos: Pos,
        facing: u8,
        kind: Kind,
        kinetics: &mut Kinetics,
    ) -> bool {
        let Some(contraption) = blocks.scan(world, pos, facing, kinetics) else {
            return false;
        };
        self.assemble_scanned(world, blocks, (pos, facing, kind), kinetics, contraption)
    }

    fn assemble_scanned(
        &mut self,
        world: World<'_>,
        blocks: &BlockMovementChecks,
        site: (Pos, u8, Kind),
        kinetics: &mut Kinetics,
        contraption: Contraption,
    ) -> bool {
        let (pos, facing, kind) = site;
        if matches!(kind, Kind::Windmill(_)) && contraption.sails < MINIMUM_SAIL_COUNT {
            return false;
        }
        let Some(origin) = contraption.anchor() else {
            return false;
        };
        let Some(removals) = contraption.blocks.removals(world, origin, blocks) else {
            return false;
        };
        let mut remove: Vec<_> = removals.collect();
        let clockwork = if matches!(kind, Kind::Clockwork(_)) {
            let Some(mut clockwork) =
                ClockworkData::assemble(world, blocks, pos, facing, kinetics, &contraption)
            else {
                return false;
            };
            if let Some(current) = &self.data.clockwork {
                clockwork.scroll_value = current.scroll_value;
            }
            if let Some(minute) = &clockwork.minute_hand {
                let Some(removals) = minute
                    .anchor()
                    .and_then(|pos| minute.blocks.removals(world, pos, blocks))
                else {
                    return false;
                };
                remove.extend(removals);
            }
            Some(clockwork)
        } else {
            None
        };
        let mut saved = BearingData {
            running: true,
            angle: 0.0,
            sequenced_angle_limit: self.data.sequenced_angle_limit,
            contraption: Some(contraption),
            clockwork,
        };
        if !fastnbt::to_bytes(&saved).is_ok_and(|bytes| bytes.len() <= MAX_ASSEMBLY_DATA_BYTES)
            || world.write(&remove) != remove.len()
        {
            return false;
        }
        if let Some(contraption) = &mut saved.contraption {
            contraption.blocks.detach_seats(world, origin);
            contraption.blocks.detach_glue(world);
        }
        if let Some(minute) = saved
            .clockwork
            .as_mut()
            .and_then(|clock| clock.minute_hand.as_mut())
        {
            if let Some(anchor) = minute.anchor() {
                minute.blocks.detach_seats(world, anchor);
            }
            minute.blocks.detach_glue(world);
        }
        crate::contraption::detach_moved_inventories(world, &remove, kinetics);
        self.data = saved;
        if matches!(kind, Kind::Windmill(_))
            && self
                .data
                .contraption
                .as_ref()
                .is_some_and(|body| body.sails >= MAXED_SAIL_COUNT)
        {
            crate::advancements::award_kinetic_placer(
                kinetics,
                world,
                pos,
                "create:windmill_maxed",
            );
        }
        true
    }

    pub(crate) fn disassemble(
        &mut self,
        world: World<'_>,
        blocks: &BlockMovementChecks,
        axis: u8,
    ) -> bool {
        self.disassemble_at(world, blocks, axis, self.data.angle)
    }

    fn disassemble_at(
        &mut self,
        world: World<'_>,
        blocks: &BlockMovementChecks,
        axis: u8,
        angle: f32,
    ) -> bool {
        self.disassemble_at_with_auxiliary(world, blocks, axis, angle, &[])
    }

    fn disassemble_at_with_auxiliary(
        &mut self,
        world: World<'_>,
        blocks: &BlockMovementChecks,
        axis: u8,
        angle: f32,
        auxiliary: &[moddedmc_api::content::BlockUpdate],
    ) -> bool {
        let Some(contraption) = &self.data.contraption else {
            return false;
        };
        let Some(anchor) = contraption.anchor() else {
            return false;
        };
        let transform = StructureTransform {
            incline: None,
            anchor,
            axis,
            angle: if self.data.clockwork.is_some() {
                0.0
            } else {
                angle
            },
        };
        let previous = collider::Frame::rotating(anchor, axis, self.data.angle);
        if let Some(clock) = &self.data.clockwork
            && let Some(minute) = &clock.minute_hand
        {
            let Some(minute_anchor) = minute.anchor() else {
                return false;
            };
            let mut both_hands = contraption.blocks.clone();
            both_hands.append_at(anchor, minute_anchor, &minute.blocks);
            if !both_hands.place_structure_with_auxiliary(world, blocks, transform, None, auxiliary) {
                return false;
            }
            contraption.blocks.settle_seats(world, transform, previous);
            minute.blocks.settle_seats(
                world,
                StructureTransform {
                    anchor: minute_anchor,
                    ..transform
                },
                collider::Frame::rotating(minute_anchor, axis, clock.minute_angle),
            );
        } else if !contraption
            .blocks
            .place_with_auxiliary(world, blocks, transform, None, previous, auxiliary)
        {
            return false;
        }
        self.clear_displays(world);
        let clockwork = self.data.clockwork.take().map(|clockwork| ClockworkData {
            scroll_value: clockwork.scroll_value,
            ..ClockworkData::default()
        });
        self.data = BearingData::default();
        self.data.clockwork = clockwork;
        self.assemble_next_tick = false;
        true
    }

    pub fn clear_displays(&mut self, world: World<'_>) {
        if let Some(origin) = self.contact_origin.take() {
            use crate::mounted_contacts::{Owner, clear_owner};
            if self.data.clockwork.is_some() {
                clear_owner(world, Owner::ClockworkHour(origin));
                clear_owner(world, Owner::ClockworkMinute(origin));
            } else {
                clear_owner(world, Owner::Bearing(origin));
            }
        }
        for body in self.data.dock_bodies() {
            body.clear_break_progress(world);
        }
        self.displays.clear(world);
        self.minute_displays.clear(world);
    }

    fn show(&mut self, world: World<'_>, axis: u8, windmill_step: Option<f32>) {
        let Some(contraption) = &self.data.contraption else {
            return;
        };
        if let Some(anchor) = contraption.anchor() {
            let transform = StructureTransform {
                incline: None,
                anchor,
                axis,
                angle: self.data.angle,
            };
            if let Some(step) = windmill_step {
                self.displays
                    .show_windmill(world, &contraption.blocks, transform, step);
            } else {
                self.displays
                    .show(world, &contraption.blocks, transform, [0.0; 3]);
            }
        }
    }

    fn tick_clockwork(&mut self, world: World<'_>, pos: Pos, facing: u8, speed: f32) -> bool {
        use crate::mounted_contacts::Owner;
        let Some(clock) = &mut self.data.clockwork else {
            return false;
        };
        let Some(time) = world.day_time() else {
            return false;
        };
        self.contact_origin = Some(pos);
        let (hour_target, minute_target) = clock.targets(time, facing);
        let speed = (speed * 3.0 / 10.0).abs();
        let axis = face_axis(facing);
        let hour_before = self.data.angle;
        let minute_before = clock.minute_angle;
        self.data.angle = clockwork_angle(hour_before, hour_target, speed / 2.0);
        clock.minute_angle = clockwork_angle(minute_before, minute_target, speed);
        let mut dirty = false;
        for (hand, before, angle, displays, owner) in [
            (
                self.data.contraption.as_mut(),
                hour_before,
                &mut self.data.angle,
                &mut self.displays,
                Owner::ClockworkHour(pos),
            ),
            (
                clock.minute_hand.as_mut(),
                minute_before,
                &mut clock.minute_angle,
                &mut self.minute_displays,
                Owner::ClockworkMinute(pos),
            ),
        ] {
            if let Some(hand) = hand
                && let Some(anchor) = hand.anchor()
            {
                let (stalled, storage_changed) = hand.blocks.tick_breakers(
                    world,
                    collider::Frame::rotating(anchor, axis, before),
                    collider::Frame::rotating(anchor, axis, *angle),
                );
                if stalled {
                    *angle = before;
                }
                dirty |= stalled || storage_changed || *angle != before;
                collider::collide_rotating(world, &mut hand.blocks, anchor, axis, before, *angle);
                // Both hands share a block entity and a time source, but
                // independently own their last visited receiver. A stopped
                // clock face still owns its admitted contact while assembled.
                dirty |= hand.blocks.tick_moving_contacts(
                    world,
                    owner,
                    collider::Frame::rotating(anchor, axis, *angle),
                    stalled || speed == 0.0,
                );
                displays.show(
                    world,
                    &hand.blocks,
                    StructureTransform {
                        incline: None,
                        anchor,
                        axis,
                        angle: *angle,
                    },
                    [0.0; 3],
                );
            }
        }
        dirty
    }

    fn tick(
        &mut self,
        world: World<'_>,
        blocks: &BlockMovementChecks,
        pos: Pos,
        kind: Kind,
        speed: f32,
        kinetics: &mut Kinetics,
    ) -> bool {
        let used = self
            .data
            .contraption
            .as_mut()
            .is_some_and(|body| self.displays.apply_clicks(world, &mut body.blocks));
        let (facing, windmill) = match kind {
            Kind::Bearing(facing) => (facing, false),
            Kind::Windmill(facing) => (facing, true),
            Kind::Clockwork(facing) => {
                let minute_used = self
                    .data
                    .clockwork
                    .as_mut()
                    .and_then(|clock| clock.minute_hand.as_mut())
                    .is_some_and(|body| self.minute_displays.apply_clicks(world, &mut body.blocks));
                let previous = std::mem::replace(&mut self.previous_speed, speed);
                if std::mem::take(&mut self.assemble_next_tick) || previous != speed {
                    if !self.data.running {
                        return self.assemble(world, blocks, pos, facing, kind, kinetics);
                    }
                    if speed == 0.0 && self.disassemble(world, blocks, face_axis(facing)) {
                        return true;
                    }
                    return used || minute_used;
                }
                let moved = self.data.running && self.tick_clockwork(world, pos, facing, speed);
                return moved || used || minute_used;
            }
            _ => return false,
        };
        let previous_speed = std::mem::replace(&mut self.previous_speed, speed);
        let mut dirty = used;
        if previous_speed != speed {
            self.assemble_next_tick |= !windmill;
            if previous_speed != 0.0
                && previous_speed.signum() != speed.signum()
                && self.data.running
            {
                self.data.angle = (self.data.angle + 0.5).floor();
                dirty = true;
            }
        }
        if std::mem::take(&mut self.assemble_next_tick)
            && !self.data.running
            && (windmill || speed != 0.0)
        {
            dirty |= self.assemble(world, blocks, pos, facing, kind, kinetics);
        }
        if self.data.running {
            self.contact_origin = Some(pos);
            let axis = face_axis(facing);
            if !windmill && speed == 0.0 && self.disassemble(world, blocks, axis) {
                return true;
            }
            let speed = if windmill && speed != 0.0 {
                self.get_generated_speed() as f32
            } else {
                speed
            };
            let before = self.data.angle;
            let step = crate::sequenced_gearshift::limit_step(
                self.data.sequenced_angle_limit,
                speed * 360.0 / 60.0 / 20.0,
            );
            let angle = (before + step) % 360.0;
            self.data.angle = angle;
            let mut moved = true;
            if let Some(contraption) = &mut self.data.contraption
                && let Some(anchor) = contraption.anchor()
            {
                let (stalled, storage_changed) = contraption.blocks.tick_breakers(
                    world,
                    collider::Frame::rotating(anchor, axis, before),
                    collider::Frame::rotating(anchor, axis, angle),
                );
                dirty |= storage_changed;
                if stalled {
                    self.data.angle = before;
                    moved = false;
                }
                collider::collide_rotating(
                    world,
                    &mut contraption.blocks,
                    anchor,
                    axis,
                    before,
                    self.data.angle,
                );
                dirty |= contraption.blocks.tick_moving_contacts(
                    world,
                    crate::mounted_contacts::Owner::Bearing(pos),
                    collider::Frame::rotating(anchor, axis, self.data.angle),
                    stalled || (!windmill && speed == 0.0),
                );
            }
            if moved {
                crate::sequenced_gearshift::spend_step(&mut self.data.sequenced_angle_limit, step);
            }
            let windmill_step =
                windmill.then_some(if self.data.angle == before { 0.0 } else { step });
            self.show(world, axis, windmill_step);
            dirty |= speed != 0.0;
        }
        dirty
    }
}

enum DeferredHand {
    One(moddedmc_api::content::DeferredBlockHand),
    Both {
        main: moddedmc_api::content::DeferredBlockHand,
        off: moddedmc_api::content::DeferredBlockHand,
    },
}
impl DeferredHand {
    fn wrench(actor: moddedmc_api::entities::Entity<'_>, held: &[u8]) -> Option<Self> {
        let main = moddedmc_api::content::DeferredBlockHand::capture(actor, true)?;
        let off = moddedmc_api::content::DeferredBlockHand::capture(actor, false)?;
        let held: fastnbt::Value = fastnbt::from_bytes(held).ok()?;
        let matches = |hand: &moddedmc_api::content::DeferredBlockHand| {
            hand.saved_stack().and_then(|stack| fastnbt::from_bytes::<fastnbt::Value>(stack).ok())
                .as_ref() == Some(&held)
        };
        match (matches(&main), matches(&off)) {
            // UseOnBlock has no actual hand selector. If both live stacks
            // match its exact image, pin both instead of guessing a hand.
            (true, true) => Some(Self::Both { main, off }),
            (true, false) => Some(Self::One(main)),
            (false, true) => Some(Self::One(off)),
            (false, false) => None,
        }
    }

    fn unchanged(&self, actor: moddedmc_api::entities::Entity<'_>) -> bool {
        match self {
            Self::One(hand) => hand.unchanged(actor),
            Self::Both { main, off } => main.unchanged(actor) && off.unchanged(actor),
        }
    }
}

pub(crate) struct DeferredDisassembly {
    axis: u8,
    geometry: Vec<crate::mounted_campfires::MountedGeometry>,
    motion: [u32; 2],
    hand: DeferredHand,
    rotation: Option<(u32, u32)>,
}
impl DeferredDisassembly {
    fn new(
        bearing: &BearingData,
        axis: u8,
        hand: DeferredHand,
    ) -> Option<Self> {
        Some(Self {
            axis,
            geometry: bearing.release_geometry(axis)?,
            motion: bearing.motion_image(),
            hand,
            rotation: None,
        })
    }

    pub(crate) fn run(
        self,
        world: World<'_>,
        position: Pos,
        actor: moddedmc_api::entities::Entity<'_>,
        kinetics: &mut Kinetics,
    ) -> Result<(), &'static str> {
        if !self.hand.unchanged(actor) {
            return Err("The hand used for the queued bearing changed");
        }
        let states = crate::states().ok_or("Create is unavailable")?;
        let checks = &states.contraption_blocks;
        let mut auxiliary = None;
        let mut controller_incarnation = None;
        if let Some((original, rotated)) = self.rotation {
            let same_bearing = matches!((states.kind(original), states.kind(rotated)),
                (Some(Kind::Bearing(_)), Some(Kind::Bearing(_)))
                    | (Some(Kind::Windmill(_)), Some(Kind::Windmill(_)))
                    | (Some(Kind::Clockwork(_)), Some(Kind::Clockwork(_))));
            if !same_bearing || world.block_state(position) != Some(original)
                || world.can_survive(position, rotated) != Some(true)
            {
                return Err("The queued bearing rotation changed");
            }
            if original != rotated {
                controller_incarnation = Some(world.entity_snapshot(position)
                    .ok_or("The bearing controller is unavailable")?.incarnation);
                auxiliary = Some(moddedmc_api::content::BlockUpdate {
                    position, state: rotated,
                    flags: moddedmc_api::content::UPDATE_ALL | moddedmc_api::content::UPDATE_FROM_NEIGHBOR_SHAPES,
                });
            }
        }
        let be = kinetics.get_mut(position).ok_or("The bearing is unavailable")?;
        let bearing = be.bearing.as_mut().ok_or("The bearing is unavailable")?;
        if be.kind.axis() != self.axis
            || !bearing.data.running
            || !bearing.data.contains_campfire()
            || bearing.data.motion_image() != self.motion
            || bearing.data.release_geometry(self.axis).as_ref() != Some(&self.geometry)
        {
            return Err("The queued moving bearing changed");
        }
        if !bearing.disassemble_at_with_auxiliary(
            world, checks, self.axis, bearing.data.angle, auxiliary.as_slice(),
        ) {
            return Err("Clear the space around the moving bearing");
        }
        be.dirty = true;
        if let Some(update) = auxiliary {
            if world.entity_snapshot(position).is_none_or(|snapshot|
                Some(snapshot.incarnation) != controller_incarnation || snapshot.state != update.state)
            {
                return Err("The bearing disassembled but its rotation could not be applied");
            }
            crate::wrench_rotate::play_rotate_sound_at(world, position);
        }
        Ok(())
    }
}

pub(crate) fn queue_wrench(
    kinetics: &mut Kinetics,
    context: &moddedmc_api::interaction::UseOnBlock<'_>,
    axis: u8,
    original: u32,
    rotated: u32,
) -> Option<moddedmc_api::interaction::UseResult> {
    use moddedmc_api::interaction::UseResult;
    let bearing = kinetics.get(context.position)?.bearing.as_ref()?;
    if !bearing.data.running || !bearing.data.contains_campfire() {
        return None;
    }
    let Some(actor) = context.player else { return Some(UseResult::Fail) };
    let Some(hand) = context.stack.read().and_then(|held| DeferredHand::wrench(actor, &held)) else {
        return Some(UseResult::Fail);
    };
    let Some(mut request) = DeferredDisassembly::new(&bearing.data, axis, hand) else {
        return Some(UseResult::Fail);
    };
    request.rotation = Some((original, rotated));
    if !crate::mounted_campfires::queue(
        context.world, context.position, actor,
        crate::mounted_campfires::DeferredAction::Bearing(request), kinetics,
    ) {
        context.action_bar("The contraption action could not be queued");
        return Some(UseResult::Fail);
    }
    context.action_bar("Contraption action queued for the next game tick");
    Some(UseResult::Consume)
}

pub fn use_item_on(
    kinetics: &mut Kinetics,
    checks: &BlockMovementChecks,
    context: &mut UseBlock<'_>,
) -> BlockUseResult {
    if context.sneaking || !context.player.is_some_and(|player| player.may_build()) {
        return BlockUseResult::Fail;
    }
    if let Some(bytes) = context.stack.read() {
        if let Some(be) = kinetics.get_mut(context.position)
            && matches!(be.kind, Kind::Windmill(_))
            && let Some(bearing) = &mut be.bearing
            && fastnbt::from_bytes::<fastnbt::Value>(&bytes)
                .ok()
                .as_ref()
                .and_then(crate::processing_recipes::item_id)
                == Some(crate::WRENCH)
        {
            bearing.counter_clockwise = !bearing.counter_clockwise;
            be.dirty = true;
            context.action_bar(if bearing.counter_clockwise {
                "Windmill direction is counterclockwise"
            } else {
                "Windmill direction is clockwise"
            });
            return BlockUseResult::Success;
        }
        return BlockUseResult::TryEmptyHand;
    }
    let Some(be) = kinetics.get_mut(context.position) else {
        return BlockUseResult::Pass;
    };
    let Some(bearing) = &mut be.bearing else {
        return BlockUseResult::Pass;
    };
    if bearing.data.running {
        if bearing.data.contains_campfire() && !crate::mounted_campfires::serial(context.world) {
            let Some(actor) = context.player else {
                return BlockUseResult::Fail;
            };
            let Some(hand) = moddedmc_api::content::DeferredBlockHand::capture(actor, context.main_hand) else {
                return BlockUseResult::Fail;
            };
            let Some(request) = DeferredDisassembly::new(&bearing.data, be.kind.axis(), DeferredHand::One(hand)) else {
                return BlockUseResult::Fail;
            };
            if !crate::mounted_campfires::queue(
                context.world, context.position, actor,
                crate::mounted_campfires::DeferredAction::Bearing(request),
                kinetics,
            ) {
                context.action_bar("The contraption action could not be queued");
                return BlockUseResult::Fail;
            }
            context.action_bar("Contraption action queued for the next game tick");
            return BlockUseResult::Consume;
        }
        be.dirty |= bearing.disassemble(context.world, checks, be.kind.axis());
    } else {
        bearing.assemble_next_tick = true;
    }
    BlockUseResult::Success
}

pub fn tick(
    world: World<'_>,
    checks: &BlockMovementChecks,
    kinetics: &mut Kinetics,
    level: &mut dyn Level,
) {
    for (pos, axis, mut bearing) in kinetics.dropped_bearings.drain(..) {
        if !bearing.disassemble(world, checks, axis) {
            bearing.clear_displays(world);
            if let Some(contraption) = bearing.data.contraption {
                contraption.blocks.drop_contents(world, pos, |item| item);
            }
            if let Some(minute) = bearing.data.clockwork.and_then(|clock| clock.minute_hand) {
                minute.blocks.drop_contents(world, pos, |item| item);
            }
        }
    }
    let positions = kinetics.take_positions_of(crate::kinetics::KindBucket::Bearing);
    for &pos in &positions {
        let Some(be) = kinetics.get_mut(pos) else {
            continue;
        };
        let (speed, kind) = (be.get_speed(), be.kind);
        let Some(mut bearing) = be.bearing.take() else {
            continue;
        };
        let dirty = bearing.tick(world, checks, pos, kind, speed, kinetics);
        let generated = bearing.get_generated_speed();
        if let Some(be) = kinetics.get_mut(pos) {
            be.bearing = Some(bearing);
            be.dirty |= dirty;
            if matches!(kind, Kind::Windmill(_)) && be.generated != generated {
                kinetics.set_generated(level, pos, generated);
            }
        }
    }
    kinetics.recycle_positions(positions);
}
