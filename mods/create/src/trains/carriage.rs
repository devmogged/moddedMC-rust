//! Carriage capture, wheel geometry and disassembly at Train Stations.
use std::collections::{HashSet, VecDeque};

use moddedmc_api::{
    Pos,
    content::{BlockUpdate, Content, World},
};
use serde::{Deserialize, Serialize};

use super::{
    bogey::{AssemblyTrack, is_bogey},
    bogey_visuals::{self, BogeyDisplay},
    controls,
    graph::{TrackEdge, TrackGraph},
    math::Vec3,
    railway,
    save::RailwayData,
    schedule::Schedule,
    targeting::{Selection, coords, directed_edge, pos, state_at},
    travelling_point::{TravellingPoint, select_edge},
};
use crate::{
    DIRECTIONS, Kinetics,
    contraption::{
        BlockMovement, BlockMovementChecks, Blocks, ContraptionDisplays, StructureTransform,
    },
    kinetics::{FACES, face_axis},
    offset,
};

// The station state and every captured block must fit one block-world write.
const MAX_TRAIN_BLOCKS: usize = 4095;

#[derive(Deserialize, Serialize)]
pub(super) struct Train {
    pub(super) station: Selection,
    #[serde(default)]
    pub(super) id: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) owner: Option<[i8; 16]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) operator: Option<[i8; 16]>,
    #[serde(rename = "Name", default = "super::train_names::default_component")]
    pub(super) name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) stopped_at: Option<Selection>,
    #[serde(rename = "Derailed", default)]
    pub(super) derailed: bool,
    #[serde(rename = "Fuel", default, skip_serializing_if = "fuel_empty")]
    pub(super) fuel_ticks: u32,
    /// Signed velocity from manual controls, never an input lease or player ID.
    /// Automatic service owns its separately destination-bound speed.
    #[serde(rename = "ManualSpeed", default, skip_serializing_if = "stopped")]
    pub(super) manual_speed: f64,
    #[serde(rename = "Throttle", default = "full_throttle")]
    pub(super) throttle: f64,
    pub(super) carriages: Vec<Carriage>,
    /// Nominal wheel distances, ordered from the rearmost point forwards.
    /// They survive graph removal so a derailed train can be relocated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) wheel_gaps: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) schedule: Option<Schedule>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Carriage {
    anchor: [i32; 3],
    pub(super) blocks: Blocks,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    portable: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) wheels: Vec<[TravellingPoint; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frame: Option<CarriageFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assembly_direction: Option<u8>,
    #[serde(default)]
    flywheel_angle: f32,
    #[serde(skip)]
    running_angles: [f32; 2],
    #[serde(skip)]
    belt_motion: [f32; 2],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    seats: Vec<TrainSeat>,
    // Write the released directional flags, not an entity id or a lease.
    #[serde(rename = "FrontConductor", default)]
    front_conductor: bool,
    #[serde(rename = "BackConductor", default)]
    back_conductor: bool,
    #[serde(skip)]
    previous_dock_frame: Option<crate::collider::Frame>,
    #[serde(skip)]
    previous_actor_frame: Option<crate::collider::Frame>,
    #[serde(skip)]
    mounted_world_actors: Option<MountedWorldActors>,
    #[serde(skip)]
    conductor_sites: std::sync::OnceLock<ConductorSites>,
}

/// Static release control geometry is compiled once for a carriage (and
/// rebuilt on cold load). Only the actual passengers of eligible seats need
/// a live query; irrelevant carriage cargo is never rescanned per tick.
#[derive(Default)]
struct ConductorSites {
    burners: [bool; 2],
    // Every nonempty mounted Burner, even a non-controlling one, is a
    // released interaction target. Keep its exact directional geometry.
    burner_blocks: std::collections::HashMap<[i32; 3], [bool; 2]>,
    seats: std::collections::HashMap<[i32; 3], [bool; 2]>,
}

/// Actual release cab geometry is distinct from a bare controls-only extension
/// train, which still has its legacy forward service.
#[derive(Clone, Copy, Default)]
pub(super) struct CabCrew {
    pub(super) occupied: [bool; 2],
    pub(super) has_station: bool,
}

impl ConductorSites {
    fn collect(carriage: &Carriage) -> Self {
        let mut sites = Self::default();
        let Some(axis) = carriage.assembly_direction.filter(|d| (2..=5).contains(d)) else {
            return sites;
        };
        let blocks: std::collections::HashMap<_, _> = carriage
            .blocks
            .block_list
            .iter()
            .filter_map(|b| {
                Some((
                    b.local_pos(),
                    carriage.blocks.palette.get(b.palette_index())?,
                ))
            })
            .collect();
        for (&local, &entry) in &blocks {
            let is_seat = crate::seat::is_seat(&entry.name);
            let burner = entry.name == crate::blaze_burner::ID
                && entry.properties.get("blaze").is_some_and(|heat| {
                    matches!(
                        heat.as_str(),
                        "smouldering" | "fading" | "kindled" | "seething"
                    )
                });
            if !is_seat && !burner {
                continue;
            }
            let sides = cab_sides(local, axis, |at| blocks.get(&at).copied());
            if burner {
                sites.burner_blocks.insert(local, sides);
            }
            if sides == [false; 2] {
                continue;
            }
            if is_seat {
                sites.seats.insert(local, sides);
            } else {
                for (side, present) in sites.burners.iter_mut().zip(sides) {
                    *side |= present;
                }
            }
        }
        sites
    }
}

#[derive(Clone, Copy, Default)]
struct MountedWorldActors {
    contacts: bool,
    bells: bool,
    dispensing: bool,
}

#[derive(Default)]
pub(super) struct MountedWorldChanges {
    pub(super) owns_contact: bool,
    pub(super) actor_state: bool,
    pub(super) visits: Vec<crate::mounted_dispensing::Visit>,
}

/// The saved physical seat carrier follows its carriage through movement and coupling.
#[derive(Clone, Deserialize, Serialize)]
struct TrainSeat {
    local: [i32; 3],
    carrier: [i8; 16],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct MountedCab {
    local: [i32; 3],
    pub(super) reversed: bool,
}

impl TrainSeat {
    fn carrier_id(&self, world: World<'_>) -> Option<i32> {
        moddedmc_api::mobs::require()
            .ok()?
            .by_uuid(world, &self.carrier.map(i8::cast_unsigned))
    }

