//! Manual control and stock-client carriage displays.
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{
        PLAYER_INPUT_BACKWARD, PLAYER_INPUT_FORWARD, PLAYER_INPUT_JUMP, PLAYER_INPUT_LEFT,
        PLAYER_INPUT_RIGHT, PLAYER_INPUT_SPRINT,
    },
    content::{self, Content, ContentEvent, World},
    entities::Entity,
    interaction::PreUseRay,
    mobs::{self, Mobs, MobsExtension},
    stacks::ItemDisplay,
};

use super::{
    cab_instruments::Instruments,
    carriage::{CarriageDisplays, MountedCab, Train},
    couplers, fuel,
    graph::{TrackEdge, TrackGraph},
    observer::ObserverRuntime,
    railway, relocation,
    save::RailwayData,
    schedule::ScheduleRunner,
    signal::SignalPlan,
    station, switches,
    targeting::{Selection, directed_edge, state_at},
    travelling_point::{TravellingPoint, select_edge},
};
use crate::{DISPLAYS, ENTITIES, door_control::DoorControl, offset};

const ARRIVAL_EPSILON: f64 = 1.0e-6;
const SWITCH_UPDATE_INTERVAL: u64 = 10;
pub(super) const SIGNAL_CLEARANCE: f64 = 1.0 / 8.0;
static INPUT: OnceLock<Mobs> = OnceLock::new();

pub(super) fn health(entity: Entity<'_>) -> Option<f32> {
    INPUT.get()?.health(entity).map(|(hp, _)| hp)
}

pub(super) fn award_roadkill(world: World<'_>, player: i32) {
    if let (Some(entities), Some(mobs)) = (ENTITIES.get(), INPUT.get()) {
        entities.with_entity(world, player, |player| {
            mobs.award_advancement(player, "create:train_roadkill", "0");
        });
    }
}

/// TrackBlockItem's extension gesture is the held key, not the sprinting pose.
pub(super) fn holds_track_extender(player: Entity<'_>) -> bool {
    INPUT
        .get()
        .and_then(|input| input.player_input(player))
        .is_some_and(|keys| keys & moddedmc_api::abi::PLAYER_INPUT_SPRINT != 0)
}

pub(super) fn game_mode(player: Entity<'_>) -> Option<i32> {
    INPUT.get()?.game_mode(player)
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    mobs.require_extension(MobsExtension::Advancements)?;
    super::handcar_collision::require()?;
    super::impact::require()?;
    relocation::require()?;
    let _ = INPUT.set(mobs);
    Ok(())
}

pub(super) fn message(player: Entity<'_>, text: &str) {
    if let Some(input) = INPUT.get() {
        input.message(player, text, true);
    }
}

#[derive(Default)]
pub(crate) struct TrainRuntime {
    trains: Option<Vec<Train>>,
    impact_contacts: super::impact::Contacts,
    stations: HashMap<Selection, Pos>,
    station_names: HashMap<Selection, String>,
    dock_outputs: HashSet<Pos>,
    last_template_flush: Option<u64>,
    station_template_docks: HashMap<i32, Selection>,
    pub(super) station_template_changed: bool,
    pub(super) retry_station_templates: bool,
    shown: HashMap<i32, Vec<CarriageDisplays>>,
    drivers: HashMap<i32, Driver>,
    schedules: HashMap<i32, ScheduleRunner>,
    // TrainStatus lives for this train in the server session, not for one
    // deserialized snapshot, route or connected player.
    train_status: HashMap<i32, super::train_status::TrainStatus>,
    network: Option<(u64, RailwayData)>,
    observers: ObserverRuntime,
    dock_cargo_pending: HashSet<i32>,
    coupler_signals: HashMap<[i32; 3], u8>,
    pub(super) pending_station_removals: HashSet<Pos>,
    pub(super) schedule_claims: HashMap<[i8; 16], super::operator_schedules::Claim>,
    switch_requests: switches::SwitchRequests,
    relocations: HashMap<i32, relocation::Session>,
    leashed_seat_uses: HashMap<i32, (i32, usize, [i32; 3], Pos)>,
    mounted_world_contacts: HashSet<crate::mounted_contacts::Owner>,
}

struct Driver {
    player: Option<i32>,
    seat: i32,
    carriage: usize,
    cab: Option<MountedCab>,
    speed: f64,
    forward: bool,
    reversing: bool,
    remote: Option<RemoteDriver>,
    horn: Option<Horn>,
    platform: super::manual_station::DriverApproach,
    double_ended: bool,
    instruments: Option<Instruments>,
}

struct Horn {
    actor: i32,
    sound: &'static str,
    end: &'static str,
    pitch: f32,
    until: i64,
    // Only the occupied player cab emits the released HonkPacket resonance.
    pulse_at: Option<i64>,
    envelope: Option<HonkEnvelope>,
    tail_sent: bool,
}

const HORN_LEASE_TICKS: u32 = 12_000;

/// CarriageSounds decrements the received HonkPacket counter before computing
/// the gain. Keep the pulse and key-release transitions separate from playback.
#[derive(Clone, Copy)]
struct HonkEnvelope {
    remaining: u8,
    releasing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HornCue {
    None,
    Start,
    End,
}

struct HornStep {
    gain: f32,
    send: bool,
    stop: bool,
    cue: HornCue,
}

impl HonkEnvelope {
    const fn new() -> Self {
        Self {
            remaining: 20,
            releasing: false,
        }
    }

    fn gain(self) -> f32 {
        let remaining = i32::from(self.remaining);
        let fade_out = (3 - remaining).clamp(0, 3) as f32 / 3.0;
        let fade_in = (remaining - 17).clamp(0, 3) as f32 / 3.0;
        1.0 - fade_out - fade_in
    }

    fn step(&mut self, held: bool, pulse: bool) -> HornStep {
        let previous = self.gain();
        if !held && self.releasing && self.remaining == 0 {
            return HornStep {
                gain: 0.0,
                send: false,
                stop: true,
                cue: HornCue::None,
            };
        }
        let release = !held && !self.releasing;
        if held && (pulse || self.releasing) {
            self.remaining = if self.remaining == 0 { 20 } else { 13 };
            self.releasing = false;
        } else if release {
            self.remaining = if self.remaining > 5 { 6 } else { 0 };
            self.releasing = true;
        }
        self.remaining = self.remaining.saturating_sub(1);
        let gain = self.gain();
        HornStep {
            gain,
            // Refresh the existing lease on the actual five-tick pulse, even
            // when gain is steady, so a newly tracking listener can catch up.
            send: release || pulse || previous.to_bits() != gain.to_bits(),
            stop: false,
            cue: match self.remaining {
                19 if !self.releasing => HornCue::Start,
                5 if self.releasing => HornCue::End,
                _ => HornCue::None,
            },
        }
    }
}

impl Horn {
    fn matches_voice(&self, train: &Train) -> bool {
        train.horn().is_some_and(|(low, semitones)| {
            let sound = if low {
                "create:whistle_train_manual_low"
            } else {
                "create:whistle_train_manual"
            };
            self.sound == sound && self.pitch == 2.0_f32.powf(semitones as f32 / 12.0)
        })
    }

    fn punctuation(&mut self, world: World<'_>, cue: HornCue) {
        let volume = match cue {
            HornCue::None => return,
            HornCue::Start => 0.5,
            HornCue::End => {
                if self.tail_sent {
                    return;
                }
                self.tail_sent = true;
                1.0
            }
        };
        if let Some(effects) = crate::EFFECTS.get() {
            effects.start_entity_audio(
                world,
                self.actor,
                self.end,
                moddedmc_api::effects::SOUND_NEUTRAL,
                volume,
                self.pitch,
                20,
                false,
            );
        }
    }

    fn set_gain(&mut self, world: World<'_>, time: i64, gain: f32) -> bool {
        if !moddedmc_api::client_presentation::require().is_ok_and(|audio| {
            audio.update_moving_audio(
                world,
                self.actor,
                self.sound,
                gain,
                self.pitch,
                HORN_LEASE_TICKS,
            )
        }) {
            return false;
        }
        self.until = time.saturating_add(i64::from(HORN_LEASE_TICKS) - 1);
        true
    }
}

const REMOTE_LEASE_TICKS: i64 = 6;

#[derive(Clone, Copy)]
struct RemoteDriver {
    rider: [u8; 16],
    expires: i64,
    input: RemoteInput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RemoteInput {
    keys: i32,
    cab_forward: bool,
    slow: bool,
    horn: bool,
}

pub(super) fn live_nonplayer(rider: Entity<'_>) -> bool {
    rider.view().is_some_and(|view| {
        view.kind & (moddedmc_api::entities::ENTITY_PLAYER | moddedmc_api::entities::ENTITY_LIVING)
            == moddedmc_api::entities::ENTITY_LIVING
    }) && INPUT
        .get()
        .and_then(|mobs| mobs.health(rider))
        .is_some_and(|(health, _)| health > 0.0)
}

impl RemoteInput {
    /// RemoteControlGoal uses the signed strength difference and prefers the
    /// opposite cab for full-speed reverse if both are present. The cab facing
    /// converts relative controls into the existing train driver's axes.
    fn new([front, rear]: [bool; 2], [f, b, l, r, jump, horn]: [u8; 6]) -> Self {
        let throttle = i32::from(f) - i32::from(b);
        let cab_forward = front && !(rear && throttle < 0);
        let relative = if front && rear && throttle < 0 {
            1
        } else {
            throttle.signum()
        };
        let absolute = if cab_forward { relative } else { -relative };
        let mut keys = 0;
        if absolute > 0 {
            keys |= PLAYER_INPUT_FORWARD;
        } else if absolute < 0 {
            keys |= PLAYER_INPUT_BACKWARD;
        }
        if l != 0 {
            keys |= if cab_forward {
                PLAYER_INPUT_LEFT
            } else {
                PLAYER_INPUT_RIGHT
            };
        }
        if r != 0 {
            keys |= if cab_forward {
                PLAYER_INPUT_RIGHT
            } else {
                PLAYER_INPUT_LEFT
            };
        }
        if jump != 0 {
            keys |= PLAYER_INPUT_JUMP;
        }
        Self {
            keys,
            cab_forward,
            slow: relative < 0,
            horn: horn != 0,
        }
    }

