//! Train Schedule items and the native station and mail paths through Create's ScheduleRuntime.
use std::{cell::OnceCell, collections::HashMap};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, BlockUpdate, Content, World},
    items::Item,
};
use serde::{Deserialize, Serialize};

use super::{
    carriage::Train,
    driving::SIGNAL_CLEARANCE,
    fuel,
    graph::{TrackEdge, TrackGraph, TrackNodeLocation},
    math::Vec3,
    railway,
    save::RailwayData,
    schedule_conditions::{Progress, Settings},
    schedule_groups::Waits,
    schedule_instructions::{Immediate, Instruction},
    schedule_mail::{ItemData, Program, StopWait},
    schedule_route, schedule_signal,
    signal::{NavigationBoundaries, SignalPlan},
    station,
    targeting::{Selection, directed_edge, locate, pos, state_at},
    travelling_point::{TravellingPoint, next_edges},
};

pub(crate) const ID: &str = "create:schedule";
const DEFAULT_WAIT: u16 = 5 * 20;
const SIGNAL_STOP_EPSILON: f64 = 1.0 / 16.0;
const RETRY_TICKS: u64 = 20;
const EPSILON: f64 = 1.0e-6;

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crate::ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: ID,
                display_name: "Train Schedule",
                carrier: "minecraft:paper",
                model: "create:item/schedule",
            },
        )
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Schedule {
    // The carriage holding the schedule survives coupling and decoupling.
    // Older archives held every schedule on the first carriage.
    #[serde(rename = "ScheduleHolderIndex", default)]
    holder: usize,
    stops: Vec<Selection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) instructions: Vec<Instruction>,
    #[serde(default)]
    applied: usize,
    #[serde(
        default,
        rename = "CurrentTitle",
        skip_serializing_if = "String::is_empty"
    )]
    title: String,
    next: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wait_entry: Option<usize>,
    waiting: u16,
    cyclic: bool,
    // None preserves existing schedules that wrapped to the installation station.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cycle_choice: Option<bool>,
    finished: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) paused: bool,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    signal_wait_seconds: u16,
    // New hosts persist a start tick, so a train stopped at red does not make
    // the entire train save dirty every tick merely to count its wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signal_wait_started_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mail: Option<MailProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    named: Option<NamedDestination>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    condition: Option<Waits<Progress>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fallback_condition: Option<Waits<Settings>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    stop_waits: Vec<StopWait>,
    #[serde(default)]
    finish_after_wait: bool,
    #[serde(default = "unknown_transit_times")]
    transit_times: Vec<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flag: Option<WhistleFlag>,
    #[serde(default)]
    pub(super) automatic: bool,
    // A selected signal boundary identifies the entered section across reloads;
    // the live section number is only an index for the current graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) reserved_signals: Vec<Selection>,
    // Physical speed belongs to the installed train, never to its returned item.
    // The selected destination and sign fence recovery to the same funded journey.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    motion: Option<TransitMotion>,
}

#[derive(Clone, Deserialize, Serialize)]
struct TransitMotion {
    destination: Selection,
    signed_speed: f64,
    /// A waypoint has reached a real station without braking. The next
    /// authored leg and that exact still-docked station fence this one-step carry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waypoint_next: Option<usize>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct WhistleFlag {
    pub(super) position: [i32; 3],
    pub(super) state: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) selector: Option<String>,
}

