//! Train Schedule items and the native station and mail paths through Create's ScheduleRuntime.
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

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
    schedule_instructions::Instruction,
    schedule_mail::{ItemData, Program, StopWait},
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
        if !self.active() || train.graph(network).is_none() {
            return Vec::new();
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
        // Future named stops do not have a physical identity until their leg begins.
        if self.named.is_some() {
            add(destination, ticks, &self.title);
            return result;
        }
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
            index = i;
            stop = &self.stops[index];
            let transit = self.transit_times.get(index).copied().unwrap_or(-1);
            arrival = if arrival < 0 || transit < 0 {
                -1
            } else {
                arrival
                    .saturating_add(i32::from(DEFAULT_WAIT))
                    .saturating_add(transit)
            };
        }
        result
    }

    fn waited_ticks(&self, now: Option<i64>) -> u16 {
        match (self.signal_wait_started_at, now) {
            (Some(start), Some(now)) => {
                u16::try_from(now.saturating_sub(start).saturating_add(1).clamp(0, 20_000))
                    .unwrap_or(0)
            }
            _ => self.signal_wait_seconds.saturating_mul(20),
        }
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

    pub(super) fn running(&self) -> bool {
        self.active() && !self.paused
    }

    /// Add the front train's carriage count when adopting a rear schedule.
    pub(super) fn prepend_carriages(&mut self, count: usize) -> Option<()> {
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

    fn has_wait_at(&self, stop: usize) -> bool {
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
        } else if let Some(condition) = &self.condition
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
        self.named.as_ref().is_none_or(|named| named.arrived)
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

    fn arrive(&mut self) {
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
type BorrowedKey<'a> = (&'a TrackNodeLocation, &'a TrackNodeLocation);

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

#[derive(Default)]
pub(super) struct RouteTrafficCosts {
    clock: Option<i64>,
    endpoints: EdgeIndex<(i32, u16)>,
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
}

#[cfg(test)]
mod traffic_tests {
    use super::*;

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

struct Route {
    path: Vec<EdgeKey>,
    index: usize,
    destination: f64,
    search_cost: f64,
}

impl Route {
    fn new<'a>(
        graph: &'a TrackGraph,
        start: &TravellingPoint,
        destination: &'a TrackEdge,
        distance: f64,
        content: Content,
        gauges: u8,
    ) -> Option<Self> {
        Self::with_cost(
            graph,
            start,
            destination,
            distance,
            content,
            gauges,
            |_, _, _| 0.0,
        )
    }

    fn with_cost<'a>(
        graph: &'a TrackGraph,
        start: &TravellingPoint,
        destination: &'a TrackEdge,
        distance: f64,
        content: Content,
        gauges: u8,
        cost_edge: impl FnMut(&TrackEdge, f64, f64) -> f64,
    ) -> Option<Self> {
        let permitted = |edge: &&TrackEdge| {
            super::runtime::permits_pathfinding(content, &edge.material, gauges)
        };
        Self::search(graph, start, destination, distance, permitted, cost_edge)
    }

    fn search<'a>(
        graph: &'a TrackGraph,
        start: &TravellingPoint,
        destination: &'a TrackEdge,
        distance: f64,
        permitted: impl Fn(&&TrackEdge) -> bool + Copy,
        mut cost_edge: impl FnMut(&TrackEdge, f64, f64) -> f64,
    ) -> Option<Self> {
        if !permitted(&destination) {
            return None;
        }
        let start_edge = start.edge(graph)?;
        let initial = (&start_edge.from, &start_edge.to);
        let target = (&destination.from, &destination.to);
        let start_end = if initial == target && start.offset() <= distance {
            distance
        } else {
            start_edge.length()
        };
        let first_cost = cost_edge(start_edge, start.offset(), start_end);
        if !first_cost.is_finite() {
            return None;
        }
        let mut price = |edge: &TrackEdge| {
            let end = if (&edge.from, &edge.to) == target {
                distance
            } else {
                edge.length()
            };
            cost_edge(edge, 0.0, end)
        };
        let mut path = vec![initial];
        let search_cost;
        if initial != target || start.offset() > distance {
            type Prior<'a> = (f64, Option<BorrowedKey<'a>>);
            let mut frontier = BinaryHeap::new();
            let mut costs: HashMap<BorrowedKey<'a>, Prior<'a>> = HashMap::new();
            let enqueue =
                |edge: BorrowedKey<'a>,
                 cost: f64,
                 prior: Option<BorrowedKey<'a>>,
                 frontier: &mut BinaryHeap<_>,
                 costs: &mut HashMap<BorrowedKey<'a>, Prior<'a>>| {
                    if cost.is_finite() && costs.get(&edge).is_none_or(|&(old, _)| cost < old) {
                        costs.insert(edge, (cost, prior));
                        // Nonnegative finite doubles have the same order as their bits.
                        frontier.push(Reverse((cost.to_bits(), edge)));
                    }
                };
            for edge in next_edges(graph, start_edge, true).filter(permitted) {
                enqueue(
                    (&edge.from, &edge.to),
                    start_edge.length() - start.offset() + first_cost + price(edge),
                    None,
                    &mut frontier,
                    &mut costs,
                );
            }
            while let Some(Reverse((cost, key))) = frontier.pop() {
                let cost = f64::from_bits(cost);
                if key == target {
                    break;
                }
                if cost > costs.get(&key)?.0 {
                    continue;
                }
                let edge = graph.edge(key.0, key.1)?;
                for next in next_edges(graph, edge, true).filter(permitted) {
                    enqueue(
                        (&next.from, &next.to),
                        cost + edge.length() + price(next),
                        Some(key),
                        &mut frontier,
                        &mut costs,
                    );
                }
            }
            let (travel_and_penalty, _) = costs.get(&target)?;
            search_cost = travel_and_penalty + distance;
            let mut prior = target;
            let mut tail = Vec::new();
            loop {
                tail.push(prior);
                let Some(key) = costs.get(&prior)?.1 else {
                    break;
                };
                prior = key;
            }
            path.extend(tail.into_iter().rev());
        } else {
            search_cost = distance - start.offset() + first_cost;
        }
        if !search_cost.is_finite() {
            return None;
        }
        Some(Self {
            search_cost,
            path: path
                .into_iter()
                .map(|(from, to)| (from.clone(), to.clone()))
                .collect(),
            index: 0,
            destination: distance,
        })
    }

    fn leading_edge<'a>(
        &mut self,
        graph: &'a TrackGraph,
        wheel: &TravellingPoint,
    ) -> Option<&'a TrackEdge> {
        let edge = wheel.edge(graph)?;
        self.index += self.path[self.index..]
            .iter()
            .position(|(from, to)| edge.from == *from && edge.to == *to)?;
        Some(edge)
    }

    fn next<'a>(&self, graph: &'a TrackGraph, current: &TrackEdge) -> Option<&'a TrackEdge> {
        let index = self.path[self.index..]
            .iter()
            .position(|(from, to)| current.from == *from && current.to == *to)?;
        let (from, to) = self.path.get(self.index + index + 1)?;
        graph.edge(from, to).filter(|edge| edge.train_can_enter())
    }

    fn remaining(&self, graph: &TrackGraph, wheel: &TravellingPoint) -> Option<f64> {
        let lead = wheel.edge(graph)?;
        let index = self.index
            + self.path[self.index..]
                .iter()
                .position(|(from, to)| *from == lead.from && *to == lead.to)?;
        let mut distance = -wheel.offset();
        for (i, (from, to)) in self.path[index..].iter().enumerate() {
            distance += if index + i + 1 == self.path.len() {
                self.destination
            } else {
                graph.edge(from, to)?.length()
            };
        }
        Some(distance.max(0.0))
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
            if edge.turn.is_some() {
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
    route: Option<Route>,
    revision: u64,
    retry_at: u64,
    mail_retry_at: u64,
    named_retry_at: u64,
    transit_ticks: i32,
    started_distance: f64,
    distance_to_signal: Option<f64>,
    distance_to_destination: Option<f64>,
    signal_wait_subticks: u8,
}

impl ScheduleRunner {
    fn estimated_ticks(&self, train: &Train, network: &RailwayData, learned: i32) -> Option<i32> {
        let distance = self
            .route
            .as_ref()?
            .remaining(train.graph(network)?, train.end_wheel(true)?)?;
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

    pub(super) fn speed(&self) -> f64 {
        self.speed
    }

    /// Resolve Catnip station-name filters only while entering the leg.
    /// The chosen station identity is saved with the train before continuing.
    pub(super) fn prepare_named(
        &mut self,
        world: World<'_>,
        content: Content,
        time: u64,
        network: &RailwayData,
        train: &mut Train,
        traffic: NamedRouteTraffic<'_, '_>,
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
        if named.arrived || named.destination.is_some() || time < self.named_retry_at {
            return false;
        }
        self.named_retry_at = time.saturating_add(RETRY_TICKS);
        let Some((graph, wheel)) = train.graph(network).zip(train.end_wheel(true)) else {
            return false;
        };
        let Some(filter) = (if schedule.next == 0 {
            Some(&named.filter)
        } else {
            named.following_filters.get(schedule.next - 1)
        }) else {
            return false;
        };
        let Some(candidates) = station::named_candidates(world, filter) else {
            return false;
        };
        let gauges = train.pathfinding_gauges();
        let target = candidates
            .into_iter()
            .filter(|station| traffic.docks.get(station).is_none_or(|id| *id == train.id))
            .filter(|station| station::can_schedule(world, content, station))
            .filter_map(|station| {
                if train.dock() == Some(&station) {
                    return Some((0.0, station));
                }
                let (edge, offset) = station_point(world, content, network, &station)?;
                let mut remaining = (schedule
                    .waited_ticks(traffic.endpoints.clock)
                    .saturating_mul(2))
                .clamp(25, 200);
                let route =
                    Route::with_cost(graph, wheel, edge, offset, content, gauges, |edge, a, b| {
                        traffic.endpoints.passage(
                            traffic.signals.navigation_boundaries(),
                            &mut remaining,
                            edge,
                            a,
                            b,
                            train.id,
                        )
                    })?;
                Some((route.search_cost, station))
            })
            .min_by(|(a, first), (b, second)| {
                a.total_cmp(b)
                    .then_with(|| first.target.cmp(&second.target))
                    .then_with(|| first.front.cmp(&second.front))
            })
            .map(|(_, station)| station);
        let Some(destination) = target else {
            return false;
        };
        let already_docked = train.dock() == Some(&destination);
        let schedule = train.schedule.as_mut().expect("active schedule");
        schedule.named.as_mut().expect("named leg").destination = Some(destination);
        if already_docked {
            schedule.arrive();
        }
        self.route = None;
        self.retry_at = 0;
        true
    }

    /// Resolve a package instruction only at the start of that instruction.
    /// Once selected, the destination remains persisted through the journey.
    pub(super) fn prepare_mail(
        &mut self,
        world: World<'_>,
        content: Content,
        time: u64,
        network: &RailwayData,
        train: &mut Train,
        traffic: NamedRouteTraffic<'_, '_>,
    ) -> bool {
        let Some(schedule) = train.schedule.as_ref().filter(|schedule| {
            !schedule.finished
                && schedule.waiting == 0
                && schedule.condition.as_ref().is_none_or(Waits::ready)
        }) else {
            return false;
        };
        let Some(mail) = schedule
            .mail
            .as_ref()
            .filter(|mail| mail.destination.is_none())
        else {
            return false;
        };
        if time < self.mail_retry_at {
            return false;
        }
        self.mail_retry_at = time.saturating_add(RETRY_TICKS);
        let retrieve = if mail.delivery {
            None
        } else {
            mail.program.retrieve.as_deref()
        };
        let Some(graph) = train.graph(network) else {
            return false;
        };
        let Some(wheel) = train.end_wheel(true) else {
            return false;
        };
        let Some(candidates) = station::mail_candidates(world, train, retrieve) else {
            return false;
        };
        let candidates: Vec<_> = candidates
            .into_iter()
            .filter(|candidate| {
                station_point(world, content, network, candidate)
                    .is_some_and(|(edge, _)| graph.edge(&edge.from, &edge.to).is_some())
            })
            .collect();
        if candidates.is_empty() {
            // The release skips retrieval with no matching mail, and delivery
            // with an empty train. Addressed cargo without a destination waits.
            if retrieve.is_some()
                || !train
                    .carriages
                    .iter()
                    .any(|carriage| carriage.blocks.any_mail(|_| true))
            {
                train.schedule.as_mut().expect("active schedule").arrive();
                return true;
            }
            return false;
        }
        let gauges = train.pathfinding_gauges();
        let target = candidates
            .into_iter()
            .filter(|candidate| station::can_schedule(world, content, candidate))
            .filter_map(|candidate| {
                if train.dock() == Some(&candidate) {
                    return Some((0.0, candidate));
                }
                let (edge, offset) = station_point(world, content, network, &candidate)?;
                let mut remaining = (schedule
                    .waited_ticks(traffic.endpoints.clock)
                    .saturating_mul(2))
                .clamp(25, 200);
                let route =
                    Route::with_cost(graph, wheel, edge, offset, content, gauges, |edge, a, b| {
                        traffic.endpoints.passage(
                            traffic.signals.navigation_boundaries(),
                            &mut remaining,
                            edge,
                            a,
                            b,
                            train.id,
                        )
                    })?;
                Some((route.search_cost, candidate))
            })
            .min_by(|(a, first), (b, second)| {
                a.total_cmp(b)
                    .then_with(|| first.target.cmp(&second.target))
            })
            .map(|(_, candidate)| candidate);
        let Some(destination) = target else {
            return false;
        };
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
        self.route = None;
        self.retry_at = 0;
        true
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
        available: bool,
        station: Option<Pos>,
        parked: &RouteTrafficCosts,
    ) -> (bool, bool) {
        self.distance_to_signal = None;
        self.distance_to_destination = None;
        // Take the wait state temporarily to lend the authoritative carriage
        // bodies immutably. Persist completion before attempting departure.
        if let Some(mut condition) = train.schedule.as_mut().and_then(|schedule| {
            (!schedule.finished
                && schedule.waiting == 0
                && schedule.should_wait_at_stop()
                && schedule.condition.as_ref().is_some_and(|c| !c.ready()))
            .then(|| schedule.condition.take())
            .flatten()
        }) {
            let changed = condition.tick(world, content, train, station);
            train.schedule.as_mut().expect("active schedule").condition = Some(condition);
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
        let Some(schedule) = train.schedule.as_mut() else {
            return (false, false);
        };
        if schedule.waiting > 0 {
            schedule.waiting -= 1;
            return (true, false);
        }
        if schedule.finish_if_ready() || schedule.advance_named() {
            return (true, false);
        }
        // ScheduleRuntime advances one immediate instruction per tick, even
        // when the following leg cannot begin yet.
        if !schedule.finished
            && Instruction::run(
                &schedule.instructions,
                schedule.next,
                &mut schedule.applied,
                &mut schedule.title,
                &mut train.throttle,
            )
        {
            return (true, false);
        }
        let Some(destination) = schedule.destination().cloned() else {
            let had_wait = schedule.clear_signal_wait();
            self.signal_wait_subticks = 0;
            self.distance_to_signal = None;
            return (schedule.clear_reservations() || had_wait, false);
        };
        if repeat_here {
            schedule.arrive();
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
            self.speed = 0.0;
            let released = train
                .schedule
                .as_mut()
                .is_some_and(Schedule::clear_reservations);
            return (released, false);
        };
        let Some(wheel) = train.end_wheel(true) else {
            let released = train
                .schedule
                .as_mut()
                .is_some_and(Schedule::clear_reservations);
            return (released, false);
        };
        if self.route.is_none() {
            if !available || time < self.retry_at {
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
            let gauges = train.pathfinding_gauges();
            self.route = station_point(world, content, network, &destination).and_then(
                |(edge, distance)| {
                    let mut remaining = train.schedule.as_ref().map_or(25, |s| {
                        (s.waited_ticks(parked.clock).saturating_mul(2)).clamp(25, 200)
                    });
                    Route::with_cost(
                        graph,
                        wheel,
                        edge,
                        distance,
                        content,
                        gauges,
                        |edge, a, b| {
                            parked.passage(
                                signals.navigation_boundaries(),
                                &mut remaining,
                                edge,
                                a,
                                b,
                                train.id,
                            )
                        },
                    )
                },
            );
            if self.route.is_none() {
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
        let Some(route) = self.route.as_mut() else {
            return (false, false);
        };
        if self.started_distance == 0.0 && train.dock().is_some() {
            self.started_distance = route.remaining(graph, wheel).unwrap_or(0.0);
        }
        self.transit_ticks = self.transit_ticks.saturating_add(1);
        let Some(edge) = route.leading_edge(graph, wheel) else {
            self.route = None;
            self.speed = 0.0;
            let released = train
                .schedule
                .as_mut()
                .is_some_and(Schedule::clear_reservations);
            return (released, false);
        };
        let spans =
            route.path[route.index..]
                .iter()
                .enumerate()
                .map_while(|(index, (from, to))| {
                    let edge = graph.edge(from, to)?;
                    let start = if index == 0 { wheel.offset() } else { 0.0 };
                    let end = if index + route.index + 1 == route.path.len() {
                        route.destination
                    } else {
                        edge.length()
                    };
                    Some((edge, start, end))
                });
        let braking = fuel::braking_distance(train, self.speed);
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
        let Some((left, buffer, turn)) = route.distances(
            graph,
            edge,
            wheel.offset(),
            &buffers,
            train.buffer_room(true),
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
        self.distance_to_destination = Some(left);
        if left <= EPSILON && available {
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
        let stop = if available {
            left
        } else {
            (left - SIGNAL_CLEARANCE).max(0.0)
        }
        .min(red)
        .min(buffer);
        let fuel_before = train.fuel_ticks;
        let target = if stop <= braking {
            0.0
        } else {
            fuel::burn(train, false);
            let top = fuel::speed_limit(train, false) * train.throttle;
            let turning = fuel::speed_limit(train, true).min(top);
            if turn
                <= fuel::braking_distance(
                    train,
                    (self.speed.powi(2) - turning.powi(2)).max(0.0).sqrt(),
                )
                || turn == 0.0
            {
                turning
            } else {
                top
            }
        };
        let acceleration = fuel::acceleration(train, target > self.speed);
        self.speed += (target - self.speed).clamp(-acceleration, acceleration);
        let fuel_changed = train.fuel_ticks != fuel_before;
        let step = self.speed.min(stop);
        let schedule = train.schedule.as_mut().expect("active schedule");
        let waiting_at_signal = red <= SIGNAL_STOP_EPSILON
            && red <= buffer
            && red
                <= if available {
                    left
                } else {
                    (left - SIGNAL_CLEARANCE).max(0.0)
                }
            && step == 0.0;
        let wait_changed = schedule.update_signal_wait(
            waiting_at_signal,
            parked.clock,
            &mut self.signal_wait_subticks,
        );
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
        let moved = train.advance(world, false, graph, step, 0.0, |edge, _| {
            route.next(graph, edge)
        });
        if moved.is_none_or(|moved| (step - moved).abs() > EPSILON) || step >= stop {
            self.speed = 0.0;
        }
        let changed = moved.is_some_and(|distance| distance > 0.0);
        (
            changed || released || fuel_changed || reserved || wait_changed,
            changed,
        )
    }
}