    fn active(self) -> bool {
        self.keys != 0 || self.horn
    }
}

impl Driver {
    /// Restore only physical motion. Neither player authority nor a control
    /// seat, steering, wheel gesture, horn or remote input survives a restart.
    fn coasting(train: &Train) -> Option<Self> {
        let speed = train.manual_speed;
        let maximum = [false, true]
            .into_iter()
            .map(super::build_limits::motion_limits)
            .map(|limits| limits.speed(false).max(limits.speed(true)))
            .fold(0.0, f64::max)
            * super::build_limits::manual_speed_modifier().max(1.0);
        if !speed.is_finite()
            || speed == 0.0
            || speed.abs() > maximum
            || train.derailed
            || train.wheel_count() == 0
            || train.dock().is_some()
            || train.portable_definition().is_some()
            || train
                .schedule
                .as_ref()
                .is_some_and(|schedule| schedule.running())
        {
            return None;
        }
        Some(Self {
            player: None,
            seat: 0,
            carriage: 0,
            cab: None,
            speed,
            forward: speed > 0.0,
            reversing: false,
            remote: None,
            horn: None,
            platform: Default::default(),
            double_ended: false,
            instruments: None,
        })
    }

    fn advance_manual_horn(
        &mut self,
        world: World<'_>,
        time: i64,
        held: bool,
        pulse: bool,
    ) {
        let Some(horn) = self.horn.as_mut() else {
            return;
        };
        let Some(envelope) = horn.envelope.as_mut() else {
            return;
        };
        if held && envelope.releasing {
            // A real re-press may keep the playback but earns its own tail.
            horn.tail_sent = false;
        }
        let step = envelope.step(held, pulse);
        horn.punctuation(world, step.cue);
        if step.stop || (step.send && !horn.set_gain(world, time, step.gain)) {
            self.stop_horn(world);
        }
    }

    fn update_horn(
        &mut self,
        world: World<'_>,
        train: &Train,
        head: Option<&CarriageDisplays>,
        keys: i32,
    ) {
        let manual = self.remote.is_none() && keys & PLAYER_INPUT_SPRINT != 0;
        if !manual && !self.remote.is_some_and(|remote| remote.input.horn) {
            if self
                .horn
                .as_mut()
                .is_some_and(|horn| horn.pulse_at.take().is_some())
            {
                self.honk_pulse(world, head, false);
            }
            if let Some(time) = world.game_time()
                && self.horn.as_ref().is_some_and(|horn| {
                    self.remote.is_none()
                        && horn.envelope.is_some()
                        && horn.actor == self.seat
                        && time < horn.until
                        && horn.matches_voice(train)
                })
            {
                self.advance_manual_horn(world, time, false, false);
            } else {
                self.stop_horn(world);
            }
            return;
        }
        let (Some(effects), Some(time)) = (crate::EFFECTS.get(), world.game_time()) else {
            self.stop_horn(world);
            return;
        };
        let Some((low, semitones)) = train.horn() else {
            self.stop_horn(world);
            return;
        };
        let (sound, end) = if low {
            (
                "create:whistle_train_manual_low",
                "create:whistle_train_manual_low_end",
            )
        } else {
            (
                "create:whistle_train_manual",
                "create:whistle_train_manual_end",
            )
        };
        let pitch = 2.0_f32.powf(semitones as f32 / 12.0);
        let envelope = manual && moddedmc_api::client_presentation::require().is_ok();
        // Keep the exact live cab, voice, pitch and old remote behavior.
        if let Some(horn) = self.horn.as_mut().filter(|horn| {
            horn.actor == self.seat
                && horn.sound == sound
                && horn.pitch == pitch
                && horn.envelope.is_some() == envelope
                && time < horn.until
        }) {
            let pulse = manual && horn.pulse_at.is_none_or(|next| time >= next);
            if pulse {
                horn.pulse_at = Some(time.saturating_add(5));
                self.honk_pulse(world, head, false);
            }
            if manual {
                self.advance_manual_horn(world, time, true, pulse);
            }
            return;
        }
        self.stop_horn(world);
        // Retain the existing full-gain vanilla fallback packet. The exact
        // live playback update below opts only negotiated listeners into the
        // released gain, without starting another instance or audio channel.
        if effects.start_entity_audio(
            world,
            self.seat,
            sound,
            moddedmc_api::effects::SOUND_NEUTRAL,
            1.0,
            pitch,
            HORN_LEASE_TICKS,
            true,
        ) {
            self.horn = Some(Horn {
                actor: self.seat,
                sound,
                end,
                pitch,
                until: time.saturating_add(i64::from(HORN_LEASE_TICKS) - 1),
                pulse_at: manual.then(|| time.saturating_add(5)),
                envelope: envelope.then(HonkEnvelope::new),
                tail_sent: false,
            });
            if manual {
                if envelope {
                    self.advance_manual_horn(world, time, true, false);
                } else if let Some(horn) = self.horn.as_mut() {
                    horn.punctuation(world, HornCue::Start);
                }
                self.honk_pulse(world, head, true);
            }
        }
    }

    fn honk_pulse(&self, world: World<'_>, head: Option<&CarriageDisplays>, award: bool) {
        let (Some(actor), Some(entities), Some(input)) = (self.player, ENTITIES.get(), INPUT.get())
        else {
            return;
        };
        entities.with_entity(world, actor, |player| {
            let Some(view) = player
                .view()
                .filter(|view| view.kind & moddedmc_api::entities::ENTITY_PLAYER != 0)
            else {
                return;
            };
            if player.vehicle() == Some(self.seat) {
                // HonkPacket.Serverbound uses the first carriage as emitter, but the
                // listener position is always the actual driver's location.
                let source = head
                    .and_then(CarriageDisplays::event_source)
                    .unwrap_or(actor);
                if !world.emit_game_event("minecraft:resonate_15", view.position, Some(source))
                    && source != actor
                {
                    world.emit_game_event("minecraft:resonate_15", view.position, Some(actor));
                }
                if award {
                    input.award_advancement(player, "create:train_whistle", "0");
                }
            }
        });
    }

    fn stop_horn(&mut self, world: World<'_>) {
        if let Some(mut horn) = self.horn.take() {
            if let Some(effects) = crate::EFFECTS.get() {
                effects.stop_entity_audio(world, horn.actor, horn.sound);
            }
            // Loss of the real mount/driver/lease still stops immediately. A
            // released soft tail that already sounded must not play a copy.
            horn.punctuation(world, HornCue::End);
        }
    }