impl WhistleFlag {
    fn state(&self, content: Content) -> Option<u32> {
        self.selector
            .as_deref()
            .map_or(Some(self.state), |name| content.state(name))
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct MailProgress {
    program: Program,
    delivery: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    destination: Option<Selection>,
}

#[derive(Clone, Deserialize, Serialize)]
struct NamedDestination {
    filter: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    following_filters: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    destination: Option<Selection>,
    #[serde(default)]
    arrived: bool,
}

fn unknown_transit_times() -> Vec<i32> {
    vec![-1; 2]
}

impl Train {
    // All carriages start together at arrival. The minimum time since an exchange
    // is therefore the time since the most recent transfer on any carriage.
    pub(super) fn cargo_exchanged(&mut self) -> Option<Waits<Progress>> {
        self.schedule.as_mut()?.condition.as_mut()?.exchange()
    }

    pub(super) fn undo_exchange(&mut self, previous: Option<Waits<Progress>>) {
        if let (Some(schedule), Some(previous)) = (&mut self.schedule, previous) {
            schedule.condition = Some(previous);
        }
    }
}

impl Schedule {
    /// Display source reports a delay only while a train is actually waiting.
    pub(super) fn waiting_status(&self) -> Option<String> {
        if self.finished {
            return None;
        }
        if self.waiting_for_condition() {
            return Some(self.status().to_owned());
        }
        if self.waiting == 0 {
            return None;
        }
        let seconds = u32::from(self.waiting).div_ceil(100) * 5;
        Some(format!("Departs in {seconds} seconds"))
    }

    fn record_transit(&mut self, ticks: i32) {
        if self.mail.is_none()
            && ticks > 0
            && let Some(previous) = self.transit_times.get_mut(self.next)
        {
            *previous = if *previous > 0 {
                ((*previous as i64 + ticks as i64) / 2) as i32
            } else {
                ticks
            };
        }
    }

    fn following(&self, index: usize) -> Option<usize> {
        if self.mail.is_some() {
            None
        } else if index + 1 < self.stops.len() {
            Some(index + 1)
        } else {
            self.cyclic
                .then_some(usize::from(self.cycle_choice == Some(true)))
        }
    }

    /// Predict at most a single cycle, including the current dock.
    /// A non-time wait has no known duration, so later arrivals are omitted.
    pub(super) fn predictions(
        &self,
        train: &Train,
        runner: Option<&ScheduleRunner>,
        network: &RailwayData,
        names: &HashMap<Selection, String>,
    ) -> Vec<super::display_data::Prediction> {
        use super::display_data::Prediction;
        if !self.running() || train.derailed || train.graph(network).is_none() {
            return Vec::new();
        }
        if let Some(named) = &self.named {
            return self.named_departures(named, train, runner, network, names);
        }
        let name = super::train_names::display_name(&train.name);
        let mut result = Vec::new();
        let mut add = |stop: &Selection, ticks: i32, title: &str| {
            if let Some(destination) = names.get(stop) {
                result.push(Prediction {
                    train_id: train.id,
                    train_name: name.clone(),
                    ticks,
                    schedule_title: title.to_owned(),
                    destination: destination.clone(),
                });
            }
        };
        let destination = self.destination();
        let dock = train.dock();
        if let Some(stop) = dock {
            add(
                stop,
                0,
                if self.title.trim().is_empty() {
                    destination
                        .and_then(|destination| names.get(destination))
                        .map_or("", String::as_str)
                } else {
                    &self.title
                },
            );
            if self.waiting_for_condition() {
                return result;
            }
        }
        let Some(destination) = destination else {
            return result;
        };
        if dock == Some(destination) {
            return result;
        }
        let learned = if self.mail.is_none() {
            self.transit_times.get(self.next).copied().unwrap_or(-1)
        } else {
            -1
        };
        let remaining = runner
            .and_then(|runner| runner.estimated_ticks(train, network, learned))
            .unwrap_or(learned);
        let ticks = if remaining < 0 {
            -1
        } else {
            remaining.saturating_add(i32::from(self.waiting))
        };
        let mut index = self.next;
        let mut arrival = ticks;
        let mut stop = destination;
        let mut title = self.title.as_str();
        for _ in usize::from(dock.is_some())..self.stops.len() {
            let next = self.following(index);
            if index != self.next || dock.is_some() {
                title = Instruction::upcoming_title(&self.instructions, index, title);
            }
            let text = if title.trim().is_empty() {
                next.and_then(|i| names.get(&self.stops[i]))
                    .map_or("", String::as_str)
            } else {
                title
            };
            add(stop, arrival, text);
            let Some(i) = next.filter(|_| !self.has_wait_at(index)) else {
                break;
            };
            let dwell = if self.waypoint_at(index) {
                0
            } else {
                i32::from(DEFAULT_WAIT)
            };
            index = i;
            stop = &self.stops[index];
            let transit = self.transit_times.get(index).copied().unwrap_or(-1);
            arrival = if arrival < 0 || transit < 0 {
                -1
            } else {
                arrival.saturating_add(dwell).saturating_add(transit)
            };
        }
        result
    }

    /// A future filter is a timetable label, not a physical route reservation.
    /// Only the currently selected station may substitute its resolved name.
    fn named_departures(
        &self,
        named: &NamedDestination,
        train: &Train,
        runner: Option<&ScheduleRunner>,
        network: &RailwayData,
        names: &HashMap<Selection, String>,
    ) -> Vec<super::display_data::Prediction> {
        let filters: Vec<_> = std::iter::once(named.filter.as_str())
            .chain(named.following_filters.iter().map(String::as_str))
            .collect();
        let mut rows = Vec::new();
        let train_name = super::train_names::display_name(&train.name);
        let mut title = self.title.as_str();
        let mut add = |entry: usize, station: &str, ticks: i32, title: &str| {
            let title = if title.trim().is_empty() && filters.len() > 1 {
                filters[(entry + 1) % filters.len()]
                    .replace('*', "")
                    .trim()
                    .to_owned()
            } else {
                title.to_owned()
            };
            rows.push(super::display_data::Prediction {
                train_id: train.id,
                train_name: train_name.clone(),
                ticks,
                schedule_title: title,
                destination: station.to_owned(),
            });
        };
        let current = self.next;
        if current >= filters.len() {
            return rows;
        }
        // A timetable reports a present train only after that schedule's current
        // destination has actually arrived, not because it was installed at a dock.
        if named.arrived
            && let Some(station) = train.dock().and_then(|stop| names.get(stop))
        {
            add(current, station, 0, title);
        }
        let learned = |i| {
            self.transit_times
                .get(i)
                .copied()
                .filter(|value| *value >= 0)
        };
        let mut elapsed = Some(if named.arrived {
            0
        } else {
            i32::from(self.waiting)
        });
        for n in 0..filters.len() {
            let raw = current + n;
            if raw >= filters.len() && !self.cyclic {
                break;
            }
            let i = raw % filters.len();
            if n != 0 {
                title = Instruction::upcoming_title(&self.instructions, i + 1, title);
            }
            if n > 0 || !named.arrived {
                let known = if n == 0 {
                    runner
                        .and_then(|runner| {
                            runner.estimated_ticks(train, network, learned(i).unwrap_or(-1))
                        })
                        .or_else(|| learned(i))
                } else {
                    learned(i)
                };
                elapsed = elapsed.zip(known).map(|(at, leg)| at.saturating_add(leg));
                let dest = (n == 0)
                    .then(|| named.destination.as_ref().and_then(|stop| names.get(stop)))
                    .flatten()
                    .map_or(filters[i], String::as_str);
                add(i, dest, elapsed.unwrap_or(-1), title);
            }
            let Some(wait) = self.predicted_dwell(i + 1) else {
                break;
            };
            elapsed = elapsed.map(|at| at.saturating_add(wait));
        }
        rows
    }

    fn predicted_dwell(&self, stop: usize) -> Option<i32> {
        if self.waypoint_at(stop) {
            return Some(0);
        }
        if let Some(group) = self.settings_at(stop) {
            group.predicted_dwell()
        } else if self.stop_waits.is_empty()
            && let Some(group) = &self.condition
        {
            group.settings().predicted_dwell()
        } else {
            Some(i32::from(DEFAULT_WAIT))
        }
    }

    fn occupied_price(&self, now: Option<i64>) -> u16 {
        self.waited_ticks(now).saturating_mul(2).clamp(25, 200)
    }

    fn wait_age(&self, now: Option<i64>, subticks: u8) -> u64 {
        match (self.signal_wait_started_at, now) {
            (Some(start), Some(now)) => {
                u64::try_from(now.saturating_sub(start).saturating_add(1)).unwrap_or(0)
            }
            _ => u64::from(self.signal_wait_seconds) * 20 + u64::from(subticks),
        }
    }

    fn retry_cross_signal(&self, at_cross: bool, now: Option<i64>, subticks: u8) -> bool {
        at_cross && self.reserved_signals.is_empty() && self.wait_age(now, subticks) % 100 == 50
    }

    fn waited_ticks(&self, now: Option<i64>) -> u16 {
        self.wait_age(now, 0).min(20_000) as u16
    }

    pub(super) fn clear_signal_wait(&mut self) -> bool {
        let had_clock = self.signal_wait_started_at.take().is_some();
        std::mem::take(&mut self.signal_wait_seconds) != 0 || had_clock
    }

    fn update_signal_wait(&mut self, active: bool, now: Option<i64>, subticks: &mut u8) -> bool {
        if !active {
            *subticks = 0;
            return self.clear_signal_wait();
        }
        if let Some(now) = now {
            if self.signal_wait_started_at.is_some() {
                return false;
            }
            let previous = i64::from(std::mem::take(&mut self.signal_wait_seconds)) * 20;
            self.signal_wait_started_at = Some(now.saturating_sub(previous));
            *subticks = 0;
            return true;
        }
        // Preserve the older runtime's whole-second format when a host does
        // not expose the persisted game clock.
        *subticks += 1;
        if *subticks < 20 {
            return false;
        }
        *subticks = 0;
        let seconds = self.signal_wait_seconds;
        self.signal_wait_seconds = seconds.saturating_add(1).min(1000);
        seconds != self.signal_wait_seconds
    }

    pub(super) fn new(
        world: World<'_>,
        content: Content,
        train: &mut Train,
        start: Selection,
        destinations: Vec<Selection>,
        saved_progress: Option<usize>,
    ) -> Option<Self> {
        let network = railway::read(&world).ok()?;
        train.recover_wheels(&network, world, content)?;
        train.reattach_wheels(&network)?;
        let graph = train.graph(&network)?;
        let gauges = train.pathfinding_gauges();
        let mut wheel = train.end_wheel(true)?.clone();
        let next = saved_progress
            .unwrap_or(0)
            .min(destinations.len().checked_sub(1)?)
            + 1;
        let mut stops = vec![start];
        stops.extend(destinations);
        // Validate every directed leg before consuming the player's schedule.
        for index in next..stops.len() {
            let destination = &stops[index];
            if index == next && destination == &stops[0] && saved_progress.is_some() {
                continue;
            }
            if destination == &stops[if index == next { 0 } else { index - 1 }] {
                return None;
            }
            let (target, offset) = station_point(world, content, &network, destination)?;
            Route::new(graph, &wheel, target, offset, content, gauges)?;
            wheel = TravellingPoint::new(target, offset);
        }
        let cyclic =
            station_point(world, content, &network, &stops[0]).is_some_and(|(target, offset)| {
                Route::new(graph, &wheel, target, offset, content, gauges).is_some()
            });
        let transit_times = vec![-1; stops.len()];
        Some(Self {
            holder: train.cab().unwrap_or(0),
            stops,
            next,
            wait_entry: None,
            waiting: DEFAULT_WAIT,
            instructions: Vec::new(),
            applied: 0,
            title: String::new(),
            cyclic,
            cycle_choice: None,
            finished: false,
            paused: false,
            signal_wait_seconds: 0,
            signal_wait_started_at: None,
            mail: None,
            named: None,
            condition: None,
            fallback_condition: None,
            stop_waits: Vec::new(),
            finish_after_wait: false,
            transit_times,
            flag: None,
            automatic: false,
            reserved_signals: Vec::new(),
            motion: None,
        })
    }

    /// Check the actual authored return leg before consuming the held schedule.
    pub(super) fn set_cycle_choice(
        &mut self,
        world: World<'_>,
        content: Content,
        train: &Train,
        choice: Option<bool>,
    ) -> Option<()> {
        let Some(repeat) = choice else {
            return Some(());
        };
        // A one-entry schedule repeats the wait at its own station and
        // does not need a rail route from that station to itself.
        if repeat && self.named.is_none() && self.stops.len() > 2 {
            let network = railway::read(&world).ok()?;
            let graph = train.graph(&network)?;
            let (last, last_offset) = station_point(world, content, &network, self.stops.last()?)?;
            let (first, first_offset) =
                station_point(world, content, &network, self.stops.get(1)?)?;
            Route::new(
                graph,
                &TravellingPoint::new(last, last_offset),
                first,
                first_offset,
                content,
                train.pathfinding_gauges(),
            )?;
        }
        self.cyclic = repeat;
        self.cycle_choice = choice;
        Some(())
    }

    pub(super) fn new_mail(
        world: World<'_>,
        content: Content,
        train: &mut Train,
        start: Selection,
        program: Program,
    ) -> Option<Self> {
        let network = railway::read(&world).ok()?;
        train.recover_wheels(&network, world, content)?;
        train.reattach_wheels(&network)?;
        train.graph(&network)?;
        let delivery = program.retrieve.is_none();
        Some(Self {
            holder: train.cab().unwrap_or(0),
            stops: vec![start.clone(), start],
            next: 0,
            wait_entry: None,
            waiting: DEFAULT_WAIT,
            instructions: Vec::new(),
            applied: 0,
            title: String::new(),
            cyclic: false,
            cycle_choice: None,
            finished: false,
            paused: false,
            signal_wait_seconds: 0,
            signal_wait_started_at: None,
            named: None,
            mail: Some(MailProgress {
                program,
                delivery,
                destination: None,
            }),
            condition: None,
            fallback_condition: None,
            stop_waits: Vec::new(),
            finish_after_wait: false,
            transit_times: unknown_transit_times(),
            flag: None,
            automatic: false,
            reserved_signals: Vec::new(),
            motion: None,
        })
    }

    /// Each named leg resolves on entering it, not when the schedule is installed.
    pub(super) fn new_named(
        world: World<'_>,
        content: Content,
        train: &mut Train,
        start: Selection,
        filter: String,
        following_filters: Vec<String>,
        saved_progress: Option<usize>,
    ) -> Option<Self> {
        if !std::iter::once(&filter)
            .chain(&following_filters)
            .all(|filter| super::schedule_mail::valid_station_filter(filter))
        {
            return None;
        }
        let network = railway::read(&world).ok()?;
        train.recover_wheels(&network, world, content)?;
        train.reattach_wheels(&network)?;
        train.graph(&network)?;
        let transit_times = vec![-1; following_filters.len() + 1];
        Some(Self {
            holder: train.cab().unwrap_or(0),
            stops: vec![start],
            next: saved_progress.unwrap_or(0).min(following_filters.len()),
            wait_entry: None,
            waiting: DEFAULT_WAIT,
            instructions: Vec::new(),
            applied: 0,
            title: String::new(),
            cyclic: false,
            cycle_choice: None,
            finished: false,
            paused: false,
            signal_wait_seconds: 0,
            signal_wait_started_at: None,
            mail: None,
            named: Some(NamedDestination {
                filter,
                following_filters,
                destination: None,
                arrived: false,
            }),
            condition: None,
            stop_waits: Vec::new(),
            finish_after_wait: false,
            fallback_condition: None,
            transit_times,
            flag: None,
            automatic: false,
            reserved_signals: Vec::new(),
            motion: None,
        })
    }

    pub(super) fn one_shot(mut self, flag: Option<WhistleFlag>) -> Self {
        self.waiting = 10;
        self.cyclic = false;
        self.flag = flag;
        self.automatic = true;
        self
    }

    pub(super) fn remove_flag(&mut self, world: World<'_>, content: Content) {
        if let Some(flag) = &self.flag
            && let Some(state) = flag.state(content)
            && let Some(air) = content.state("minecraft:air")
            && replace_flag(world, pos(flag.position), state, air)
        {
            self.flag = None;
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.finished
    }

    pub(super) fn clear_reservations(&mut self) -> bool {
        let had_claims = !self.reserved_signals.is_empty();
        self.reserved_signals.clear();
        had_claims
    }

    /// Navigation.cancelNavigation interrupts the current journey, not the paid
    /// program. A station chosen by a rule must be resolved from the new rail.
    pub(super) fn interrupt_navigation(&mut self) {
        self.clear_motion();
        self.clear_reservations();
        self.clear_signal_wait();
        if !self.running() {
            return;
        }
        if let Some(named) = &mut self.named
            && !named.arrived
        {
            named.destination = None;
        }
        if let Some(mail) = &mut self.mail {
            mail.destination = None;
        }
    }

    pub(super) fn clear_motion(&mut self) -> bool {
        self.motion.take().is_some()
    }

    fn restore_motion(&self, backwards: bool, maximum: f64) -> Option<f64> {
        let previous = self.motion.as_ref()?;
        let speed = previous.signed_speed;
        (self.running()
            && previous.waypoint_next.is_none()
            && self.destination() == Some(&previous.destination)
            && speed.is_finite()
            && speed != 0.0
            && speed.abs() <= maximum
            && speed.is_sign_negative() == backwards)
            .then(|| speed.abs())
    }

    fn saved_waypoint_speed(&self, dock: Option<&Selection>, maximum: f64) -> Option<f64> {
        let previous = self.motion.as_ref()?;
        let speed = previous.signed_speed;
        (self.running()
            && self.previous_waypoint()
            && previous.waypoint_next == Some(self.next)
            && dock == Some(&previous.destination)
            && speed.is_finite()
            && speed != 0.0
            && speed.abs() <= maximum)
            .then_some(speed)
    }

    fn record_waypoint_motion(&mut self, dock: &Selection, signed_speed: f64) -> bool {
        if !self.running()
            || !self.previous_waypoint()
            || !signed_speed.is_finite()
            || signed_speed == 0.0
        {
            return self.clear_motion();
        }
        if self.motion.as_ref().is_some_and(|stored| {
            stored.waypoint_next == Some(self.next)
                && &stored.destination == dock
                && stored.signed_speed == signed_speed
        }) {
            return false;
        }
        self.motion = Some(TransitMotion {
            destination: dock.clone(),
            signed_speed,
            waypoint_next: Some(self.next),
        });
        true
    }

    fn record_motion(&mut self, signed_speed: f64) -> bool {
        if !self.running() || !signed_speed.is_finite() || signed_speed == 0.0 {
            return self.clear_motion();
        }
        let Some(destination) = self.destination() else {
            return self.clear_motion();
        };
        if self.motion.as_ref().is_some_and(|stored| {
            stored.waypoint_next.is_none() && &stored.destination == destination
        }) {
            let stored = self.motion.as_mut().expect("matched installed movement");
            if stored.signed_speed == signed_speed {
                return false;
            }
            stored.signed_speed = signed_speed;
        } else {
            self.motion = Some(TransitMotion {
                destination: destination.clone(),
                signed_speed,
                waypoint_next: None,
            });
        }
        true
    }

    pub(super) fn running(&self) -> bool {
        self.active() && !self.paused
    }

    /// Add the front train's carriage count when adopting a rear schedule.
    pub(super) fn prepend_carriages(&mut self, count: usize) -> Option<()> {
        self.clear_motion();
        self.holder = self.holder.checked_add(count)?;
        Some(())
    }

    /// The holder follows its carriage into the rear train, with a local index.
    pub(super) fn transfer_to_rear(schedule: &mut Option<Self>, split: usize) -> Option<Self> {
        if schedule
            .as_ref()
            .is_some_and(|schedule| schedule.holder >= split)
        {
            let mut rear = schedule.take()?;
            rear.clear_motion();
            rear.holder -= split;
            Some(rear)
        } else {
            None
        }
    }

    pub(super) fn holder(&self) -> usize {
        self.holder
    }

    pub(super) fn destination(&self) -> Option<&Selection> {
        if self.paused {
            return None;
        }
        if let Some(named) = &self.named {
            return (!self.finished && !named.arrived)
                .then_some(named.destination.as_ref())
                .flatten();
        }
        if let Some(mail) = &self.mail {
            return (!self.finished)
                .then_some(mail.destination.as_ref())
                .flatten();
        }
        (!self.finished && !self.finish_after_wait)
            .then(|| self.stops.get(self.next))
            .flatten()
    }

    pub(super) fn item_stack(&self) -> Option<Vec<u8>> {
        let data =
            fastnbt::ByteArray::new(self.item_data()?.into_iter().map(u8::cast_signed).collect());
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": ID,
            "count": 1i32,
            "components": { "minecraft:custom_data": { "moddedmc:data": data } }
        }))
        .ok()
    }

    fn item_data(&self) -> Option<Vec<u8>> {
        ItemData::reclaimed(
            self.mail.as_ref().map(|mail| mail.program.clone()),
            if self.mail.is_some() {
                &[]
            } else {
                self.stops.get(1..)?
            },
            self.named
                .as_ref()
                .map(|named| (named.filter.clone(), named.following_filters.clone())),
            &self.instructions,
            if self.stop_waits.is_empty() {
                self.condition.as_ref().map(Waits::settings)
            } else {
                self.fallback_condition.clone()
            },
            &self.stop_waits,
            (self.cycle_choice, self.saved_progress()),
        )
    }

