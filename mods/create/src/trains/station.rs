//! Station placement follows TrackTargetingBlockItem and TrackTargetingBehaviour.
use super::{
    bogey::{AssemblyTrack, Placement as BogeyPlacement},
    carriage::Train,
    curve_target::CurvePoint,
    driving::TrainRuntime,
    railway, runtime, schedule, signal,
    targeting::{
        Selection, TargetUse, coords, directed_edge, front_from_yaw, place_block, placement, pos,
        sound, state_at, use_target,
    },
    track::TrackShape,
};
use moddedmc_api::entities::Entity;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, ShapeBox, State, World},
    interaction::{BlockUseResult, ItemUse, ItemUseResult, UseBlock, UseOnBlock, UseResult},
    player_transactions::{self, require_atomic_give},
    saved_data::{Key, SavedData},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::OnceLock};

pub(crate) const ID: &str = "create:track_station";
const SHAPE: &[ShapeBox] = &[
    ShapeBox {
        min: [0, 0, 0],
        max: [16, 2, 16],
    },
    ShapeBox {
        min: [1, 0, 1],
        max: [15, 13, 15],
    },
];
static SAVE: OnceLock<(SavedData, Key)> = OnceLock::new();
static STATE_IDS: OnceLock<[Option<u32>; 4]> = OnceLock::new();
const PROPERTIES: [&str; 4] = [
    "assembling=false,waterlogged=false",
    "assembling=false,waterlogged=true",
    "assembling=true,waterlogged=false",
    "assembling=true,waterlogged=true",
];

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Station {
    dimension: String,
    position: [i32; 3],
    target: [i32; 3],
    front: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    curve: Option<CurvePoint>,
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_disassembled_train_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    schedule_template: Option<fastnbt::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template_visit: Option<TemplateVisit>,
}

/// Only the last visit is recorded; the Depot still owns the sole item.
/// A missing record identifies a save made before arrival replacement existed.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct TemplateVisit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    train: Option<i32>,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Stations {
    #[serde(rename = "Stations")]
    stations: Vec<Station>,
    #[serde(rename = "Trains", default, skip_serializing_if = "Vec::is_empty")]
    pub(super) trains: Vec<Train>,
    #[serde(rename = "LastTrainId", default)]
    last_train_id: i32,
    #[serde(rename = "Mail", default, skip_serializing_if = "Vec::is_empty")]
    mail: Vec<crate::logistics_port::OfflineMail>,
    #[serde(
        rename = "OperatorSchedules",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub(super) operator_schedules: Vec<super::operator_schedules::HeldSchedule>,
}

impl Stations {
    pub(super) fn append_train(&mut self, mut train: Train) -> Option<()> {
        self.last_train_id = self.last_train_id.checked_add(1)?;
        train.id = self.last_train_id;
        self.trains.push(train);
        Some(())
    }

    pub(super) fn station_names(
        &self,
        dimension: &str,
    ) -> std::collections::HashMap<Selection, String> {
        self.stations
            .iter()
            .filter(|station| station.dimension == dimension)
            .map(|station| (station.selection(), station.name.clone()))
            .collect()
    }

    pub(super) fn controller_positions(
        &self,
        dimension: &str,
    ) -> std::collections::HashMap<Selection, Pos> {
        self.stations
            .iter()
            .filter(|station| station.dimension == dimension)
            .map(|station| (station.selection(), pos(station.position)))
            .collect()
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
    saved: SavedData,
) -> Result<(), RegistrationError> {
    moddedmc_api::interaction::register_map_waypoint_source::<StationMapSource>(
        registry, "station",
    )?;
    let key = saved.register(registry, "create_stations")?;
    SAVE.set((saved, key))
        .map_err(|_| RegistrationError::DuplicateId)?;
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Train Station",
            item_model: "create:block/track_station/item",
            entity: ID,
            states: &PROPERTIES.map(|properties| State {
                properties,
                physical: if properties.ends_with("true") {
                    "minecraft:stone_slab[type=bottom,waterlogged=true]"
                } else {
                    "minecraft:stone_slab[type=bottom,waterlogged=false]"
                },
                model: "create:block/track_station/block",
                rotating_model: if properties.starts_with("assembling=true") {
                    "create:block/track_station/flag_assemble"
                } else {
                    "create:block/track_station/flag_off"
                },
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: SHAPE,
            }),
        },
        None,
    )
}

pub(crate) fn has_saved_data(world: World<'_>) -> bool {
    SAVE.get()
        .is_some_and(|&(save, key)| save.read(&world, key).is_some())
}

pub(super) fn read(world: World<'_>) -> Option<Stations> {
    let &(save, key) = SAVE.get()?;
    match save.read(&world, key) {
        Some(bytes) => decode_stations(&bytes),
        None => Some(Stations::default()),
    }
}

fn decode_stations(bytes: &[u8]) -> Option<Stations> {
    let mut data: Stations = fastnbt::from_bytes(bytes).ok()?;
    let mut id = data
        .trains
        .iter()
        .map(|train| train.id)
        .max()
        .unwrap_or(0)
        .max(data.last_train_id);
    for train in data.trains.iter_mut().filter(|train| train.id == 0) {
        id = id.checked_add(1)?;
        train.id = id;
    }
    data.last_train_id = id;
    Some(data)
}

pub(crate) fn name_at(world: World<'_>, position: Pos) -> Option<String> {
    Some(
        read(world)?
            .at(world.dimension_id()?, position)?
            .name
            .clone(),
    )
}

pub(super) fn rename_station(world: World<'_>, position: Pos, expected: &str, name: &str) -> bool {
    crate::with_world(world, |kinetics| {
        let Some(mut data) = read(world) else {
            return false;
        };
        let Some(dimension) = world.dimension_id() else {
            return false;
        };
        let Some(entry) = data
            .stations
            .iter_mut()
            .find(|entry| entry.dimension == dimension && entry.position == coords(position))
        else {
            return false;
        };
        if entry.name != expected {
            return false;
        }
        entry.name = name.to_owned();
        if !write(world, &data) {
            return false;
        }
        kinetics.train_runtime.refresh(world);
        true
    })
}

/// The current docked train's stable ID and persisted name component.
pub(super) fn train_name_at(world: World<'_>, position: Pos) -> Option<(i32, String)> {
    let data = read(world)?;
    let selection = data.at(world.dimension_id()?, position)?.selection();
    let train = data
        .trains
        .iter()
        .find(|train| train.dock() == Some(&selection))?;
    Some((train.id, train.name.clone()))
}

/// Update only the named, still-docked train. Position snapshots never overwrite its name.
pub(super) fn rename_train(
    world: World<'_>,
    position: Pos,
    id: i32,
    expected: &str,
    name: &str,
) -> bool {
    crate::with_world(world, |kinetics| {
        let Some(mut data) = read(world) else {
            return false;
        };
        let Some(selection) = world
            .dimension_id()
            .and_then(|dimension| data.at(dimension, position))
            .map(Station::selection)
        else {
            return false;
        };
        let Some(train) = data
            .trains
            .iter_mut()
            .find(|train| train.id == id && train.dock() == Some(&selection))
        else {
            return false;
        };
        if train.name != expected {
            return false;
        }
        train.name = super::train_names::literal_component(name);
        if !write(world, &data) {
            return false;
        }
        kinetics.train_runtime.refresh(world);
        true
    })
}

pub(super) fn stops(world: World<'_>, dimension: &str) -> Vec<Selection> {
    let Some(data) = read(world) else {
        return Vec::new();
    };
    data.stations
        .iter()
        .filter(|station| station.dimension == dimension)
        .filter_map(|station| {
            let selection = station.selection();
            (!data
                .trains
                .iter()
                .any(|train| train.dock() == Some(&selection)))
            .then_some(selection)
        })
        .collect()
}

/// The selected title can change before a new instruction, but the resolved
/// depot ID stays stable while a train is already en route.
pub(super) fn named_candidates(world: World<'_>, filter: &str) -> Option<Vec<Selection>> {
    let dimension = world.dimension_id()?;
    Some(
        read(world)?
            .stations
            .iter()
            .filter(|entry| {
                entry.dimension == dimension
                    && crate::logistics_address::wildcard(filter, &entry.name)
            })
            .map(Station::selection)
            .collect(),
    )
}

pub(super) fn mail_candidates(
    world: World<'_>,
    train: &Train,
    retrieve: Option<&str>,
) -> Option<Vec<Selection>> {
    let dimension = world.dimension_id()?;
    let data = read(world)?;
    let cargo: Vec<_> = train
        .carriages
        .iter()
        .map(|carriage| &carriage.blocks)
        .collect();
    Some(
        data.stations
            .iter()
            .filter(|station| station.dimension == dimension)
            .filter(|station| {
                crate::logistics_port::station_matches_mail(
                    world,
                    pos(station.position),
                    &data.mail,
                    retrieve,
                    &cargo,
                )
            })
            .map(Station::selection)
            .collect(),
    )
}

pub(super) fn save_running_trains<'a>(
    world: World<'_>,
    trains: impl Iterator<Item = &'a Train>,
    changed_blocks: &[i32],
) -> bool {
    let Some(mut data) = read(world) else {
        return false;
    };
    for train in trains {
        let Some(saved) = data.trains.iter_mut().find(|saved| saved.id == train.id) else {
            return false;
        };
        saved.copy_position(train);
        if changed_blocks.contains(&train.id) {
            for (destination, source) in saved.carriages.iter_mut().zip(&train.carriages) {
                destination.blocks.clone_from(&source.blocks);
            }
        }
    }
    write(world, &data)
}