    fn mark(&self, world: World<'_>, active: bool) -> bool {
        let Some(id) = self.carrier_id(world) else {
            return !active;
        };
        crate::ENTITIES.get().is_some_and(|entities| {
            entities.with_entity(world, id, |entity| {
                crate::seat::mark_train_carrier(world, entity, active)
            }) == Some(true)
        })
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
struct CarriageFrame {
    center: [f64; 3],
    yaw: f32,
    #[serde(default, skip_serializing_if = "level_pitch")]
    pitch: f32,
}

fn level_pitch(pitch: &f32) -> bool {
    *pitch == 0.0
}

fn full_throttle() -> f64 {
    1.0
}

fn stopped(speed: &f64) -> bool {
    *speed == 0.0
}

fn fuel_empty(ticks: &u32) -> bool {
    *ticks == 0
}

fn block_pathfinding_gauges(blocks: &Blocks) -> Option<u8> {
    let mut common = None;
    for block in &blocks.block_list {
        let entry = blocks.palette.get(block.palette_index())?;
        if let Some(gauges) = super::bogey::pathfinding_gauges(&entry.name) {
            common = Some(common.map_or(gauges, |mask| mask & gauges));
        }
    }
    common
}

impl Train {
    /// Match the released horn's whistle size and semitone offset.
    pub(super) fn horn(&self) -> Option<(bool, i32)> {
        self.carriages.iter().find_map(|carriage| {
            carriage.blocks.block_list.iter().find_map(|block| {
                let entry = carriage.blocks.palette.get(block.palette_index())?;
                if entry.name != crate::steam_whistle::ID {
                    return None;
                }
                let size = entry.properties.get("size")?.as_str();
                let pitch = match block.nbt.as_ref().and_then(|data| data.get("Pitch")) {
                    Some(fastnbt::Value::Int(pitch)) => *pitch,
                    _ => 0,
                };
                Some((
                    size == "large",
                    if size == "small" { 12 - pitch } else { -pitch },
                ))
            })
        })
    }

    pub(super) fn pathfinding_gauges(&self) -> u8 {
        if self.carriages.is_empty() {
            return 0;
        }
        self.carriages
            .iter()
            .try_fold(super::bogey::ALL_GAUGES, |common, carriage| {
                let gauges = if let Some(id) = &carriage.portable {
                    super::portable::definition(id)?.pathfinding_gauges()
                } else {
                    block_pathfinding_gauges(&carriage.blocks)?
                };
                Some(common & gauges)
            })
            .unwrap_or(0)
    }

    pub(super) fn capture(
        world: World<'_>,
        content: Content,
        station: Selection,
        track: AssemblyTrack,
        checks: &BlockMovementChecks,
        kinetics: &Kinetics,
        trains: &[Self],
    ) -> Result<Self, &'static str> {
        let bogeys = track.bogeys(world, content);
        if bogeys.first().map(|&(i, _)| i) != Some(0) {
            return Err("Put the first bogey one rail past the station");
        }
        if bogeys.windows(2).any(|pair| pair[1].0 - pair[0].0 < 3) {
            return Err("Leave at least three blocks between bogeys");
        }
        let network = railway::read(&world).map_err(|_| "Could not read the rail network")?;
        let mut wheel_points = Vec::with_capacity(bogeys.len());
        for &(_, bogey) in &bogeys {
            wheel_points.push(
                wheel_pair(&network, world, content, &station, bogey, track.step)
                    .ok_or("Extend the straight track beyond the bogeys")?,
            );
        }
        let direction = FACES
            .iter()
            .position(|&face| face == track.step)
            .ok_or("The train needs straight, level track")? as u8;
        let mut occupied: HashSet<_> = trains
            .iter()
            .filter(|train| train.station.dimension == station.dimension)
            .flat_map(|train| train.carriages.iter())
            .flat_map(|carriage| {
                let (transform, _) = carriage.transform();
                carriage
                    .blocks
                    .block_list
                    .iter()
                    .map(move |block| transform.apply(block.local_pos()))
            })
            .collect();
        let mut carriages = Vec::new();
        let mut forward_controls = false;
        let mut block_count = 0;
        let mut index = 0;
        while index < bogeys.len() {
            let anchor = bogeys[index].1;
            let Some(BlockMovement::Movable(entry)) = checks.classify(world, anchor) else {
                return Err("The bogey must be loaded");
            };
            let (mut blocks, _) = checks
                .collect_attached(
                    world,
                    anchor,
                    VecDeque::from([(anchor, entry)]),
                    HashSet::new(),
                    None,
                )
                .ok_or("Could not move the blocks attached to the bogey")?;
            if blocks.block_list.len() <= 1 {
                return Err("Attach blocks to every bogey");
            }
            block_count += blocks.block_list.len();
            if block_count > MAX_TRAIN_BLOCKS {
                return Err("The train is too large");
            }
            if blocks
                .positions(anchor)
                .any(|position| !occupied.insert(position))
            {
                return Err("Carriages cannot overlap");
            }
            let mut second_bogey = false;
            for block in &blocks.block_list {
                let entry = &blocks.palette[block.palette_index()];
                let local = block.local_pos();
                if local != [0; 3] && is_bogey(&entry.name) {
                    if second_bogey {
                        return Err("A carriage can have at most two bogeys");
                    }
                    if bogeys.get(index + 1).map(|&(_, pos)| pos) != Some(offset(anchor, local)) {
                        return Err("Connect bogeys in order along the track");
                    }
                    second_bogey = true;
                }
                if entry.name == controls::ID {
                    let Some(facing) = DIRECTIONS.iter().position(|&facing| {
                        entry
                            .properties
                            .get("facing")
                            .is_some_and(|name| name == facing)
                    }) else {
                        return Err("The Train Controls have an invalid facing");
                    };
                    if face_axis(facing as u8) != face_axis(direction) {
                        return Err("Face Train Controls along the track");
                    }
                    forward_controls |= facing == usize::from(direction);
                }
            }
            blocks
                .capture_entities(world, anchor, kinetics)
                .ok_or("Could not capture the carriage's block data")?;
            for entry in &mut blocks.palette {
                if entry.name == controls::ID {
                    entry.properties.insert("open".into(), "true".into());
                }
            }
            blocks.invalidate_geometry();
            let next = index + 1 + usize::from(second_bogey);
            let seats = blocks
                .seats()
                .filter_map(|local| {
                    let local = coords(local);
                    let carrier = crate::seat::mounted_carrier(world, offset(anchor, local))?;
                    Some(TrainSeat {
                        local,
                        carrier: carrier.map(u8::cast_signed),
                    })
                })
                .collect();
            carriages.push(Carriage {
                anchor: coords(anchor),
                blocks,
                portable: None,
                wheels: wheel_points[index..next].to_vec(),
                frame: None,
                assembly_direction: Some(direction),
                flywheel_angle: 0.0,
                running_angles: [0.0; 2],
                belt_motion: [0.0; 2],
                seats,
                previous_dock_frame: None,
                previous_actor_frame: None,
                mounted_world_actors: None,
                front_conductor: false,
                back_conductor: false,
                conductor_sites: Default::default(),
            });
            index = next;
        }
        if !forward_controls {
            return Err("Add Train Controls facing the assembly direction");
        }
        let mut train = Self {
            station,
            id: 0,
            owner: None,
            operator: None,
            name: super::train_names::default_component(),
            stopped_at: None,
            derailed: false,
            fuel_ticks: 0,
            manual_speed: 0.0,
            throttle: full_throttle(),
            carriages,
            wheel_gaps: Vec::new(),
            schedule: None,
        };
        if !train.remember_wheel_gaps(&network) {
            return Err("Could not record train wheel spacing");
        }
        Ok(train)
    }

    pub(super) fn count(&self) -> usize {
        self.carriages.len()
    }

    pub(super) fn wheel_count(&self) -> usize {
        self.carriages
            .iter()
            .map(|carriage| carriage.wheels.len() * 2)
            .sum()
    }

    pub(super) fn removals(&self, checks: &BlockMovementChecks) -> Option<Vec<BlockUpdate>> {
        let mut removals = Vec::new();
        for carriage in &self.carriages {
            removals.extend(carriage.blocks.removals(pos(carriage.anchor), checks)?);
        }
        Some(removals)
    }

    pub(super) fn detach_glue(&mut self, world: World<'_>) {
        for carriage in &mut self.carriages {
            carriage.blocks.detach_glue(world);
        }
    }

    /// Original conductor seats are directional, as are nonempty Blaze
    /// Burners next to controls. A nearby mob or a bare second cab is not
    /// authority to drive an itinerary backwards.
    pub(super) fn staffed_cabs(&self) -> CabCrew {
        let mut crew = CabCrew::default();
        for carriage in &self.carriages {
            let sites = carriage
                .conductor_sites
                .get_or_init(|| ConductorSites::collect(carriage));
            crew.has_station |= sites.burners != [false; 2] || !sites.seats.is_empty();
            crew.occupied[0] |= sites.burners[0] || carriage.front_conductor;
            crew.occupied[1] |= sites.burners[1] || carriage.back_conductor;
            if crew.occupied == [true; 2] {
                break;
            }
        }
        crew
    }

    /// Train.doubleEnded is set by actual backward-facing controls in the assembled body.
    pub(super) fn rear_controls(&self) -> bool {
        self.carriages.iter().any(|carriage| {
            carriage.assembly_direction.is_some_and(|direction| {
                carriage.blocks.block_list.iter().any(|block| {
                    carriage
                        .blocks
                        .palette
                        .get(block.palette_index())
                        .is_some_and(|entry| {
                            entry.name == controls::ID && entry.facing() == Some(direction ^ 1)
                        })
                })
            })
        })
    }

    pub(super) fn cab(&self) -> Option<usize> {
        if self.portable_definition().is_some() {
            return Some(0);
        }
        self.carriages.iter().position(|carriage| {
            carriage
                .blocks
                .palette
                .iter()
                .any(|entry| entry.name == controls::ID)
        })
    }

    pub(super) fn portable(
        station: Selection,
        item: &str,
        owner: [i8; 16],
        graph: &TrackGraph,
        wheels: [TravellingPoint; 2],
    ) -> Option<Self> {
        let (front, rear) = (wheels[0].location(graph)?, wheels[1].location(graph)?);
        let spacing = super::relocation::gap(graph, &wheels[1], &wheels[0])?;
        let center = front.plus(rear).scale(0.5);
        let direction = front.minus(rear);
        let yaw = (-direction.z).atan2(direction.x).to_degrees() as f32;
        let center = [center.x, center.y + 1.5, center.z];
        let (namespace, path) = item.split_once(':')?;
        Some(Self {
            station,
            id: 0,
            owner: Some(owner),
            operator: None,
            name: serde_json::json!({"translate": format!("block.{namespace}.{path}")}).to_string(),
            stopped_at: None,
            derailed: false,
            fuel_ticks: 0,
            manual_speed: 0.0,
            throttle: full_throttle(),
            carriages: vec![Carriage {
                anchor: center.map(|coordinate| coordinate.floor() as i32),
                blocks: Blocks::default(),
                portable: Some(item.to_owned()),
                wheels: vec![wheels],
                frame: Some(CarriageFrame {
                    center,
                    yaw,
                    pitch: 0.0,
                }),
                assembly_direction: None,
                flywheel_angle: 0.0,
                running_angles: [0.0; 2],
                belt_motion: [0.0; 2],
                seats: Vec::new(),
                previous_dock_frame: None,
                previous_actor_frame: None,
                mounted_world_actors: None,
                front_conductor: false,
                back_conductor: false,
                conductor_sites: Default::default(),
            }],
            wheel_gaps: vec![spacing],
            schedule: None,
        })
    }

    pub(super) fn portable_definition(&self) -> Option<&'static super::portable::Definition> {
        self.carriages
            .first()?
            .portable
            .as_deref()
            .and_then(super::portable::definition)
    }