    fn saved_progress(&self) -> Option<usize> {
        if self.mail.is_some() || self.automatic {
            return None;
        }
        if let Some(named) = &self.named {
            return Some(self.next.min(named.following_filters.len()));
        }
        // The physical runtime points at the next leg before its wait finishes.
        if self.stops.len() <= 2 {
            return None;
        }
        let index = if self.waiting_for_condition() {
            self.wait_entry.unwrap_or(self.next)
        } else {
            self.next
        };
        Some(index.saturating_sub(1))
    }

    pub(super) fn arrive_if_resuming_here(
        &mut self,
        dock: Option<&Selection>,
        progress: Option<usize>,
    ) {
        if progress.is_some()
            && self.named.is_none()
            && self.destination() == dock
            && dock.is_some()
        {
            self.arrive();
        }
    }

    pub(super) fn set_condition(&mut self, settings: Waits<Settings>) {
        self.condition = Some(settings.start());
        if self.named.is_none() {
            self.waiting = 0;
        }
    }

    pub(super) fn set_stop_waits(&mut self, waits: Vec<StopWait>) -> bool {
        if waits.is_empty() {
            return true;
        }
        let count = self.named.as_ref().map_or_else(
            || self.stops.len().saturating_sub(1),
            |named| named.following_filters.len() + 1,
        );
        if self.mail.is_some()
            || waits.len() > count
            || waits.iter().enumerate().any(|(i, entry)| {
                entry.stop == 0
                    || entry.stop > count
                    || Instruction::waypoint(&self.instructions, entry.stop)
                    || !entry.condition.valid()
                    || waits[..i]
                        .iter()
                        .any(|previous| previous.stop == entry.stop)
            })
        {
            return false;
        }
        if self.named.is_some() {
            self.fallback_condition = self.condition.take().map(|wait| wait.settings());
        } else {
            self.fallback_condition = self.condition.as_ref().map(Waits::settings);
        }
        self.stop_waits = waits;
        true
    }

    fn settings_at(&self, stop: usize) -> Option<&Waits<Settings>> {
        self.stop_waits
            .iter()
            .find(|entry| entry.stop == stop)
            .map(|entry| &entry.condition)
            .or(self.fallback_condition.as_ref())
    }

    fn waypoint_at(&self, stop: usize) -> bool {
        Instruction::waypoint(&self.instructions, stop)
    }

    fn current_waypoint(&self) -> bool {
        self.waypoint_at(self.next + usize::from(self.named.is_some()))
    }

    fn previous_waypoint(&self) -> bool {
        self.wait_entry
            .is_some_and(|entry| self.waypoint_at(entry + usize::from(self.named.is_some())))
    }

    fn has_wait_at(&self, stop: usize) -> bool {
        if self.waypoint_at(stop) {
            return false;
        }
        if self.stop_waits.is_empty() {
            self.condition.is_some()
        } else {
            self.settings_at(stop).is_some()
        }
    }

    pub(super) fn status(&self) -> &str {
        if self.finished {
            "Schedule complete"
        } else if self.paused {
            "Schedule paused for manual control"
        } else if self.named.as_ref().is_some_and(|named| !named.arrived) {
            "Named destination schedule"
        } else if self.should_wait_at_stop()
            && let Some(condition) = &self.condition
            && !condition.ready()
        {
            condition.status()
        } else if self.mail.as_ref().is_some_and(|mail| mail.delivery) {
            "Package delivery schedule"
        } else if self.mail.is_some() {
            "Package retrieval schedule"
        } else if self.cyclic {
            "Cyclic schedule"
        } else {
            "One-way schedule"
        }
    }

    fn should_wait_at_stop(&self) -> bool {
        !self.previous_waypoint() && self.named.as_ref().is_none_or(|named| named.arrived)
    }

    pub(super) fn waiting_for_condition(&self) -> bool {
        self.running()
            && self.should_wait_at_stop()
            && self
                .condition
                .as_ref()
                .is_some_and(|condition| !condition.ready())
    }

    fn finish_if_ready(&mut self) -> bool {
        if !self.finish_after_wait || !self.condition.as_ref().is_some_and(Waits::ready) {
            return false;
        }
        self.finish_after_wait = false;
        self.finished = true;
        true
    }

    fn advance_named(&mut self) -> bool {
        let Some(named) = &mut self.named else {
            return false;
        };
        if self.finished
            || self.finish_after_wait
            || !named.arrived
            || self
                .condition
                .as_ref()
                .is_some_and(|condition| !condition.ready())
        {
            return false;
        }
        self.next = if self.next < named.following_filters.len() {
            self.next + 1
        } else {
            0
        };
        named.destination = None;
        named.arrived = false;
        self.waiting = if self.condition.is_some() {
            0
        } else {
            DEFAULT_WAIT
        };
        true
    }

    fn pass_waypoint(&mut self) {
        self.clear_motion();
        self.applied = 0;
        self.wait_entry = Some(self.next);
        self.waiting = 0;
        self.finish_after_wait = false;
        if let Some(named) = &mut self.named {
            if self.next == named.following_filters.len() && !self.cyclic {
                self.finished = true;
            } else {
                self.next = if self.next == named.following_filters.len() {
                    0
                } else {
                    self.next + 1
                };
            }
            named.arrived = false;
            named.destination = None;
        } else if let Some(next) = self.following(self.next) {
            self.next = next;
        } else {
            self.finished = true;
        }
        // The fallback condition is still authored for ordinary later stops.
        // It is never reset or evaluated as a waypoint dwell.
    }

    fn arrive(&mut self) {
        if self.current_waypoint() && super::schedule_instructions::waypoint_enabled() {
            self.pass_waypoint();
            return;
        }
        self.clear_motion();
        self.applied = 0;
        self.wait_entry = Some(self.next);
        if self.stop_waits.is_empty() {
            if let Some(condition) = &mut self.condition {
                condition.reset();
            }
        } else {
            let stop = if self.named.is_some() {
                self.next + 1
            } else {
                self.next
            };
            self.condition = self.settings_at(stop).map(Waits::start);
        }
        if let Some(named) = &mut self.named {
            named.arrived = true;
            if self.next == named.following_filters.len() && !self.cyclic {
                self.finish_after_wait = self.condition.is_some();
                self.finished = !self.finish_after_wait;
            }
            return;
        }
        let wait = if self.condition.is_some() {
            0
        } else {
            DEFAULT_WAIT
        };
        if let Some(mail) = &mut self.mail {
            mail.destination = None;
            if !mail.delivery && mail.program.deliver {
                mail.delivery = true;
                self.waiting = wait;
            } else {
                self.finished = true;
            }
            return;
        }
        if let Some(next) = self.following(self.next) {
            self.next = next;
            self.waiting = wait;
        } else if !self.stop_waits.is_empty() && self.condition.is_some() {
            self.finish_after_wait = true;
            self.waiting = 0;
        } else {
            self.finished = true;
        }
    }
}

#[test]
fn cold_momentum_is_bound_to_the_installed_leg_and_direction() {
    let station = |x| Selection {
        dimension: "minecraft:overworld".into(),
        target: [x, 70, 0],
        front: true,
        curve: None,
    };
    let mut scheduled: Schedule = serde_json::from_value(serde_json::json!({
        "stops": [station(10), station(20)], "next": 1, "waiting": 0,
        "cyclic": true, "finished": false
    }))
    .unwrap();
    // An older train has no saved speed. The carried ticket never owns it.
    assert_eq!(scheduled.restore_motion(false, 1.0), None);
    let carried = scheduled.item_data().unwrap();
    assert!(scheduled.record_motion(-0.25));
    assert!(!scheduled.record_motion(-0.25));
    let archive = fastnbt::to_bytes(&scheduled).unwrap();
    let mut restored: Schedule = fastnbt::from_bytes(&archive).unwrap();
    assert_eq!(restored.item_data().unwrap(), carried);
    assert_eq!(restored.restore_motion(true, 1.0), Some(0.25));
    assert_eq!(restored.restore_motion(false, 1.0), None);
    assert_eq!(restored.restore_motion(true, 0.125), None);
    restored.paused = true;
    assert_eq!(restored.restore_motion(true, 1.0), None);
    restored.paused = false;
    restored.next = 0;
    assert_eq!(restored.restore_motion(true, 1.0), None);
    assert!(restored.record_motion(0.125));
    assert_eq!(restored.restore_motion(false, 1.0), Some(0.125));
    restored.interrupt_navigation();
    assert_eq!(restored.restore_motion(false, 1.0), None);
    assert!(restored.record_motion(0.125));
    restored.arrive();
    assert!(restored.motion.is_none());
}

#[test]
fn waypoint_motion_is_bound_to_the_actual_arrived_station_and_next_leg() {
    let station = |x| Selection {
        dimension: "minecraft:overworld".into(),
        target: [x, 70, 0],
        front: true,
        curve: None,
    };
    let mut schedule: Schedule = serde_json::from_value(serde_json::json!({
        "stops": [station(10), station(20), station(30)],
        "next": 1, "waiting": 0, "cyclic": false, "finished": false,
        "instructions": [{"stop":1,"id":"railways:waypoint_destination","value":""}],
    }))
    .unwrap();
    assert!(schedule.current_waypoint());
    assert_eq!(schedule.predicted_dwell(1), Some(0));
    schedule.pass_waypoint();
    assert_eq!(schedule.next, 2);
    assert_eq!(schedule.waiting, 0);
    assert!(!schedule.should_wait_at_stop());
    assert!(schedule.record_waypoint_motion(&station(20), 0.4));
    let bytes = fastnbt::to_bytes(&schedule).unwrap();
    let mut restored: Schedule = fastnbt::from_bytes(&bytes).unwrap();
    assert_eq!(
        restored.saved_waypoint_speed(Some(&station(20)), 1.0),
        Some(0.4)
    );
    assert_eq!(restored.saved_waypoint_speed(Some(&station(30)), 1.0), None);
    assert_eq!(restored.saved_waypoint_speed(Some(&station(20)), 0.2), None);
    assert_eq!(restored.restore_motion(false, 1.0), None);
    restored.next = 1;
    assert_eq!(restored.saved_waypoint_speed(Some(&station(20)), 1.0), None);
}

#[test]
fn old_return_leg_and_reclaimed_destinations_keep_their_order() {
    #[derive(Serialize)]
    struct Legacy {
        stops: [Selection; 2],
        next: usize,
        waiting: u16,
        cyclic: bool,
        finished: bool,
        transit_times: [i32; 2],
    }
    let station = |x| Selection {
        dimension: "minecraft:overworld".into(),
        target: [x, 70, 0],
        front: true,
        curve: None,
    };
    let bytes = fastnbt::to_bytes(&Legacy {
        stops: [station(10), station(20)],
        next: 0,
        waiting: 30,
        cyclic: true,
        finished: false,
        transit_times: [125, 60],
    })
    .unwrap();
    let mut schedule: Schedule = fastnbt::from_bytes(&bytes).unwrap();
    assert_eq!(schedule.destination(), Some(&station(10)));
    schedule.record_transit(135);
    assert_eq!(schedule.transit_times, [130, 60]);
    schedule.arrive();
    assert_eq!(schedule.destination(), Some(&station(20)));
    let original = schedule.item_data().unwrap();
    assert_eq!(
        fastnbt::from_bytes::<Selection>(&original).unwrap(),
        station(20)
    );

    schedule.stops.push(station(30));
    schedule.transit_times.push(-1);
    schedule.arrive();
    assert_eq!(schedule.destination(), Some(&station(30)));
    let item = ItemData::decode(&schedule.item_data().unwrap()).unwrap();
    assert_eq!(item.station, Some(station(20)));
    assert_eq!(item.following, [station(30)]);
    schedule.arrive();
    assert_eq!(schedule.destination(), Some(&station(10)));
    schedule.cycle_choice = Some(true);
    let saved = fastnbt::to_bytes(&schedule).unwrap();
    let mut restored: Schedule = fastnbt::from_bytes(&saved).unwrap();
    assert_eq!(restored.following(2), Some(1));
    let item = ItemData::decode(&restored.item_data().unwrap()).unwrap();
    assert_eq!(item.cycle_choice, Some(true));
    assert_eq!(item.station, Some(station(20)));
    assert_eq!(item.following, [station(30)]);
    restored.cyclic = false;
    restored.cycle_choice = Some(false);
    assert_eq!(restored.following(2), None);
    let item = ItemData::decode(&restored.item_data().unwrap()).unwrap();
    assert_eq!(item.cycle_choice, Some(false));
}