pub(super) fn settle_parcel(
    world: World<'_>,
    id: i32,
    index: usize,
    live: &mut crate::contraption::Blocks,
    visit: crate::mounted_dispensing::Visit,
) -> Option<()> {
    let (save, key) = schedule_save()?;
    let before = save.read(&world, key)?;
    let mut record: Stations = fastnbt::from_bytes(&before).ok()?;
    let train = record
        .trains
        .iter()
        .position(|train| train.id == id && !train.derailed)?;
    let body = &mut record.trains[train].carriages.get_mut(index)?.blocks;
    let (effect, cue) = visit.prepare(world, body)?;
    let after = fastnbt::to_bytes(&record).ok()?;
    if !effect.commit(
        world,
        moddedmc_api::block_output::ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &after,
        },
    ) {
        return None;
    }
    let body = &mut record.trains[train].carriages[index].blocks;
    std::mem::swap(&mut live.dispensing_actors, &mut body.dispensing_actors);
    // Only the private/carried block inventories and first movement flags were
    // changed. Keep other in-flight actor state and collision caches on the train.
    std::mem::swap(&mut live.block_list, &mut body.block_list);
    if cue {
        visit.cue(world);
    }
    Some(())
}

/// Exchange mail while a train is actually docked, not merely on a nearby
/// track. Save the revised mounted inventories before moving on to another port.
pub(super) fn transfer_mail(world: World<'_>, train: &mut Train, position: Pos) {
    if train.dock().is_none() {
        return;
    }
    for port in crate::logistics_port::station_ports(world, position) {
        for index in 0..train.carriages.len() {
            let mut cargo = train.carriages[index].blocks.clone();
            let Some(exchange) =
                crate::logistics_port::plan_mail(world, position, port, &mut cargo)
            else {
                continue;
            };
            if !exchange.commit(world) {
                continue;
            }
            let original = std::mem::replace(&mut train.carriages[index].blocks, cargo);
            let prior_wait = train.cargo_exchanged();
            if !save_running_trains(world, std::iter::once(&*train), &[train.id]) {
                if exchange.rollback(world) {
                    train.carriages[index].blocks = original;
                    train.undo_exchange(prior_wait);
                } else {
                    // A rejected compensation must not silently discard the
                    // already transferred cargo. Retain it and try saving again.
                    moddedmc_api::warn("Postbox mail compensation rejected; retrying train save");
                    if !save_running_trains(world, std::iter::once(&*train), &[train.id]) {
                        moddedmc_api::warn("Could not persist the Postbox mail transfer");
                    }
                }
                return;
            }
            exchange.particles(world);
        }
    }
    transfer_offline_mail(world, train, position);
}

pub(crate) fn pending_mail_at(
    world: World<'_>,
    position: Pos,
) -> Option<crate::logistics_port::OfflineMail> {
    let dimension = world.dimension_id()?;
    read(world)?.mail.into_iter().find(|record| {
        record.dimension == dimension && record.position() == position && record.pending()
    })
}

fn sync_mail(world: World<'_>, events: &[ContentEvent], time: u64) {
    use crate::logistics_port as mail;
    if !mail::mail_needs_sync(world, time, events) {
        return;
    }
    let (Some(dimension), Some(mut data)) = (world.dimension_id(), read(world)) else {
        return;
    };
    let stations: std::collections::HashSet<_> = data
        .stations
        .iter()
        .filter(|station| station.dimension == dimension)
        .map(|station| pos(station.position))
        .collect();
    let sync = mail::reconcile_mail(world, dimension, &mut data.mail, |position| {
        stations.contains(&position)
    });
    if !sync.changed || write(world, &data) {
        mail::acknowledge_mail(world, dimension, &data.mail, sync);
    }
}

fn transfer_offline_mail(world: World<'_>, train: &mut Train, station: Pos) {
    use crate::logistics_port as mail;
    let (Some(dimension), Some(mut data)) = (world.dimension_id(), read(world)) else {
        return;
    };
    if data
        .at(dimension, station)
        .is_none_or(|station| train.dock() != Some(&station.selection()))
    {
        return;
    }
    let Some(train_index) = data.trains.iter().position(|saved| saved.id == train.id) else {
        return;
    };
    for port_index in 0..data.mail.len() {
        let record = &data.mail[port_index];
        if record.dimension != dimension
            || record.station != coords(station)
            || state_at(world, record.position()).is_some()
        {
            continue;
        }
        for index in 0..train.carriages.len() {
            let mut cargo = train.carriages[index].blocks.clone();
            let mut updated = data.mail[port_index].clone();
            if !updated.exchange(&mut cargo) {
                continue;
            }
            let original = std::mem::replace(&mut data.mail[port_index], updated.clone());
            let Some(saved) = data.trains[train_index].carriages.get_mut(index) else {
                data.mail[port_index] = original;
                return;
            };
            let original_cargo = std::mem::replace(&mut saved.blocks, cargo.clone());
            let prior_wait = data.trains[train_index].cargo_exchanged();
            if mail::commit_offline_mail(world, &updated, || write(world, &data)) {
                train.carriages[index].blocks = cargo;
                train.cargo_exchanged();
            } else {
                data.mail[port_index] = original;
                data.trains[train_index].carriages[index].blocks = original_cargo;
                data.trains[train_index].undo_exchange(prior_wait);
            }
        }
    }
}

pub(super) fn schedule_save() -> Option<(SavedData, Key)> {
    SAVE.get().copied()
}

pub(super) fn write(world: World<'_>, stations: &Stations) -> bool {
    let (Some(&(save, key)), Ok(bytes)) = (SAVE.get(), fastnbt::to_bytes(stations)) else {
        return false;
    };
    save.write(&world, key, &bytes)
}

fn station_states(content: Content) -> &'static [Option<u32>; 4] {
    STATE_IDS
        .get_or_init(|| PROPERTIES.map(|properties| content.state(&format!("{ID}[{properties}]"))))
}

pub(crate) fn is_station(content: Content, state: u32) -> bool {
    station_states(content).contains(&Some(state))
}

pub(crate) fn is_station_state(content: Content, state: u32) -> bool {
    is_station(content, state)
}

pub(crate) fn registered(world: World<'_>, position: Pos) -> bool {
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    read(world).is_some_and(|data| data.at(dimension, position).is_some())
}

fn occupied(stations: &Stations, selection: &Selection) -> bool {
    stations
        .stations
        .iter()
        .any(|station| super::targeting::same_track_window(&station.selection(), selection))
}

fn available(world: World<'_>, content: Content, selection: &Selection) -> bool {
    !claimed(world, selection)
        && !signal::claimed(world, selection)
        && !super::observer::claimed(world, content, selection)
        && !super::switches::claimed(world, selection)
        && !super::couplers::claimed(world, selection)
}

pub(crate) fn use_item(context: &mut ItemUse<'_>, content: Content) -> ItemUseResult {
    super::targeting::use_curve_item(context, |world, target| available(world, content, target))
}

pub(crate) fn use_on_block(context: &mut UseOnBlock<'_>, content: Content) -> UseResult {
    if let Some(result) = super::targeting::use_curve_on_block(context, |world, target| {
        available(world, content, target)
    }) {
        return result;
    }
    match use_target(context, content, |world, selection| {
        available(world, content, selection)
    }) {
        TargetUse::Handled(result) => result,
        TargetUse::Place(selection, clicked) => {
            let world = context.world;
            crate::with_world(world, |kinetics| {
                let result = place(context, content, selection, clicked);
                if matches!(result, UseResult::Success) {
                    kinetics.train_runtime.refresh(world);
                }
                result
            })
        }
    }
}

fn place(
    context: &mut UseOnBlock<'_>,
    content: Content,
    selection: Selection,
    clicked: u32,
) -> UseResult {
    let world = context.world;
    let Some(mut stations) = read(world) else {
        return UseResult::Fail;
    };
    let Some(placed) = placement(context, content, &selection, clicked) else {
        return UseResult::Fail;
    };
    if occupied(&stations, &selection)
        || signal::claimed(world, &selection)
        || super::observer::claimed(world, content, &selection)
        || super::switches::claimed(world, &selection)
        || super::couplers::claimed(world, &selection)
    {
        return UseResult::Fail;
    }
    let position = placed.0;
    let target = coords(position);
    let wet = world.fluid_id(position).as_deref() == Some("minecraft:water");
    let Some(state) = station_states(content)[usize::from(wet)] else {
        return UseResult::Fail;
    };

    let station = Station {
        dimension: selection.dimension.clone(),
        position: target,
        target: selection.target,
        front: selection.front,
        curve: selection.curve,
        name: "Track Station".to_owned(),
        last_disassembled_train_name: None,
        schedule_template: None,
        template_visit: None,
    };
    stations.stations.push(station);
    let result = place_block(context, &selection, placed, state, || {
        write(world, &stations)
    });
    if matches!(result, UseResult::Success)
        && let Some(player) = context.player
    {
        crate::advancements::record_placer(world, position, player);
    }
    result
}

pub(super) fn claimed(world: World<'_>, selection: &Selection) -> bool {
    read(world).is_none_or(|stations| occupied(&stations, selection))
}

