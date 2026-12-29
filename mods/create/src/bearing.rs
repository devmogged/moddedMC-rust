//! Create 6.0.10's MechanicalBearingBlockEntity and BearingContraption.

use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::DayTime,
    content::{Block, Content, EntitySnapshot, State, World},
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

#[derive(Clone, Copy)]
pub(crate) enum HatchDock {
    Fluid,
}

#[derive(Clone, Copy)]
enum HeldDock {
    Hatch(HatchDock),
    CaaEnergy,
}

/// The detached full saved and live images of a real, powered, dock-stalled
/// ordinary Bearing. Only an admitted complete owner settlement may publish it.
pub(crate) struct HatchBody {
    pub(crate) expected: EntitySnapshot,
    pub(crate) data: BearingData,
    pub(crate) saved: HashMap<String, Value>,
}

pub(crate) fn prepare_hatch_body(
    world: World<'_>,
    kinetics: &Kinetics,
    controller: Pos,
    target: Pos,
    dock: HatchDock,
) -> Option<HatchBody> {
    prepare_held_body(world, kinetics, controller, target, HeldDock::Hatch(dock))
}

pub(crate) fn prepare_caa_energy_body(
    world: World<'_>,
    kinetics: &Kinetics,
    controller: Pos,
    target: Pos,
) -> Option<HatchBody> {
    prepare_held_body(world, kinetics, controller, target, HeldDock::CaaEnergy)
}

fn prepare_held_body(
    world: World<'_>,
    kinetics: &Kinetics,
    controller: Pos,
    target: Pos,
    dock: HeldDock,
) -> Option<HatchBody> {
    let be = kinetics.get(controller)?;
    let Kind::Bearing(facing) = be.kind else {
        return None;
    };
    if be.dirty {
        return None;
    }
    let expected = world.entity_snapshot(controller)?;
    if crate::states()?.kind(expected.state) != Some(be.kind) {
        return None;
    }
    let mut current = crate::save(controller, be);
    current.bracket = kinetics.brackets.saved(controller);
    let Value::Compound(current) = fastnbt::to_value(&current).ok()? else {
        return None;
    };
    let saved: HashMap<String, Value> = fastnbt::from_bytes(&expected.nbt).ok()?;
    if !complete_hatch_preimage(&saved, &current, controller) {
        return None;
    }
    let data =
        be.bearing
            .as_ref()?
            .ordinary_stalled_body(world, facing, be.get_speed(), target, dock)?;
    Some(HatchBody {
        expected,
        data,
        saved,
    })
}

pub(crate) fn complete_hatch_preimage(
    saved: &HashMap<String, Value>,
    current: &HashMap<String, Value>,
    pos: Pos,
) -> bool {
    let mut compared = saved.clone();
    if compared.remove("id") != Some(Value::String(ID.into()))
        || compared.remove("x") != Some(Value::Int(pos.x))
        || compared.remove("y") != Some(Value::Int(pos.y))
        || compared.remove("z") != Some(Value::Int(pos.z))
    {
        return false;
    }
    &compared == current
}