#[test]
fn named_destination_keeps_the_selected_station_until_arrival_and_reclaims_the_filter() {
    let selected = Selection {
        dimension: "minecraft:overworld".into(),
        target: [14, 70, -32],
        front: false,
        curve: None,
    };
    let mut schedule = Schedule {
        holder: 0,
        stops: vec![selected.clone()],
        instructions: Vec::new(),
        applied: 0,
        title: String::new(),
        next: 0,
        wait_entry: None,
        waiting: 0,
        cyclic: false,
        cycle_choice: None,
        finished: false,
        paused: false,
        signal_wait_seconds: 0,
        signal_wait_started_at: None,
        mail: None,
        named: Some(NamedDestination {
            filter: "Ore *".into(),
            following_filters: Vec::new(),
            destination: Some(selected.clone()),
            arrived: false,
        }),
        condition: None,
        stop_waits: Vec::new(),
        finish_after_wait: false,
        fallback_condition: None,
        transit_times: vec![-1],
        flag: None,
        automatic: false,
        reserved_signals: Vec::new(),
        motion: None,
    };
    schedule.paused = true;
    let saved = fastnbt::to_bytes(&schedule).unwrap();
    schedule = fastnbt::from_bytes(&saved).unwrap();
    assert!(schedule.active());
    assert!(!schedule.running());
    assert_eq!(schedule.status(), "Schedule paused for manual control");
    assert!(schedule.destination().is_none());
    schedule.paused = false;
    assert!(schedule.running());
    assert_eq!(schedule.destination(), Some(&selected));
    let mut interrupted = schedule.clone();
    interrupted.reserved_signals.push(selected.clone());
    interrupted.signal_wait_started_at = Some(40);
    interrupted.interrupt_navigation();
    assert_eq!(interrupted.destination(), None);
    assert_eq!(interrupted.named.as_ref().unwrap().filter, "Ore *");
    assert!(interrupted.reserved_signals.is_empty());
    assert_eq!(interrupted.waited_ticks(Some(160)), 0);
    let carried = ItemData::decode(&interrupted.item_data().unwrap()).unwrap();
    assert_eq!(carried.station_filter.as_deref(), Some("Ore *"));
    assert_eq!(carried.saved_progress, Some(0));
    assert!(schedule.set_stop_waits(vec![StopWait {
        stop: 1,
        condition: Waits::parse("delay 8s").unwrap(),
    }]));
    assert!(!schedule.waiting_for_condition());
    schedule.arrive();
    assert!(schedule.active());
    assert!(schedule.waiting_for_condition());
    assert!(schedule.destination().is_none());
    let saved = fastnbt::to_bytes(&schedule).unwrap();
    schedule = fastnbt::from_bytes(&saved).unwrap();
    assert!(!schedule.finish_if_ready());
    let Waits::Group { columns } = schedule.condition.as_mut().unwrap() else {
        panic!("expected named destination wait group");
    };
    columns[0][0].ready = true;
    assert!(schedule.finish_if_ready());
    let item = ItemData::decode(&schedule.item_data().unwrap()).unwrap();
    assert!(item.station.is_none());
    assert_eq!(item.station_filter.as_deref(), Some("Ore *"));
    assert_eq!(item.stop_waits[0].condition.text(), "delay 8s");

    schedule.finished = false;
    schedule.named.as_mut().unwrap().following_filters = vec!["Depot *".into()];
    assert!(schedule.set_stop_waits(vec![
        StopWait {
            stop: 1,
            condition: Waits::parse("powered").unwrap()
        },
        StopWait {
            stop: 2,
            condition: Waits::parse("delay 2s").unwrap()
        },
    ]));
    schedule.arrive();
    assert!(!schedule.advance_named());
    let Waits::Group { columns } = schedule.condition.as_mut().unwrap() else {
        panic!()
    };
    columns[0][0].ready = true;
    assert!(schedule.advance_named());
    assert_eq!(schedule.next, 1);
    assert!(schedule.destination().is_none());
    let bytes = fastnbt::to_bytes(&schedule).unwrap();
    schedule = fastnbt::from_bytes(&bytes).unwrap();
    schedule.arrive();
    assert_eq!(
        schedule.condition.as_ref().unwrap().settings().text(),
        "delay 2s"
    );
    assert!(schedule.finish_after_wait);
    assert!(!schedule.advance_named());
    let item = ItemData::decode(&schedule.item_data().unwrap()).unwrap();
    assert_eq!(item.following_filters, ["Depot *"]);
    assert_eq!(item.stop_waits.len(), 2);
    assert_eq!(item.saved_progress, Some(1));
}

#[test]
fn stop_waits_choose_the_arrival_index_and_finish_only_after_the_terminal_wait() {
    #[derive(Serialize)]
    struct Legacy {
        stops: [Selection; 3],
        next: usize,
        waiting: u16,
        cyclic: bool,
        finished: bool,
    }
    let station = |x| Selection {
        dimension: "minecraft:overworld".into(),
        target: [x, 70, 0],
        front: true,
        curve: None,
    };
    let bytes = fastnbt::to_bytes(&Legacy {
        stops: [station(10), station(20), station(30)],
        next: 1,
        waiting: 0,
        cyclic: false,
        finished: false,
    })
    .unwrap();
    let mut schedule: Schedule = fastnbt::from_bytes(&bytes).unwrap();
    assert!(schedule.set_stop_waits(vec![
        StopWait {
            stop: 1,
            condition: Waits::parse("powered").unwrap()
        },
        StopWait {
            stop: 2,
            condition: Waits::parse("delay 8s").unwrap()
        },
    ]));
    assert!(!schedule.waiting_for_condition());
    assert_eq!(schedule.destination(), Some(&station(20)));
    schedule.arrive();
    assert_eq!(schedule.destination(), Some(&station(30)));
    assert_eq!(
        schedule.condition.as_ref().unwrap().settings().text(),
        "powered"
    );
    schedule.arrive();
    assert!(schedule.destination().is_none());
    assert!(schedule.active());
    assert!(!schedule.finish_if_ready());
    let bytes = fastnbt::to_bytes(&schedule).unwrap();
    let mut saved: Schedule = fastnbt::from_bytes(&bytes).unwrap();
    assert!(saved.waiting_for_condition());
    let Waits::Group { columns } = saved.condition.as_mut().unwrap() else {
        panic!("expected wait group")
    };
    assert_eq!(columns[0][0].settings.id, "create:delay");
    assert_eq!(columns[0][0].settings.value, "8s");
    columns[0][0].ready = true;
    assert!(saved.finish_if_ready());
    assert!(!saved.active());
    let item = ItemData::decode(&saved.item_data().unwrap()).unwrap();
    assert!(item.condition.is_none());
    assert_eq!(item.stop_waits.len(), 2);
    assert_eq!(item.stop_waits[1].condition.text(), "delay 8s");
}

pub(super) fn replace_flag(world: World<'_>, position: Pos, expected: u32, state: u32) -> bool {
    world.compare_transition(
        BlockUpdate {
            position,
            state,
            flags: content::UPDATE_ALL,
        },
        expected,
        None,
    )
}

fn station_point<'a>(
    world: World<'_>,
    content: Content,
    network: &'a RailwayData,
    selection: &Selection,
) -> Option<(&'a TrackEdge, f64)> {
    if state_at(world, pos(selection.target)).is_some() {
        directed_edge(network, world, content, selection)
    } else {
        // A train can continue along the saved graph when nobody is near its destination.
        [
            Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
            Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
        ]
        .into_iter()
        .find_map(|axis| locate(network, selection, axis))
    }
}

type EdgeKey = (TrackNodeLocation, TrackNodeLocation);

fn is_zero_u16(value: &u16) -> bool {
    *value == 0
}

/// Half of the released Train.getNavigationPenalty belongs to each endpoint.
/// A penalty ranks routes, never replaces the signal plan's admission.
fn navigation_penalty(
    manual: bool,
    stopped: bool,
    wait_ticks: u16,
    destination: Option<f64>,
    signal: Option<f64>,
) -> u16 {
    if manual {
        return 200;
    }
    if stopped {
        return 700;
    }
    if wait_ticks > 0 {
        return 50 + (wait_ticks / 20).min(1000);
    }
    if destination.is_some_and(|distance| distance < 50.0)
        || signal.is_some_and(|distance| distance < 20.0)
    {
        50
    } else {
        25
    }
}

/// Penalties are collected before the tick's trains plan their next legs.
type EdgeIndex<T> = HashMap<TrackNodeLocation, HashMap<TrackNodeLocation, Vec<T>>>;

struct StationTrafficPoint {
    distance: f64,
    selection: Selection,
    approach: bool,
}

/// A released GlobalStation is one point on both directions of its edge.
/// The selected direction alone admits arrival, but either direction pays
/// the through-station penalty. Keep this independent of the mutable signal
/// weight budget and of the existing train-wheel endpoint penalty.
#[derive(Default)]
struct StationTrafficCosts(EdgeIndex<StationTrafficPoint>);

impl StationTrafficCosts {
    fn insert(&mut self, edge: &TrackEdge, distance: f64, selection: &Selection) {
        if !distance.is_finite() || !(0.0..=edge.length()).contains(&distance) {
            return;
        }
        for (from, to, at, approach) in [
            (&edge.from, &edge.to, distance, true),
            (&edge.to, &edge.from, edge.length() - distance, false),
        ] {
            self.0.entry(from.clone()).or_default().entry(to.clone()).or_default().push(
                StationTrafficPoint { distance: at, selection: selection.clone(), approach },
            );
        }
    }

    fn load(world: World<'_>, content: Content, network: &RailwayData,
        stations: &HashMap<Selection, Pos>) -> Self {
        let mut costs = Self::default();
        for (selection, &position) in stations {
            if station::ordinary_navigation_point(world, content, position)
                && let Some((edge, distance)) = station_point(world, content, network, selection)
            {
                costs.insert(edge, distance, selection);
            }
        }
        costs
    }

    fn cost(&self, edge: &TrackEdge, start: f64, end: f64, own: i32,
        goal: bool, docks: &HashMap<Selection, i32>) -> f64 {
        self.0.get(&edge.from).and_then(|out| out.get(&edge.to)).into_iter().flatten()
            .filter(|point| (start..=end).contains(&point.distance))
            .map(|point| {
                let present = docks.get(&point.selection).copied();
                if present == Some(own) {
                    return 0.0;
                }
                // A foreign present train is charged before testing the target.
                // An accepted target itself does not pay the subsequent 50.
                let occupied = if present.is_some() { 300.0 } else { 0.0 };
                let accepted = goal && point.approach && point.distance == end;
                occupied + if accepted { 0.0 } else { 50.0 }
            }).sum()
    }
}

#[derive(Default)]
pub(super) struct RouteTrafficCosts {
    clock: Option<i64>,
    endpoints: EdgeIndex<(i32, u16)>,
    stations: OnceCell<StationTrafficCosts>,
}

impl RouteTrafficCosts {
    pub(super) fn snapshot(
        network: &RailwayData,
        trains: &[Train],
        manual: impl Fn(i32) -> bool,
        scheduled: &HashMap<i32, ScheduleRunner>,
        clock: Option<i64>,
    ) -> Self {
        let mut costs = Self {
            clock,
            ..Self::default()
        };
        for train in trains {
            let runner = scheduled.get(&train.id);
            let destination = runner.and_then(|runner| runner.distance_to_destination);
            let wait = train
                .schedule
                .as_ref()
                .map_or(0, |schedule| schedule.waited_ticks(clock));
            let half = navigation_penalty(
                manual(train.id),
                train
                    .schedule
                    .as_ref()
                    .is_none_or(|schedule| !schedule.running()),
                wait,
                destination,
                runner.and_then(|runner| runner.distance_to_signal),
            ) / 2;
            let Some(graph) = train.graph(network) else {
                continue;
            };
            for wheel in [train.end_wheel(true), train.end_wheel(false)]
                .into_iter()
                .flatten()
            {
                let Some(edge) = wheel.edge(graph) else {
                    continue;
                };
                for (from, to) in [(&edge.from, &edge.to), (&edge.to, &edge.from)] {
                    if graph.edge(from, to).is_some() {
                        costs
                            .endpoints
                            .entry(from.clone())
                            .or_default()
                            .entry(to.clone())
                            .or_default()
                            .push((train.id, half));
                    }
                }
            }
        }
        costs
    }

    fn passage(
        &self,
        bounds: &NavigationBoundaries<'_>,
        remaining: &mut u16,
        edge: &TrackEdge,
        start: f64,
        end: f64,
        own: i32,
    ) -> f64 {
        self.cost(&edge.from, &edge.to, own) + bounds.cost(edge, start, end, remaining)
    }

