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
    driving::{ACCELERATION, SIGNAL_CLEARANCE, TOP_SPEED, TURN_SPEED},
    fuel,
    graph::{TrackEdge, TrackGraph, TrackNodeLocation},
    math::Vec3,
    railway,
    save::RailwayData,
    schedule_conditions::{Progress, Settings},
    schedule_groups::Waits,
    schedule_instructions::Instruction,
    schedule_mail::{ItemData, Program},
    signal::SignalPlan,
    station,
    targeting::{Selection, directed_edge, locate, pos, state_at},
    travelling_point::{TravellingPoint, next_edges},
};

pub(crate) const ID: &str = "create:schedule";
const DEFAULT_WAIT: u16 = 5 * 20;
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
    waiting: u16,
    cyclic: bool,
    finished: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mail: Option<MailProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    condition: Option<Waits<Progress>>,
    #[serde(default = "unknown_transit_times")]
    transit_times: Vec<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flag: Option<WhistleFlag>,
    #[serde(default)]
    pub(super) automatic: bool,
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
            self.cyclic.then_some(0)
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
            let Some(i) = next.filter(|_| self.condition.is_none()) else {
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

    pub(super) fn new(
        world: World<'_>,
        content: Content,
        train: &mut Train,
        start: Selection,
        destinations: Vec<Selection>,
    ) -> Option<Self> {
        let network = railway::read(&world).ok()?;
        train.recover_wheels(&network, world, content)?;
        train.reattach_wheels(&network)?;
        let graph = train.graph(&network)?;
        let gauges = train.pathfinding_gauges();
        let mut wheel = train.end_wheel(true)?.clone();
        let mut stops = vec![start];
        // Validate every directed leg before consuming the player's schedule.
        for destination in destinations {
            if stops.last() == Some(&destination) {
                return None;
            }
            let (target, offset) = station_point(world, content, &network, &destination)?;
            Route::new(graph, &wheel, target, offset, content, gauges)?;
            wheel = TravellingPoint::new(target, offset);
            stops.push(destination);
        }
        if stops.len() < 2 {
            return None;
        }
        let cyclic =
            station_point(world, content, &network, &stops[0]).is_some_and(|(target, offset)| {
                Route::new(graph, &wheel, target, offset, content, gauges).is_some()
            });
        let transit_times = vec![-1; stops.len()];
        Some(Self {
            holder: train.cab().unwrap_or(0),
            stops,
            next: 1,
            waiting: DEFAULT_WAIT,
            instructions: Vec::new(),
            applied: 0,
            title: String::new(),
            cyclic,
            finished: false,
            mail: None,
            condition: None,
            transit_times,
            flag: None,
            automatic: false,
        })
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
            waiting: DEFAULT_WAIT,
            instructions: Vec::new(),
            applied: 0,
            title: String::new(),
            cyclic: false,
            finished: false,
            mail: Some(MailProgress {
                program,
                delivery,
                destination: None,
            }),
            condition: None,
            transit_times: unknown_transit_times(),
            flag: None,
            automatic: false,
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
        if let Some(mail) = &self.mail {
            return (!self.finished)
                .then_some(mail.destination.as_ref())
                .flatten();
        }
        (!self.finished)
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
            &self.instructions,
            self.condition.as_ref().map(Waits::settings),
        )
    }

    pub(super) fn set_condition(&mut self, settings: Waits<Settings>) {
        self.condition = Some(settings.start());
        self.waiting = 0;
    }

    pub(super) fn status(&self) -> &str {
        if self.finished {
            "Schedule complete"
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

    pub(super) fn waiting_for_condition(&self) -> bool {
        !self.finished
            && self
                .condition
                .as_ref()
                .is_some_and(|condition| !condition.ready())
    }

    fn arrive(&mut self) {
        self.applied = 0;
        if let Some(condition) = &mut self.condition {
            condition.reset();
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

struct Route {
    path: Vec<EdgeKey>,
    index: usize,
    destination: f64,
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
        let permitted = |edge: &&TrackEdge| {
            super::runtime::permits_pathfinding(content, &edge.material, gauges)
        };
        if !permitted(&destination) {
            return None;
        }
        let start_edge = start.edge(graph)?;
        let initial = (&start_edge.from, &start_edge.to);
        let target = (&destination.from, &destination.to);
        let mut path = vec![initial];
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
                    if costs.get(&edge).is_none_or(|&(old, _)| cost < old) {
                        costs.insert(edge, (cost, prior));
                        // Nonnegative finite doubles have the same order as their bits.
                        frontier.push(Reverse((cost.to_bits(), edge)));
                    }
                };
            for edge in next_edges(graph, start_edge, true).filter(permitted) {
                enqueue(
                    (&edge.from, &edge.to),
                    start_edge.length() - start.offset(),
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
                        cost + edge.length(),
                        Some(key),
                        &mut frontier,
                        &mut costs,
                    );
                }
            }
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
        }
        Some(Self {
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

    /// Remaining distance and distances to the first red boundary and curve.
    fn distances(
        &self,
        graph: &TrackGraph,
        lead: &TrackEdge,
        offset: f64,
        red: &[(&TrackEdge, f64)],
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
            for &(red_edge, red_offset) in red {
                if std::ptr::eq(edge, red_edge) && (start..=end).contains(&red_offset) {
                    limit = limit.min((travelled + red_offset - start - SIGNAL_CLEARANCE).max(0.0));
                }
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
    transit_ticks: i32,
    started_distance: f64,
}

impl ScheduleRunner {
    fn estimated_ticks(&self, train: &Train, network: &RailwayData, learned: i32) -> Option<i32> {
        let distance = self
            .route
            .as_ref()?
            .remaining(train.graph(network)?, train.end_wheel(true)?)?;
        let top = fuel::speed_limit(train, false, TOP_SPEED);
        let turn = fuel::speed_limit(train, true, TURN_SPEED);
        let speed = (top * train.throttle).min((top + turn) / 2.0);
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

    pub(super) fn moving(&self) -> bool {
        self.speed != 0.0
    }

    pub(super) fn speed(&self) -> f64 {
        self.speed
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
        let Some(leading) = wheel.edge(graph) else {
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
                let route = Route::new(graph, wheel, edge, offset, content, gauges)?;
                let (length, _, _) =
                    route.distances(graph, leading, wheel.offset(), &[], &[], 0.0)?;
                Some((length, candidate))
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
    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        content: Content,
        time: u64,
        network: &RailwayData,
        signals: &SignalPlan<'_>,
        train: &mut Train,
        available: bool,
        station: Option<Pos>,
    ) -> (bool, bool) {
        // Take the wait state temporarily to lend the authoritative carriage
        // bodies immutably. Persist completion before attempting departure.
        if let Some(mut condition) = train.schedule.as_mut().and_then(|schedule| {
            (!schedule.finished
                && schedule.waiting == 0
                && schedule.condition.as_ref().is_some_and(|c| !c.ready()))
            .then(|| schedule.condition.take())
            .flatten()
        }) {
            let changed = condition.tick(world, content, train, station);
            train.schedule.as_mut().expect("active schedule").condition = Some(condition);
            return (changed, false);
        }
        let Some(schedule) = train.schedule.as_mut() else {
            return (false, false);
        };
        if schedule.waiting > 0 {
            schedule.waiting -= 1;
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
            return (false, false);
        };
        if self.revision != railway::revision() {
            self.route = None;
            self.revision = railway::revision();
            self.retry_at = 0;
        }
        let Some(graph) = train.graph(network) else {
            self.speed = 0.0;
            return (false, false);
        };
        let Some(wheel) = train.end_wheel(true) else {
            return (false, false);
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
                if let Some(mail) = train
                    .schedule
                    .as_mut()
                    .and_then(|schedule| schedule.mail.as_mut())
                {
                    mail.destination = None;
                    return (true, false);
                }
                return (false, false);
            }
            let gauges = train.pathfinding_gauges();
            self.route = station_point(world, content, network, &destination).and_then(
                |(edge, distance)| Route::new(graph, wheel, edge, distance, content, gauges),
            );
            if self.route.is_none() {
                if let Some(mail) = &mut train.schedule.as_mut().expect("active schedule").mail {
                    mail.destination = None;
                    return (true, false);
                }
                return (false, false);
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
            return (false, false);
        };
        let red = signals.blocking(graph, train.id, true);
        let buffers = super::buffer::points(world, network, graph);
        let Some((left, red, turn)) = route.distances(
            graph,
            edge,
            wheel.offset(),
            &red,
            &buffers,
            train.buffer_room(true),
        ) else {
            self.route = None;
            self.speed = 0.0;
            return (false, false);
        };
        if left <= EPSILON && available {
            train.stopped_at = Some(destination);
            if let Some(schedule) = train.schedule.as_mut() {
                if self.started_distance > 0.0 {
                    schedule.record_transit(self.transit_ticks);
                }
                schedule.arrive();
                schedule.remove_flag(world, content);
            }
            *self = Self::default();
            return (true, false);
        }
        let braking = self.speed.powi(2) / (2.0 * ACCELERATION);
        let stop = if available {
            left
        } else {
            (left - SIGNAL_CLEARANCE).max(0.0)
        }
        .min(red);
        let fuel_before = train.fuel_ticks;
        let target = if stop <= braking {
            0.0
        } else {
            fuel::burn(train, false);
            let top = fuel::speed_limit(train, false, TOP_SPEED) * train.throttle;
            let turning = fuel::speed_limit(train, true, TURN_SPEED).min(top);
            if turn <= braking - turning.powi(2) / (2.0 * ACCELERATION) || turn == 0.0 {
                turning
            } else {
                top
            }
        };
        let acceleration = fuel::acceleration(train, target > self.speed, ACCELERATION);
        self.speed += (target - self.speed).clamp(-acceleration, acceleration);
        let fuel_changed = train.fuel_ticks != fuel_before;
        let step = self.speed.min(stop);
        if step == 0.0 {
            self.speed = 0.0;
            return (fuel_changed, false);
        }
        // Keep the timetable running even with no player loading the carriage's chunk.
        let moved = train.advance(world, false, graph, step, 0.0, |edge, _| {
            route.next(graph, edge)
        });
        if moved.is_none_or(|moved| (step - moved).abs() > EPSILON) || step >= stop {
            self.speed = 0.0;
        }
        let changed = moved.is_some_and(|distance| distance > 0.0);
        (changed || fuel_changed, changed)
    }
}