    /// Snapshot crash recipients before the explosion or removal can eject them.
    /// Ordinary passengers qualify; the controlling player only qualifies for
    /// Blind Spot when driving backwards without countering forward movement.
    fn crash_awards(&self, world: World<'_>) -> Vec<(i32, &'static str)> {
        let (Some(entities), Some(actor)) =
            (ENTITIES.get().filter(|_| self.seat != 0), self.player)
        else {
            return Vec::new();
        };
        let players = entities.players(world);
        let mut awards = entities
            .with_entity(world, self.seat, |seat| {
                players
                    .into_iter()
                    .filter(|&player| player != actor && seat.has_indirect_passenger(player))
                    .map(|player| (player, "create:train_crash"))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if self.reversing && self.remote.is_none() {
            awards.push((actor, "create:train_crash_backwards"));
        }
        awards
    }

    fn keys(&self, world: World<'_>) -> Option<i32> {
        let actor = self.player?;
        if self.seat == 0 {
            return None;
        }
        if let Some(remote) = self.remote {
            if world.game_time()? > remote.expires
                || INPUT.get()?.by_uuid(world, &remote.rider)? != actor
            {
                return None;
            }
            return ENTITIES.get()?.with_entity(world, actor, |rider| {
                (live_nonplayer(rider) && rider.vehicle() == Some(self.seat))
                    .then_some(remote.input.keys)
            })?;
        }
        let input = *INPUT.get()?;
        ENTITIES.get()?.with_entity(world, actor, |player| {
            (player.vehicle() == Some(self.seat) && input.game_mode(player) != Some(3))
                .then(|| input.player_input(player))
                .flatten()
        })?
    }

    fn accelerate(&mut self, train: &Train, target: f64) {
        let countering = self.speed * target < 0.0;
        let acceleration = fuel::acceleration(train, target.abs() > self.speed.abs());
        let step = acceleration * if countering { 2.0 } else { 1.0 };
        self.speed += (target - self.speed).clamp(-step, step);
    }

    fn stop_driving(&mut self, world: World<'_>) {
        self.stop_horn(world);
        self.platform.clear(world, self.player);
        self.platform = Default::default();
        let actor = self.player.take();
        if self.seat == 0 {
            return;
        }
        if self.remote.is_some() {
            // Releasing wireless control must never eject a seated passenger.
            self.seat = 0;
            return;
        }
        if let (Some(entities), Some(actor)) = (ENTITIES.get(), actor) {
            entities.with_entity(world, actor, |player| {
                if player.vehicle() == Some(self.seat) {
                    player.stop_riding();
                }
            });
        }
        if let Some(displays) = DISPLAYS.get() {
            displays.remove(world, self.seat);
        }
        self.seat = 0;
    }
}

fn seat(position: [f64; 3]) -> ItemDisplay {
    ItemDisplay {
        position,
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: 0.0,
        context: 0,
        interpolation: 1,
    }
}

impl TrainRuntime {
    pub(super) fn scroll_cab(&mut self, rider: Entity<'_>, up: bool) {
        let Some((id, driver)) = self.drivers.iter_mut().find(|(_, driver)| {
            driver.player == Some(rider.id())
                && driver.remote.is_none()
                && rider.vehicle() == Some(driver.seat)
                && driver.instruments.is_some()
        }) else {
            return;
        };
        if let Some(train) = self
            .trains
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|train| train.id == *id && !train.derailed)
            && let Some(instruments) = &mut driver.instruments
        {
            instruments.detent(train.throttle, up);
        }
    }

    fn cancel_relocation(&mut self, world: World<'_>, actor: i32) {
        if let Some(session) = self.relocations.remove(&actor) {
            relocation::clear_preview(world, actor, session.preview_mask);
        }
    }

    fn relocation_moving(&self, id: i32) -> bool {
        self.drivers
            .get(&id)
            .is_some_and(|driver| driver.speed.abs() > 1.0 / 32.0)
            || self
                .schedules
                .get(&id)
                .is_some_and(|schedule| schedule.speed().abs() > 1.0 / 32.0)
    }

    pub(super) fn relocation_use(
        &mut self,
        ctx: &moddedmc_api::interaction::PreUseRay<'_>,
        content: Content,
        wrench: bool,
    ) -> bool {
        let player = ctx.player;
        let actor = player.id();
        if !wrench {
            self.cancel_relocation(ctx.world, actor);
            return false;
        }
        let Some(mode @ (0 | 1)) = game_mode(player) else {
            self.cancel_relocation(ctx.world, actor);
            return false;
        };
        let Some(uuid) = INPUT.get().and_then(|mobs| mobs.uuid(player)) else {
            return false;
        };
        if !ctx.may_build || player.vehicle().is_some() {
            self.cancel_relocation(ctx.world, actor);
            return false;
        }
        if let Some(session) = self.relocations.get(&actor).copied() {
            let same_train = self
                .loaded_trains()
                .iter()
                .find(|train| train.id == session.train)
                .and_then(|train| train.carriages.get(session.carriage))
                .is_some_and(|carriage| carriage.center() == session.center);
            let creative = mode == 1;
            if session.uuid != uuid
                || ctx.sneaking
                || !same_train
                || self.relocation_moving(session.train)
                || !relocation::within_origin_range(
                    ctx.eye,
                    session.origin,
                    ctx.reach,
                    creative,
                    relocation::railways_rules().unwrap_or(false),
                )
            {
                self.cancel_relocation(ctx.world, actor);
                message(player, "Train relocation aborted");
                return true;
            }
            let Ok(network) = railway::read(&ctx.world) else {
                return true;
            };
            let look = super::math::Vec3 {
                x: ctx.end[0] - ctx.eye[0],
                y: ctx.end[1] - ctx.eye[1],
                z: ctx.end[2] - ctx.eye[2],
            };
            let Some((graph, rear)) = relocation::destination(
                &network,
                ctx.world,
                player,
                ctx.block.map(|(pos, _)| pos),
                look,
                content,
                creative,
            ) else {
                message(player, "Select a valid track for relocation");
                return true;
            };
            if !self.flush_dock_cargo(ctx.world) {
                return true;
            }
            let success = (|| {
                let mut data = station::read(ctx.world)?;
                relocation::relocate(
                    ctx.world,
                    content,
                    &network,
                    &mut data,
                    session.train,
                    graph,
                    rear,
                )?;
                let (saved, key) = station::schedule_save()?;
                let bytes = fastnbt::to_bytes(&data).ok()?;
                (saved.commit(&ctx.world, key, &bytes) == Some(true)).then_some(())
            })()
            .is_some();
            if success {
                self.relocations.retain(|&actor, other| {
                    if other.train == session.train {
                        relocation::clear_preview(ctx.world, actor, other.preview_mask);
                        false
                    } else {
                        true
                    }
                });
                self.reset_schedule_runner(session.train);
                if let Some(mut driver) = self.drivers.remove(&session.train) {
                    driver.stop_driving(ctx.world);
                }
                self.refresh(ctx.world);
                message(player, "Train relocated");
            } else {
                message(player, "Cannot relocate train here");
            }
            return true;
        }
        if ctx.sneaking {
            return false;
        }
        let Some(session) = relocation::select(self.loaded_trains(), ctx, uuid) else {
            return false;
        };
        if self.relocation_moving(session.train) {
            message(player, "Cannot relocate a moving train");
        } else {
            self.relocations.insert(actor, session);
            message(player, "Select a track to relocate the train");
        }
        true
    }

    pub(super) fn station_template_docks_changed(&mut self) -> bool {
        let docks = || {
            self.loaded_trains()
                .iter()
                .filter_map(|train| train.dock().map(|dock| (train.id, dock)))
        };
        let changed = self.station_template_docks.len() != docks().count()
            || docks().any(|(id, dock)| self.station_template_docks.get(&id) != Some(dock));
        if changed {
            let current = docks().map(|(id, dock)| (id, dock.clone())).collect();
            self.station_template_docks = current;
        }
        changed
    }

    pub(super) fn loaded_trains(&self) -> &[Train] {
        self.trains.as_deref().unwrap_or_default()
    }

    pub(crate) fn observed_train_name(&self, position: Pos) -> Option<String> {
        let id = self.observers.current_train(position)?;
        let train = self.trains.as_ref()?.iter().find(|train| train.id == id)?;
        Some(super::train_names::display_name(&train.name))
    }

    pub(crate) fn station_name(&self, position: Pos) -> Option<&str> {
        let selection = self
            .stations
            .iter()
            .find_map(|(selection, &pos)| (pos == position).then_some(selection))?;
        self.station_names.get(selection).map(String::as_str)
    }

    pub(crate) fn present_train(&self, position: Pos) -> Option<super::display_data::PresentTrain> {
        let selection = self
            .stations
            .iter()
            .find_map(|(selection, &pos)| (pos == position).then_some(selection))?;
        let train = self
            .trains
            .as_ref()?
            .iter()
            .find(|train| train.dock() == Some(selection))?;
        Some(super::display_data::PresentTrain {
            id: train.id,
            name: super::train_names::display_name(&train.name),
            waiting_status: if self.drivers.contains_key(&train.id) {
                None
            } else {
                train
                    .schedule
                    .as_ref()
                    .filter(|schedule| schedule.running())
                    .and_then(|schedule| schedule.waiting_status())
            },
        })
    }

    pub(crate) fn dock_bodies(
        &mut self,
    ) -> impl Iterator<Item = (i32, &mut crate::contraption::Blocks)> {
        let pending = &self.dock_cargo_pending;
        self.trains
            .iter_mut()
            .flatten()
            .filter(move |train| !pending.contains(&train.id))
            .flat_map(|train| {
                let id = train.id;
                train
                    .carriages
                    .iter_mut()
                    .map(move |carriage| (id, &mut carriage.blocks))
            })
    }

    pub(crate) fn save_dock_cargo(&mut self, world: World<'_>, changed: impl Iterator<Item = i32>) {
        for id in changed {
            if let Some(train) = self
                .trains
                .iter_mut()
                .flatten()
                .find(|train| train.id == id)
            {
                train.cargo_exchanged();
            }
            self.dock_cargo_pending.insert(id);
        }
        if !self.flush_dock_cargo(world) {
            moddedmc_api::warn("Could not save docked train fluid cargo");
        }
    }

    fn flush_dock_cargo(&mut self, world: World<'_>) -> bool {
        if self.dock_cargo_pending.is_empty() {
            return true;
        }
        let ids: Vec<_> = self.dock_cargo_pending.iter().copied().collect();
        if !station::save_running_trains(
            world,
            self.trains
                .iter()
                .flatten()
                .filter(|train| self.dock_cargo_pending.contains(&train.id)),
            &ids,
        ) {
            return false;
        }
        self.dock_cargo_pending.clear();
        true
    }

    pub(crate) fn use_observer_filter(
        &mut self,
        context: &mut moddedmc_api::interaction::UseBlock<'_>,
        content: Content,
    ) -> moddedmc_api::interaction::BlockUseResult {
        self.observers.use_filter(context, content)
    }

    pub(super) fn installed_schedule(&mut self, id: i32) {
        if let Some(status) = self.train_status.get_mut(&id) {
            status.new_schedule();
        }
        self.reset_schedule_runner(id);
    }

    pub(super) fn reset_schedule_runner(&mut self, id: i32) {
        self.schedules.remove(&id);
    }

    pub(super) fn refresh(&mut self, world: World<'_>) {
        if !self.flush_dock_cargo(world) {
            return;
        }
        self.trains = None;
        if let Some(data) = station::read(world) {
            self.train_status
                .retain(|id, _| data.trains.iter().any(|train| train.id == *id));
            self.schedules.retain(|id, _| {
                data.trains
                    .iter()
                    .any(|train| train.id == *id && train.schedule.is_some())
            });
            self.shown.retain(|id, shown| {
                let exists = data.trains.iter().any(|train| train.id == *id);
                if !exists {
                    for display in shown {
                        display.clear(world);
                    }
                }
                exists
            });
        }
    }

    pub(crate) fn coupler_changes(&mut self, world: World<'_>, time: u64) -> Vec<Pos> {
        if time.is_multiple_of(6)
            && let Some(&content) = crate::CONTENT.get()
        {
            return couplers::poll(world, content, &mut self.coupler_signals);
        }
        Vec::new()
    }

    /// A held map repaints continually. Read the same small station views
    /// already loaded for the train tick, not the train archives each time.
    pub(super) fn map_station_source(
        &self,
        world: World<'_>,
        content: Content,
        source: Pos,
    ) -> moddedmc_api::interaction::MapWaypointSourceView {
        use moddedmc_api::interaction::MapWaypointSourceView::{Missing, Present, Unavailable};

        if self.trains.is_none() {
            // The next tick refreshes the views after load, placement or rename.
            return Unavailable;
        }
        let Some((selection, _)) = self.stations.iter().find(|(_, at)| **at == source) else {
            return Missing;
        };
        let Some(state) = world.block_state(super::targeting::pos(selection.target)) else {
            return Unavailable;
        };
        if super::runtime::track_state(content, state).is_none()
            || self.network.as_ref().is_some_and(|(revision, data)| {
                *revision == railway::revision()
                    && super::targeting::directed_edge(data, world, content, selection).is_none()
            })
        {
            return Missing;
        }
        let Some(caption) = self.station_names.get(selection) else {
            return Unavailable;
        };
        Present {
            anchor: station::map_anchor(world, selection),
            caption: caption.clone(),
        }
    }

    pub(super) fn has_driver(&self, world: World<'_>, id: i32) -> bool {
        self.drivers
            .get(&id)
            .is_some_and(|driver| driver.keys(world).is_some())
    }

    /// Refresh a short-lived manual-control lease for a real, UUID-resolved
    /// non-player passenger of a captured carriage seat. Nothing here binds
    /// a free-standing entity to a train or takes over a player's controls.
    pub(super) fn submit_seated_controls(
        &mut self,
        world: World<'_>,
        rider: [u8; 16],
        strengths: [u8; 6],
    ) -> Option<()> {
        if strengths.iter().any(|&strength| strength > 15) {
            return None;
        }
        let expires = world.game_time()?.saturating_add(REMOTE_LEASE_TICKS);
        let id = INPUT.get()?.by_uuid(world, &rider)?;
        let carrier = ENTITIES.get()?.with_entity(world, id, |entity| {
            live_nonplayer(entity).then(|| entity.vehicle()).flatten()
        })??;
        let (train, carriage, cabs) = self.trains.as_ref()?.iter().find_map(|train| {
            if train.derailed {
                return None;
            }
            if train
                .schedule
                .as_ref()
                .is_some_and(|schedule| schedule.active())
            {
                return None;
            }
            train
                .carriages
                .iter()
                .enumerate()
                .find_map(|(index, carriage)| {
                    Some((train.id, index, carriage.seated_cabs(world, carrier)?))
                })
        })?;
        let input = RemoteInput::new(cabs, strengths);
        if let Some(driver) = self.drivers.get_mut(&train) {
            let same = driver.remote.is_some_and(|remote| remote.rider == rider);
            if !same && driver.keys(world).is_some() {
                return None;
            }
            if !input.active() {
                if same {
                    driver.stop_driving(world);
                }
                return Some(());
            }
            if same {
                driver.player = Some(id);
                driver.seat = carrier;
                driver.carriage = carriage;
                driver.remote = Some(RemoteDriver {
                    rider,
                    expires,
                    input,
                });
                if driver.speed == 0.0 {
                    driver.forward = input.cab_forward;
                }
                return Some(());
            }
        } else if !input.active() {
            return Some(());
        }
        let mut driver = Driver {
            player: Some(id),
            seat: carrier,
            carriage,
            cab: None,
            speed: 0.0,
            forward: input.cab_forward,
            reversing: false,
            remote: Some(RemoteDriver {
                rider,
                expires,
                input,
            }),
            horn: None,
            platform: Default::default(),
            double_ended: false,
            instruments: None,
        };
        if let Some(mut old) = self.drivers.remove(&train) {
            old.stop_driving(world);
            driver.speed = old.speed;
            if old.speed != 0.0 {
                driver.forward = old.forward;
            }
        }
        self.drivers.insert(train, driver);
        Some(())
    }

    /// The persisted cart has been exchanged for an item (or discarded in
    /// Creative). Release its controller before removing the visible parts.
    pub(super) fn recovered_portable(&mut self, world: World<'_>, id: i32) {
        if let Some(mut driver) = self.drivers.remove(&id) {
            driver.stop_driving(world);
        }
        if let Some(carriages) = self.shown.remove(&id) {
            for mut carriage in carriages {
                carriage.clear(world);
            }
        }
        self.schedules.remove(&id);
        if let Some(trains) = &mut self.trains {
            trains.retain(|train| train.id != id);
        }
        self.refresh(world);
    }

    pub(super) fn coupler_split(&mut self, world: World<'_>, front: i32, back: i32, split: usize) {
        if let Some(displays) = self
            .shown
            .get_mut(&front)
            .filter(|parts| split < parts.len())
        {
            let rear = displays.split_off(split);
            self.shown.insert(back, rear);
        }
        if self
            .drivers
            .get(&front)
            .is_some_and(|driver| driver.carriage >= split)
            && let Some(mut driver) = self.drivers.remove(&front)
        {
            driver.carriage -= split;
            self.drivers.insert(back, driver);
        }
        self.schedules.remove(&front);
        self.refresh(world);
    }

    pub(super) fn coupler_join(&mut self, world: World<'_>, front: i32, back: i32, split: usize) {
        if let Some(mut rear) = self.shown.remove(&back) {
            if let Some(parts) = self
                .shown
                .get_mut(&front)
                .filter(|parts| parts.len() == split)
            {
                parts.append(&mut rear);
            } else {
                for mut display in rear {
                    display.clear(world);
                }
            }
        }
        if let Some(mut driver) = self.drivers.remove(&back) {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.drivers.entry(front) {
                driver.carriage += split;
                entry.insert(driver);
            } else {
                driver.stop_driving(world);
            }
        }
        self.schedules.remove(&front);
        self.schedules.remove(&back);
        self.refresh(world);
    }

    pub(super) fn board_at_rail(
        &mut self,
        world: World<'_>,
        position: Pos,
        player: Entity<'_>,
    ) -> bool {
        let (Some(dimension), Some(data)) = (world.dimension_id(), station::read(world)) else {
            return false;
        };
        data.trains
            .iter()
            .find(|train| {
                train.station.dimension == dimension
                    && train.cab().is_some_and(|index| {
                        let (frame, _) = train.carriages[index].transform();
                        offset(frame.anchor, [0, -1, 0]) == position
                    })
            })
            .is_some_and(|train| self.board(world, train, player))
    }

    pub(super) fn board(&mut self, world: World<'_>, train: &Train, player: Entity<'_>) -> bool {
        if self.drivers.get(&train.id).is_some_and(|driver| {
            driver.player.is_some()
                && driver.remote.is_none()
                && (driver.speed != 0.0 || driver.keys(world).is_some())
        }) {
            return false;
        }
        self.mount_driver(world, train, player, None)
    }

    /// The portable controls inherit Create's click-to-release and
    /// controller transfer behavior. Keep ordinary train boarding unchanged.
    pub(super) fn operate_portable(&mut self, world: World<'_>, train: &Train, player: Entity<'_>) {
        if game_mode(player) == Some(3) {
            return;
        }
        if let Some(driver) = self.drivers.get_mut(&train.id)
            && driver.seat != 0
            && driver.player == Some(player.id())
            && player.vehicle() == Some(driver.seat)
        {
            driver.stop_driving(world);
            return;
        }
        // Mount the new controller before releasing the old one. This keeps
        // the current controller and speed intact if the new mount fails.
        if self.mount_driver(world, train, player, None) {
            message(player, "Drive with W/S and steer with A/D");
        }
    }

    fn mount_driver(
        &mut self,
        world: World<'_>,
        train: &Train,
        player: Entity<'_>,
        mounted: Option<(usize, MountedCab)>,
    ) -> bool {
        if train.derailed || game_mode(player) == Some(3) || !self.flush_dock_cargo(world) {
            return false;
        }
        let take_over = train
            .schedule
            .as_ref()
            .is_some_and(|schedule| schedule.running());
        let current_speed = self
            .schedules
            .get(&train.id)
            .map_or(0.0, ScheduleRunner::speed);
        let (Some(displays), Some(carriage)) = (
            DISPLAYS.get(),
            mounted.map(|(index, _)| index).or_else(|| train.cab()),
        ) else {
            return false;
        };
        let cab = mounted.map(|(_, cab)| cab);
        let position = train.carriages[carriage].driver_position_for(cab);
        // The empty-scale display is a mount with no saved entity or visible item.
        let nbt = fastnbt::nbt!({ "id": "minecraft:stone", "count": 1i32 });
        let Ok(stack) = fastnbt::to_bytes(&nbt) else {
            return false;
        };
        let Some(seat_id) = displays.spawn_item(world, &stack, &seat(position)) else {
            return false;
        };
        if !player.start_riding(seat_id, false) {
            displays.remove(world, seat_id);
            return false;
        }
        if take_over {
            let paused = station::read(world).is_some_and(|mut data| {
                let Some(schedule) = data
                    .trains
                    .iter_mut()
                    .find(|saved| saved.id == train.id)
                    .and_then(|saved| saved.schedule.as_mut())
                    .filter(|schedule| schedule.running())
                else {
                    return false;
                };
                schedule.paused = true;
                schedule.clear_motion();
                schedule.clear_signal_wait();
                schedule.clear_reservations();
                station::write(world, &data)
            });
            if !paused {
                player.stop_riding();
                displays.remove(world, seat_id);
                return false;
            }
            self.schedules.remove(&train.id);
            self.refresh(world);
        }
        let mut driver = Driver {
            player: Some(player.id()),
            seat: seat_id,
            carriage,
            cab,
            speed: current_speed,
            forward: true,
            reversing: false,
            remote: None,
            horn: None,
            platform: Default::default(),
            double_ended: train.rear_controls(),
            instruments: None,
        };
        if let Some(mut old) = self.drivers.remove(&train.id) {
            old.stop_driving(world);
            driver.speed = old.speed;
            driver.forward = old.forward;
        }
        if train.portable_definition().is_none()
            && let (Some(entities), Some(input)) = (ENTITIES.get(), INPUT.get())
            && let Some(uuid) = entities
                .with_entity(world, seat_id, |mount| input.uuid(mount))
                .flatten()
        {
            let carriage = &train.carriages[carriage];
            let mut instruments = Instruments::new(uuid);
            instruments.show(
                world,
                seat_id,
                train,
                driver.speed,
                carriage.cab_heading(cab),
            );
            driver.instruments = Some(instruments);
        }
        self.drivers.insert(train.id, driver);
        true
    }

    /// A vanilla mob mounted in a captured conductor seat is the released
    /// schedule interaction target. Nearby seats/mobs cannot resume a train.
    pub(super) fn resume_from_conductor(&mut self, world: World<'_>, carrier: i32) -> Option<bool> {
        if !self.flush_dock_cargo(world) {
            return None;
        }
        let mut data = station::read(world)?;
        let train = data.trains.iter_mut().find(|train| {
            train
                .schedule
                .as_ref()
                .is_some_and(|schedule| schedule.active() && schedule.paused)
                && train
                    .carriages
                    .iter()
                    .any(|carriage| carriage.seated_cabs(world, carrier).is_some())
        })?;
        let id = train.id;
        if self.has_driver(world, id) {
            return Some(false);
        }
        train.schedule.as_mut()?.paused = false;
        if !station::write(world, &data) {
            return Some(false);
        }
        self.reset_schedule_runner(id);
        self.refresh(world);
        Some(true)
    }

    fn operate_cab(
        &mut self,
        world: World<'_>,
        train: &Train,
        carriage: usize,
        local: [i32; 3],
        player: Entity<'_>,
    ) {
        let Some(cab) = train
            .carriages
            .get(carriage)
            .and_then(|car| car.mounted_cab(local))
        else {
            return;
        };
        if let Some(driver) = self.drivers.get_mut(&train.id)
            && driver.player.is_some()
            && driver.remote.is_none()
            && (driver.speed != 0.0 || driver.keys(world).is_some())
        {
            if driver.carriage == carriage
                && driver.cab == Some(cab)
                && driver.player == Some(player.id())
                && player.vehicle() == Some(driver.seat)
            {
                driver.stop_driving(world);
            }
            return;
        }
        if self.mount_driver(world, train, player, Some((carriage, cab))) {
            message(player, "Drive with W/S and steer with A/D");
        }
    }

    /// Companion's advertised empty-hand use produces an ordinary server ray
    /// even on an air miss. Only a loaded, unobstructed, aligned Controls
    /// block at the nearest carriage hit can take over; this does not add a
    /// general client display allowlist.
    pub(super) fn use_cab_ray(&mut self, ctx: &PreUseRay<'_>) -> bool {
        let Some((id, carriage, local, fraction, cab, seat, anchor)) = self
            .loaded_trains()
            .iter()
            .filter(|train| self.shown.contains_key(&train.id))
            .flat_map(|train| {
                train
                    .carriages
                    .iter()
                    .enumerate()
                    .filter_map(move |(index, car)| {
                        let (fraction, local) =
                            car.first_mounted_hit(ctx.world, ctx.eye, ctx.end)?;
                        Some((
                            train.id,
                            index,
                            local,
                            fraction,
                            car.mounted_cab(local).is_some(),
                            car.mounted_seat(local),
                            car.transform().0.anchor,
                        ))
                    })
            })
            .min_by(|a, b| a.3.total_cmp(&b.3))
        else {
            return false;
        };
        if !cab && !seat {
            return false;
        }
        let hit = std::array::from_fn(|i| ctx.eye[i] + (ctx.end[i] - ctx.eye[i]) * fraction);
        if ctx.world.raycast(ctx.eye, hit, Some(ctx.player.id())) != Some((None, None)) {
            return false;
        }
        if seat {
            if crate::seat::leashed_passenger(ctx.world, ctx.player).is_none() {
                return false;
            }
            self.leashed_seat_uses
                .insert(ctx.player.id(), (id, carriage, local, anchor));
            return true;
        }
        let Some(data) = station::read(ctx.world) else {
            return false;
        };
        let Some(train) = data.trains.iter().find(|train| train.id == id) else {
            return false;
        };
        self.operate_cab(ctx.world, train, carriage, local, ctx.player);
        true
    }

    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        content: Content,
        time: u64,
        events: &[ContentEvent],
    ) -> bool {
        if !self.flush_dock_cargo(world) {
            return false;
        }
        self.impact_contacts.begin_tick(time);
        // A selection is a live gesture, not a saved train capability.
        // Drop it when the player disconnects, switches away from the wrench,
        // or the selected carriage moves before the next click.
        if !self.relocations.is_empty() {
            let trains = self.trains.as_deref().unwrap_or_default();
            let drivers = &self.drivers;
            let schedules = &self.schedules;
            self.relocations.retain(|&actor, session| {
                let stationary = trains
                    .iter()
                    .find(|train| train.id == session.train)
                    .and_then(|train| train.carriages.get(session.carriage))
                    .is_some_and(|carriage| carriage.center() == session.center)
                    && drivers
                        .get(&session.train)
                        .is_none_or(|driver| driver.speed.abs() <= 1.0 / 32.0)
                    && schedules
                        .get(&session.train)
                        .is_none_or(|schedule| schedule.speed().abs() <= 1.0 / 32.0);
                let keep = ENTITIES.get().and_then(|entities| {
                    entities.with_entity(world, actor, |player| {
                        let still_holding = INPUT.get().and_then(|mobs| mobs.uuid(player))
                            == Some(session.uuid)
                            && matches!(game_mode(player), Some(0 | 1))
                            && player.may_build()
                            && player
                                .player_selected_slot()
                                .and_then(|slot| player.player_inventory_item(slot))
                                .as_deref()
                                == Some(crate::WRENCH);
                        if !stationary && still_holding {
                            message(player, "Cannot relocate a moving train");
                        }
                        stationary && still_holding
                    })
                }) == Some(true);
                if !keep {
                    relocation::clear_preview(world, actor, session.preview_mask);
                }
                keep
            });
        }
        if time.is_multiple_of(SWITCH_UPDATE_INTERVAL) {
            switches::acknowledge(world, &mut self.switch_requests);
        }
        let reload = self.trains.is_none();
        if reload {
            let (Some(dimension), Some(data)) = (world.dimension_id(), station::read(world)) else {
                return false;
            };
            self.stations = data.controller_positions(dimension);
            self.station_names = data.station_names(dimension);
            self.trains = Some(
                data.trains
                    .into_iter()
                    .filter(|train| train.station.dimension == dimension)
                    .collect(),
            );
        }
        for &position in self.stations.values() {
            self.station_template_changed |= station::collect_landed_templates(
                world,
                position,
                content,
                time,
                &mut self.last_template_flush,
            );
        }
        let Some(trains) = self.trains.as_mut() else {
            return false;
        };
        for train in &mut *trains {
            // TrainStatus belongs to the train, not its active route: the owner
            // can log back in after the schedule has already finished.
            if let Some(status) = self.train_status.get_mut(&train.id) {
                status.deliver(world, train.owner, &train.name);
            }
            for carriage in &mut train.carriages {
                carriage.prepare_mounted_world_actors();
            }
        }
        let mut moved = Vec::new();
        let mut impact_steps = Vec::new();
        let mut dirty = Vec::new();
        if reload {
            for train in trains.iter_mut().filter(|train| train.manual_speed != 0.0) {
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    self.drivers.entry(train.id)
                {
                    if let Some(coast) = Driver::coasting(train) {
                        entry.insert(coast);
                    } else {
                        train.manual_speed = 0.0;
                        dirty.push(train.id);
                    }
                }
            }
        }
        let mut occupancy_changed = reload;
        let mut changed_blocks = Vec::new();
        let mut schedule_pulses = Vec::new();
        let mut crash_effects = Vec::new();
        let mut crash_players = Vec::new();
        let mut cab_uses = Vec::new();
        let seat_uses = std::mem::take(&mut self.leashed_seat_uses);
        for train in trains.iter_mut() {
            let Some(shown) = self.shown.get_mut(&train.id) else {
                continue;
            };
            let mut crew_changed = false;
            let mut used = false;
            let mut door_toggles = Vec::new();
            for (index, (carriage, display)) in train.carriages.iter_mut().zip(shown).enumerate() {
                let mut cabs = Vec::new();
                used |= display.apply_clicks(world, carriage, &mut door_toggles, &mut cabs);
                for (&player, &(target, car, local, anchor)) in &seat_uses {
                    if target == train.id && car == index && anchor == carriage.transform().0.anchor
                    {
                        used |= carriage.board_occupied_slot(world, local, player, true);
                    }
                }
                crew_changed |= carriage.refresh_conductors(world);
                cab_uses.extend(
                    cabs.into_iter()
                        .map(|(local, player)| (train.id, index, local, player)),
                );
            }
            for (filter, disabled) in door_toggles {
                for carriage in &mut train.carriages {
                    carriage.blocks.set_actor_filter_disabled(&filter, disabled);
                }
            }
            if used {
                changed_blocks.push(train.id);
            }
            if used || crew_changed {
                dirty.push(train.id);
            }
        }
        let scheduled = trains
            .iter()
            .any(|train| !train.derailed && train.schedule.as_ref().is_some_and(|s| s.running()));
        self.observers.sync(world, content, events);
        let driving = scheduled || !self.drivers.is_empty();
        if driving || !self.observers.is_empty() || !trains.is_empty() {
            let revision = railway::revision();
            if reload
                || self
                    .network
                    .as_ref()
                    .is_none_or(|(old, _)| *old != revision)
            {
                self.network = railway::read(&world).ok().map(|data| (revision, data));
                if let Some((_, network)) = &self.network {
                    for train in trains.iter_mut() {
                        if train.reattach_wheels(network) == Some(true) {
                            dirty.push(train.id);
                            occupancy_changed = true;
                            self.schedules.remove(&train.id);
                        }
                        if train.remember_wheel_gaps(network) {
                            dirty.push(train.id);
                        }
                    }
                }
            }
        }
        if let Some((revision, network)) = &self.network {
            self.observers
                .tick(world, content, *revision, network, trains);
            if time.is_multiple_of(4)
                && !self.relocations.is_empty()
                && let Some(entities) = ENTITIES.get()
            {
                for (&actor, session) in &mut self.relocations {
                    entities.with_entity(world, actor, |player| {
                        relocation::refresh_preview(
                            world, content, network, trains, player, session,
                        );
                    });
                }
            }
        }
        if driving {
            let mut stations = None;
            let mut docked: HashMap<_, _> = trains
                .iter()
                .filter_map(|train| Some((train.dock()?.clone(), train.id)))
                .collect();
            let automatic_switches = self.network.as_ref().is_some_and(|(_, network)| {
                network
                    .graphs
                    .iter()
                    .any(|saved| saved.graph.has_automatic_switches)
            });
            let mut signals = self
                .network
                .as_ref()
                .map(|(_, network)| SignalPlan::load(world, content, network, trains));
            self.drivers.retain(|id, driver| {
                let Some(train) = trains.iter_mut().find(|train| train.id == *id) else {
                    driver.stop_driving(world);
                    return false;
                };
                if train.schedule.as_ref().is_some_and(|schedule| {
                    (driver.remote.is_some() && schedule.active())
                        || (driver.player.is_none() && schedule.running())
                }) {
                    driver.stop_driving(world);
                    if train.manual_speed != 0.0 {
                        train.manual_speed = 0.0;
                        dirty.push(*id);
                    }
                    return false;
                }
                // The save is available at boot before a distant player's
                // chunks. No physical step can be tested there yet: keep the
                // saved momentum, without loading chunks or attaching a rider.
                if driver.player.is_none()
                    && train
                        .carriages
                        .iter()
                        .any(|carriage| state_at(world, carriage.transform().0.anchor).is_none())
                {
                    return true;
                }
                let keys = driver.keys(world).filter(|_| {
                    driver.remote.is_none()
                        || train
                            .carriages
                            .get(driver.carriage)
                            .and_then(|carriage| carriage.seated_cabs(world, driver.seat))
                            .is_some()
                });
                if let Some(schedule) = &mut train.schedule
                    && !schedule.reserved_signals.is_empty()
                {
                    schedule.reserved_signals.clear();
                    if let Some(signals) = &mut signals {
                        occupancy_changed |= signals.replace_reservations(*id, &[]);
                    }
                    dirty.push(*id);
                }
                if let Some(keys) = keys {
                    let head = self.shown.get(id).and_then(|shown| shown.first());
                    driver.update_horn(world, train, head, keys);
                    if driver.remote.is_none()
                        && let Some(instruments) = &mut driver.instruments
                        && instruments.apply(train)
                    {
                        dirty.push(*id);
                    }
                } else {
                    driver.stop_driving(world);
                }
                let fuel_before = train.fuel_ticks;
                let impact_step = if driver.speed != 0.0
                    || keys.is_some_and(|keys| {
                        keys & (PLAYER_INPUT_FORWARD | PLAYER_INPUT_BACKWARD | PLAYER_INPUT_JUMP)
                            != 0
                    }) {
                    let controlled =
                        (keys.is_some() && driver.remote.is_none()).then_some(driver.carriage);
                    super::impact::Step::capture(train, driver.player, controlled)
                } else {
                    None
                };
                let old_dock = train.dock().cloned();
                let platforms = super::manual_station::Platforms {
                    names: &self.station_names,
                    docked: &docked,
                };
                if let (Some((_, network)), Some(signals)) = (&self.network, &mut signals)
                    && tick_driver(
                        world,
                        content,
                        network,
                        train,
                        driver,
                        keys.unwrap_or(0),
                        &mut stations,
                        &platforms,
                        signals,
                    )
                {
                    if train.dock() != old_dock.as_ref() {
                        if let Some(old) = old_dock {
                            docked.remove(&old);
                        }
                        if let Some(new) = train.dock() {
                            docked.insert(new.clone(), *id);
                        }
                    }
                    occupancy_changed |= signals.update_train(train);
                    if automatic_switches {
                        switches::request_from_train(&mut self.switch_requests, network, train);
                    }
                    moved.push(*id);
                    impact_steps.extend(impact_step);
                    dirty.push(*id);
                } else if train.fuel_ticks != fuel_before {
                    dirty.push(*id);
                }
                if train.fuel_ticks > fuel_before {
                    changed_blocks.push(*id);
                }
                if train.portable_definition().is_none() && train.manual_speed != driver.speed {
                    train.manual_speed = driver.speed;
                    if dirty.last() != Some(id) {
                        dirty.push(*id);
                    }
                }
                driver.seat != 0 || driver.speed != 0.0
            });
            if scheduled && let (Some((_, network)), Some(signals)) = (&self.network, &mut signals)
            {
                let traffic = super::schedule::RouteTrafficCosts::snapshot(
                    network,
                    trains,
                    |id| self.drivers.get(&id).is_some_and(|driver| driver.seat != 0),
                    &self.schedules,
                    world.game_time(),
                );
                let mut docks: HashMap<_, _> = trains
                    .iter()
                    .filter_map(|train| train.dock().map(|dock| (dock.clone(), train.id)))
                    .collect();
                for train in trains.iter_mut() {
                    // ScheduleRuntime.tick stops before instructions or dwell on a wreck.
                    if train.derailed {
                        continue;
                    }
                    if self.drivers.contains_key(&train.id) {
                        self.schedules.remove(&train.id);
                        // A schedule taken over by a driver stays paused. A new
                        // automatic Depot visit may instead have a live dwell;
                        // observe it at the dock, without moving the train twice.
                        if train
                            .schedule
                            .as_ref()
                            .is_some_and(|s| s.automatic && s.running())
                            && let Some(station) =
                                train.dock().and_then(|dock| self.stations.get(dock))
                            && super::schedule::tick_dwell(world, content, train, Some(*station))
                                == Some(true)
                        {
                            dirty.push(train.id);
                        }
                        continue;
                    }
                    if !train
                        .schedule
                        .as_ref()
                        .is_some_and(|schedule| schedule.running())
                    {
                        continue;
                    }
                    let before = train.dock().cloned();
                    let runner = self.schedules.entry(train.id).or_default();
                    let route_traffic = super::schedule::NamedRouteTraffic {
                        signals,
                        docks: &docks,
                        endpoints: &traffic,
                    };
                    let status = self.train_status.entry(train.id).or_default();
                    let mut step = super::schedule::InstructionStep {
                        time,
                        traffic: route_traffic,
                        status,
                    };
                    let prepared =
                        runner.prepare_instruction(world, content, network, train, &mut step);
                    let available = train
                        .schedule
                        .as_ref()
                        .and_then(|schedule| schedule.destination())
                        .and_then(|destination| docks.get(destination))
                        .is_none_or(|&id| id == train.id);
                    let fuel_before = train.fuel_ticks;
                    let previously_reserved = train
                        .schedule
                        .as_ref()
                        .is_some_and(|schedule| !schedule.reserved_signals.is_empty());
                    let station = before
                        .as_ref()
                        .and_then(|dock| self.stations.get(dock))
                        .copied();
                    let impact_step = super::impact::Step::capture(train, None, None);
                    let (mut changed, travelled) = runner.tick(
                        world,
                        content,
                        time,
                        network,
                        signals,
                        train,
                        step.status,
                        available,
                        station,
                        &traffic,
                    );
                    schedule_pulses.extend(runner.take_signal());
                    changed |= runner.checkpoint_motion(train);
                    // Apply a due cross-signal instruction on this tick rather
                    // than losing it if the server stops before the next one.
                    if runner.rechecking() {
                        changed |=
                            runner.prepare_instruction(world, content, network, train, &mut step);
                    }
                    if travelled {
                        occupancy_changed |= signals.update_train(train);
                    }
                    if let Some(schedule) = &mut train.schedule
                        && (previously_reserved || !schedule.reserved_signals.is_empty())
                    {
                        let count = schedule.reserved_signals.len();
                        signals.retain_ahead_claims(train.id, &mut schedule.reserved_signals);
                        changed |= count != schedule.reserved_signals.len();
                        occupancy_changed |=
                            signals.replace_reservations(train.id, &schedule.reserved_signals);
                    }
                    if train.fuel_ticks > fuel_before {
                        changed_blocks.push(train.id);
                    }
                    if changed || prepared {
                        dirty.push(train.id);
                        if let Some(before) = before {
                            docks.remove(&before);
                        }
                        if let Some(dock) = train.dock() {
                            docks.insert(dock.clone(), train.id);
                        }
                    }
                    if travelled {
                        moved.push(train.id);
                        impact_steps.extend(impact_step);
                        if automatic_switches {
                            switches::request_from_train(&mut self.switch_requests, network, train);
                        }
                    }
                }
            }
        }
        if let Some((_, network)) = &self.network {
            let removed = super::handcar_collision::collisions(
                world,
                network,
                trains,
                &moved,
                |id| {
                    self.drivers.get(&id).map_or_else(
                        || self.schedules.get(&id).map_or(0.0, ScheduleRunner::speed),
                        |driver| driver.speed,
                    )
                },
                |ids, point, power| {
                    for train in trains.iter().filter(|train| ids.contains(&train.id)) {
                        award_crash(world, train, self.drivers.get(&train.id));
                    }
                    if let Some(power) = power {
                        super::handcar_collision::explode(world, point, power);
                    }
                },
            );
            occupancy_changed |= !removed.is_empty();
            for id in &removed {
                if let Some(mut driver) = self.drivers.remove(id) {
                    driver.stop_driving(world);
                }
                if let Some(carriages) = self.shown.remove(id) {
                    for mut carriage in carriages {
                        carriage.clear(world);
                    }
                }
                self.schedules.remove(id);
            }
            if !removed.is_empty() {
                trains.retain(|train| !removed.contains(&train.id));
                dirty.retain(|id| !removed.contains(id));
            }
            for (ids, point) in
                super::handcar_collision::ordinary_collisions(world, network, trains, &moved)
            {
                let [first, second] = ids.map(|id| {
                    self.drivers.get(&id).map_or_else(
                        || self.schedules.get(&id).map_or(0.0, ScheduleRunner::speed),
                        |driver| driver.speed,
                    )
                });
                crash_effects.push((
                    point,
                    super::handcar_collision::explosion_power(first, second),
                ));
                for train in trains.iter_mut().filter(|train| ids.contains(&train.id)) {
                    award_crash(world, train, self.drivers.get(&train.id));
                    if let Some(mut driver) = self.drivers.remove(&train.id) {
                        if driver.remote.is_none()
                            && let Some(player) = driver.player
                        {
                            crash_players.push(player);
                        }
                        driver.stop_driving(world);
                    }
                    self.schedules.remove(&train.id);
                    train.derail();
                    dirty.push(train.id);
                }
                occupancy_changed = true;
            }
        }
        for train in trains.iter_mut() {
            let shown = self.shown.entry(train.id).or_default();
            shown.resize_with(train.carriages.len(), CarriageDisplays::default);
            if !train
                .carriages
                .iter()
                .zip(shown.iter_mut())
                .any(|(carriage, display)| display.has_doors(carriage))
            {
                continue;
            }
            let stop = train
                .dock()
                .and_then(|dock| self.stations.get(dock))
                .copied();
            let mode = if moved.contains(&train.id) {
                DoorControl::None
            } else if let Some(pos) = stop {
                if state_at(world, pos).is_none() {
                    continue;
                }
                DoorControl::at(world, pos, station::ID).unwrap_or(DoorControl::None)
            } else {
                DoorControl::None
            };
            let mut changed = false;
            for (carriage, display) in train.carriages.iter_mut().zip(shown) {
                changed |= display.control_doors(world, carriage, mode, reload);
            }
            if changed {
                dirty.push(train.id);
                changed_blocks.push(train.id);
            }
        }
        for train in trains
            .iter()
            .filter(|train| reload || moved.contains(&train.id))
        {
            if reload {
                train.restore_seat_positions(world);
            }
            train.move_operator(world);
        }
        let mut mounted_contacts = HashSet::new();
        let mut parcel_visits = Vec::new();
        for train in trains.iter_mut() {
            let mut changed = false;
            for (index, carriage) in train.carriages.iter_mut().enumerate() {
                let owner = crate::mounted_contacts::Owner::TrainCarriage(train.id, index);
                let effects = carriage.tick_mounted_world_actors(world, owner, train.derailed);
                if effects.owns_contact {
                    mounted_contacts.insert(owner);
                }
                changed |= effects.actor_state;
                if !effects.visits.is_empty() {
                    parcel_visits.push((train.id, index, effects.visits));
                }
            }
            if changed {
                dirty.push(train.id);
            }
        }
        // Coupling, disassembly, relocation, and unloaded carriages must not
        // leave a receiver powered by an actor which no longer owns it.
        for owner in self.mounted_world_contacts.difference(&mounted_contacts) {
            crate::mounted_contacts::clear_owner(world, *owner);
        }
        self.mounted_world_contacts = mounted_contacts;
        if !dirty.is_empty()
            && !station::save_running_trains(
                world,
                trains.iter().filter(|train| dirty.contains(&train.id)),
                &changed_blocks,
            )
        {
            moddedmc_api::warn("Could not save running trains");
            for id in changed_blocks {
                if let Some(shown) = self.shown.remove(&id) {
                    for mut carriage in shown {
                        carriage.clear(world);
                    }
                }
            }
            self.trains = None;
            for driver in self.drivers.values_mut() {
                driver.speed = 0.0;
                driver.stop_driving(world);
            }
            self.drivers.clear();
            self.schedules.clear();
            return false;
        }
        // The transient instruction's effect follows the saved cursor, never
        // a failed archive update. The live position continues to follow the
        // first carriage until the release's eight ticks expire.
        super::schedule_signal::commit(world, schedule_pulses);
        if let Some((_, network)) = &self.network {
            super::schedule_signal::move_anchors(world, trains, network);
        }
        // An actor may offer material only after the actual arriving train is
        // saved. Every paid receiver/ejection commits with that archive, not with
        // a later movement save. A rejected action changes neither owner.
        for (id, index, visits) in parcel_visits {
            if let Some(carriage) = trains
                .iter_mut()
                .find(|train| train.id == id && !train.derailed)
                .and_then(|train| train.carriages.get_mut(index))
            {
                for visit in visits {
                    station::settle_parcel(world, id, index, &mut carriage.blocks, visit);
                }
            }
        }
        if !impact_steps.is_empty() {
            let mut struck = HashSet::new();
            for step in impact_steps {
                if let Some(train) = trains.iter().find(|train| train.id == step.train_id) {
                    step.resolve(world, train, &mut self.impact_contacts, &mut struck, time);
                }
            }
        }
        if let Some(entities) = ENTITIES.get() {
            for player in crash_players {
                entities.with_entity(world, player, |player| {
                    message(player, "Train derailed in a collision");
                });
            }
        }
        for (point, power) in crash_effects {
            if let Some(power) = power {
                super::handcar_collision::explode(world, point, power);
            }
        }
        // Notify after the dock state has been saved. A comparator looks up
        // that same authoritative state; approach/path claims never power it.
        if reload || !dirty.is_empty() || events.iter().any(|event| event.reason == content::LOADED)
        {
            let occupied: HashSet<_> = trains
                .iter()
                .filter_map(|train| self.stations.get(train.dock()?).copied())
                .collect();
            let changes: Vec<_> = self
                .dock_outputs
                .symmetric_difference(&occupied)
                .copied()
                .collect();
            for position in changes {
                // Remember the last notification for an unloaded station.
                // Its subsequent LOADED event retries against the current dock owner.
                if world.update_comparator_output(position) {
                    if occupied.contains(&position) {
                        self.dock_outputs.insert(position);
                    } else {
                        self.dock_outputs.remove(&position);
                    }
                }
            }
        }
        // The released train checks its station periodically and on arrival.
        // Do this after the position save so mail is never loaded in transit.
        for train in trains.iter_mut() {
            if (reload || time.is_multiple_of(20) || moved.contains(&train.id))
                && let Some(position) = train
                    .dock()
                    .and_then(|dock| self.stations.get(dock))
                    .copied()
                && state_at(world, position)
                    .is_none_or(|state| station::is_station_state(content, state))
            {
                station::transfer_mail(world, train, position);
            }
        }
        if (reload || time.is_multiple_of(100))
            && let Some(dimension) = world.dimension_id()
        {
            let predictions = self.network.as_ref().map_or_else(Vec::new, |(_, network)| {
                trains
                    .iter()
                    .filter(|train| !self.drivers.contains_key(&train.id))
                    .filter_map(|train| train.schedule.as_ref().map(|schedule| (train, schedule)))
                    .flat_map(|(train, schedule)| {
                        schedule.predictions(
                            train,
                            self.schedules.get(&train.id),
                            network,
                            &self.station_names,
                        )
                    })
                    .collect()
            });
            super::display_data::publish(dimension, predictions);
        }
        let refresh = reload
            || time.is_multiple_of(20)
            || events
                .iter()
                .any(|event| matches!(event.reason, content::LOADED | content::UNLOADED));
        for train in trains {
            let moving = moved.contains(&train.id);
            let mount = self
                .drivers
                .get(&train.id)
                .map(|driver| driver.seat)
                .filter(|&seat| seat != 0);
            let mount_changed = train.portable_definition().is_some()
                && self
                    .shown
                    .get(&train.id)
                    .and_then(|shown| shown.first())
                    .is_some_and(|shown| shown.mount_changed(mount));
            let mut dock_changed = false;
            for carriage in &mut train.carriages {
                dock_changed |= carriage.tick_docks(world);
            }
            let belt_stopped = !moving
                && self
                    .shown
                    .get(&train.id)
                    .is_some_and(|cars| cars.iter().any(CarriageDisplays::belt_moving));
            if refresh || moving || dock_changed || mount_changed || belt_stopped {
                let bogey_graph = train
                    .carriages
                    .iter()
                    .any(|carriage| carriage.wheels.len() == 2)
                    .then(|| train.graph(&self.network.as_ref()?.1))
                    .flatten();
                let shown = self.shown.entry(train.id).or_default();
                shown.resize_with(train.carriages.len(), CarriageDisplays::default);
                for (carriage, display) in train.carriages.iter().zip(shown) {
                    let (frame, _) = carriage.transform();
                    if state_at(world, offset(frame.anchor, [0, -1, 0])).is_some() {
                        display.set_carriage(carriage, train.schedule.is_some());
                        display.show(world, carriage, moving, mount, bogey_graph);
                    } else {
                        display.clear(world);
                    }
                }
            } else if let Some(shown) = self.shown.get_mut(&train.id) {
                for (carriage, display) in train.carriages.iter().zip(shown) {
                    display.set_carriage(carriage, train.schedule.is_some());
                    display.animate_docked_doors(world, carriage);
                }
            }
            if let Some(driver) = self.drivers.get_mut(&train.id)
                && driver.seat != 0
                && let Some(instruments) = &mut driver.instruments
                && let Some(carriage) = train.carriages.get(driver.carriage)
            {
                instruments.show(
                    world,
                    driver.seat,
                    train,
                    driver.speed,
                    carriage.cab_heading(driver.cab),
                );
            }
            if moving
                && let Some(driver) = self.drivers.get(&train.id)
                && driver.remote.is_none()
                && driver.seat != 0
                && let Some(displays) = DISPLAYS.get()
                && let Some(carriage) = train.carriages.get(driver.carriage)
            {
                displays.update(
                    world,
                    driver.seat,
                    &seat(carriage.driver_position_for(driver.cab)),
                );
            }
        }
        if !cab_uses.is_empty()
            && let Some(entities) = ENTITIES.get()
            && let Some(data) = station::read(world)
        {
            for (id, carriage, local, actor) in cab_uses {
                if let Some(train) = data.trains.iter().find(|train| train.id == id) {
                    entities.with_entity(world, actor, |player| {
                        self.operate_cab(world, train, carriage, local, player);
                    });
                }
            }
        }
        occupancy_changed
    }
}

/// Released manual control applies the current itinerary throttle to the
/// configured straight limit, then caps it by the cab's local turn/slow limit.
fn manual_speed_cap(straight: f64, turn: Option<f64>, throttle: f64, slow: bool) -> f64 {
    let cap = turn.unwrap_or(straight) * if slow { 0.25 } else { 1.0 };
    cap.min(straight * throttle)
}

#[cfg(test)]
#[test]
fn manual_honk_counter_fades_refreshes_and_stops_without_a_second_tail() {
    let mut envelope = HonkEnvelope::new();
    let equal_gain = |actual: f32, expected: f32| {
        assert!((actual - expected).abs() < f32::EPSILON);
    };
    for (gain, cue) in [
        (1.0 / 3.0, HornCue::Start),
        (2.0 / 3.0, HornCue::None),
        (1.0, HornCue::None),
    ] {
        let step = envelope.step(true, false);
        equal_gain(step.gain, gain);
        assert!(step.send && !step.stop);
        assert_eq!(step.cue, cue);
    }
    assert!(!envelope.step(true, false).send);
    assert!(!envelope.step(true, false).send);
    let pulse = envelope.step(true, true);
    assert_eq!(envelope.remaining, 12);
    assert!(pulse.send && !pulse.stop);
    equal_gain(pulse.gain, 1.0);
    let release = envelope.step(false, false);
    assert_eq!(release.cue, HornCue::End);
    assert!(release.send && !release.stop);
    for gain in [1.0, 1.0, 2.0 / 3.0, 1.0 / 3.0, 0.0] {
        let step = envelope.step(false, false);
        equal_gain(step.gain, gain);
        assert_eq!(step.cue, HornCue::None);
        assert!(!step.stop);
    }
    assert!(envelope.step(false, false).stop);

    let mut envelope = HonkEnvelope::new();
    envelope.step(true, false);
    envelope.step(false, false);
    let resumed = envelope.step(true, true);
    assert_eq!(envelope.remaining, 12);
    assert_eq!(resumed.cue, HornCue::None);
    equal_gain(resumed.gain, 1.0);
    assert_eq!(envelope.step(false, false).cue, HornCue::End);
}

#[cfg(test)]
#[test]
fn manual_motion_caps_curves_reverse_and_carried_throttle_independently() {
    assert_eq!(manual_speed_cap(0.0, Some(0.5), 1.0, false), 0.0);
    assert_eq!(manual_speed_cap(0.5, None, 0.5, false), 0.25);
    assert_eq!(manual_speed_cap(0.125, Some(0.25), 1.0, false), 0.125);
    assert_eq!(manual_speed_cap(2.0, Some(0.5), 1.0, false), 0.5);
    assert_eq!(manual_speed_cap(2.0, Some(0.5), 1.0, true), 0.125);
    assert_eq!(manual_speed_cap(2.0, Some(0.5), 0.03125, true), 0.0625);
}

/// Snapshot the actual carriage occupants before a crash detaches control,
/// ejects passengers, or drops a portable train. An autonomous train may have
/// riders even without a driver entry; a nearby player is not a passenger.
fn award_crash(world: World<'_>, train: &Train, driver: Option<&Driver>) {
    let (Some(entities), Some(&mobs)) = (ENTITIES.get(), INPUT.get()) else {
        return;
    };
    let direct = driver.filter(|driver| driver.remote.is_none() && driver.keys(world).is_some());
    let mut awards = train
        .player_passenger_ids(world)
        .unwrap_or_default()
        .into_iter()
        .filter(|id| direct.is_none_or(|driver| driver.player != Some(*id)))
        .map(|id| (id, "create:train_crash"))
        .collect::<HashSet<_>>();
    if let Some(driver) = direct {
        awards.extend(driver.crash_awards(world));
    }
    for (id, advancement) in awards {
        entities.with_entity(world, id, |player| {
            mobs.award_advancement(player, advancement, "0");
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn tick_driver(
    world: World<'_>,
    content: Content,
    network: &RailwayData,
    train: &mut Train,
    driver: &mut Driver,
    keys: i32,
    stations: &mut Option<Vec<Selection>>,
    platforms: &super::manual_station::Platforms<'_>,
    signals: &SignalPlan<'_>,
) -> bool {
    driver.reversing = false;
    let cab_sign = if driver.cab.is_some_and(|cab| cab.reversed) {
        -1.0
    } else {
        1.0
    };
    let throttle = cab_sign
        * f64::from(
            i32::from(keys & PLAYER_INPUT_FORWARD != 0)
                - i32::from(keys & PLAYER_INPUT_BACKWARD != 0),
        );
    let jump = keys & PLAYER_INPUT_JUMP != 0;
    let physical_cab = driver.player.is_some()
        && driver.remote.is_none()
        && driver.seat != 0
        && train.portable_definition().is_none();
    if !jump {
        driver.platform.cancel();
    }
    if driver.speed == 0.0
        && (jump || throttle == 0.0)
        && let Some(dock) = train.dock()
    {
        if physical_cab
            && jump
            && let Some(name) = platforms.names.get(dock)
        {
            driver.platform.arrived(world, driver.player, name);
        }
        return false;
    }
    let idle_offer = !jump && throttle == 0.0 && driver.speed == 0.0;
    if idle_offer && (!physical_cab || !driver.platform.offer_due(world)) {
        return false;
    }
    if train.recover_wheels(network, world, content).is_none() {
        driver.speed = 0.0;
        return false;
    }
    let Some(graph) = train.graph(network) else {
        driver.speed = 0.0;
        return false;
    };
    let steer = cab_sign
        * f64::from(
            i32::from(keys & PLAYER_INPUT_RIGHT != 0) - i32::from(keys & PLAYER_INPUT_LEFT != 0),
        );
    let forward = if driver.speed != 0.0 {
        driver.speed > 0.0
    } else if throttle != 0.0 {
        throttle > 0.0
    } else {
        driver.forward
    };
    // The cab follows its own carriage's leading and trailing edges. A trailer
    // still in the bend does not keep a different cab at the turn limit.
    let on_turn = train.carriages.get(driver.carriage).is_some_and(|cab| {
        [
            cab.wheels.first().and_then(|wheels| wheels.first()),
            cab.wheels.last().and_then(|wheels| wheels.last()),
        ]
        .into_iter()
        .flatten()
        .any(|point| point.edge(graph).is_some_and(|edge| edge.turn.is_some()))
    });
    if throttle != 0.0 {
        fuel::burn(train, !forward);
    }
    if let Some(vehicle) = train.portable_definition()
        && driver.remote.is_none()
        && driver.seat != 0
        && driver.speed != 0.0
        && let (Some(entities), Some(actor)) = (ENTITIES.get(), driver.player)
    {
        entities.with_entity(world, actor, |player| {
            vehicle.exhaust_driver(player, driver.speed);
        });
    }
    let straight = fuel::speed_limit(train, false) * super::build_limits::manual_speed_modifier();
    let slow = driver
        .remote
        .map_or(throttle * cab_sign < 0.0, |remote| remote.input.slow);
    let top_speed = manual_speed_cap(
        straight,
        on_turn.then(|| fuel::speed_limit(train, true)),
        train.throttle,
        slow,
    );
    if slow {
        driver.reversing =
            driver.remote.is_none() && !jump && driver.seat != 0 && driver.speed * cab_sign <= 0.0;
    }
    let braking_distance = fuel::braking_distance(train, driver.speed);
    let approach_forward = if physical_cab {
        driver
            .platform
            .direction(driver.double_ended, throttle, driver.speed, cab_sign > 0.0)
    } else {
        forward
    };
    let stop = if physical_cab && train.dock().is_none() {
        driver.platform.update(
            world,
            content,
            network,
            graph,
            train,
            platforms,
            signals,
            approach_forward,
            braking_distance,
            driver.player,
            jump,
        )
    } else if jump {
        let stops =
            stations.get_or_insert_with(|| station::stops(world, train.station.dimension.as_str()));
        approaching_station(
            world,
            content,
            network,
            graph,
            train,
            stops,
            forward,
            steer,
            (1.5 * braking_distance).max(32.0),
        )
    } else {
        None
    };
    if idle_offer {
        return false;
    }
    let occupied = stop
        .as_ref()
        .is_some_and(|(s, _)| platforms.docked.get(s).is_some_and(|id| *id != train.id));
    let stop = stop.map(|(s, d)| {
        (
            s,
            if occupied {
                (d - SIGNAL_CLEARANCE).max(0.0)
            } else {
                d
            },
        )
    });
    let planned = |along| driver.platform.route(along);
    let red_ahead = |forward| {
        let wheel = train.end_wheel(forward)?;
        let red: Vec<_> = signals
            .blocking(graph, train.id, forward)
            .into_iter()
            .map(|(edge, offset)| ((), edge, offset))
            .collect();
        scan_path(
            graph,
            wheel,
            forward,
            |e| match planned(forward) {
                Some(route) => route.next(graph, e),
                None => select_edge(graph, e, forward, steer, None),
            },
            braking_distance.max(fuel::speed_limit(train, false)) + SIGNAL_CLEARANCE,
            &red,
        )
        .map(|(_, distance)| (distance - SIGNAL_CLEARANCE).max(0.0))
    };
    let red = red_ahead(forward);

    let buffers = super::buffer::points(world, network, graph);
    let buffer_ahead = |forward| {
        let room = train.buffer_room(forward);
        let at = braking_distance + room;
        let departure = if train.dock().is_some() { 4.5 } else { 0.0 };
        let lookahead = if at.is_finite() {
            (at + 3.0 - at % 3.0).clamp(departure, 500.0)
        } else {
            500.0
        };
        scan_path(
            graph,
            train.end_wheel(forward)?,
            forward,
            |e| match planned(forward) {
                Some(route) => route.next(graph, e),
                None => select_edge(graph, e, forward, steer, None),
            },
            lookahead.max(driver.speed.abs()),
            &buffers,
        )
        .map(|(_, raw)| (raw, (raw - room).max(0.0) + 0.25))
    };
    let buffer = buffer_ahead(forward);
    let reverse_buffer = buffer_ahead(!forward);
    let mut target = if red.is_some_and(|distance| distance <= braking_distance) {
        0.0
    } else if jump && (stop.is_some() || !physical_cab) {
        if stop
            .as_ref()
            .is_some_and(|(_, distance)| *distance > braking_distance)
        {
            if approach_forward {
                top_speed
            } else {
                -top_speed
            }
        } else {
            0.0
        }
    } else {
        throttle * top_speed
    };
    let requested_forward = target > 0.0;
    let requested_buffer = if requested_forward == forward {
        buffer
    } else {
        reverse_buffer
    };
    if target != 0.0 && requested_buffer.is_some_and(|(_, distance)| distance < 3.0) {
        target = 0.0;
    }
    if let Some((_, distance)) = buffer {
        let slowdown = straight * distance / 10.0;
        if distance < 10.0 && slowdown < driver.speed.abs() {
            driver.speed += (slowdown - driver.speed.abs()) * 0.5 * driver.speed.signum();
        } else if distance <= braking_distance {
            target = 0.0;
        }
    }
    // Only a step through zero can need the opposite signal snapshot.
    let opposite_red = (target != 0.0 && (target > 0.0) != forward)
        .then(|| red_ahead(!forward))
        .flatten();
    driver.accelerate(train, target);
    let mut distance = driver.speed;
    if let Some((_, to_stop)) = &stop
        && (distance == 0.0 || (distance > 0.0) == approach_forward)
        && (distance.abs() >= *to_stop
            || (distance == 0.0 && *to_stop <= fuel::acceleration(train, false)))
    {
        distance = if approach_forward {
            *to_stop
        } else {
            -*to_stop
        };
    }
    let intended_forward = if distance == 0.0 {
        forward
    } else {
        distance > 0.0
    };
    let limit = if intended_forward == forward {
        red
    } else {
        opposite_red
    };
    if let Some(limit) = limit
        && distance.abs() >= limit
    {
        distance = if intended_forward { limit } else { -limit };
        driver.speed = 0.0;
    }
    let physical_buffer = if intended_forward == forward {
        buffer
    } else {
        reverse_buffer
    };
    if let Some((raw, _)) = physical_buffer
        && distance.abs() >= raw
    {
        distance = if intended_forward { raw } else { -raw };
        driver.speed = 0.0;
    }
    if distance == 0.0 {
        return false;
    }
    let departing = if physical_cab {
        train.dock().and_then(|dock| platforms.names.get(dock))
    } else {
        None
    };
    let Some(moved) =
        train.advance(
            world,
            true,
            graph,
            distance,
            steer,
            |edge, forward| match driver.platform.route(forward) {
                Some(route) => route.next(graph, edge),
                None => select_edge(graph, edge, forward, steer, None),
            },
        )
    else {
        driver.speed = 0.0;
        return false;
    };
    if moved.abs() > ARRIVAL_EPSILON {
        driver.forward = moved > 0.0;
        if let Some(name) = departing {
            driver.platform.departing(world, driver.player, name);
        }
    }
    if let Some((station, to_stop)) = stop
        && !occupied
        && (moved > 0.0) == approach_forward
        && (moved.abs() - to_stop).abs() < ARRIVAL_EPSILON
    {
        let name = physical_cab
            .then(|| platforms.names.get(&station))
            .flatten();
        train.stopped_at = Some(station);
        driver.speed = 0.0;
        if let Some(name) = name {
            driver.platform.arrived(world, driver.player, name);
        } else if driver.remote.is_none()
            && let (Some(entities), Some(&input), Some(actor)) =
                (ENTITIES.get(), INPUT.get(), driver.player)
        {
            entities.with_entity(world, actor, |player| {
                input.message(player, "Train arrived at the station", true)
            });
        }
        return true;
    }
    if (moved - distance).abs() > ARRIVAL_EPSILON {
        driver.speed = 0.0;
    }
    moved.abs() > ARRIVAL_EPSILON
}

#[allow(clippy::too_many_arguments)]
fn approaching_station(
    world: World<'_>,
    content: Content,
    network: &RailwayData,
    graph: &TrackGraph,
    train: &Train,
    stops: &[Selection],
    forward: bool,
    steer: f64,
    max_distance: f64,
) -> Option<(Selection, f64)> {
    let wheel = train.end_wheel(forward)?;
    let stops: Vec<_> = stops
        .iter()
        .filter_map(|station| {
            let (target, offset) = directed_edge(network, world, content, station)?;
            if forward {
                Some((station, target, offset))
            } else {
                Some((
                    station,
                    graph.edge(&target.to, &target.from)?,
                    target.length() - offset,
                ))
            }
        })
        .collect();
    // shortcut: look ahead along the path selected by the driver's steering. Scheduled trains use routed destinations.
    let (station, distance) = scan_ahead(graph, wheel, forward, steer, max_distance, &stops)?;
    Some((station.clone(), distance))
}

pub(super) fn scan_ahead<T: Copy>(
    graph: &TrackGraph,
    wheel: &TravellingPoint,
    forward: bool,
    steer: f64,
    max_distance: f64,
    points: &[(T, &TrackEdge, f64)],
) -> Option<(T, f64)> {
    scan_path(
        graph,
        wheel,
        forward,
        |edge| select_edge(graph, edge, forward, steer, None),
        max_distance,
        points,
    )
}

fn scan_path<'g, T: Copy>(
    graph: &'g TrackGraph,
    wheel: &TravellingPoint,
    forward: bool,
    next: impl Fn(&'g TrackEdge) -> Option<&'g TrackEdge>,
    max_distance: f64,
    points: &[(T, &TrackEdge, f64)],
) -> Option<(T, f64)> {
    if points.is_empty() {
        return None;
    }
    let mut edge = wheel.edge(graph)?;
    let mut start = wheel.offset();
    let mut travelled = 0.0;
    // A long configurable braking range can cover a complete loop. Once we
    // return to an edge already scanned from its entrance, no new target can
    // appear: graph, direction and steering are fixed for this read.
    let mut full_edges = (max_distance > 500.0).then(HashSet::new);
    let mut from_entrance = false;
    while travelled <= max_distance {
        if from_entrance
            && full_edges
                .as_mut()
                .is_some_and(|seen| !seen.insert(std::ptr::from_ref(edge)))
        {
            break;
        }
        let found = points
            .iter()
            .filter_map(|&(point, target, offset)| {
                if !std::ptr::eq(edge, target) {
                    return None;
                }
                let distance = (offset - start) * if forward { 1.0 } else { -1.0 };
                (distance >= 0.0 && travelled + distance <= max_distance)
                    .then_some((point, travelled + distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some(found) = found {
            return Some(found);
        }
        travelled += if forward {
            edge.length() - start
        } else {
            start
        };
        edge = next(edge)?;
        start = if forward { 0.0 } else { edge.length() };
        from_entrance = true;
    }
    None
}