fn is_schedule_template(item: &fastnbt::Value) -> bool {
    crate::processing_recipes::item_id(item) == Some(schedule::ID)
        && crate::belt_inventory::count(item) == 1
}

fn schedule_item(item: &fastnbt::Value) -> Option<super::schedule_mail::ItemData> {
    use fastnbt::Value::{ByteArray, Compound};
    if !is_schedule_template(item) {
        return None;
    }
    let Compound(item) = item else { return None };
    let Compound(components) = item.get("components")? else {
        return None;
    };
    let Compound(data) = components.get("minecraft:custom_data")? else {
        return None;
    };
    let ByteArray(data) = data.get("moddedmc:data")? else {
        return None;
    };
    let bytes: Vec<_> = data.iter().copied().map(i8::cast_unsigned).collect();
    let settings = super::schedule_mail::ItemData::decode(&bytes)?;
    if settings.append
        || (settings.station.is_none()
            && settings.station_filter.is_none()
            && settings.program.is_none())
    {
        return None;
    }
    // Compile a copy at the carried cursor without editing the Depot item.
    Some(settings)
}

/// Observe settled items from the normal world tick, outside their physics callback.
/// Check only actual registered station positions, staggered across ten ticks.
pub(super) fn collect_landed_templates(
    world: World<'_>,
    position: Pos,
    content: Content,
    time: u64,
    last_flush: &mut Option<u64>,
) -> bool {
    let phase = (i64::from(position.x) + i64::from(position.z)).rem_euclid(10) as u64;
    if time % 10 != phase {
        return false;
    }
    let Some(state) = state_at(world, position).filter(|&state| is_station(content, state)) else {
        return false;
    };
    let Some(&entities) = crate::ENTITIES.get() else {
        return false;
    };
    let (x, y, z) = (
        f64::from(position.x),
        f64::from(position.y) + 13.0 / 16.0,
        f64::from(position.z),
    );
    entities
        .entities_in(world, [x, y - 0.05, z], [x + 1.0, y + 0.05, z + 1.0], 0)
        .into_iter()
        .any(|id| {
            entities.with_entity(world, id, |item| {
                receive_landed_template(world, position, state, item, time, last_flush)
            }) == Some(true)
        })
}

/// The Station's internal Depot accepts a real schedule resting on its top.
/// Guard the loaded Station block entity as well as the internal archive,
/// so a simultaneous hopper or block replacement cannot also claim the item.
fn receive_landed_template(
    world: World<'_>,
    position: Pos,
    state: u32,
    item: moddedmc_api::entities::Entity<'_>,
    time: u64,
    last_flush: &mut Option<u64>,
) -> bool {
    use moddedmc_api::entities::{ENTITY_ALIVE, ENTITY_ITEM};
    let Some(view) = item.view() else {
        return false;
    };
    if view.kind & ENTITY_ITEM == 0
        || item.flags() & ENTITY_ALIVE == 0
        || !view.on_ground
        || view.motion[1] > 0.0
        || (view.position[1] - f64::from(position.y) - 13.0 / 16.0).abs() > 1e-5
        || view.position[0].floor() != f64::from(position.x)
        || view.position[2].floor() != f64::from(position.z)
    {
        return false;
    }
    let (Some(stacks), Ok(contact)) = (
        crate::STACKS.get(),
        moddedmc_api::stacks::require_ground_item_contact(),
    ) else {
        return false;
    };
    let Some(stack) = stacks.entity_stack(item) else {
        return false;
    };
    let Ok(template) = fastnbt::from_bytes(&stack) else {
        return false;
    };
    if !is_schedule_template(&template) {
        return false;
    }
    let Some(cell) = world
        .entity_snapshot(position)
        .filter(|cell| cell.state == state)
    else {
        return false;
    };
    let (Some(dimension), Some((saved, key))) = (world.dimension_id(), schedule_save()) else {
        return false;
    };
    let Some(before) = saved.read(&world, key) else {
        return false;
    };
    let Ok(mut stations) = fastnbt::from_bytes::<Stations>(&before) else {
        return false;
    };
    let Some(station) = stations
        .stations
        .iter_mut()
        .find(|station| station.dimension == dimension && station.position == coords(position))
    else {
        return false;
    };
    if station.schedule_template.is_some() {
        return false;
    }
    station.schedule_template = Some(template);
    station.template_visit = Some(TemplateVisit::default());
    let Ok(after) = fastnbt::to_bytes(&stations) else {
        return false;
    };
    // Train movement and placement write this archive in memory. The
    // ground-item transaction needs its original image durable before it
    // can move the only physical schedule. Never flush for empty sweeps
    // or repeatedly if an item cannot settle.
    if last_flush.is_none_or(|last| time.saturating_sub(last) >= 20) {
        *last_flush = Some(time);
        if saved.commit(&world, key, &before) != Some(true) {
            return false;
        }
    }
    contact.compare(
        world,
        item,
        &[moddedmc_api::multi_entity_cas::Participant {
            position,
            expected: &cell,
            replacement: &cell.nbt,
        }],
        key,
        &stack,
        1,
        &before,
        &after,
    )
}

pub(crate) fn comparator_output(world: World<'_>, position: Pos) -> u8 {
    let present = || {
        let data = read(world)?;
        let station = data.at(world.dimension_id()?, position)?.selection();
        Some(
            data.trains
                .iter()
                .any(|train| train.dock() == Some(&station)),
        )
    };
    if present() == Some(true) { 15 } else { 0 }
}

pub(crate) fn receive_template(offer: moddedmc_api::item_input::Offer<'_>) -> u32 {
    let Ok(item) = fastnbt::from_bytes(offer.stack) else {
        return 0;
    };
    if !is_schedule_template(&item) {
        return 0;
    }
    crate::with_world(offer.world, |kinetics| {
        if state_at(offer.world, offer.position) != Some(offer.state) {
            return 0;
        }
        let Some(dimension) = offer.world.dimension_id() else {
            return 0;
        };
        let Some(mut data) = read(offer.world) else {
            return 0;
        };
        let Some(station) = data.stations.iter_mut().find(|station| {
            station.dimension == dimension && station.position == coords(offer.position)
        }) else {
            return 0;
        };
        if station.schedule_template.is_some() {
            return 0;
        }
        if offer.simulate {
            return 1;
        }
        station.schedule_template = Some(item);
        station.template_visit = Some(TemplateVisit::default());
        let persisted = write(offer.world, &data);
        kinetics.train_runtime.station_template_changed |= persisted;
        u32::from(persisted)
    })
}

pub(crate) fn extract_template(take: moddedmc_api::item_input::Take<'_>) -> Option<Vec<u8>> {
    if take.slot != 0 {
        return None;
    }
    crate::with_world(take.world, |_| {
        (state_at(take.world, take.position) == Some(take.state)).then_some(())?;
        let dimension = take.world.dimension_id()?;
        let mut data = read(take.world)?;
        let station = data.stations.iter_mut().find(|station| {
            station.dimension == dimension && station.position == coords(take.position)
        })?;
        let item = station.schedule_template.as_ref()?;
        let bytes = fastnbt::to_bytes(item).ok()?;
        if let Some(expected) = take.expected {
            if fastnbt::from_bytes::<fastnbt::Value>(expected)
                .ok()
                .as_ref()
                != Some(item)
            {
                return None;
            }
            station.schedule_template = None;
            station.template_visit = None;
            write(take.world, &data).then_some(bytes)
        } else {
            Some(bytes)
        }
    })
}

fn compile_template(
    world: World<'_>,
    content: Content,
    train: &mut Train,
    selection: Selection,
    settings: super::schedule_mail::ItemData,
) -> Result<schedule::Schedule, &'static str> {
    let resume = settings.saved_progress.or_else(|| {
        (settings.cycle_choice == Some(true)
            && settings.following.is_empty()
            && settings.station.as_ref() == Some(&selection))
        .then_some(0)
    });
    let next = if let Some(program) = settings.program {
        schedule::Schedule::new_mail(world, content, train, selection, program)
    } else if let Some(filter) = settings.station_filter {
        schedule::Schedule::new_named(
            world,
            content,
            train,
            selection,
            filter,
            settings.following_filters,
            resume,
        )
    } else if let Some(destination) = settings.station {
        let destinations: Vec<_> = std::iter::once(destination)
            .chain(settings.following)
            .collect();
        if destinations.iter().any(|stop| {
            stop.dimension != selection.dimension || !can_schedule(world, content, stop)
        }) {
            return Err("The destination station is unavailable");
        }
        schedule::Schedule::new(world, content, train, selection, destinations, resume)
    } else {
        return Err("Select a destination or edit a mail schedule in the air");
    };
    let mut next = next.ok_or("The train has no route to that station")?;
    next.set_cycle_choice(world, content, train, settings.cycle_choice)
        .ok_or("There is no route from the last destination back to the first")?;
    if !super::schedule_instructions::Instruction::available(&settings.instructions) {
        return Err("Invalid or unavailable schedule instruction");
    }
    next.instructions = settings.instructions;
    if let Some(condition) = settings.condition {
        if !condition.valid() {
            return Err("Invalid or unavailable schedule condition");
        }
        next.set_condition(condition);
    }
    if !next.set_stop_waits(settings.stop_waits) {
        return Err("Invalid or unavailable destination wait");
    }
    next.arrive_if_resuming_here(train.dock(), resume);
    Ok(next)
}