    fn cost(&self, from: &TrackNodeLocation, to: &TrackNodeLocation, own: i32) -> f64 {
        // Navigation.search applies half the train's penalty to each
        // endpoint, even if both endpoints share a short edge.
        self.endpoints
            .get(from)
            .and_then(|out| out.get(to))
            .into_iter()
            .flatten()
            .filter(|&&(id, _)| id != own)
            .map(|&(_, value)| f64::from(value))
            .sum()
    }
}

#[derive(Clone, Copy)]
pub(super) struct NamedRouteTraffic<'a, 'g> {
    pub(super) signals: &'a SignalPlan<'g>,
    pub(super) docks: &'a HashMap<Selection, i32>,
    pub(super) endpoints: &'a RouteTrafficCosts,
    pub(super) stations: &'a HashMap<Selection, Pos>,
}

enum RouteChoice {
    Selected(Selection, Option<Route>),
    NoTarget,
    NoPath,
}

pub(super) struct InstructionStep<'a, 'g> {
    pub(super) time: u64,
    pub(super) traffic: NamedRouteTraffic<'a, 'g>,
    pub(super) status: &'a mut super::train_status::TrainStatus,
}

impl InstructionStep<'_, '_> {
    fn lacks_crew(&mut self, train: &Train) -> bool {
        let crew = train.staffed_cabs();
        let missing = crew.has_station
            && train.portable_definition().is_none()
            && crew.occupied == [false; 2];
        if missing {
            self.status.observe(true, false);
        }
        missing
    }
}

impl NamedRouteTraffic<'_, '_> {
    fn station_costs(&self, world: World<'_>, content: Content, network: &RailwayData,
        train: &Train) -> Option<&StationTrafficCosts> {
        // Only the ordinary named automatic route adopts this price. Manual
        // approach, legacy physical destinations and mail keep their old policy.
        let schedule = train.schedule.as_ref()?;
        if schedule.named.is_none() || train.portable_definition().is_some() {
            return None;
        }
        Some(self.endpoints.stations.get_or_init(||
            StationTrafficCosts::load(world, content, network, self.stations)))
    }

    fn select(
        &self,
        world: World<'_>,
        content: Content,
        network: &RailwayData,
        train: &Train,
        candidates: impl Iterator<Item = Selection>,
    ) -> Option<RouteChoice> {
        let graph = train.graph(network)?;
        let mut matched = false;
        let mut stations = Vec::new();
        for candidate in candidates.filter(|s| station::can_schedule(world, content, s)) {
            if train.dock() == Some(&candidate) {
                return Some(RouteChoice::Selected(candidate, None));
            }
            if let Some((edge, offset)) = station_point(world, content, network, &candidate)
                && graph.edge(&edge.from, &edge.to).is_some()
            {
                matched = true;
                if self.docks.get(&candidate).is_none_or(|id| *id == train.id) {
                    stations.push((candidate, edge, offset));
                }
            }
        }
        if !matched {
            return Some(RouteChoice::NoTarget);
        }
        stations.sort_by(|(a, _, _), (b, _, _)| {
            a.target.cmp(&b.target).then_with(|| a.front.cmp(&b.front))
        });
        let targets: Vec<_> = stations.iter().map(|&(_, edge, at)| (edge, at)).collect();
        let station_costs = self.station_costs(world, content, network, train);
        let Some((arrival, backwards)) = schedule_route::for_train(
            train.staffed_cabs().occupied,
            content,
            train,
            graph,
            &targets,
            train
                .schedule
                .as_ref()?
                .occupied_price(self.endpoints.clock),
            &|edge, a, b, remaining| {
                self.endpoints.passage(
                    self.signals.navigation_boundaries(),
                    remaining,
                    edge,
                    a,
                    b,
                    train.id,
                )
            },
            &|edge, start, end, goal| station_costs.map_or(0.0, |costs|
                costs.cost(edge, start, end, train.id, goal, self.docks)),
        ) else {
            return Some(RouteChoice::NoPath);
        };
        let (station, _, offset) = stations.swap_remove(arrival.dest);
        Some(RouteChoice::Selected(
            station,
            Some(Route::directed(arrival, offset, backwards)),
        ))
    }
}

#[cfg(test)]
mod traffic_tests {
    use super::*;

    #[test]
    fn signal_wait_age_survives_reload_without_a_save_per_tick() {
        let mut schedule: Schedule = serde_json::from_value(serde_json::json!({
            "stops": [], "next": 0, "waiting": 0, "cyclic": false, "finished": false,
            "signal_wait_seconds": 1
        }))
        .unwrap();
        let mut sub = 0;
        assert_eq!(schedule.occupied_price(Some(500)), 40);
        assert!(schedule.update_signal_wait(true, Some(500), &mut sub));
        assert_eq!(schedule.waited_ticks(Some(500)), 21);
        assert!(!schedule.update_signal_wait(true, Some(505), &mut sub));
        let bytes = fastnbt::to_bytes(&schedule).unwrap();
        let mut cold: Schedule = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(cold.occupied_price(Some(506)), 54);
        assert_eq!(cold.occupied_price(Some(800)), 200);
        assert!(!cold.retry_cross_signal(true, Some(528), 0)); // 49 ticks
        assert!(cold.retry_cross_signal(true, Some(529), 0));
        assert!(!cold.retry_cross_signal(false, Some(529), 0)); // ordinary entry
        assert!(!cold.retry_cross_signal(true, Some(530), 0));
        assert!(cold.retry_cross_signal(true, Some(629), 0)); // 150 ticks
        assert!(cold.retry_cross_signal(true, Some(20_629), 0)); // beyond the capped price
        cold.reserved_signals.push(Selection {
            dimension: "minecraft:overworld".into(),
            target: [1, 2, 3],
            front: false,
            curve: None,
        });
        assert!(!cold.retry_cross_signal(true, Some(629), 0));
        cold.reserved_signals.clear();
        assert!(cold.update_signal_wait(false, Some(801), &mut sub));
        assert_eq!(cold.occupied_price(Some(801)), 25);
        assert!(!cold.clear_signal_wait());
    }

    #[test]
    fn a_sibling_occupied_boundary_spends_the_same_search_budget() {
        let nodes = [
            (0., 0.),
            (10., 0.),
            (14., 1.),
            (18., 2.),
            (23., -2.),
            (38., -4.),
        ]
        .map(|(x, z)| {
            TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x, y: 64., z }, 0)
        });
        let mut graph = TrackGraph::default();
        for node in &nodes {
            graph.create_node_if_absent(
                node.clone(),
                Vec3 {
                    x: 0.,
                    y: 1.,
                    z: 0.,
                },
            );
        }
        for (a, b) in [(0, 1), (1, 2), (2, 3), (1, 4), (4, 5)] {
            assert!(graph.connect_nodes_with_curve(&nodes[a], &nodes[b], "create:track", None));
        }
        let edge = |a: usize, b: usize| graph.edge(&nodes[a], &nodes[b]).unwrap();
        let wheel = TravellingPoint::new(edge(0, 1), 2.);
        let mut costs = NavigationBoundaries::default();
        costs.insert(edge(2, 3), 1., false, true); // explored short dead end, no target
        costs.insert(edge(4, 5), 1., false, true);
        costs.insert(edge(4, 5), 3., true, true); // forced outranks occupancy, does not halve
        costs.insert(edge(4, 5), 4., false, true);
        let route = schedule_route::nearest(
            &graph,
            &wheel,
            &[(edge(4, 5), 8.), (edge(4, 5), 6.)],
            |_| true,
            25,
            &|e, a, b, remaining| costs.cost(e, a, b, remaining),
        )
        .unwrap();
        assert_eq!(route.dest, 1);
        let travelled = edge(0, 1).length() - 2. + edge(1, 4).length() + 6.;
        assert!((route.cost - travelled - (12. + 400. + 6.)).abs() < 1.0e-6);
        let mut full = 200;
        assert_eq!(
            costs.cost(edge(4, 5), 0., 8., &mut full),
            200. + 400. + 100.
        );
        assert_eq!(full, 50);
    }

    #[test]
    fn active_traffic_penalty_matches_release_thresholds() {
        assert_eq!(
            navigation_penalty(true, true, 2000, Some(1.0), Some(1.0)),
            200
        );
        assert_eq!(
            navigation_penalty(false, true, 2000, Some(1.0), Some(1.0)),
            700
        );
        assert_eq!(
            navigation_penalty(false, false, 0, Some(50.0), Some(20.0)),
            25
        );
        assert_eq!(navigation_penalty(false, false, 0, Some(49.5), None), 50);
        assert_eq!(navigation_penalty(false, false, 0, None, Some(19.5)), 50);
        assert_eq!(navigation_penalty(false, false, 140, None, None), 57);
        assert_eq!(navigation_penalty(false, false, 40000, None, None), 1050);
    }

    #[test]
    fn rear_wheel_follows_the_selected_edges_without_turning_the_carriage() {
        let nodes = [(0., 0.), (10., 0.), (20., 0.), (30., 0.), (0., 1.)].map(|(x, z)| {
            TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x, y: 64., z }, 0)
        });
        let mut graph = TrackGraph::default();
        for n in &nodes {
            graph.create_node_if_absent(
                n.clone(),
                Vec3 {
                    x: 0.,
                    y: 1.,
                    z: 0.,
                },
            );
        }
        for (a, b) in [(0, 1), (1, 2), (2, 3), (1, 4)] {
            assert!(graph.connect_nodes_with_curve(&nodes[a], &nodes[b], "create:track", None));
        }
        let mut rear = TravellingPoint::new(graph.edge(&nodes[2], &nodes[3]).unwrap(), 4.);
        let goal = graph.edge(&nodes[1], &nodes[0]).unwrap();
        let arrival = schedule_route::nearest_from(
            &graph,
            rear.directed(&graph, true).unwrap(),
            &[(goal, 4.)],
            |_| true,
            25,
            &|_, _, _, _| 0.,
        )
        .unwrap();
        assert_eq!(arrival.cost, 18.);
        let route = Route::directed(arrival, 4., true);
        assert_eq!(route.remaining(&graph, &rear), Some(18.));
        assert_eq!(
            rear.travel_until(
                &graph,
                -18.,
                |edge, forward| {
                    assert!(!forward);
                    route.next(&graph, edge)
                },
                |_, _, _| None
            ),
            Some(-18.)
        );
        let (physical, offset) = rear.directed(&graph, false).unwrap();
        assert_eq!((&physical.from, &physical.to), (&nodes[0], &nodes[1]));
        assert_eq!(offset, 6.);
        assert_eq!(route.remaining(&graph, &rear), Some(0.));
    }

    #[test]
    fn ordinary_station_prefix_prices_are_directional_and_exclude_the_accepted_goal() {
        let nodes = [
            (0.0, 0.0), (10.0, 0.0), (20.0, 2.0),
            (30.0, 2.0), (40.0, 0.0), (50.0, 0.0),
        ].map(|(x, z)| TrackNodeLocation::from_world(
            "minecraft:overworld", Vec3 { x, y: 64.0, z }, 0));
        let mut graph = TrackGraph::default();
        for node in &nodes {
            graph.create_node_if_absent(node.clone(), Vec3 { x: 0.0, y: 1.0, z: 0.0 });
        }
        for (a, b) in [(0, 1), (1, 4), (1, 2), (2, 3), (3, 4), (4, 5)] {
            assert!(graph.connect_nodes_with_curve(&nodes[a], &nodes[b], "create:track", None));
        }
        let direct = graph.edge(&nodes[1], &nodes[4]).unwrap();
        let reverse = graph.edge(&nodes[4], &nodes[1]).unwrap();
        let selection = |x| Selection {
            dimension: "minecraft:overworld".into(), target: [x, 64, 0], front: true, curve: None,
        };
        let near = selection(16);
        let farther = selection(28);
        let mut prices = StationTrafficCosts::default();
        let mut docks = HashMap::new();
        prices.insert(direct, 6.0, &near);
        prices.insert(direct, 18.0, &farther);
        assert_eq!(prices.cost(direct, 0.0, 5.0, 17, false, &docks), 0.0);
        assert_eq!(prices.cost(direct, 0.0, 6.0, 17, true, &docks), 0.0);
        assert_eq!(prices.cost(direct, 0.0, 6.0, 17, false, &docks), 50.0);
        assert_eq!(prices.cost(direct, 0.0, 18.0, 17, true, &docks), 50.0);
        assert_eq!(prices.cost(direct, 0.0, 18.0, 17, false, &docks), 100.0);
        // Reverse passage sees both physical points, but cannot claim the
        // primary station's target exemption from the wrong side.
        assert_eq!(prices.cost(reverse, 0.0, 12.0, 17, true, &docks), 50.0);
        assert_eq!(prices.cost(reverse, 0.0, 24.0, 17, false, &docks), 100.0);
        docks.insert(near.clone(), 42);
        assert_eq!(prices.cost(direct, 0.0, 6.0, 17, true, &docks), 300.0);
        assert_eq!(prices.cost(direct, 0.0, 6.0, 17, false, &docks), 350.0);
        assert_eq!(prices.cost(direct, 0.0, 6.0, 42, false, &docks), 0.0);
        docks.clear();
        let first = graph.edge(&nodes[0], &nodes[1]).unwrap();
        let target = graph.edge(&nodes[4], &nodes[5]).unwrap();
        let search = |stations: &StationTrafficCosts| schedule_route::nearest_with_station_price(
            &graph, (first, 2.0), &[(target, 5.0)], |_| true, 25, &|_, _, _, _| 0.0,
            &|edge, from, to, goal| stations.cost(edge, from, to, 17, goal, &docks),
            0.0..=f64::INFINITY,
        ).unwrap();
        assert_eq!(search(&StationTrafficCosts::default()).path[1],
            (nodes[1].clone(), nodes[4].clone()));
        assert_eq!(search(&prices).path[1], (nodes[1].clone(), nodes[2].clone()));
    }

    #[test]
    fn actual_route_detours_another_scheduled_or_parked_train_but_not_itself() {
        let nodes = [
            (0.0, 0.0),
            (10.0, 0.0),
            (20.0, 2.0),
            (30.0, 2.0),
            (40.0, 0.0),
            (50.0, 0.0),
        ]
        .map(|(x, z)| {
            TrackNodeLocation::from_world("minecraft:overworld", Vec3 { x, y: 64.0, z }, 0)
        });
        let mut graph = TrackGraph::default();
        for node in &nodes {
            graph.create_node_if_absent(
                node.clone(),
                Vec3 {
                    x: 0.0,
                    y: 1.0,
                    z: 0.0,
                },
            );
        }
        for (a, b) in [(0, 1), (1, 4), (1, 2), (2, 3), (3, 4), (4, 5)] {
            assert!(graph.connect_nodes_with_curve(&nodes[a], &nodes[b], "create:track", None));
        }
        let target = graph.edge(&nodes[4], &nodes[5]).unwrap();
        let wheel = TravellingPoint::new(graph.edge(&nodes[0], &nodes[1]).unwrap(), 2.0);
        let mut weights = RouteTrafficCosts::default();
        weights
            .endpoints
            .entry(nodes[1].clone())
            .or_default()
            .insert(nodes[4].clone(), vec![(42, 350), (42, 350)]);
        let direct = graph.edge(&nodes[1], &nodes[4]).unwrap();
        let reverse = graph.edge(&nodes[4], &nodes[1]).unwrap();
        let mut red = NavigationBoundaries::default();
        red.insert(direct, 6.0, true, false);
        red.insert(direct, 18.0, true, false);
        red.insert(direct, 18.0, true, false); // A second box on the same boundary.
        assert!(
            red.cost(reverse, 0.0, reverse.length(), &mut 25)
                .is_infinite()
        );
        assert_eq!(red.cost(reverse, 0.0, 1.0, &mut 25), 0.0);
        for at in [6.0, 18.0] {
            red.insert(reverse, direct.length() - at, false, false);
        }
        assert_eq!(red.cost(reverse, 0.0, reverse.length(), &mut 25), 0.0);
        let here = TravellingPoint::new(direct, 8.0);
        let priced = |destination| {
            Route::search(
                &graph,
                &here,
                direct,
                destination,
                |_| true,
                |edge, a, b| red.cost(edge, a, b, &mut 25),
            )
            .unwrap()
            .search_cost
        };
        assert_eq!(priced(17.0), 9.0);
        assert_eq!(priced(20.0), 412.0);
        let detour = Route::search(
            &graph,
            &wheel,
            target,
            5.0,
            |_| true,
            |edge, a, b| red.cost(edge, a, b, &mut 25),
        )
        .unwrap();
        assert_eq!(detour.path[1], (nodes[1].clone(), nodes[2].clone()));
        let own = Route::search(
            &graph,
            &wheel,
            target,
            5.0,
            |_| true,
            |edge, _, _| weights.cost(&edge.from, &edge.to, 42),
        )
        .unwrap();
        let other = Route::search(
            &graph,
            &wheel,
            target,
            5.0,
            |_| true,
            |edge, _, _| weights.cost(&edge.from, &edge.to, 17),
        )
        .unwrap();
        assert_eq!(own.path[1], (nodes[1].clone(), nodes[4].clone()));
        assert_eq!(other.path[1], (nodes[1].clone(), nodes[2].clone()));
        assert!(other.remaining(&graph, &wheel).unwrap() > own.remaining(&graph, &wheel).unwrap());
        let approach = navigation_penalty(false, false, 0, Some(35.0), None) / 2;
        let waiting = navigation_penalty(false, false, 1200, Some(35.0), Some(0.0)) / 2;
        for half in [approach, waiting] {
            *weights
                .endpoints
                .get_mut(&nodes[1])
                .unwrap()
                .get_mut(&nodes[4])
                .unwrap() = vec![(42, half), (42, half)];
            let route = Route::search(
                &graph,
                &wheel,
                target,
                5.0,
                |_| true,
                |edge, _, _| weights.cost(&edge.from, &edge.to, 17),
            )
            .unwrap();
            assert_eq!(route.path[1], (nodes[1].clone(), nodes[2].clone()));
        }
    }
}