    pub(super) fn move_operator(&self, world: World<'_>) {
        let Some(operator) = self.operator else {
            return;
        };
        let Some(cab) = self.operator_cab() else {
            return;
        };
        let Ok(mobs) = moddedmc_api::mobs::require() else {
            return;
        };
        let Some(id) = mobs.by_uuid(world, &operator.map(i8::cast_unsigned)) else {
            return;
        };
        if let Some(entities) = crate::ENTITIES.get() {
            entities.with_entity(world, id, |entity| {
                // A real carriage seat is authoritative over the legacy whistle operator position.
                if entity.vehicle().is_some_and(|vehicle| {
                    entities.with_entity(world, vehicle, crate::seat::is_train_carrier)
                        == Some(true)
                }) {
                    return;
                }
                entity.set_position(self.carriages[cab].driver_position());
            });
        }
    }

    pub(super) fn player_passengers(&self, world: World<'_>) -> Option<usize> {
        self.player_passenger_ids(world).map(|aboard| aboard.len())
    }

    pub(super) fn player_passenger_ids(&self, world: World<'_>) -> Option<HashSet<i32>> {
        let entities = crate::ENTITIES.get()?;
        let players = entities.players(world);
        let mut aboard = HashSet::new();
        for seat in self.carriages.iter().flat_map(|carriage| &carriage.seats) {
            if let Some(id) = seat.carrier_id(world) {
                entities.with_entity(world, id, |carrier| {
                    if crate::seat::is_train_carrier(carrier) {
                        aboard.extend(
                            players
                                .iter()
                                .copied()
                                .filter(|&player| carrier.has_indirect_passenger(player)),
                        );
                    }
                });
            }
        }
        Some(aboard)
    }

    pub(super) fn mark_train_seats(&self, world: World<'_>, active: bool) -> bool {
        let mut ok = true;
        for seat in self.carriages.iter().flat_map(|carriage| &carriage.seats) {
            ok &= seat.mark(world, active);
        }
        ok
    }

    pub(super) fn restore_seat_positions(&self, world: World<'_>) {
        for carriage in &self.carriages {
            carriage.move_train_seats(world);
        }
    }

    /// The conductor stays with the carriage whose schedule was adopted.
    pub(super) fn operator_cab(&self) -> Option<usize> {
        self.schedule
            .as_ref()
            .map(|schedule| schedule.holder())
            .filter(|&index| index < self.carriages.len())
            .or_else(|| self.cab())
    }

    pub(super) fn copy_position(&mut self, source: &Self) {
        self.stopped_at.clone_from(&source.stopped_at);
        self.derailed = source.derailed;
        self.schedule.clone_from(&source.schedule);
        self.fuel_ticks = source.fuel_ticks;
        self.manual_speed = source.manual_speed;
        self.throttle = source.throttle;
        self.wheel_gaps.clone_from(&source.wheel_gaps);
        for (carriage, moved) in self.carriages.iter_mut().zip(&source.carriages) {
            carriage.seats.clone_from(&moved.seats);
            carriage.front_conductor = moved.front_conductor;
            carriage.back_conductor = moved.back_conductor;
            carriage.wheels.clone_from(&moved.wheels);
            carriage.frame = moved.frame;
            carriage.flywheel_angle = moved.flywheel_angle;
            carriage.running_angles = moved.running_angles;
            carriage
                .blocks
                .copy_mounted_world_actor_state(&moved.blocks);
        }
    }

    /// Leave the last physical frame and the paid schedule in the train.
    /// Relocation is the only recovery path for an explicit collision.
    pub(super) fn derail(&mut self) {
        self.derailed = true;
        self.manual_speed = 0.0;
        self.stopped_at = None;
        if let Some(schedule) = self.schedule.as_mut() {
            schedule.interrupt_navigation();
        }
    }