pub(crate) fn use_schedule(context: &mut UseOnBlock<'_>, content: Content) -> UseResult {
    let world = context.world;
    let (Some(player), Some(dimension)) = (context.player, world.dimension_id()) else {
        return UseResult::Pass;
    };
    if !state_at(world, context.position).is_some_and(|state| is_station(content, state)) {
        return UseResult::Pass;
    }
    if !player.may_build() {
        return UseResult::Fail;
    }
    crate::with_world(world, |kinetics| {
        let Some(mut data) = read(world) else {
            return UseResult::Fail;
        };
        let Some(station) = data.at(dimension, context.position) else {
            return UseResult::Fail;
        };
        let selection = station.selection();
        let mut settings = context
            .stack
            .data()
            .as_deref()
            .and_then(super::schedule_mail::ItemData::decode);
        if !settings.as_ref().is_some_and(|data| data.append)
            && let Some(train) = data
                .trains
                .iter_mut()
                .find(|train| train.dock() == Some(&selection))
        {
            if train.schedule.is_some() {
                super::driving::message(
                    player,
                    "Sneak-use with an empty hand to reclaim the installed schedule",
                );
                return UseResult::Fail;
            }
            let Some(settings) = settings else {
                super::driving::message(
                    player,
                    "Use the schedule on the destination station first",
                );
                return UseResult::Fail;
            };
            let schedule = match compile_template(world, content, train, selection, settings) {
                Ok(schedule) => schedule,
                Err(reason) => {
                    super::driving::message(player, reason);
                    return UseResult::Fail;
                }
            };
            let status = schedule.status().to_owned();
            let id = train.id;
            train.schedule = Some(schedule);
            if !write(world, &data) {
                return UseResult::Fail;
            }
            kinetics.train_runtime.installed_schedule(id);
            kinetics.train_runtime.refresh(world);
            if !context.creative {
                context.stack.shrink(1);
            }
            super::driving::message(player, &status);
            UseResult::Success
        } else {
            let settings = settings.get_or_insert_default();
            if !settings.select(selection) {
                super::driving::message(player, "Choose a different station on this route");
                return UseResult::Fail;
            }
            let Ok(bytes) = fastnbt::to_bytes(&settings) else {
                return UseResult::Fail;
            };
            if !context.stack.set_data(&bytes) {
                return UseResult::Fail;
            }
            super::driving::message(
                player,
                "Destination selected. Use the schedule on a docked train's station",
            );
            UseResult::Success
        }
    })
}

pub(super) fn bind_operator(world: World<'_>, owner: [u8; 16], operator: [u8; 16]) -> Option<i32> {
    crate::with_world(world, |kinetics| {
        let mobs = moddedmc_api::mobs::require().ok()?;
        let dimension = world.dimension_id()?;
        let id = mobs.by_uuid(world, &operator)?;
        let location = crate::ENTITIES.get()?.with_entity(world, id, |entity| {
            mobs.kind(entity)?;
            Some(entity.view()?.position)
        })??;
        let mut data = read(world)?;
        let train = data.trains.iter_mut().find(|train| {
            train.owner == Some(owner.map(u8::cast_signed))
                && train.station.dimension == dimension
                && train.dock().is_some()
                && train
                    .operator
                    .is_none_or(|bound| bound == operator.map(u8::cast_signed))
                && !kinetics.train_runtime.has_driver(world, train.id)
                && train.operator_cab().is_some_and(|cab| {
                    let delta = train.carriages[cab].driver_position();
                    location
                        .into_iter()
                        .zip(delta)
                        .map(|(a, b)| (a - b).powi(2))
                        .sum::<f64>()
                        <= 2.25
                })
        })?;
        let train_id = train.id;
        train.operator = Some(operator.map(u8::cast_signed));
        train.move_operator(world);
        write(world, &data).then_some(())?;
        kinetics.train_runtime.refresh(world);
        Some(train_id)
    })
}

pub(super) fn dispatch_train(
    world: World<'_>,
    request: &moddedmc_api::services::create_tracks::TrainDispatch,
) -> Option<()> {
    crate::with_world(world, |kinetics| {
        if kinetics.train_runtime.has_driver(world, request.train) || !request.yaw.is_finite() {
            return None;
        }
        let content = *crate::CONTENT.get()?;
        let dimension = world.dimension_id()?;
        let mobs = moddedmc_api::mobs::require().ok()?;
        mobs.by_uuid(world, &request.operator)?;
        let mut data = read(world)?;
        let mut flag_site = None;
        let destination = if let Some(station) = data.at(dimension, request.destination) {
            station.selection()
        } else {
            let (shape, _) = runtime::track_state(content, state_at(world, request.destination)?)?;
            let [axis] = shape.axes() else { return None };
            let air = content.state("minecraft:air")?;
            flag_site = [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0], [0, 1, 0]]
                .into_iter()
                .map(|offset| crate::offset(request.destination, offset))
                .find(|&position| state_at(world, position) == Some(air))
                .map(|position| (position, air));
            flag_site?;
            Selection {
                dimension: dimension.into(),
                target: coords(request.destination),
                front: front_from_yaw(*axis, request.yaw),
                curve: None,
            }
        };
        let train = data.trains.iter_mut().find(|train| {
            train.id == request.train
                && train.owner == Some(request.owner.map(u8::cast_signed))
                && train.operator == Some(request.operator.map(u8::cast_signed))
                && train.station.dimension == dimension
        })?;
        let held = match train
            .schedule
            .as_ref()
            .filter(|schedule| !schedule.automatic)
        {
            Some(schedule) => Some(super::operator_schedules::HeldSchedule::new(
                request.operator,
                schedule.item_stack()?,
            )),
            None => None,
        };
        let origin = train.dock().unwrap_or(&train.station).clone();
        let flag = flag_site.map(|(position, _)| schedule::WhistleFlag {
            position: coords(position),
            state: request.flag_state,
            selector: content.describe_state(request.flag_state),
        });
        let next = schedule::Schedule::new(world, content, train, origin, vec![destination], None)?
            .one_shot(flag);
        if let Some((position, air)) = flag_site {
            schedule::replace_flag(world, position, air, request.flag_state).then_some(())?;
        }
        let mut previous = train.schedule.replace(next);
        let saved = if let Some(held) = held {
            data.operator_schedules.push(held);
            super::operator_schedules::save_dispatch(world, &data)
        } else {
            write(world, &data)
        };
        if !saved {
            if let Some((position, air)) = flag_site {
                schedule::replace_flag(world, position, request.flag_state, air);
            }
            return None;
        }
        if let Some(previous) = &mut previous {
            previous.remove_flag(world, content);
        }
        kinetics.train_runtime.installed_schedule(request.train);
        kinetics.train_runtime.refresh(world);
        Some(())
    })
}

pub(super) fn return_operator_schedules(
    world: World<'_>,
    operator: moddedmc_api::entities::Entity<'_>,
    recipient: Option<[u8; 16]>,
) -> bool {
    crate::with_world(world, |kinetics| {
        super::operator_schedules::return_held(
            world,
            operator,
            recipient,
            &mut kinetics.train_runtime.schedule_claims,
        )
    })
}

pub(super) fn can_schedule(world: World<'_>, content: Content, destination: &Selection) -> bool {
    let Some(data) = read(world) else {
        return false;
    };
    data.stations
        .iter()
        .find(|station| station.selection() == *destination)
        .is_some_and(|station| {
            state_at(world, pos(station.position))
                .is_none_or(|state| station_states(content)[..2].contains(&Some(state)))
        })
}

pub(crate) fn use_station(context: &UseBlock<'_>, content: Content) -> Option<BlockUseResult> {
    let row = station_states(content)
        .iter()
        .position(|&state| state == Some(context.state))?;
    if let Some(result) = crate::door_control::use_block(context) {
        return Some(result);
    }
    if context.with_item {
        return Some(use_held_at_station(context, content));
    }
    let world = context.world;
    let position = context.position;
    let can_edit = context.creative || context.player.is_some_and(|player| player.may_build());
    if !can_edit {
        return Some(BlockUseResult::Fail);
    }
    Some(crate::with_world(world, |kinetics| {
        if context.sneaking {
            return match use_assembly(
                context.world,
                context.position,
                context.player,
                content,
                row,
                None,
                kinetics,
            ) {
                Ok(result) => result,
                Err(message) => {
                    context.action_bar(message);
                    sound(world, position, "minecraft:block.lever.click", 0.5);
                    BlockUseResult::Fail
                }
            };
        }
        if context.main_hand
            && let Some(result) = reclaim_template(context)
        {
            return result;
        }
        if row < 2 {
            let Some(dimension) = world.dimension_id() else {
                return BlockUseResult::Fail;
            };
            let Some(stations) = read(world) else {
                return BlockUseResult::Fail;
            };
            let Some(station) = stations.at(dimension, position) else {
                return BlockUseResult::Fail;
            };
            let selection = station.selection();
            if let Some(train) = stations
                .trains
                .iter()
                .find(|train| train.dock() == Some(&selection))
            {
                if let Some(schedule) = &train.schedule
                    && schedule.waiting_for_condition()
                {
                    context.action_bar(schedule.status());
                    return BlockUseResult::Success;
                }
                return if context
                    .player
                    .is_some_and(|player| kinetics.train_runtime.board(world, train, player))
                {
                    context.action_bar(
                        "Drive with W/S, steer with A/D, hold Space to stop at a station",
                    );
                    BlockUseResult::Success
                } else {
                    context.action_bar("The train controls are occupied or unavailable");
                    BlockUseResult::Fail
                };
            }
            if !can_enter_assembly(world, content, station) {
                return BlockUseResult::Fail;
            }
        }
        let Some(state) = station_states(content)[row ^ 2] else {
            return BlockUseResult::Fail;
        };
        if world.write(&[BlockUpdate {
            position,
            state,
            flags: content::UPDATE_ALL,
        }]) != 1
        {
            return BlockUseResult::Fail;
        }
        sound(world, position, "minecraft:block.lever.click", 1.0);
        BlockUseResult::Success
    }))
}