pub(crate) fn complete_hatch_image(
    data: &BearingData,
    saved: &mut HashMap<String, Value>,
) -> Option<Vec<u8>> {
    if fastnbt::to_bytes(data).ok()?.len() > MAX_ASSEMBLY_DATA_BYTES {
        return None;
    }
    saved.insert("Bearing".into(), fastnbt::to_value(data).ok()?);
    fastnbt::to_bytes(saved).ok()
}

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
    angle_flush_countdown: u8,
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

    /// A live collar can hold an ordinary powered bearing at one real
    /// transform. A zero RPM bearing ordinarily disassembles instead.
    fn ordinary_stalled_body(
        &self,
        world: World<'_>,
        facing: u8,
        speed: f32,
        target: Pos,
        dock: HeldDock,
    ) -> Option<BearingData> {
        if !self.data.valid_external_body()
            || self.assemble_next_tick
            || !speed.is_finite()
            || speed == 0.0
            || self.previous_speed != speed
            || self.data.sequenced_angle_limit.is_some()
        {
            return None;
        }
        let contraption = self.data.contraption.as_ref()?;
        let anchor = contraption.anchor()?;
        let angle = self.data.angle;
        let next = (angle + speed * 360.0 / 60.0 / 20.0) % 360.0;
        if next == angle {
            return None;
        }
        let before = collider::Frame::rotating(anchor, face_axis(facing), angle);
        let after = collider::Frame::rotating(anchor, face_axis(facing), next);
        let held = match dock {
            HeldDock::Hatch(HatchDock::Fluid) => {
                crate::addon_mounted_energy::held_standard_fluid_dock(
                    &contraption.blocks,
                    world,
                    target,
                    before,
                    after,
                )
            }
            HeldDock::CaaEnergy => crate::addon_mounted_energy::held_caa_energy_dock(
                &contraption.blocks,
                world,
                target,
                before,
                after,
            ),
        };
        held.then(|| self.data.clone())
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
        if matches!(kind, Kind::Windmill(_)) && contraption.sails < MINIMUM_SAIL_COUNT {
            return false;
        }
        let Some(origin) = contraption.anchor() else {
            return false;
        };
        let Some(removals) = contraption.blocks.removals(origin, blocks) else {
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
                    .and_then(|pos| minute.blocks.removals(pos, blocks))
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
            if !both_hands.place_structure(world, blocks, transform, None) {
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
            .place(world, blocks, transform, None, previous)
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
                dirty |= collider::collide_rotating(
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
            // Large steady-state contraptions avoid re-serializing hundreds of blocks every tick
            // when only the angle advanced; flush immediately on any structural or state change.
            const LARGE_CONTRAPTION_BLOCKS: usize = 64;
            let large_steady = previous_speed == speed
                && self.data.sequenced_angle_limit.is_none()
                && self
                    .data
                    .contraption
                    .as_ref()
                    .is_some_and(|c| c.blocks.block_list.len() > LARGE_CONTRAPTION_BLOCKS);
            dirty = angle_flush_due(&mut self.angle_flush_countdown, speed, large_steady, dirty);
        }
        dirty
    }
}

fn angle_flush_due(countdown: &mut u8, speed: f32, large_steady: bool, dirty: bool) -> bool {
    const LARGE_ANGLE_FLUSH_INTERVAL: u8 = 20;
    if speed == 0.0 {
        return dirty;
    }
    if dirty || !large_steady {
        *countdown = 0;
        return true;
    }
    if *countdown == 0 {
        *countdown = LARGE_ANGLE_FLUSH_INTERVAL - 1;
        true
    } else {
        *countdown -= 1;
        false
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_angle_flush_never_defers_actor_changes() {
        let mut countdown = 0;
        assert!(angle_flush_due(&mut countdown, 1.0, true, false));
        assert_eq!(countdown, 19);
        assert!(!angle_flush_due(&mut countdown, 1.0, true, false));
        assert_eq!(countdown, 18);

        // A carried actor change chooses the ordinary immediate-save path.
        assert!(angle_flush_due(&mut countdown, 1.0, true, true));
        assert_eq!(countdown, 0);
        assert!(angle_flush_due(&mut countdown, 1.0, true, false));
        for _ in 0..19 {
            assert!(!angle_flush_due(&mut countdown, 1.0, true, false));
        }
        assert!(angle_flush_due(&mut countdown, 1.0, true, false));

        assert!(angle_flush_due(&mut countdown, 1.0, false, false));
        assert_eq!(countdown, 0);
        assert!(!angle_flush_due(&mut countdown, 0.0, true, false));
        assert!(angle_flush_due(&mut countdown, 0.0, true, true));
        assert_eq!(countdown, 0);
    }
}