pub(super) struct Route {
    backwards: bool,
    path: Vec<EdgeKey>,
    index: usize,
    destination: f64,
    #[cfg(test)]
    search_cost: f64,
}

impl Route {
    fn from_arrival(arrival: schedule_route::Arrival, destination: f64) -> Self {
        Self::directed(arrival, destination, false)
    }

    pub(super) fn directed(
        arrival: schedule_route::Arrival,
        destination: f64,
        backwards: bool,
    ) -> Self {
        Self {
            backwards,
            path: arrival.path,
            destination,
            index: 0,
            #[cfg(test)]
            search_cost: arrival.cost,
        }
    }

    fn new<'g>(
        graph: &'g TrackGraph,
        start: &TravellingPoint,
        destination: &'g TrackEdge,
        distance: f64,
        content: Content,
        gauges: u8,
    ) -> Option<Self> {
        let arrival = schedule_route::nearest(
            graph,
            start,
            &[(destination, distance)],
            |edge| super::runtime::permits_pathfinding(content, &edge.material, gauges),
            0,
            &|_, _, _, _| 0.0,
        )?;
        Some(Self::from_arrival(arrival, distance))
    }

    #[cfg(test)]
    fn search<'g>(
        graph: &'g TrackGraph,
        start: &TravellingPoint,
        destination: &'g TrackEdge,
        distance: f64,
        permitted: impl Fn(&&TrackEdge) -> bool + Copy,
        cost: impl Fn(&TrackEdge, f64, f64) -> f64,
    ) -> Option<Self> {
        let arrival = schedule_route::nearest(
            graph,
            start,
            &[(destination, distance)],
            permitted,
            0,
            &|edge, a, b, _| cost(edge, a, b),
        )?;
        Some(Self::from_arrival(arrival, distance))
    }

    fn leading_edge<'a>(
        &mut self,
        graph: &'a TrackGraph,
        wheel: &TravellingPoint,
    ) -> Option<(&'a TrackEdge, f64)> {
        let (edge, offset) = wheel.directed(graph, self.backwards)?;
        self.index += self.path[self.index..]
            .iter()
            .position(|(from, to)| edge.from == *from && edge.to == *to)?;
        Some((edge, offset))
    }

    pub(super) fn next<'a>(
        &self,
        graph: &'a TrackGraph,
        current: &TrackEdge,
    ) -> Option<&'a TrackEdge> {
        let (a, b) = if self.backwards {
            (&current.to, &current.from)
        } else {
            (&current.from, &current.to)
        };
        let index = self.path[self.index..]
            .iter()
            .position(|(from, to)| a == from && b == to)?;
        let (from, to) = self.path.get(self.index + index + 1)?;
        let next = if self.backwards {
            graph.edge(to, from)
        } else {
            graph.edge(from, to)
        };
        next.filter(|edge| edge.train_can_enter())
    }

    pub(super) fn remaining(&self, graph: &TrackGraph, wheel: &TravellingPoint) -> Option<f64> {
        let (lead, offset) = wheel.directed(graph, self.backwards)?;
        let index = self.index
            + self.path[self.index..]
                .iter()
                .position(|(from, to)| *from == lead.from && *to == lead.to)?;
        let mut distance = -offset;
        for (i, (from, to)) in self.path[index..].iter().enumerate() {
            distance += if index + i + 1 == self.path.len() {
                self.destination
            } else {
                graph.edge(from, to)?.length()
            };
        }
        Some(distance.max(0.0))
    }

    pub(super) fn admitted(
        &self,
        graph: &TrackGraph,
        wheel: &TravellingPoint,
        signals: &super::signal::SignalPlan<'_>,
    ) -> bool {
        let Some((lead, offset)) = wheel.directed(graph, self.backwards) else {
            return false;
        };
        let Some(index) = self
            .path
            .iter()
            .position(|(a, b)| *a == lead.from && *b == lead.to)
        else {
            return false;
        };
        self.path[index..].iter().enumerate().all(|(i, (a, b))| {
            let Some(edge) = graph.edge(a, b) else {
                return false;
            };
            let start = if i == 0 { offset } else { 0.0 };
            let end = if i + index + 1 == self.path.len() {
                self.destination
            } else {
                edge.length()
            };
            edge.train_can_enter()
                && signals
                    .navigation_boundaries()
                    .cost(edge, start, end, &mut 0)
                    .is_finite()
        })
    }
    /// Scout through the selected station along actual admitted forward track,
    /// while the travel path itself still terminates at the waypoint witness.
    fn waypoint_scout(
        &self,
        graph: &TrackGraph,
        content: Content,
        gauges: u8,
        mut ahead: f64,
    ) -> Option<(Self, bool)> {
        let mut path = self.path.clone();
        let (from, to) = path.last()?;
        let mut edge = graph.edge(from, to)?;
        let mut end = self.destination;
        let requested = ahead;
        let mut continuous = false;
        for _ in 0..256 {
            let remainder = (edge.length() - end).max(0.0);
            if ahead <= remainder {
                end += ahead;
                continuous = true;
                break;
            }
            ahead -= remainder;
            end = edge.length();
            // The next schedule may select a different branch. Only an
            // unambiguous admitted continuation is a sound rolling witness.
            let mut choices = next_edges(graph, edge, true).filter(|next| {
                super::runtime::permits_pathfinding(content, &next.material, gauges)
            });
            let Some(next) = choices.next() else {
                // A real end after a positive unambiguous suffix is a known
                // braking limit, not a compulsory stop at the waypoint. The
                // ordinary distance, buffer and signal checks still own it.
                continuous = requested - ahead > EPSILON;
                break;
            };
            if choices.next().is_some() {
                break;
            }
            let key = (next.from.clone(), next.to.clone());
            if path.contains(&key) {
                break;
            }
            path.push(key);
            edge = next;
            end = 0.0;
        }
        Some((
            Self {
                backwards: self.backwards,
                path,
                index: self.index,
                destination: end,
                #[cfg(test)]
                search_cost: self.search_cost,
            },
            continuous,
        ))
    }

    /// Remaining distance and distances to the first buffer and curve.
    fn distances(
        &self,
        graph: &TrackGraph,
        lead: &TrackEdge,
        offset: f64,
        buffers: &[((), &TrackEdge, f64)],
        buffer_room: f64,
    ) -> Option<(f64, f64, f64)> {
        let mut travelled = 0.0;
        let mut limit = f64::INFINITY;
        let mut next_turn = f64::INFINITY;
        let mut start = offset;
        for (index, (from, to)) in self.path[self.index..].iter().enumerate() {
            let edge = if index == 0 {
                lead
            } else {
                graph.edge(from, to)?
            };
            let end = if index + self.index + 1 == self.path.len() {
                self.destination
            } else {
                edge.length()
            };
            if edge.turn.as_ref().is_some_and(|turn| turn.slows_navigation) {
                next_turn = next_turn.min(travelled);
            }
            for &(_, buffer_edge, buffer_offset) in buffers {
                if std::ptr::eq(edge, buffer_edge)
                    && (start..=end + buffer_room).contains(&buffer_offset)
                {
                    limit = limit.min((travelled + buffer_offset - start - buffer_room).max(0.0));
                }
            }
            travelled += end - start;
            start = 0.0;
        }
        Some((travelled, limit, next_turn))
    }
}