fn use_held_at_station(context: &UseBlock<'_>, content: Content) -> BlockUseResult {
    let Some(bytes) = context.stack.read() else {
        return BlockUseResult::TryEmptyHand;
    };
    if context.sneaking {
        return BlockUseResult::Pass;
    }
    let Ok(stack) = fastnbt::from_bytes::<fastnbt::Value>(&bytes) else {
        return BlockUseResult::Pass;
    };
    let Some(item) = crate::processing_recipes::item_id(&stack) else {
        return BlockUseResult::Pass;
    };
    // The map acts on its shared saved data, not on the Station's Depot.
    if item == "minecraft:filled_map" {
        return toggle_station_marker(context, content);
    }
    // The wrench uses the controls above; a schedule selects or pays the train.
    if matches!(item, "create:wrench" | schedule::ID) {
        return BlockUseResult::Pass;
    }
    if !context.creative && context.player.is_none_or(|player| !player.may_build()) {
        return BlockUseResult::Fail;
    }
    if let Some(result) = reclaim_template(context) {
        return result;
    }
    // Ordinary held items open the linked station even when they are
    // supplied by a mod. The schedule, wrench and map have their own routes.
    if name_at(context.world, context.position).is_some() {
        return crate::door_control::open_station(context).unwrap_or(BlockUseResult::Fail);
    }
    BlockUseResult::Pass
}

fn toggle_station_marker(context: &UseBlock<'_>, content: Content) -> BlockUseResult {
    let world = context.world;
    let (Some(dimension), Some(stations), Ok(tracks), Ok(waypoint)) = (
        world.dimension_id(),
        read(world),
        railway::read(&world),
        moddedmc_api::interaction::require_held_map_waypoint(),
    ) else {
        return BlockUseResult::Fail;
    };
    let Some(station) = stations.at(dimension, context.position) else {
        return BlockUseResult::Fail;
    };
    let selection = station.selection();
    if directed_edge(&tracks, world, content, &selection).is_none()
        || !waypoint.toggle(
            context,
            map_anchor(world, &selection),
            "station",
            &station.name,
        )
    {
        return BlockUseResult::Fail;
    }
    BlockUseResult::Success
}

pub(super) fn map_anchor(world: World<'_>, selection: &Selection) -> Pos {
    let target = pos(selection.target);
    selection
        .curve
        .and_then(|curve| curve.map_position(world, target))
        .unwrap_or(target)
}

struct StationMapSource;

impl moddedmc_api::interaction::MapWaypointSource for StationMapSource {
    fn resolve(world: World<'_>, source: Pos) -> moddedmc_api::interaction::MapWaypointSourceView {
        use moddedmc_api::interaction::MapWaypointSourceView::{Missing, Unavailable};

        let (Some(&content), Some(state)) = (crate::CONTENT.get(), world.block_state(source))
        else {
            return Unavailable;
        };
        if !is_station(content, state) {
            return Missing;
        }
        crate::with_world(world, |kinetics| {
            kinetics
                .train_runtime
                .map_station_source(world, content, source)
        })
    }
}

struct OrdinaryTemplateTake {
    item: fastnbt::Value,
    archive: Vec<u8>,
}

/// Plan a single, uniquely located physical Station row without normalizing
/// unrelated trains, mail, other stations or any unknown archive fields.
fn ordinary_template_image(
    before: &[u8],
    dimension: &str,
    position: Pos,
) -> Option<Option<OrdinaryTemplateTake>> {
    use fastnbt::Value;
    // Admit the complete archive, including the existing checked legacy train
    // ID normalization, exactly as the original reader did. Only the raw
    // selected Station is edited below; the normalized copy is not written.
    let admitted = decode_stations(before)?;
    let Value::Compound(mut root) = fastnbt::from_bytes(before).ok()? else {
        return None;
    };
    let Value::List(rows) = root.get_mut("Stations")? else {
        return None;
    };
    if rows.len() != admitted.stations.len() {
        return None;
    }
    let mut matching = None;
    for (index, station) in admitted.stations.iter().enumerate() {
        if station.dimension == dimension
            && station.position == coords(position)
            && matching.replace(index).is_some()
        {
            return None;
        }
    }
    let Some(index) = matching else {
        return Some(None);
    };
    let Value::Compound(fields) = rows.get_mut(index)? else {
        return None;
    };
    let Some(item) = fields.remove("schedule_template") else {
        return Some(None);
    };
    if !is_schedule_template(&item) || !crate::manual_machine_pickup::stack_shape(&item) {
        return None;
    }
    fields.remove("template_visit");
    let archive = fastnbt::to_bytes(&Value::Compound(root)).ok()?;
    Some(Some(OrdinaryTemplateTake { item, archive }))
}

/// Native ordinary give merges selected/offhand/main stacks first and then
/// fills the first empty main slot. This scope has an actually empty main
/// hand and no other Schedule to merge with; retain the legacy routes for
/// other hand/creative/merge/overflow cases.
fn ordinary_template_destination(
    inventory: &player_transactions::InventorySnapshot,
) -> Option<Option<u32>> {
    let selected = usize::from(inventory.selected);
    if inventory.slots.len() != 41 || selected >= 9 {
        return None;
    }
    if !inventory.cursor.is_empty() || !inventory.slots[selected].is_empty() {
        return Some(None);
    }
    let main = &inventory.slots[..36];
    for bytes in main.iter().chain(std::iter::once(&inventory.slots[40])) {
        if bytes.is_empty() {
            continue;
        }
        let stack: fastnbt::Value = fastnbt::from_bytes(bytes).ok()?;
        if crate::processing_recipes::item_id(&stack)? == schedule::ID {
            return Some(None);
        }
    }
    Some(Some(u32::try_from(main.iter().position(Vec::is_empty)?).ok()?))
}

fn ordinary_template_take(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    if context.with_item || !context.main_hand || context.sneaking || context.creative {
        return None;
    }
    let player = context.player?;
    if moddedmc_api::mobs::require().ok()?.game_mode(player) != Some(0) {
        return None;
    }
    let world = context.world;
    let (save, key) = schedule_save()?;
    let before = save.read(&world, key)?;
    let Some(plan) = world
        .dimension_id()
        .and_then(|dimension| ordinary_template_image(&before, &dimension, context.position))
    else {
        return Some(BlockUseResult::Fail);
    };
    let plan = plan?;
    let Some(inventory) = player_transactions::require_archive_transfers()
        .ok()
        .and_then(|api| api.snapshot(player))
    else {
        return Some(BlockUseResult::Fail);
    };
    let Some(destination) = ordinary_template_destination(&inventory) else {
        return Some(BlockUseResult::Fail);
    };
    let destination = destination?;
    let committed = (|| {
        let cell = world
            .entity_snapshot(context.position)
            .filter(|cell| cell.state == context.state)?;
        let paid = fastnbt::to_bytes(&plan.item).ok()?;
        let stacks = crate::STACKS.get()?;
        let info = stacks.info(&paid)?;
        if info.count != 1
            || info.max_count == 0
            || !stacks.damage(&paid, 0).is_some_and(|native| {
                crate::manual_machine_pickup::same_saved_stack(&plan.item, &native)
            })
        {
            return None;
        }
        let slots: Vec<_> = inventory
            .slots
            .iter()
            .zip(0..41_u32)
            .map(|(expected, slot)| player_transactions::SlotEdit {
                slot,
                expected,
                replacement: if slot == destination { &paid } else { expected },
            })
            .collect();
        Some(player_transactions::require_archive_cell_transfers().ok()?.compare(
            world,
            player,
            player_transactions::ArchiveEdit {
                key,
                expected: Some(&before),
                replacement: &plan.archive,
                slots: &slots,
                selected: Some(inventory.selected),
                selected_after: None,
                cursor: Some(player_transactions::StackEdit {
                    expected: &inventory.cursor,
                    replacement: &inventory.cursor,
                }),
                item: None,
            },
            player_transactions::CellEdit {
                position: context.position,
                state: cell.state,
                incarnation: cell.incarnation,
                expected: Some(&cell.nbt),
                replacement_state: cell.state,
                replacement: Some(&cell.nbt),
            },
        ))
    })();
    // Once selected, no separately written archive, give, or rollback is
    // allowed on rejection. The Host compares the complete loaded cell and
    // physical player image while committing the exact archive replacement.
    if committed != Some(true) {
        return Some(BlockUseResult::Fail);
    }
    template_pickup_feedback(context);
    Some(BlockUseResult::Success)
}