    pub(super) fn dock(&self) -> Option<&Selection> {
        if self.derailed {
            return None;
        }
        if self.carriages.first()?.frame.is_some() {
            self.stopped_at.as_ref()
        } else {
            Some(&self.station)
        }
    }

    pub(super) fn visit_track_spans<'a>(
        &self,
        graph: &'a TrackGraph,
        mut visit: impl FnMut(&'a TrackEdge, f64, f64),
    ) -> bool {
        let mut previous: Option<(&TrackEdge, f64)> = None;
        for point in self.carriages.iter().rev().flat_map(|carriage| {
            carriage
                .wheels
                .iter()
                .rev()
                .flat_map(|pair| pair.iter().rev())
        }) {
            let Some(edge) = point.edge(graph) else {
                return false;
            };
            let offset = point.offset();
            visit(edge, offset, offset);
            if let Some((mut prior, mut start)) = previous {
                let mut visited = HashSet::new();
                while (!std::ptr::eq(prior, edge) || offset < start)
                    && visited.insert((&prior.from, &prior.to))
                {
                    visit(prior, start, prior.length());
                    let Some(next) = select_edge(graph, prior, true, 0.0, Some(edge)) else {
                        break;
                    };
                    prior = next;
                    start = 0.0;
                }
                if std::ptr::eq(prior, edge) && offset >= start {
                    visit(edge, start, offset);
                }
            }
            previous = Some((edge, offset));
        }
        true
    }