#[derive(Default)]
pub(super) struct ScheduleRunner {
    speed: f64,
    checked_saved_motion: bool,
    route: Option<Route>,
    revision: u64,
    retry_at: u64,
    mail_retry_at: u64,
    named_retry_at: u64,
    reconsider_instruction: bool,
    transit_ticks: i32,
    started_distance: f64,
    distance_to_signal: Option<f64>,
    distance_to_destination: Option<f64>,
    signal_wait_subticks: u8,
    pending_signal: Option<schedule_signal::Pending>,
    waypoint_speed: Option<f64>,
}

impl ScheduleRunner {
    pub(super) fn take_signal(&mut self) -> Option<schedule_signal::Pending> {
        self.pending_signal.take()
    }
}

/// Advance a timetable's delay or wait condition, but never its navigation.
/// A Depot can install a new automatic timetable after the player has boarded.
pub(super) fn tick_dwell(
    world: World<'_>,
    content: Content,
    train: &mut Train,
    station: Option<Pos>,
) -> Option<bool> {
    let schedule = train.schedule.as_mut()?;
    if !schedule.running() {
        return None;
    }
    if schedule.waiting > 0 {
        schedule.waiting -= 1;
        return Some(true);
    }
    if !schedule.should_wait_at_stop() || !schedule.condition.as_ref().is_some_and(|c| !c.ready()) {
        return None;
    }
    // Lend the authoritative carriage bodies to the wait, then put it back.
    let mut condition = schedule.condition.take()?;
    let changed = condition.tick(world, content, train, station);
    train.schedule.as_mut().expect("active schedule").condition = Some(condition);
    Some(changed)
}

impl ScheduleRunner {
    fn estimated_ticks(&self, train: &Train, network: &RailwayData, learned: i32) -> Option<i32> {
        let route = self.route.as_ref()?;
        let distance =
            route.remaining(train.graph(network)?, train.end_wheel(!route.backwards)?)?;
        let top = fuel::speed_limit(train, false);
        let turn = fuel::speed_limit(train, true);
        let speed = (top * train.throttle).min((top + turn) / 2.0);
        if speed == 0.0 {
            return (distance <= EPSILON).then_some(0);
        }
        let geometric = (distance / speed) as i32;
        let geometric = geometric.saturating_mul(2);
        if learned > 0 && self.started_distance > 0.0 {
            let historical =
                (f64::from(learned) * (distance / self.started_distance).clamp(0.0, 1.0)) as i32;
            Some(((i64::from(geometric) + i64::from(historical)) / 2) as i32)
        } else {
            Some(geometric)
        }
    }

    pub(super) fn checkpoint_motion(&self, train: &mut Train) -> bool {
        if let (Some(speed), Some(dock)) = (self.waypoint_speed, train.dock().cloned()) {
            return train
                .schedule
                .as_mut()
                .is_some_and(|schedule| schedule.record_waypoint_motion(&dock, speed));
        }
        let moving = self.route.is_some()
            && !train.derailed
            && train.dock().is_none()
            && train.portable_definition().is_none();
        train
            .schedule
            .as_mut()
            .is_some_and(|schedule| schedule.record_motion(if moving { self.speed() } else { 0.0 }))
    }

    pub(super) fn speed(&self) -> f64 {
        if let Some(speed) = self.waypoint_speed {
            return speed;
        }
        if self.route.as_ref().is_some_and(|r| r.backwards) {
            -self.speed
        } else {
            self.speed
        }
    }

    pub(super) fn prepare_instruction(
        &mut self,
        world: World<'_>,
        content: Content,
        network: &RailwayData,
        train: &mut Train,
        step: &mut InstructionStep<'_, '_>,
    ) -> bool {
        self.prepare_named(world, content, network, train, step)
            || self.prepare_mail(world, content, network, train, step)
    }

    pub(super) fn rechecking(&self) -> bool {
        self.reconsider_instruction
    }

    /// Resolve the station once on departure, or on the released cross-signal retry.
    /// A failed retry leaves the previously selected station and route in place.
    fn prepare_named(
        &mut self,
        world: World<'_>,
        content: Content,
        network: &RailwayData,
        train: &mut Train,
        step: &mut InstructionStep<'_, '_>,
    ) -> bool {
        let Some(schedule) = train
            .schedule
            .as_ref()
            .filter(|schedule| !schedule.finished && schedule.waiting == 0)
        else {
            return false;
        };
        let Some(named) = &schedule.named else {
            return false;
        };
        let reconsider = std::mem::take(&mut self.reconsider_instruction);
        if named.arrived
            || (named.destination.is_some() && !reconsider)
            || step.time < self.named_retry_at
        {
            return false;
        }
        self.named_retry_at = step.time.saturating_add(RETRY_TICKS);
        let Some(filter) = (if schedule.next == 0 {
            Some(&named.filter)
        } else {
            named.following_filters.get(schedule.next - 1)
        }) else {
            return false;
        };
        if step.lacks_crew(train) {
            return false;
        }
        let Some(candidates) = station::named_candidates(world, filter) else {
            return false;
        };
        let (destination, route) =
            match step
                .traffic
                .select(world, content, network, train, candidates.into_iter())
            {
                Some(RouteChoice::Selected(target, route)) => (target, route),
                Some(RouteChoice::NoTarget) => {
                    step.status.no_match(filter);
                    return false;
                }
                Some(RouteChoice::NoPath) => {
                    step.status.no_path();
                    return false;
                }
                None => return false,
            };
        step.status.navigation_succeeded();
        let changed = schedule.destination() != Some(&destination);
        let already_docked = train.dock() == Some(&destination);
        let schedule = train.schedule.as_mut().expect("active schedule");
        schedule.named.as_mut().expect("named leg").destination = Some(destination);
        // Immediate instructions must still execute if this named target is
        // already the real current station. The normal runner owns arrival.
        self.route = route;
        self.revision = railway::revision();
        self.retry_at = 0;
        changed || already_docked
    }

    /// Mail uses the same cross-signal retry; the paid contents are not moved by a search.
    fn prepare_mail(
        &mut self,
        world: World<'_>,
        content: Content,
        network: &RailwayData,
        train: &mut Train,
        step: &mut InstructionStep<'_, '_>,
    ) -> bool {
        let Some(schedule) = train.schedule.as_ref().filter(|schedule| {
            !schedule.finished
                && schedule.waiting == 0
                && schedule.condition.as_ref().is_none_or(Waits::ready)
        }) else {
            return false;
        };
        let Some(mail) = schedule.mail.as_ref() else {
            return false;
        };
        let reconsider = std::mem::take(&mut self.reconsider_instruction);
        if mail.destination.is_some() && !reconsider {
            return false;
        }
        if step.time < self.mail_retry_at {
            return false;
        }
        self.mail_retry_at = step.time.saturating_add(RETRY_TICKS);
        let retrieve = if mail.delivery {
            None
        } else {
            mail.program.retrieve.as_deref()
        };
        if train.end_wheel(true).is_none() || step.lacks_crew(train) {
            return false;
        }
        let Some(candidates) = station::mail_candidates(world, train, retrieve) else {
            return false;
        };
        let (destination, route) =
            match step
                .traffic
                .select(world, content, network, train, candidates.into_iter())
            {
                Some(RouteChoice::Selected(target, route)) => (target, route),
                Some(RouteChoice::NoPath) => {
                    step.status.no_path();
                    return false;
                }
                Some(RouteChoice::NoTarget) => {
                    if reconsider && mail.destination.is_some() {
                        return false;
                    }
                    // A fetch with no matching packages and a delivery with empty cargo
                    // are finished instructions, not navigation failures or payments.
                    if retrieve.is_none()
                        && let Some(address) = train
                            .carriages
                            .iter()
                            .find_map(|carriage| carriage.blocks.first_mail_address())
                    {
                        step.status.no_package(address);
                        return false;
                    }
                    train.schedule.as_mut().expect("active schedule").arrive();
                    return true;
                }
                None => return false,
            };
        step.status.navigation_succeeded();
        let changed = schedule.destination() != Some(&destination);
        let already_docked = train.dock() == Some(&destination);
        let schedule = train.schedule.as_mut().expect("active schedule");
        if already_docked {
            schedule.arrive();
        } else {
            schedule
                .mail
                .as_mut()
                .expect("mail instruction")
                .destination = Some(destination);
        }
        self.route = route;
        self.revision = railway::revision();
        self.retry_at = 0;
        changed || already_docked
    }

    fn stop_without_driver(
        &mut self,
        train: &mut Train,
        time: u64,
        opposite: bool,
        status: &mut super::train_status::TrainStatus,
    ) -> (bool, bool) {
        status.observe(true, opposite);
        self.route = None;
        self.waypoint_speed = None;
        self.speed = 0.0;
        self.retry_at = time.saturating_add(RETRY_TICKS);
        self.signal_wait_subticks = 0;
        let changed = train.schedule.as_mut().is_some_and(|schedule| {
            schedule.clear_reservations() | schedule.clear_motion() | schedule.clear_signal_wait()
        });
        (changed, false)
    }

    /// The released station listener stops this travelling-point step at the
    /// actual station, but does not zero the train's speed. Arrival still owns
    /// the station and normal mail/occupancy updates. The next leg revalidates
    /// its route and admits the retained speed only for the same direction.
    fn finish_waypoint(
        &mut self,
        train: &mut Train,
        destination: Selection,
        world: World<'_>,
        content: Content,
    ) {
        let speed = self.speed();
        train.stopped_at = Some(destination);
        let mut carry = None;
        if let Some(schedule) = train.schedule.as_mut() {
            if self.started_distance > 0.0 {
                schedule.record_transit(self.transit_ticks);
            }
            schedule.pass_waypoint();
            schedule.clear_signal_wait();
            schedule.reserved_signals.clear();
            schedule.remove_flag(world, content);
            if schedule.running() && speed != 0.0 {
                carry = Some(speed);
            }
        }
        *self = Self::default();
        self.waypoint_speed = carry;
    }