/// StationBlock.useItemOn returns the Depot's original, not an installed
/// itinerary copy. The native give also drops overflow for a full inventory.
fn reclaim_template(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    if let Some(result) = ordinary_template_take(context) {
        return Some(result);
    }
    let world = context.world;
    let dimension = world.dimension_id()?;
    let mut data = read(world)?;
    let station = data.stations.iter().position(|station| {
        station.dimension == dimension && station.position == coords(context.position)
    })?;
    let item = data.stations[station].schedule_template.take()?;
    let visit = data.stations[station].template_visit.take();
    let Ok(bytes) = fastnbt::to_bytes(&item) else {
        return Some(BlockUseResult::Fail);
    };
    if !write(world, &data) {
        return Some(BlockUseResult::Fail);
    }
    if !context.give(&bytes) {
        data.stations[station].schedule_template = Some(item);
        data.stations[station].template_visit = visit;
        if !write(world, &data) {
            moddedmc_api::warn("Could not restore the train station's schedule template");
        }
        return Some(BlockUseResult::Fail);
    }
    template_pickup_feedback(context);
    Some(BlockUseResult::Success)
}

fn template_pickup_feedback(context: &UseBlock<'_>) {
    let world = context.world;
    if let (Some(effects), Some(player)) = (
        crate::EFFECTS.get(),
        context.player.and_then(|entity| entity.as_player()),
    ) {
        let at = player.position();
        let center = [at.x, at.y, at.z].map(|p| p.floor() + 0.5);
        effects.play_sound(
            world,
            center,
            "minecraft:entity.item.pickup",
            moddedmc_api::effects::SOUND_PLAYERS,
            0.2,
            1.0 + world.random_float().unwrap_or(0.5),
        );
    }
    context.action_bar("Train Station schedule template returned");
}

fn can_enter_assembly(world: World<'_>, content: Content, station: &Station) -> bool {
    assembly_track(world, content, station).is_some()
        && railway::read(&world)
            .is_ok_and(|data| directed_edge(&data, world, content, &station.selection()).is_some())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AssemblyEdit {
    Enter,
    Finish,
    Leave,
}
impl AssemblyEdit {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Enter => "enter_assembly",
            Self::Finish => "assemble_train",
            Self::Leave => "leave_assembly",
        }
    }
    pub(super) fn label(self, docked: bool) -> &'static str {
        match self {
            Self::Enter if docked => "Disassemble train",
            Self::Enter => "Enter assembly mode",
            Self::Finish => "Assemble train",
            Self::Leave => "Leave assembly mode",
        }
    }
}

pub(crate) fn assembly_mode(world: World<'_>, pos: Pos) -> Option<bool> {
    let state = state_at(world, pos)?;
    station_states(*crate::CONTENT.get()?)
        .iter()
        .position(|value| *value == Some(state))
        .map(|row| row >= 2)
}

/// The operation is bound to a physical Station and the *same* docked train
/// shown to this player. Never turn an old "assemble" click into disassembly.
pub(super) fn edit_assembly(
    world: World<'_>,
    position: Pos,
    actor: Entity<'_>,
    wanted: AssemblyEdit,
    docked: Option<i32>,
) -> Result<(), &'static str> {
    let content = *crate::CONTENT.get().ok_or("Station unavailable")?;
    let current = state_at(world, position).ok_or("Station unavailable")?;
    let states = station_states(content);
    let row = states
        .iter()
        .position(|state| *state == Some(current))
        .ok_or("The station changed")?;
    let dimension = world.dimension_id().ok_or("Station unavailable")?;
    let data = read(world).ok_or("Station unavailable")?;
    let station = data
        .at(dimension, position)
        .ok_or("Place the station against a rail")?;
    let selection = station.selection();
    let train = data.trains.iter().find(|t| t.dock() == Some(&selection));
    if train.map(|t| t.id) != docked {
        return Err("The train at this station changed");
    }
    match (wanted, row >= 2) {
        (AssemblyEdit::Finish, true) if train.is_none() => {
            return crate::with_world(world, |k| {
                use_assembly(world, position, Some(actor), content, row, None, k)
            })
            .map(|_| ());
        }
        (AssemblyEdit::Enter, false) => {
            if !can_enter_assembly(world, content, station) {
                return Err("The station needs straight, level track");
            }
            if train.is_some() {
                // Restore the station flag in the same placement batch as the physical
                // carriages, so obstruction leaves both the dock and its train alone.
                let flag = BlockUpdate {
                    position,
                    state: states[row ^ 2].ok_or("Station unavailable")?,
                    flags: content::UPDATE_ALL,
                };
                return crate::with_world(world, |k| {
                    use_assembly(world, position, Some(actor), content, row, Some(flag), k)
                })
                .map(|_| ());
            }
        }
        (AssemblyEdit::Leave, true) => {}
        _ => return Err("The station changed"),
    }
    let next = states[row ^ 2].ok_or("Station unavailable")?;
    if world.write(&[BlockUpdate {
        position,
        state: next,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return Err("Could not change the assembly flag");
    }
    sound(world, position, "minecraft:block.lever.click", 1.0);
    Ok(())
}

fn use_assembly(
    world: World<'_>,
    position: Pos,
    player: Option<Entity<'_>>,
    content: Content,
    row: usize,
    docked_flag: Option<BlockUpdate>,
    kinetics: &mut crate::Kinetics,
) -> Result<BlockUseResult, &'static str> {
    let dimension = world
        .dimension_id()
        .ok_or("The station's dimension is unknown")?;
    let mut data = read(world).ok_or("Could not read the train stations")?;
    let station = data
        .at(dimension, position)
        .ok_or("Place the station against a rail")?;
    let selection = station.selection();
    let checks = &crate::states()
        .ok_or("Could not load Create's block states")?
        .contraption_blocks;
    if let Some(index) = data
        .trains
        .iter()
        .position(|train| train.dock() == Some(&selection))
    {
        if kinetics
            .train_runtime
            .has_driver(world, data.trains[index].id)
        {
            return Err("The driver must leave the train before disassembly");
        }
        // Keep the port's separate crouch-use pickup: the explicit assembly
        // button, unlike this shortcut, must return the schedule after placement.
        if docked_flag.is_none()
            && let Some(schedule) = data.trains[index]
                .schedule
                .take_if(|schedule| !schedule.automatic)
        {
            let stack = schedule
                .item_stack()
                .ok_or("Could not encode the Train Schedule")?;
            if !write(world, &data) {
                return Err("Could not save the train");
            }
            // Return the paid program to the acting player, not onto the station's
            // ground-intake surface. Native inventory placement drops only overflow.
            if !player.is_some_and(|actor| {
                crate::INTERACTION
                    .get()
                    .is_some_and(|api| api.give(actor, &stack))
            }) {
                data.trains[index].schedule = Some(schedule);
                if !write(world, &data) {
                    moddedmc_api::warn(
                        "Could not restore train save after reclaiming its schedule failed",
                    );
                }
                return Err("Could not reclaim the Train Schedule");
            }
            kinetics.train_runtime.refresh(world);
            if let Some(player) = player.and_then(|actor| actor.as_player()) {
                player.action_bar("Reclaimed the Train Schedule");
            }
            return Ok(BlockUseResult::Success);
        }
        let returned = data.trains[index]
            .schedule
            .as_ref()
            .filter(|schedule| !schedule.automatic)
            .map(|schedule| {
                let stack = schedule
                    .item_stack()
                    .ok_or("Could not encode the Train Schedule")?;
                let actor = player.ok_or("A player must receive the installed Train Schedule")?;
                // The release uses Inventory.placeItemBackInInventory only
                // when the main hand is empty (so a hotbar slot is available).
                // A held item, even with a wholly full bag, returns the
                // schedule as a zero-velocity item at the station center.
                let selected = actor
                    .player_selected_slot()
                    .ok_or("Could not read the driver's main hand")?;
                Ok((
                    stack,
                    actor,
                    actor.player_inventory_item(selected).is_none(),
                ))
            })
            .transpose()?;
        let train = data.trains.remove(index);
        let station_index = data
            .stations
            .iter()
            .position(|station| station.selection() == selection)
            .ok_or("The train station no longer exists")?;
        let previous_name = data.stations[station_index]
            .last_disassembled_train_name
            .replace(train.name.clone());
        if !write(world, &data) {
            return Err("Could not save the train");
        }
        if !train.disassemble(world, checks, docked_flag.as_slice()) {
            data.stations[station_index].last_disassembled_train_name = previous_name;
            data.trains.insert(index, train);
            if !write(world, &data) {
                moddedmc_api::warn("Could not restore train save after disassembly failed");
            }
            return Err("Clear the space around the train before disassembling");
        }
        // The physical seats have returned to the world; normal seat removal
        // must once again be allowed to discard their carriers.
        train.mark_train_seats(world, false);
        if let Some((stack, actor, into_inventory)) = returned {
            let inserted = into_inventory
                && require_atomic_give().is_ok_and(|give| give.give(world, actor, &stack));
            let delivered = inserted
                || crate::STACKS.get().is_some_and(|stacks| {
                    let center = coords(position).map(|coordinate| f64::from(coordinate) + 0.5);
                    stacks.spawn(world, center, [0.0; 3], &stack).is_some()
                });
            if !delivered {
                moddedmc_api::warn(
                    "Disassembled a train but could not deliver its returned schedule",
                );
                if let Some(player) = actor.as_player() {
                    player.action_bar("The Train Schedule could not be returned");
                }
            }
        }
    } else if row >= 2 {
        let track = assembly_track(world, content, station)
            .ok_or("The station needs straight, level track")?;
        let mut train = Train::capture(
            world,
            content,
            selection,
            track,
            checks,
            kinetics,
            &data.trains,
        )?;
        let mut removals = train
            .removals(checks)
            .ok_or("Could not prepare the carriage blocks")?;
        removals.push(BlockUpdate {
            position,
            state: station_states(content)[row ^ 2].ok_or("Could not update the station flag")?,
            flags: content::UPDATE_ALL,
        });
        train.id = data
            .last_train_id
            .checked_add(1)
            .ok_or("Too many trains in this world")?;
        data.last_train_id = train.id;
        train.owner = player.and_then(|player| {
            moddedmc_api::mobs::require()
                .ok()?
                .uuid(player)
                .map(|uuid| uuid.map(u8::cast_signed))
        });
        let station_index = data
            .stations
            .iter()
            .position(|station| station.selection() == train.station)
            .ok_or("The train station no longer exists")?;
        let previous_name = data.stations[station_index]
            .last_disassembled_train_name
            .take();
        if let Some(name) = &previous_name {
            train.name.clone_from(name);
        }
        data.trains.push(train);
        if !write(world, &data) {
            return Err("Could not save the train");
        }
        let seats_marked = data
            .trains
            .last()
            .is_some_and(|train| train.mark_train_seats(world, true));
        if !seats_marked || world.write(&removals) != removals.len() {
            data.stations[station_index].last_disassembled_train_name = previous_name;
            if let Some(train) = data.trains.pop() {
                train.mark_train_seats(world, false);
            }
            if !write(world, &data) {
                moddedmc_api::warn("Could not restore train save after assembly failed");
            }
            if !seats_marked {
                return Err("Could not secure the carriage's occupied seats");
            }
            return Err("The train's blocks must all be loaded");
        }
        if let Some(train) = data.trains.last_mut() {
            train.detach_glue(world);
        }
        crate::contraption::detach_moved_inventories(world, &removals, kinetics);
    } else {
        return Ok(BlockUseResult::Pass);
    }
    kinetics.train_runtime.refresh(world);
    sound(world, position, "minecraft:block.lever.click", 1.0);
    Ok(BlockUseResult::Success)
}