    pub(super) fn graph<'a>(&self, network: &'a RailwayData) -> Option<&'a TrackGraph> {
        if self.derailed {
            return None;
        }
        let wheel = self.carriages.first()?.wheels.first()?.first()?;
        network
            .graphs
            .iter()
            .find_map(|entry| wheel.edge(&entry.graph).map(|_| &entry.graph))
    }

    pub(super) fn buffer_room(&self, forward: bool) -> f64 {
        let carriage = if forward {
            self.carriages.first()
        } else {
            self.carriages.last()
        };
        let Some(carriage) = carriage else { return 1.0 };
        let Some(direction) = carriage.assembly_direction else {
            return 1.0;
        };
        let axis = usize::from(face_axis(direction));
        let sign = if matches!(direction, 3 | 5) == forward {
            -1
        } else {
            1
        };
        let blocks = &carriage.blocks;
        let mut outer = i32::MIN;
        let mut bogey = i32::MIN;
        for block in &blocks.block_list {
            let along = sign * block.local_pos()[axis];
            outer = outer.max(along);
            if is_bogey(&blocks.palette[block.palette_index()].name) {
                bogey = bogey.max(along);
            }
        }
        if bogey == i32::MIN {
            1.0
        } else {
            f64::from(outer - bogey) + 1.0
        }
    }

    pub(super) fn end_wheel(&self, forward: bool) -> Option<&TravellingPoint> {
        if forward {
            self.carriages.first()?.wheels.first()?.first()
        } else {
            self.carriages.last()?.wheels.last()?.last()
        }
    }

    /// Upgrade trains assembled before wheel-spacing persistence was added.
    /// A missing or ambiguous original path fails closed.
    pub(super) fn remember_wheel_gaps(&mut self, network: &RailwayData) -> bool {
        if super::relocation::valid_gaps(&self.wheel_gaps, self.wheel_count()) {
            return false;
        }
        let Some(graph) = self.graph(network) else {
            return false;
        };
        let points: Vec<_> = self
            .carriages
            .iter()
            .rev()
            .flat_map(|c| c.wheels.iter().rev().flat_map(|p| p.iter().rev()))
            .collect();
        let Some(gaps) = points
            .windows(2)
            .map(|pair| super::relocation::gap(graph, pair[0], pair[1]))
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        if !super::relocation::valid_gaps(&gaps, self.wheel_count()) {
            return false;
        }
        self.wheel_gaps = gaps;
        true
    }

    /// Install an already validated rear-to-front wheel plan. No world
    /// entities are touched here: the caller must persist the train first.
    pub(super) fn install_relocation(
        &mut self,
        world: World<'_>,
        graph: &TrackGraph,
        mut points: Vec<TravellingPoint>,
    ) -> Option<()> {
        if points.len() != self.wheel_count() {
            return None;
        }
        let mut replacements = Vec::with_capacity(self.carriages.len());
        for carriage in &self.carriages {
            let mut wheels = Vec::with_capacity(carriage.wheels.len());
            for _ in &carriage.wheels {
                wheels.push([points.pop()?, points.pop()?]);
            }
            let frame = carriage.relocated_frame(graph, &wheels)?;
            let anchor = pos(frame.center.map(|coordinate| coordinate.floor() as i32));
            state_at(world, anchor)?;
            for wheel in wheels.iter().flatten() {
                let point = wheel.location(graph)?;
                state_at(
                    world,
                    pos([point.x, point.y, point.z].map(|v| v.floor() as i32)),
                )?;
            }
            replacements.push((wheels, frame));
        }
        for (carriage, (wheels, frame)) in self.carriages.iter_mut().zip(replacements) {
            carriage.wheels = wheels;
            carriage.frame = Some(frame);
        }
        self.stopped_at = None;
        Some(())
    }

    pub(super) fn recover_wheels(
        &mut self,
        network: &RailwayData,
        world: World<'_>,
        content: Content,
    ) -> Option<()> {
        if self.derailed {
            return None;
        }
        if self.wheel_count() != 0 {
            return Some(());
        }
        let (edge, _) = directed_edge(network, world, content, &self.station)?;
        let direction = edge.direction(true);
        let step = [-direction.x.round() as i32, 0, -direction.z.round() as i32];
        let wheels = self
            .carriages
            .iter()
            .map(|carriage| {
                let mut bogeys: Vec<_> = carriage
                    .blocks
                    .block_list
                    .iter()
                    .filter(|block| is_bogey(&carriage.blocks.palette[block.palette_index()].name))
                    .map(|block| block.local_pos())
                    .collect();
                bogeys.sort_by_key(|local| local[0] * step[0] + local[2] * step[2]);
                bogeys
                    .into_iter()
                    .map(|local| {
                        wheel_pair(
                            network,
                            world,
                            content,
                            &self.station,
                            offset(pos(carriage.anchor), local),
                            step,
                        )
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        for (carriage, points) in self.carriages.iter_mut().zip(wheels) {
            carriage.wheels = points;
        }
        Some(())
    }

    /// Remap every wheel onto the same replacement graph, or leave the train
    /// unchanged. Older, never-moved trains were assembled on straight track.
    pub(super) fn reattach_wheels(&mut self, network: &RailwayData) -> Option<bool> {
        if self.derailed || self.wheel_count() == 0 {
            return None;
        }
        if let Some(graph) = self.graph(network).filter(|graph| {
            self.carriages
                .iter()
                .flat_map(|carriage| carriage.wheels.iter().flatten())
                .all(|wheel| wheel.valid_on(graph))
        }) {
            let mut changed = false;
            for wheel in self
                .carriages
                .iter_mut()
                .flat_map(|carriage| carriage.wheels.iter_mut().flatten())
            {
                changed |= wheel.remember_geometry(graph);
            }
            return Some(changed);
        }
        let wheels = {
            let mut matches = network.graphs.iter().filter_map(|saved| {
                self.carriages
                    .iter()
                    .map(|carriage| {
                        carriage
                            .wheels
                            .iter()
                            .map(|pair| {
                                Some([
                                    pair[0].reattach(&saved.graph, carriage.frame.is_none())?,
                                    pair[1].reattach(&saved.graph, carriage.frame.is_none())?,
                                ])
                            })
                            .collect::<Option<Vec<_>>>()
                    })
                    .collect::<Option<Vec<_>>>()
            });
            let wheels = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            wheels
        };
        for (carriage, points) in self.carriages.iter_mut().zip(wheels) {
            carriage.wheels = points;
        }
        Some(true)
    }

    /// Move the leading wheel first, then follow its route with the rest of the train.
    pub(super) fn advance<'a>(
        &mut self,
        world: World<'_>,
        require_loaded: bool,
        graph: &'a TrackGraph,
        distance: f64,
        steer: f64,
        select: impl Fn(&'a super::graph::TrackEdge, bool) -> Option<&'a super::graph::TrackEdge>,
    ) -> Option<f64> {
        let mut wheels: Vec<_> = self
            .carriages
            .iter()
            .flat_map(|carriage| carriage.wheels.iter().flatten().cloned())
            .collect();
        let mut follow = None;
        let mut travelled = distance;
        let forward = distance >= 0.0;
        let portable = self.portable_definition();
        let content = *crate::CONTENT.get()?;
        if !forward {
            wheels.reverse();
        }
        for wheel in &mut wheels {
            let moved = wheel.travel_until(
                graph,
                travelled,
                |edge, forward| {
                    let next = if follow.is_some() {
                        select_edge(graph, edge, forward, steer, follow)
                    } else {
                        select(edge, forward)
                    }?;
                    portable
                        .is_none_or(|definition| definition.can_use(content, next))
                        .then_some(next)
                },
                |edge, from, to| {
                    if follow.is_some() {
                        return None;
                    }
                    let limit = super::buffer::limit(world, content, edge, from, to)?;
                    // Keep a small gap so another tick cannot continue through the stop.
                    Some(if from < to {
                        (limit - 1.0e-3).max(from)
                    } else {
                        (limit + 1.0e-3).min(from)
                    })
                },
            )?;
            if follow.is_some() && (moved - travelled).abs() > 1.0e-6 {
                return None;
            }
            travelled = moved;
            follow = wheel.edge(graph);
        }
        if travelled == 0.0 {
            return Some(0.0);
        }
        if !forward {
            wheels.reverse();
        }
        let mut points = wheels.as_chunks::<2>().0.iter();
        let frames = self
            .carriages
            .iter()
            .map(|carriage| {
                let wheels = points
                    .by_ref()
                    .take(carriage.wheels.len())
                    .cloned()
                    .collect::<Vec<_>>();
                let frame = carriage.wheel_frame(graph, &wheels)?;
                let [x, y, z] = frame.center.map(|v| v.floor() as i32);
                if require_loaded {
                    super::targeting::state_at(world, Pos { x, y, z })?;
                }
                Some((wheels, frame))
            })
            .collect::<Option<Vec<_>>>()?;
        for (carriage, (wheels, frame)) in self.carriages.iter_mut().zip(frames) {
            carriage.wheels = wheels;
            carriage.frame = Some(frame);
            carriage.move_train_seats(world);
            carriage.flywheel_angle = if let Some(definition) = portable {
                definition.wheel_angle(carriage.flywheel_angle, travelled)
            } else {
                bogey_visuals::advance_angles(&mut carriage.running_angles, travelled);
                carriage.belt_motion =
                    bogey_visuals::advance_belt(carriage.belt_motion[0], travelled);
                carriage.assembly_direction.map_or(0.0, |direction| {
                    flywheel_angle(carriage.flywheel_angle, direction, travelled)
                })
            };
        }
        self.stopped_at = None;
        Some(travelled)
    }

    pub(super) fn disassemble(
        &self,
        world: World<'_>,
        checks: &BlockMovementChecks,
        docked_flag: &[BlockUpdate],
    ) -> bool {
        let Some(first) = self.carriages.first() else {
            return false;
        };
        if first.portable.is_some() {
            return false;
        }
        let (transform, translation) = first.transform();
        let aligned = |angle: f32, shift: [f32; 3]| {
            (angle / 90.0 - (angle / 90.0).round()).abs() < 0.001
                && shift.into_iter().all(|v| v.abs() < 0.01)
        };
        if transform.incline.is_some() || !aligned(transform.angle, translation) {
            return false;
        }
        let inverse = StructureTransform {
            angle: -transform.angle,
            ..transform
        };
        let mut blocks = first.blocks.clone();
        let mut occupied: HashSet<_> = blocks.positions(transform.anchor).collect();
        for carriage in &self.carriages[1..] {
            let (frame, shift) = carriage.transform();
            if frame.incline.is_some()
                || !aligned(frame.angle, shift)
                || (frame.angle - transform.angle).abs() > 0.01
            {
                return false;
            }
            let anchor = inverse.apply([
                frame.anchor.x - transform.anchor.x,
                frame.anchor.y - transform.anchor.y,
                frame.anchor.z - transform.anchor.z,
            ]);
            if carriage
                .blocks
                .positions(anchor)
                .any(|pos| !occupied.insert(pos))
            {
                return false;
            }
            blocks.append_at(transform.anchor, anchor, &carriage.blocks);
        }
        // Place every carriage in one batch, so an obstruction leaves the whole train docked.
        blocks.place_structure_with_auxiliary(world, checks, transform, None, docked_flag)
    }
}

fn wheel_pair(
    network: &RailwayData,
    world: World<'_>,
    content: Content,
    station: &Selection,
    bogey: Pos,
    step: [i32; 3],
) -> Option<[TravellingPoint; 2]> {
    let state = state_at(world, bogey)?;
    let rail = super::bogey::rail_for(content, state, bogey)?;
    let selection = Selection {
        target: coords(rail),
        ..station.clone()
    };
    let (edge, distance) = directed_edge(network, world, content, &selection)?;
    let graph = &network
        .graphs
        .iter()
        .find(|saved| saved.graph.edge(&edge.from, &edge.to).is_some())?
        .graph;
    let mut points = [
        TravellingPoint::new(edge, distance),
        TravellingPoint::new(edge, distance),
    ];
    let half_spacing = super::bogey::wheel_spacing(content, state)? / 2.0;
    for (point, travel) in points.iter_mut().zip([half_spacing, -half_spacing]) {
        let location = Vec3 {
            x: f64::from(rail.x) + 0.5 - f64::from(step[0]) * travel,
            y: f64::from(rail.y),
            z: f64::from(rail.z) + 0.5 - f64::from(step[2]) * travel,
        };
        if point.travel_straight(graph, travel) != Some(travel)
            || point.location(graph)?.distance(location) > 1.0e-6
        {
            return None;
        }
    }
    Some(points)
}

impl Carriage {
    /// Recheck only when the carriage is present. As in the released
    /// `updateConductors`, a partially restored ride keeps the whole last
    /// observation; a fully published empty carrier clears that seat.
    pub(super) fn refresh_conductors(&mut self, world: World<'_>) -> bool {
        let sites = self
            .conductor_sites
            .get_or_init(|| ConductorSites::collect(self));
        let mut observed = sites.burners;
        for seat in &self.seats {
            let Some(sides) = sites.seats.get(&seat.local) else {
                continue;
            };
            let Some(staffed) = seat
                .carrier_id(world)
                .and_then(|carrier| crate::seat::observe_train_conductor(world, carrier))
            else {
                return false;
            };
            if staffed {
                for (has_crew, &sits_here) in observed.iter_mut().zip(sides) {
                    *has_crew |= sits_here;
                }
            }
        }
        let changed = [self.front_conductor, self.back_conductor] != observed;
        [self.front_conductor, self.back_conductor] = observed;
        changed
    }

    fn seat_position(&self, local: [i32; 3]) -> [f64; 3] {
        let (transform, translation) = self.transform();
        transform
            .physical_frame(translation)
            .to_world(crate::seat::position(pos(local)))
    }

    fn move_train_seats(&self, world: World<'_>) {
        let Some(entities) = crate::ENTITIES.get() else {
            return;
        };
        for seat in &self.seats {
            if let Some(carrier) = seat.carrier_id(world) {
                entities.with_entity(world, carrier, |entity| {
                    if crate::seat::is_train_carrier(entity) {
                        entity.set_position(self.seat_position(seat.local));
                    }
                });
            }
        }
    }

    /// The rider must actually be mounted on this carriage's saved carrier,
    /// whose transformed position must still coincide with a captured seat.
    pub(super) fn seated_cabs(&self, world: World<'_>, carrier: i32) -> Option<[bool; 2]> {
        let entities = crate::ENTITIES.get()?;
        let seat = self
            .seats
            .iter()
            .find(|seat| seat.carrier_id(world) == Some(carrier))?;
        let position = self.seat_position(seat.local);
        if entities.with_entity(world, carrier, |entity| {
            crate::seat::is_train_carrier(entity)
                && entity.view().is_some_and(|view| {
                    (0..3).all(|i| (view.position[i] - position[i]).abs() <= 0.25)
                })
        }) != Some(true)
        {
            return None;
        }
        control_cabs(&self.blocks, seat.local, self.assembly_direction?)
    }

    pub(super) fn center(&self) -> [f64; 3] {
        self.frame.map_or_else(
            || self.anchor.map(|i| f64::from(i) + 0.5),
            |frame| frame.center,
        )
    }

    fn mounted_world_actors(&mut self) -> MountedWorldActors {
        *self.mounted_world_actors.get_or_insert_with(|| {
            let mut actors = MountedWorldActors {
                dispensing: self.blocks.has_dispensing_actors(),
                ..MountedWorldActors::default()
            };
            for entry in &self.blocks.palette {
                actors.contacts |= entry.name == crate::elevator::CONTACT;
                actors.bells |= crate::mounted_bells::is_moving_bell(&entry.name);
            }
            actors
        })
    }

    pub(super) fn prepare_mounted_world_actors(&mut self) {
        let actors = self.mounted_world_actors();
        if actors.bells || actors.dispensing {
            self.previous_actor_frame = Some(self.collision_frame());
        }
    }

    /// The carriage's rail-derived transform supplies the same frame used
    /// for its blocks, passengers, and movement collision.
    pub(super) fn tick_mounted_world_actors(
        &mut self,
        world: World<'_>,
        owner: crate::mounted_contacts::Owner,
        cancelled: bool,
    ) -> MountedWorldChanges {
        let actors = self.mounted_world_actors();
        if !actors.contacts && !actors.bells && !actors.dispensing {
            return MountedWorldChanges::default();
        }
        let (transform, translation) = self.transform();
        if state_at(world, offset(transform.anchor, [0, -1, 0])).is_none() {
            self.previous_actor_frame = None;
            return MountedWorldChanges::default();
        }
        let frame = Self::collision_frame_for(transform, translation);
        let before = self.previous_actor_frame.take().unwrap_or(frame);
        let contact_changed = actors.contacts
            && self
                .blocks
                .tick_moving_contacts(world, owner, frame, cancelled);
        let bells_changed =
            actors.bells && !cancelled && self.blocks.tick_bells(world, before, frame, None);
        MountedWorldChanges {
            owns_contact: actors.contacts && !cancelled,
            actor_state: contact_changed || bells_changed,
            visits: if actors.dispensing && !cancelled {
                crate::mounted_dispensing::Visit::collect(&self.blocks, before, frame)
            } else {
                Vec::new()
            },
        }
    }

    pub(super) fn tick_docks(&mut self, world: World<'_>) -> bool {
        if self.blocks.dock_actors.as_ref().is_some_and(Vec::is_empty)
            && !crate::addon_contraption::has_movement(&mut self.blocks)
        {
            return false;
        }
        let (transform, translation) = self.transform();
        if state_at(world, offset(transform.anchor, [0, -1, 0])).is_none() {
            let had_dock = !self.blocks.docks.is_empty();
            self.blocks.docks.clear();
            self.previous_dock_frame = None;
            return had_dock;
        }
        let frame = transform.physical_frame(translation);
        let before = self.previous_dock_frame.replace(frame).unwrap_or(frame);
        crate::addon_mounted_energy::tick_carriage_docks(&mut self.blocks, world, before, frame)
    }

    fn wheel_frame(
        &self,
        graph: &TrackGraph,
        wheels: &[[TravellingPoint; 2]],
    ) -> Option<CarriageFrame> {
        let (_, previous_yaw, _) = Self::wheel_pose(graph, &self.wheels)?;
        let (center, next_yaw, pitch) = Self::wheel_pose(graph, wheels)?;
        let yaw = next_yaw - previous_yaw + self.frame.map_or(0.0, |frame| frame.yaw);
        Some(CarriageFrame {
            center: [center.x, center.y + 1.5, center.z],
            pitch: if self.portable.is_some() { 0.0 } else { pitch },
            yaw: (yaw + 180.0).rem_euclid(360.0) - 180.0,
        })
    }

    fn wheel_pose(graph: &TrackGraph, wheels: &[[TravellingPoint; 2]]) -> Option<(Vec3, f32, f32)> {
        let [front, rear] = wheels.first()?;
        let (front, rear) = (front.location(graph)?, rear.location(graph)?);
        let center = front.plus(rear).scale(0.5);
        let direction = if let Some([front, rear]) = wheels.get(1) {
            center.minus(
                front
                    .location(graph)?
                    .plus(rear.location(graph)?)
                    .scale(0.5),
            )
        } else {
            front.minus(rear)
        };
        Some((
            center,
            (-direction.z).atan2(direction.x).to_degrees() as f32,
            -direction
                .y
                .atan2(direction.x.hypot(direction.z))
                .to_degrees() as f32,
        ))
    }

    fn relocated_frame(
        &self,
        graph: &TrackGraph,
        wheels: &[[TravellingPoint; 2]],
    ) -> Option<CarriageFrame> {
        let (center, next_yaw, pitch) = Self::wheel_pose(graph, wheels)?;
        let base_yaw = if self.portable.is_some() {
            0.0
        } else {
            let [x, _, z] = *FACES.get(usize::from(self.assembly_direction?))?;
            f64::from(z).atan2(-f64::from(x)).to_degrees() as f32
        };
        let yaw = next_yaw - base_yaw;
        Some(CarriageFrame {
            center: [center.x, center.y + 1.5, center.z],
            pitch: if self.portable.is_some() { 0.0 } else { pitch },
            yaw: (yaw + 180.0).rem_euclid(360.0) - 180.0,
        })
    }

    /// Wheel heading is expressed in world space; pitch must first rotate around
    /// the transverse axis of the original structure, which can face either way.
    fn incline(&self) -> Option<(u8, f32)> {
        self.local_incline(self.frame?.pitch)
    }

    fn local_incline(&self, pitch: f32) -> Option<(u8, f32)> {
        if pitch == 0.0 {
            return None;
        }
        let [x, _, z] = *FACES.get(usize::from(self.assembly_direction?))?;
        if x != 0 {
            Some((2, pitch * x as f32))
        } else if z != 0 {
            Some((0, -pitch * z as f32))
        } else {
            None
        }
    }

    pub(super) fn transform(&self) -> (StructureTransform, [f32; 3]) {
        let (anchor, angle, translation) = if let Some(frame) = self.frame {
            let [x, y, z] = frame.center.map(|coord| coord.floor() as i32);
            let anchor = Pos { x, y, z };
            let translation = std::array::from_fn(|i| {
                (frame.center[i] - f64::from(coords(anchor)[i]) - 0.5) as f32
            });
            (anchor, frame.yaw, translation)
        } else {
            (pos(self.anchor), 0.0, [0.0; 3])
        };
        (
            StructureTransform {
                incline: self.incline(),
                anchor,
                axis: 1,
                angle,
            },
            translation,
        )
    }

    /// A two-bogey body follows the chord between its pivots. Each standard
    /// truck instead faces the line between its *own* wheel points. As in
    /// translateBogey, keep the pivot attached to the body, then undo the
    /// body's angles and apply that truck's local pitch and world yaw.
    fn bogey_transform(
        &self,
        graph: &TrackGraph,
        body: StructureTransform,
        translation: [f32; 3],
        local: [i32; 3],
    ) -> Option<(StructureTransform, [f32; 3])> {
        if self.wheels.len() != 2 || self.frame.is_none() {
            return None;
        }
        let wheels = self.wheels.get(usize::from(local != [0; 3]))?;
        let pose = self.relocated_frame(graph, std::slice::from_ref(wheels))?;
        let truck = StructureTransform {
            angle: pose.yaw,
            incline: self.local_incline(pose.pitch),
            ..body
        };
        let pivot = local.map(|c| f64::from(c) + 0.5);
        let fixed = body.physical_frame(translation).to_world(pivot);
        let projected = truck.physical_frame(translation).to_world(pivot);
        let shift = std::array::from_fn(|i| translation[i] + (fixed[i] - projected[i]) as f32);
        Some((truck, shift))
    }

    pub(super) fn mounted_cab(&self, local: [i32; 3]) -> Option<MountedCab> {
        let direction = self.assembly_direction?;
        let block = self
            .blocks
            .block_list
            .iter()
            .find(|block| block.local_pos() == local)?;
        let entry = self.blocks.palette.get(block.palette_index())?;
        let facing = entry.facing()?;
        (entry.name == controls::ID && (facing == direction || facing == direction ^ 1)).then_some(
            MountedCab {
                local,
                reversed: facing != direction,
            },
        )
    }

    pub(super) fn mounted_burner(&self, local: [i32; 3]) -> Option<bool> {
        self.conductor_sites
            .get_or_init(|| ConductorSites::collect(self))
            .burner_blocks
            .get(&local)
            .map(|sides| sides[0] || sides[1])
    }

    pub(super) fn mounted_seat(&self, local: [i32; 3]) -> bool {
        self.blocks.block_list.iter().any(|block| {
            block.local_pos() == local
                && self
                    .blocks
                    .palette
                    .get(block.palette_index())
                    .is_some_and(|entry| crate::seat::is_seat(&entry.name))
        })
    }

    pub(super) fn board_occupied_slot(
        &mut self,
        world: World<'_>,
        local: [i32; 3],
        player: i32,
        leashed_only: bool,
    ) -> bool {
        if !self.mounted_seat(local) {
            return false;
        }
        let index = self.seats.iter().position(|seat| seat.local == local);
        let carrier = index.and_then(|i| self.seats[i].carrier_id(world));
        let Some(uuid) = crate::seat::board_train(
            world,
            self.seat_position(local),
            player,
            carrier,
            leashed_only,
        ) else {
            return false;
        };
        let seat = TrainSeat {
            local,
            carrier: uuid.map(u8::cast_signed),
        };
        if let Some(i) = index {
            self.seats[i] = seat;
        } else {
            self.seats.push(seat);
        }
        true
    }

    pub(super) fn first_mounted_hit(
        &self,
        world: World<'_>,
        from: [f64; 3],
        to: [f64; 3],
    ) -> Option<(f64, [i32; 3])> {
        let (transform, translation) = self.transform();
        super::targeting::state_at(world, offset(transform.anchor, [0, -1, 0]))?;
        let frame = Self::collision_frame_for(transform, translation);
        let (index, distance) = self
            .blocks
            .first_hit_distance(frame.to_local(from), frame.to_local(to))?;
        Some((distance, self.blocks.block_list.get(index)?.local_pos()))
    }

    /// For a paid click, refuse another block at the same nearest hit.
    /// Keep the existing ordinary cab/seat picking behavior unchanged.
    pub(super) fn unique_mounted_hit(
        &self,
        world: World<'_>,
        from: [f64; 3],
        to: [f64; 3],
        fraction: f64,
        target: [i32; 3],
    ) -> bool {
        if self.first_mounted_hit(world, from, to) != Some((fraction, target)) {
            return false;
        }
        let (transform, translation) = self.transform();
        let frame = Self::collision_frame_for(transform, translation);
        let (from, to) = (frame.to_local(from), frame.to_local(to));
        let mut selected = 0;
        for block in &self.blocks.block_list {
            let local = block.local_pos();
            if local == target {
                selected += 1;
                continue;
            }
            if block
                .shapes
                .as_deref()
                .unwrap_or(&[crate::collider::Collider::BLOCK])
                .iter()
                .any(|shape| {
                    shape
                        .translate(local.map(f64::from))
                        .clip(from, to)
                        .is_some_and(|distance| distance <= fraction)
                })
            {
                return false;
            }
        }
        selected == 1
    }

    pub(super) fn collision_frame(&self) -> crate::collider::Frame {
        let (transform, translation) = self.transform();
        Self::collision_frame_for(transform, translation)
    }

    fn collision_frame_for(
        transform: StructureTransform,
        translation: [f32; 3],
    ) -> crate::collider::Frame {
        transform.physical_frame(translation)
    }

    /// Minecraft yaw for the control block's forward side, using its live carriage pose.
    pub(super) fn cab_heading(&self, cab: Option<MountedCab>) -> f32 {
        let direction = self.assembly_direction.unwrap_or(5);
        let face = direction ^ u8::from(cab.is_some_and(|cab| cab.reversed));
        let Some(&[x, _, z]) = FACES.get(usize::from(face)) else {
            return 0.0;
        };
        let (transform, shift) = self.transform();
        let frame = transform.physical_frame(shift);
        let start = frame.to_world([0.0; 3]);
        let end = frame.to_world([f64::from(x), 0.0, f64::from(z)]);
        (-(end[0] - start[0]).atan2(end[2] - start[2]).to_degrees()) as f32
    }

    pub(super) fn driver_position(&self) -> [f64; 3] {
        self.driver_position_for(None)
    }

    pub(super) fn driver_position_for(&self, cab: Option<MountedCab>) -> [f64; 3] {
        let (transform, shift) = self.transform();
        if self.portable.is_some() {
            let [x, y, z] = self.center();
            let (sin, cos) = f64::from(transform.angle).to_radians().sin_cos();
            let offset = self
                .portable
                .as_deref()
                .and_then(super::portable::definition)
                .map_or(-0.5, super::portable::Definition::rider_offset);
            return [x + offset * cos, y - 0.25, z - offset * sin];
        }
        let local = cab
            .map(|cab| cab.local)
            .or_else(|| {
                self.blocks.block_list.iter().find_map(|block| {
                    (self.blocks.palette[block.palette_index()].name == controls::ID)
                        .then(|| block.local_pos())
                })
            })
            .unwrap_or([0, 1, 0]);
        let [x, y, z] = local.map(f64::from);
        transform
            .physical_frame(shift)
            .to_world([x + 0.5, y + 0.5 - 7.0 / 16.0, z + 0.5])
    }
}

/// CarriageContraption.inControl: the controls must face the seat and lie on
/// the assembly axis. The first flag denotes the forward cab.
fn control_cabs(blocks: &Blocks, seat: [i32; 3], direction: u8) -> Option<[bool; 2]> {
    let block = blocks
        .block_list
        .iter()
        .find(|block| block.local_pos() == seat)?;
    if !crate::seat::is_seat(&blocks.palette.get(block.palette_index())?.name) {
        return None;
    }
    adjacent_controls(blocks, seat, direction)
}

fn adjacent_controls(blocks: &Blocks, seat: [i32; 3], direction: u8) -> Option<[bool; 2]> {
    if !(2..=5).contains(&direction) {
        return None;
    }
    let at = |local| {
        blocks.block_list.iter().find_map(|block| {
            (block.local_pos() == local)
                .then(|| blocks.palette.get(block.palette_index()))
                .flatten()
        })
    };
    let sides = cab_sides(seat, direction, at);
    (sides[0] || sides[1]).then_some(sides)
}

fn cab_sides<'a>(
    seat: [i32; 3],
    direction: u8,
    at: impl Fn([i32; 3]) -> Option<&'a crate::contraption::PaletteEntry>,
) -> [bool; 2] {
    [direction ^ 1, direction].map(|side| {
        let adjacent = std::array::from_fn(|i| seat[i] + FACES[usize::from(side)][i]);
        at(adjacent)
            .is_some_and(|entry| entry.name == controls::ID && entry.facing() == Some(side ^ 1))
    })
}

#[derive(Default)]
pub(super) struct CarriageDisplays {
    blocks: ContraptionDisplays,
    bogeys: Option<Vec<BogeyDisplay>>,
    portable: super::portable::Displays,
}

impl CarriageDisplays {
    pub(super) fn event_source(&self) -> Option<i32> {
        self.blocks
            .event_source()
            .or_else(|| self.portable.event_source())
            .or_else(|| {
                self.bogeys
                    .as_ref()?
                    .iter()
                    .find_map(BogeyDisplay::event_source)
            })
    }

    pub(super) fn apply_clicks(
        &mut self,
        world: World<'_>,
        carriage: &mut Carriage,
        door_toggles: &mut Vec<(fastnbt::Value, bool)>,
        train_cabs: &mut Vec<([i32; 3], i32)>,
    ) -> bool {
        let mut seats = Vec::new();
        let mut changed = self.blocks.apply_carriage_clicks(
            world,
            &mut carriage.blocks,
            door_toggles,
            &mut seats,
            train_cabs,
        );
        for (local, player) in seats {
            changed |= carriage.board_occupied_slot(world, local, player, false);
        }
        changed
    }

    pub(super) fn has_doors(&mut self, carriage: &Carriage) -> bool {
        self.blocks.has_doors(&carriage.blocks)
    }

    pub(super) fn control_doors(
        &mut self,
        world: World<'_>,
        carriage: &mut Carriage,
        mode: crate::door_control::DoorControl,
        first_movement: bool,
    ) -> bool {
        let (transform, translation) = carriage.transform();
        if super::targeting::state_at(world, offset(transform.anchor, [0, -1, 0])).is_none() {
            return false;
        }
        let frame = transform.physical_frame(translation);
        self.blocks
            .control_doors(world, &mut carriage.blocks, frame, mode, first_movement)
    }

    pub(super) fn set_carriage(&mut self, carriage: &Carriage, scheduled: bool) {
        if let Some(direction) = carriage.assembly_direction {
            self.blocks
                .set_carriage(face_axis(direction), carriage.flywheel_angle, scheduled);
        }
    }

    pub(super) fn animate_docked_doors(&mut self, world: World<'_>, carriage: &Carriage) {
        self.portable.stop_rumble(world);
        let (frame, translation) = carriage.transform();
        self.blocks
            .animate_docked_doors(world, &carriage.blocks, frame, translation);
    }

    pub(super) fn belt_moving(&self) -> bool {
        self.bogeys
            .as_ref()
            .is_some_and(|bogeys| bogeys.iter().any(BogeyDisplay::belt_moving))
    }

    pub(super) fn mount_changed(&self, mount: Option<i32>) -> bool {
        self.portable.mount_changed(mount)
    }

    pub(super) fn show(
        &mut self,
        world: World<'_>,
        carriage: &Carriage,
        moving: bool,
        mount: Option<i32>,
        graph: Option<&TrackGraph>,
    ) {
        let (frame, translation) = carriage.transform();
        if let Some(id) = &carriage.portable {
            if let Some(definition) = super::portable::definition(id) {
                self.portable.show(
                    world,
                    definition,
                    frame,
                    translation,
                    carriage.flywheel_angle,
                    mount,
                );
                if moving {
                    self.portable.play_rumble(world, definition);
                } else {
                    self.portable.stop_rumble(world);
                }
            }
            return;
        }
        self.blocks
            .show_moving(world, &carriage.blocks, frame, translation);
        let bogeys = self.bogeys.get_or_insert_with(|| {
            carriage
                .blocks
                .block_list
                .iter()
                .filter_map(|block| {
                    let entry = carriage.blocks.palette.get(block.palette_index())?;
                    BogeyDisplay::new(
                        block.local_pos(),
                        &entry.name,
                        entry.properties.get("axis").is_some_and(|axis| axis == "x"),
                    )
                })
                .collect()
        });
        for bogey in bogeys {
            let (truck, shift) = graph
                .and_then(|g| carriage.bogey_transform(g, frame, translation, bogey.local))
                .unwrap_or((frame, translation));
            bogey.show(
                world,
                truck,
                shift,
                carriage.running_angles,
                [
                    carriage.belt_motion[0],
                    if moving { carriage.belt_motion[1] } else { 0.0 },
                ],
            );
        }
    }

    pub(super) fn clear(&mut self, world: World<'_>) {
        self.blocks.clear(world);
        self.portable.clear(world);
        if let Some(bogeys) = &mut self.bogeys {
            for bogey in bogeys {
                bogey.clear(world);
            }
        }
    }
}

fn flywheel_angle(angle: f32, direction: u8, distance: f64) -> f32 {
    const WHEEL_RADIUS: f64 = 23.0 / 16.0;
    let sign = if matches!(direction, 3 | 4) {
        -1.0
    } else {
        1.0
    };
    (f64::from(angle) + sign * (distance / WHEEL_RADIUS).to_degrees()).rem_euclid(360.0) as f32
}