    /// Returns whether the timetable changed and whether the train moved.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tick<'g>(
        &mut self,
        world: World<'_>,
        content: Content,
        time: u64,
        network: &'g RailwayData,
        signals: &SignalPlan<'g>,
        train: &mut Train,
        status: &mut super::train_status::TrainStatus,
        available: bool,
        station: Option<Pos>,
        traffic: NamedRouteTraffic<'_, 'g>,
    ) -> (bool, bool) {
        let parked = traffic.endpoints;
        self.distance_to_signal = None;
        self.distance_to_destination = None;
        if let Some(changed) = tick_dwell(world, content, train, station) {
            return (changed, false);
        }
        let repeat_here = train.dock().is_some_and(|dock| {
            train.schedule.as_ref().is_some_and(|schedule| {
                schedule.named.is_none()
                    && schedule.cycle_choice == Some(true)
                    && schedule.stops.len() == 2
                    && schedule.destination() == Some(dock)
            })
        });
        let dock = train.dock().cloned();
        // Recover only a genuinely persisted previous waypoint carry. The
        // normal live route below must still agree with its signed direction.
        if self.waypoint_speed.is_none()
            && !self.checked_saved_motion
            && train.portable_definition().is_none()
            && let Some(schedule) = train.schedule.as_ref().filter(|schedule| {
                schedule
                    .motion
                    .as_ref()
                    .is_some_and(|motion| motion.waypoint_next.is_some())
            })
        {
            let maximum = [false, true]
                .map(|powered| super::build_limits::motion_limits(powered).speed(false))
                .into_iter()
                .fold(0.0, f64::max);
            self.waypoint_speed = schedule.saved_waypoint_speed(dock.as_ref(), maximum);
        }
        let signal_anchor = train.schedule.as_ref().and_then(|schedule| {
            let stop = schedule.next + usize::from(schedule.named.is_some());
            Instruction::next_is_signal(&schedule.instructions, stop, schedule.applied)
                .then(|| schedule_signal::anchor(train, network).zip(world.game_time()))
                .flatten()
        });
        let train_id = train.id;
        let Some(schedule) = train.schedule.as_mut() else {
            return (false, false);
        };
        if schedule.finish_if_ready() || schedule.advance_named() {
            return (true, false);
        }
        // ScheduleRuntime advances one immediate instruction per tick, even
        // when the following leg cannot begin yet.
        if !schedule.finished {
            let stop = schedule.next + usize::from(schedule.named.is_some());
            match Instruction::run(
                &schedule.instructions,
                stop,
                &mut schedule.applied,
                &mut schedule.title,
                &mut train.throttle,
                |key, power| {
                    let Some((position, now)) = signal_anchor else {
                        return false;
                    };
                    self.pending_signal = Some(schedule_signal::Pending::new(
                        train_id, position, key, power, now,
                    ));
                    true
                },
            ) {
                Immediate::Applied => return (true, false),
                Immediate::Blocked => return (false, false),
                Immediate::None => {}
            }
        }
        let Some(destination) = schedule.destination().cloned() else {
            self.waypoint_speed = None;
            let had_wait = schedule.clear_signal_wait();
            self.signal_wait_subticks = 0;
            self.distance_to_signal = None;
            return (schedule.clear_reservations() || had_wait, false);
        };
        let waypoint = schedule.current_waypoint();
        if waypoint && !super::schedule_instructions::waypoint_enabled() {
            self.waypoint_speed = None;
            self.speed = 0.0;
            return (false, false);
        }
        if repeat_here || (schedule.named.is_some() && dock.as_ref() == Some(&destination)) {
            if waypoint {
                self.finish_waypoint(train, destination, world, content);
            } else {
                schedule.arrive();
                // No actual rolling waypoint may force speed into a same-station wait.
                self.waypoint_speed = None;
            }
            return (true, false);
        }
        if self.revision != railway::revision() {
            let invalidated = self.route.take().is_some();
            self.revision = railway::revision();
            self.retry_at = 0;
            if invalidated && schedule.clear_reservations() {
                return (true, false);
            }
        }
        let Some(graph) = train.graph(network) else {
            self.waypoint_speed = None;
            self.speed = 0.0;
            let released = train
                .schedule
                .as_mut()
                .is_some_and(Schedule::clear_reservations);
            return (released, false);
        };
        if train.end_wheel(true).is_none() {
            self.waypoint_speed = None;
            let released = train
                .schedule
                .as_mut()
                .is_some_and(Schedule::clear_reservations);
            return (released, false);
        };
        if self.route.is_none() && time < self.retry_at {
            return (false, false);
        }
        let crew = train.staffed_cabs();
        let require_driver = crew.has_station && train.portable_definition().is_none();
        if require_driver && crew.occupied == [false; 2] {
            return self.stop_without_driver(train, time, false, status);
        }
        if self.route.is_none() {
            if !available {
                self.waypoint_speed = None;
                return (false, false);
            }
            self.retry_at = time + RETRY_TICKS;
            let has_destination = match train
                .schedule
                .as_ref()
                .and_then(|schedule| schedule.flag.as_ref())
            {
                Some(flag) => flag.state(content).is_some_and(|state| {
                    state_at(world, pos(flag.position)).is_none_or(|current| current == state)
                }),
                None => station::can_schedule(world, content, &destination),
            };
            if !has_destination {
                self.waypoint_speed = None;
                let released = train
                    .schedule
                    .as_mut()
                    .is_some_and(Schedule::clear_reservations);
                if let Some(mail) = train
                    .schedule
                    .as_mut()
                    .and_then(|schedule| schedule.mail.as_mut())
                {
                    mail.destination = None;
                    return (true, false);
                }
                if let Some(named) = &mut train.schedule.as_mut().expect("active schedule").named {
                    named.destination = None;
                    return (true, false);
                }
                return (released, false);
            }
            let station_costs = traffic.station_costs(world, content, network, train);
            self.route = station_point(world, content, network, &destination).and_then(
                |(edge, distance)| {
                    let (arrival, backwards) = schedule_route::for_train(
                        crew.occupied,
                        content,
                        train,
                        graph,
                        &[(edge, distance)],
                        train.schedule.as_ref()?.occupied_price(parked.clock),
                        &|edge, a, b, remaining| {
                            parked.passage(
                                signals.navigation_boundaries(),
                                remaining,
                                edge,
                                a,
                                b,
                                train.id,
                            )
                        },
                        &|edge, start, end, goal| station_costs.map_or(0.0, |costs|
                            costs.cost(edge, start, end, train.id, goal, traffic.docks)),
                    )?;
                    Some(Route::directed(arrival, distance, backwards))
                },
            );
            if self.route.is_none() {
                self.waypoint_speed = None;
                let released = train
                    .schedule
                    .as_mut()
                    .is_some_and(Schedule::clear_reservations);
                if let Some(mail) = &mut train.schedule.as_mut().expect("active schedule").mail {
                    mail.destination = None;
                    return (true, false);
                }
                if let Some(named) = &mut train.schedule.as_mut().expect("active schedule").named {
                    named.destination = None;
                    return (true, false);
                }
                return (released, false);
            }
        }
        let Some(backwards) = self.route.as_ref().map(|route| route.backwards) else {
            return (false, false);
        };
        if (require_driver || backwards) && !crew.occupied[usize::from(backwards)] {
            let opposite = backwards && crew.occupied[0];
            return self.stop_without_driver(train, time, opposite, status);
        }
        status.observe(false, false);
        let Some(route) = self.route.as_mut() else {
            return (false, false);
        };
        let Some(wheel) = train.end_wheel(!route.backwards) else {
            return (false, false);
        };
        // An archive is not authority to move. Reconstruct a live route and validate
        // the current cab/wheel first; signals, the physical stop and buffer are
        // computed below using this initial speed on the very first resumed tick.
        if let Some(speed) = self.waypoint_speed.take() {
            self.checked_saved_motion = true;
            self.speed = if speed.is_sign_negative() == route.backwards {
                speed.abs()
            } else {
                0.0
            };
        }
        if !self.checked_saved_motion {
            self.checked_saved_motion = true;
            if train.dock().is_none() && train.portable_definition().is_none() {
                let maximum = [false, true]
                    .map(|powered| super::build_limits::motion_limits(powered).speed(false))
                    .into_iter()
                    .fold(0.0, f64::max);
                if let Some(speed) = train
                    .schedule
                    .as_ref()
                    .and_then(|schedule| schedule.restore_motion(route.backwards, maximum))
                {
                    self.speed = speed;
                }
            }
        }
        if self.started_distance == 0.0 && train.dock().is_some() {
            self.started_distance = route.remaining(graph, wheel).unwrap_or(0.0);
        }
        self.transit_ticks = self.transit_ticks.saturating_add(1);
        let Some((edge, wheel_offset)) = route.leading_edge(graph, wheel) else {
            self.route = None;
            self.speed = 0.0;
            let released = train
                .schedule
                .as_mut()
                .is_some_and(Schedule::clear_reservations);
            return (released, false);
        };
        let braking = fuel::braking_distance(train, self.speed);
        let waypoint_left = if waypoint {
            route.remaining(graph, wheel)
        } else {
            None
        };
        let scout = waypoint_left.filter(|_| available).and_then(|left| {
            let horizon = (braking.max(fuel::speed_limit(train, false))
                + train.buffer_room(!route.backwards)
                + SIGNAL_CLEARANCE)
                .clamp(32.0, 1000.0);
            (left < horizon)
                .then(|| route.waypoint_scout(graph, content, train.pathfinding_gauges(), horizon))
                .flatten()
        });
        let scout_continuous = scout.as_ref().is_some_and(|(_, continuous)| *continuous);
        let scout_route = scout.as_ref().map(|(route, _)| route).unwrap_or(&*route);
        let spans = scout_route.path[scout_route.index..]
            .iter()
            .enumerate()
            .map_while(|(index, (from, to))| {
                let edge = graph.edge(from, to)?;
                let start = if index == 0 { wheel_offset } else { 0.0 };
                let end = if index + scout_route.index + 1 == scout_route.path.len() {
                    scout_route.destination
                } else {
                    edge.length()
                };
                Some((edge, start, end))
            });
        let want_claim = available
            && train
                .schedule
                .as_ref()
                .is_some_and(|schedule| schedule.reserved_signals.is_empty());
        let approach = signals.scheduled_approach(
            graph,
            train.id,
            spans,
            if want_claim {
                braking.max(fuel::speed_limit(train, false)) + SIGNAL_CLEARANCE
            } else {
                -1.0
            },
        );
        self.distance_to_signal = approach.block;
        let red = approach.block.map_or(f64::INFINITY, |distance| {
            (distance - SIGNAL_CLEARANCE).max(0.0)
        });
        let buffers = super::buffer::points(world, network, graph);
        let Some((scout_left, buffer, turn)) = scout_route.distances(
            graph,
            edge,
            wheel_offset,
            &buffers,
            train.buffer_room(!route.backwards),
        ) else {
            self.route = None;
            self.speed = 0.0;
            let stale = train
                .schedule
                .as_mut()
                .is_some_and(Schedule::clear_reservations);
            return (stale, false);
        };
        // Create's navigation drops an advance claim when redstone forces a
        // boundary on its chosen chain shut. Physical wheel occupancy remains
        // untouched, and an unrelated red signal cannot revoke this route.
        let released = approach.forced_boundary.is_some_and(|boundary| {
            train.schedule.as_mut().is_some_and(|schedule| {
                schedule.reserved_signals.contains(boundary) && schedule.clear_reservations()
            })
        });
        let left = waypoint_left.unwrap_or(scout_left);
        self.distance_to_destination = Some(left);
        if left <= EPSILON && available {
            if waypoint {
                if !scout_continuous || red <= EPSILON || buffer <= EPSILON {
                    self.speed = 0.0;
                }
                self.finish_waypoint(train, destination, world, content);
                return (true, false);
            }
            train.stopped_at = Some(destination);
            if let Some(schedule) = train.schedule.as_mut() {
                if self.started_distance > 0.0 {
                    schedule.record_transit(self.transit_ticks);
                }
                schedule.arrive();
                schedule.clear_signal_wait();
                schedule.reserved_signals.clear();
                schedule.remove_flag(world, content);
            }
            *self = Self::default();
            return (true, false);
        }
        let destination_limit = if available {
            if waypoint { scout_left } else { left }
        } else {
            (left - SIGNAL_CLEARANCE).max(0.0)
        };
        let stop = destination_limit.min(red).min(buffer);
        let fuel_before = train.fuel_ticks;
        self.speed = super::schedule_motion::advance(
            train,
            self.speed,
            stop,
            turn,
            braking,
            route.backwards,
        );
        let fuel_changed = train.fuel_ticks != fuel_before;
        // The station listener ends this physical travelling-point step at
        // the actual waypoint, without using it as a braking target.
        let step = self.speed.min(stop).min(left);
        let schedule = train.schedule.as_mut().expect("active schedule");
        let waiting_at_signal =
            red <= SIGNAL_STOP_EPSILON && red <= buffer && red <= destination_limit && step == 0.0;
        let wait_changed = schedule.update_signal_wait(
            waiting_at_signal,
            parked.clock,
            &mut self.signal_wait_subticks,
        );
        if waiting_at_signal
            && schedule.retry_cross_signal(
                approach.waiting_cross,
                parked.clock,
                self.signal_wait_subticks,
            )
        {
            if schedule.named.is_some() || schedule.mail.is_some() {
                self.reconsider_instruction = true;
            } else {
                // A fixed ticket may choose a different path, never a different stop.
                self.route = None;
                self.retry_at = 0;
            }
            self.speed = 0.0;
            return (released || fuel_changed || wait_changed, false);
        }
        if step == 0.0 {
            self.speed = 0.0;
            return (released || fuel_changed || wait_changed, false);
        }
        let reserved = !approach.reserve.is_empty();
        if reserved {
            train
                .schedule
                .as_mut()
                .expect("active schedule")
                .reserved_signals = approach.reserve;
        }
        // Keep the timetable running even with no player loading the carriage's chunk.
        let signed_step = if route.backwards { -step } else { step };
        let moved = train.advance(world, false, graph, signed_step, 0.0, |edge, _| {
            route.next(graph, edge)
        });
        let changed = moved.is_some_and(|distance| distance != 0.0);
        if waypoint
            && available
            && step + EPSILON >= left
            && moved.is_some_and(|distance| (signed_step - distance).abs() <= EPSILON)
        {
            // A real buffer/closed signal/track end still owns a hard stop.
            if !scout_continuous
                || red <= left + EPSILON
                || buffer <= left + EPSILON
                || scout_left <= left + EPSILON
            {
                self.speed = 0.0;
            }
            self.finish_waypoint(train, destination, world, content);
            return (true, changed);
        }
        if moved.is_none_or(|moved| (signed_step - moved).abs() > EPSILON) || step >= stop {
            self.speed = 0.0;
        }
        (
            changed || released || fuel_changed || reserved || wait_changed,
            changed,
        )
    }
}