impl Station {
    fn selection(&self) -> Selection {
        Selection {
            dimension: self.dimension.clone(),
            target: self.target,
            front: self.front,
            curve: self.curve,
        }
    }
}

impl Stations {
    fn at(&self, dimension: &str, position: Pos) -> Option<&Station> {
        self.stations
            .iter()
            .find(|station| station.dimension == dimension && station.position == coords(position))
    }
}

fn assembly_track(world: World<'_>, content: Content, station: &Station) -> Option<AssemblyTrack> {
    let anchor = pos(station.target);
    let state = state_at(world, anchor)?;
    let (shape, _) = runtime::track_state(content, state)?;
    let sign = if station.front { 1 } else { -1 };
    let step = match shape {
        TrackShape::XOrtho => [sign, 0, 0],
        TrackShape::ZOrtho => [0, 0, sign],
        _ => return None,
    };
    Some(AssemblyTrack {
        anchor,
        step,
        shape,
        waterlogged: runtime::track_waterlogged(content, state),
    })
}

fn bogey(
    world: World<'_>,
    content: Content,
    position: Pos,
    has_casing: bool,
    addon_style: bool,
    looking_up: bool,
) -> BogeyPlacement {
    let (Some(dimension), Some(data)) = (world.dimension_id(), read(world)) else {
        return BogeyPlacement::None;
    };
    for station in data
        .stations
        .iter()
        .filter(|station| station.dimension == dimension)
    {
        let Some(station_state) = state_at(world, pos(station.position)) else {
            continue;
        };
        if !station_states(content)[2..].contains(&Some(station_state)) {
            continue;
        }
        let Some(track) = assembly_track(world, content, station) else {
            continue;
        };
        let placement = track.place(
            world,
            content,
            position,
            has_casing,
            addon_style,
            looking_up,
        );
        if !matches!(placement, BogeyPlacement::None) {
            return placement;
        }
    }
    BogeyPlacement::None
}

pub(crate) fn use_casing(context: &mut UseOnBlock<'_>, content: Content) -> UseResult {
    let world = context.world;
    if !state_at(world, context.position)
        .is_some_and(|state| runtime::track_state(content, state).is_some())
    {
        return UseResult::Pass;
    }
    crate::with_world(world, |_| {
        let looking_up = context
            .player
            .and_then(|player| player.view())
            .is_some_and(|view| view.pitch < 0.0);
        match bogey(
            world,
            content,
            context.position,
            true,
            context.sneaking,
            looking_up,
        ) {
            BogeyPlacement::None => UseResult::Pass,
            BogeyPlacement::Rejected => UseResult::Fail,
            BogeyPlacement::Resized => UseResult::Success,
            BogeyPlacement::Place => {
                if !context.creative {
                    context.stack.shrink(1);
                }
                UseResult::Success
            }
        }
    })
}

pub(crate) fn use_assembly_track(
    context: &UseBlock<'_>,
    content: Content,
) -> Option<BlockUseResult> {
    runtime::track_state(content, context.state)?;
    if context.with_item {
        return (context.stack.read().is_none()).then_some(BlockUseResult::TryEmptyHand);
    }
    let world = context.world;
    crate::with_world(world, |kinetics| {
        if !context.sneaking
            && context.player.is_some_and(|player| {
                kinetics
                    .train_runtime
                    .board_at_rail(world, context.position, player)
            })
        {
            context.action_bar("Drive with W/S, steer with A/D, hold Space to stop at a station");
            return Some(BlockUseResult::Success);
        }
        let looking_up = context
            .player
            .and_then(|player| player.view())
            .is_some_and(|view| view.pitch < 0.0);
        match bogey(
            world,
            content,
            context.position,
            context.creative,
            false,
            looking_up,
        ) {
            BogeyPlacement::Place | BogeyPlacement::Resized => Some(BlockUseResult::Success),
            BogeyPlacement::None | BogeyPlacement::Rejected => None,
        }
    })
}

pub(crate) fn tick(
    world: World<'_>,
    content: Content,
    events: &[ContentEvent],
    time: u64,
    trains: &mut TrainRuntime,
) -> bool {
    super::operator_schedules::tick(world, &mut trains.schedule_claims);
    sync_mail(world, events, time);
    let moved = trains.tick(world, content, time, events);
    let dock_changed = trains.station_template_docks_changed();
    let template_changed = std::mem::take(&mut trains.station_template_changed);
    let station_loaded = events
        .iter()
        .any(|event| event.reason == content::LOADED && is_station(content, event.state));
    if dock_changed
        || template_changed
        || station_loaded
        || (time.is_multiple_of(20) && trains.retry_station_templates)
    {
        trains.retry_station_templates = apply_templates(world, content, trains);
    }
    let pending = &mut trains.pending_station_removals;
    pending.extend(events.iter().filter_map(|event| {
        (matches!(
            event.reason,
            content::STATE_CHANGED | content::MOVED_STATE_CHANGED
        ) && is_station(content, event.previous)
            && !is_station(content, event.state))
        .then_some(event.position)
    }));
    pending.retain(|&pos| state_at(world, pos).is_none_or(|state| !is_station(content, state)));
    if pending.is_empty() {
        return moved;
    }
    let (Some(dimension), Some(stations)) = (world.dimension_id(), read(world)) else {
        return moved;
    };
    let mut ready = pending.clone();
    let mut refunded = Vec::new();
    for station in &stations.stations {
        let position = pos(station.position);
        if station.dimension != dimension || !ready.contains(&position) {
            continue;
        }
        let Some(item) = station.schedule_template.as_ref() else {
            continue;
        };
        let drop = state_at(world, position).and_then(|_| {
            let bytes = fastnbt::to_bytes(item).ok()?;
            let [x, y, z] = station.position.map(f64::from);
            crate::STACKS
                .get()?
                .spawn(world, [x + 0.5, y + 0.3, z + 0.5], [0.0, 0.1, 0.0], &bytes)
        });
        if let Some(id) = drop {
            refunded.push(id);
        } else {
            ready.remove(&position);
        }
    }
    let attempted = ready.clone();
    match settle_removals(&mut ready, dimension, stations, |stations| {
        write(world, stations)
    }) {
        Ok(changed) => {
            pending.retain(|position| !attempted.contains(position));
            if changed {
                trains.refresh(world);
            }
        }
        Err(()) => {
            if let Some(entities) = crate::ENTITIES.get() {
                for id in refunded {
                    entities.with_entity(world, id, |item| item.discard());
                }
            }
            if time.is_multiple_of(20) {
                moddedmc_api::warn("Could not save the updated train stations");
            }
        }
    }
    moved
}

/// A Depot applies its authored copy when it receives the item or a new train
/// actually docks. It does not reset an active itinerary every tick.
fn apply_templates(world: World<'_>, content: Content, runtime: &mut TrainRuntime) -> bool {
    let (Some(dimension), Some(mut data)) = (world.dimension_id(), read(world)) else {
        return false;
    };
    let mut changed_visits = false;
    let mut installed = Vec::new();
    let mut retry = false;
    for station in data
        .stations
        .iter_mut()
        .filter(|station| station.dimension == dimension && station.schedule_template.is_some())
    {
        if !state_at(world, pos(station.position))
            .is_some_and(|state| station_states(content)[..2].contains(&Some(state)))
        {
            continue;
        }
        let selection = station.selection();
        let train = data
            .trains
            .iter_mut()
            .find(|train| train.dock() == Some(&selection));
        let dock = train.as_ref().map(|train| train.id);
        if station
            .template_visit
            .as_ref()
            .is_some_and(|visit| visit.train == dock)
        {
            continue;
        }

        // A visit missing from a legacy save may already have applied its
        // template. Preserve that train's existing itinerary on upgrade.
        let was_observed = station.template_visit.is_some();
        if let Some(train) = train
            && (was_observed || train.schedule.is_none())
            && let Some(settings) = station.schedule_template.as_ref().and_then(schedule_item)
        {
            // The matched dock, not whether a player already holds the controls,
            // qualifies this Depot visit. Installing the copy does not remove the driver.
            // A route failure must not mutate the currently running train.
            // Compilation may recover its wheel paths, so use a detached image.
            let Some(mut updated) = fastnbt::to_bytes(train)
                .ok()
                .and_then(|bytes| fastnbt::from_bytes::<Train>(&bytes).ok())
            else {
                continue;
            };
            let Ok(mut schedule) =
                compile_template(world, content, &mut updated, selection, settings)
            else {
                retry = true;
                continue;
            };
            schedule.automatic = true;
            updated.schedule = Some(schedule);
            *train = updated;
            installed.push((train.id, station.position));
        }
        // A blank item still occupies the Depot, but cannot interrupt service.
        station.template_visit = Some(TemplateVisit { train: dock });
        changed_visits = true;
    }
    if changed_visits {
        if !write(world, &data) {
            return true;
        }
        if !installed.is_empty() {
            for (id, position) in installed {
                runtime.installed_schedule(id);
                confirm_template(world, pos(position));
            }
            runtime.refresh(world);
        }
    }
    retry
}

/// StationBlockEntity.applyAutoSchedule (Create 6.0.10), after the copy is installed.
fn confirm_template(world: World<'_>, position: Pos) {
    use crate::advancements;
    if let Some(owner) = advancements::block_data(world, position)
        .as_ref()
        .and_then(advancements::owner)
    {
        advancements::award(world, owner, "create:conductor");
    }
    if let Some(effects) = crate::EFFECTS.get() {
        let center = coords(position).map(|value| f64::from(value) + 0.5);
        effects.play_sound(
            world,
            center,
            "create:confirm",
            moddedmc_api::effects::SOUND_PLAYERS,
            0.5,
            0.8,
        );
        let [x, y, z] = center;
        effects.particles(
            world,
            "minecraft:happy_villager",
            [x, y + 0.5, z],
            [0.35, 0.05, 0.35],
            1.0,
            8,
        );
        effects.particles(
            world,
            "minecraft:end_rod",
            [x, y + 0.75, z],
            [0.05, 1.0, 0.05],
            0.005,
            10,
        );
    }
}

fn settle_removals(
    pending: &mut HashSet<Pos>,
    dimension: &str,
    mut stations: Stations,
    save: impl FnOnce(&Stations) -> bool,
) -> Result<bool, ()> {
    let count = stations.stations.len();
    stations.stations.retain(|station| {
        station.dimension != dimension || !pending.contains(&pos(station.position))
    });
    let changed = stations.stations.len() != count;
    if changed && !save(&stations) {
        return Err(());
    }
    pending.clear();
    Ok(changed)
}

pub(crate) fn describe(world: World<'_>, content: Content, position: Pos) -> Option<String> {
    let dimension = world.dimension_id()?;
    let live = state_at(world, position);
    if live.is_some_and(|state| !is_station(content, state)) {
        return None;
    }
    let data = read(world)?;
    let station = data.at(dimension, position)?;
    let [x, y, z] = station.target;
    let selection = station.selection();
    let status = if live.is_none() {
        "Unloaded".to_owned()
    } else if let Some((edge, distance)) =
        directed_edge(&railway::read(&world).ok()?, world, content, &selection)
    {
        format!("Connected at {distance:.2}/{:.2}", edge.length())
    } else {
        "Disconnected".to_owned()
    };
    let assembling = live.is_some_and(|state| station_states(content)[2..].contains(&Some(state)));
    let mode = if assembling {
        " Assembling".to_owned()
    } else if let Some(train) = data
        .trains
        .iter()
        .find(|train| train.dock() == Some(&selection))
    {
        let mut message = format!(
            " Docked Carriages={} WheelPoints={}",
            train.count(),
            train.wheel_count()
        );
        if let Some(schedule) = &train.schedule {
            message.push(' ');
            message.push_str(schedule.status());
        }
        message
    } else {
        String::new()
    };
    let mut description = format!("{} targets {x} {y} {z} {status}{mode}", station.name);
    if station.schedule_template.is_some() {
        description.push_str(" Auto Schedule ready");
    }
    if live.is_none() {
        let (pending, packages) = data
            .mail
            .iter()
            .filter(|record| {
                record.dimension == dimension
                    && record.station == coords(position)
                    && record.pending()
            })
            .fold((0, 0), |(ports, packages), record| {
                (ports + 1, packages + record.package_count())
            });
        description.push_str(&format!(
            " OfflineMailPorts={pending} OfflineMailPackages={packages}"
        ));
    }
    Some(description)
}
#[cfg(test)]
mod depot_tests {
    use super::*;

    fn marked_schedule(marker: i32) -> fastnbt::Value {
        fastnbt::nbt!({
            "id": "create:schedule", "count": 1i32,
            "components": {"minecraft:custom_data": {"StationPaid": marker}},
        })
    }

    fn archive_station(at: [i32; 3], item: fastnbt::Value) -> fastnbt::Value {
        fastnbt::nbt!({
            "dimension": "minecraft:overworld",
            "position": [at[0], at[1], at[2]],
            "target": [0i32, 151i32, 0i32],
            "front": true,
            "name": "Station",
            "schedule_template": item,
            "template_visit": {"train": 8i32},
            "future_field": "retain",
        })
    }

    #[test]
    fn ordinary_take_debits_only_the_unique_saved_station_template() {
        use fastnbt::{Value, nbt};
        let position = Pos { x: 5, y: 151, z: 1 };
        let target = archive_station(coords(position), marked_schedule(71));
        let other = archive_station([8, 151, 1], marked_schedule(72));
        let before = nbt!({
            "Stations": [target.clone(), other.clone()],
            "future_archive": {"opaque": "unchanged"},
        });
        let encoded = fastnbt::to_bytes(&before).unwrap();
        let plan = ordinary_template_image(&encoded, "minecraft:overworld", position)
            .unwrap()
            .unwrap();
        assert_eq!(plan.item, marked_schedule(71));
        let mut expected = before.clone();
        let Value::Compound(root) = &mut expected else { unreachable!() };
        let Some(Value::List(rows)) = root.get_mut("Stations") else { unreachable!() };
        let Value::Compound(fields) = &mut rows[0] else { unreachable!() };
        fields.remove("schedule_template");
        fields.remove("template_visit");
        assert_eq!(fastnbt::from_bytes::<Value>(&plan.archive).unwrap(), expected);
        assert!(ordinary_template_image(&plan.archive, "minecraft:overworld", position)
            .unwrap()
            .is_none());

        let duplicate = fastnbt::to_bytes(&nbt!({"Stations": [target.clone(), target]})).unwrap();
        assert!(ordinary_template_image(&duplicate, "minecraft:overworld", position).is_none());
        assert!(ordinary_template_image(&encoded, "minecraft:the_nether", position)
            .unwrap()
            .is_none());

        let malformed = fastnbt::to_bytes(&nbt!({
            "Stations": [archive_station(coords(position), marked_schedule(71))],
            "Trains": "not a train list",
        }))
        .unwrap();
        assert!(decode_stations(&malformed).is_none());
        assert!(ordinary_template_image(&malformed, "minecraft:overworld", position).is_none());
    }

    #[test]
    fn ordinary_take_uses_first_free_main_only_when_native_has_no_schedule_merge() {
        let mut inventory = player_transactions::InventorySnapshot {
            slots: vec![Vec::new(); 41],
            selected: 6,
            cursor: Vec::new(),
        };
        let stick = fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:stick","count":1i32})).unwrap();
        inventory.slots[0] = stick.clone();
        assert_eq!(ordinary_template_destination(&inventory), Some(Some(1)));
        inventory.slots[1] = stick.clone();
        assert_eq!(ordinary_template_destination(&inventory), Some(Some(2)));
        inventory.slots[40] = fastnbt::to_bytes(&marked_schedule(71)).unwrap();
        assert_eq!(ordinary_template_destination(&inventory), Some(None));
        inventory.slots[40].clear();
        inventory.slots[8] = fastnbt::to_bytes(&marked_schedule(72)).unwrap();
        assert_eq!(ordinary_template_destination(&inventory), Some(None));
        inventory.slots[8].clear();
        inventory.slots[6] = stick;
        assert_eq!(ordinary_template_destination(&inventory), Some(None));
    }

    #[test]
    fn blank_schedule_is_a_depot_item_but_not_a_runnable_route() {
        let blank = fastnbt::nbt!({
            "id": "create:schedule",
            "count": 1i32,
            "components": {"minecraft:custom_data": {"Marker": 17i32}},
        });
        assert!(is_schedule_template(&blank));
        assert!(schedule_item(&blank).is_none());
        assert!(!is_schedule_template(
            &fastnbt::nbt!({"id": "minecraft:paper", "count": 1i32})
        ));
        assert!(!is_schedule_template(
            &fastnbt::nbt!({"id": "create:schedule", "count": 2i32})
        ));
    }
}
