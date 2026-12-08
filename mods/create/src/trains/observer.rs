//! Create 6.0.10 Train Observer placement and track edge points.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, Content, ContentEvent, State, World},
    interaction::{
        BlockUseResult, ItemUse, ItemUsePhase, ItemUseResult, Stack, UseBlock, UseOnBlock,
        UseResult,
    },
    saved_data::{Key, SavedData},
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    belt_inventory::TransportedItemStack,
    display_model::ModelDisplay,
    filtering::{self, Filter},
};

use super::{
    carriage::Train,
    curve_target,
    graph::TrackEdge,
    graph::TrackNodeLocation,
    math::Vec3,
    runtime,
    save::RailwayData,
    signal, station,
    targeting::{self, Selection, TargetUse, coords, pos, state_at},
};

pub(crate) const ID: &str = "create:track_observer";
const PROPERTIES: [&str; 2] = ["powered=false", "powered=true"];
static STATES: OnceLock<[Option<u32>; 2]> = OnceLock::new();
static SAVE: OnceLock<(SavedData, Key)> = OnceLock::new();
static CLAIM_WRITE: Mutex<()> = Mutex::new(());

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
    saved: SavedData,
) -> Result<(), RegistrationError> {
    let key = saved.register(registry, "create_train_observers")?;
    SAVE.set((saved, key))
        .map_err(|_| RegistrationError::DuplicateId)?;
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Train Observer",
            item_model: "create:block/track_observer/block",
            entity: ID,
            states: &std::array::from_fn::<_, 2, _>(|index| State {
                properties: PROPERTIES[index],
                physical: "minecraft:gold_block",
                model: if index == 0 {
                    "create:block/track_observer/block"
                } else {
                    "create:block/track_observer/block_powered"
                },
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            }),
        },
        None,
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:gold_block",
            hardness: None,
            map_color: Some("podzol"),
        },
    )?;
    moddedmc_api::block_physics::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, ID, 3.0, 6.0, true, "minecraft:netherite_block")
}

fn states(content: Content) -> &'static [Option<u32>; 2] {
    STATES
        .get_or_init(|| PROPERTIES.map(|properties| content.state(&format!("{ID}[{properties}]"))))
}

pub(crate) fn powered(content: Content, state: u32) -> Option<bool> {
    states(content)
        .iter()
        .position(|&slot| slot == Some(state))
        .map(|index| index != 0)
}

const BINDING: &str = "RailBinding";

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Binding {
    target: Selection,
    axis: [i8; 3],
}

impl Binding {
    fn axis(&self) -> Vec3 {
        let [x, y, z] = self.axis.map(f64::from);
        Vec3 { x, y, z }
    }
}

#[derive(Deserialize, Serialize)]
struct Claim {
    position: [i32; 3],
    track: Selection,
}

#[derive(Default, Deserialize, Serialize)]
struct Claims {
    entries: Vec<Claim>,
}

fn claims(world: World<'_>) -> Option<Claims> {
    let &(save, key) = SAVE.get()?;
    match save.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok(),
        None => Some(Claims::default()),
    }
}

fn write_claims(world: World<'_>, claims: &Claims) -> bool {
    let (Some(&(save, key)), Ok(bytes)) = (SAVE.get(), fastnbt::to_bytes(claims)) else {
        return false;
    };
    save.write(&world, key, &bytes)
}

fn same_track(left: &Selection, right: &Selection) -> bool {
    if left.dimension != right.dimension || left.target != right.target {
        return false;
    }
    match (left.curve, right.curve) {
        (None, None) => true,
        (Some(a), Some(b)) => a.end == b.end && a.segment.abs_diff(b.segment) <= 1,
        _ => false,
    }
}

pub(super) fn claimed(world: World<'_>, content: Content, target: &Selection) -> bool {
    claims(world).is_none_or(|claims| {
        claims.entries.iter().any(|claim| {
            same_track(&claim.track, target)
                && state_at(world, pos(claim.position))
                    .is_none_or(|state| powered(content, state).is_some())
        })
    })
}

fn record_claim(world: World<'_>, content: Content, position: Pos, target: &Selection) -> bool {
    let _guard = CLAIM_WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(mut claims) = claims(world) else {
        return false;
    };
    let position = coords(position);
    for claim in &claims.entries {
        if same_track(&claim.track, target) {
            if claim.position == position {
                return true;
            }
            if state_at(world, pos(claim.position))
                .is_none_or(|state| powered(content, state).is_some())
            {
                return false;
            }
        }
    }
    claims.entries.retain(|claim| {
        !(same_track(&claim.track, target)
            || (claim.track.dimension == target.dimension && claim.position == position))
    });
    claims.entries.push(Claim {
        position,
        track: target.clone(),
    });
    write_claims(world, &claims)
}

fn forget_claims(world: World<'_>, removed: &HashSet<[i32; 3]>) {
    let _guard = CLAIM_WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let (Some(dimension), Some(mut claims)) = (world.dimension_id(), claims(world)) else {
        return;
    };
    let count = claims.entries.len();
    claims
        .entries
        .retain(|claim| claim.track.dimension != dimension || !removed.contains(&claim.position));
    if claims.entries.len() != count && !write_claims(world, &claims) {
        moddedmc_api::warn("Could not update Train Observer rail attachments");
    }
}

fn available(world: World<'_>, content: Content, target: &Selection) -> bool {
    (target.curve.is_some()
        || (!station::claimed(world, target)
            && !signal::claimed(world, target)
            && !super::switches::claimed(world, target)
            && !super::couplers::claimed(world, target)))
        && !claimed(world, content, target)
}

fn select_curve(
    world: World<'_>,
    content: Content,
    target: &Selection,
    stack: &mut Stack<'_>,
    sneaking: bool,
) -> bool {
    let changed = if sneaking && stack.data().is_some() {
        stack.set_data(&[])
    } else {
        available(world, content, target)
            && fastnbt::to_bytes(target).is_ok_and(|bytes| stack.set_data(&bytes))
    };
    if changed {
        targeting::sound(
            world,
            pos(target.target),
            "minecraft:block.lever.click",
            if sneaking { 0.5 } else { 1.0 },
        );
    }
    changed
}

pub(crate) fn use_item(context: &mut ItemUse<'_>, content: Content) -> ItemUseResult {
    if context.phase != ItemUsePhase::Start || !context.main_hand {
        return ItemUseResult::Pass;
    }
    let Some(player) = context.player else {
        return ItemUseResult::Pass;
    };
    let Some(target) = curve_target::pick(context.world, player, context.creative) else {
        return ItemUseResult::Pass;
    };
    select_curve(
        context.world,
        content,
        &target,
        &mut context.stack,
        player.flags() & moddedmc_api::entities::ENTITY_SNEAKING != 0,
    );
    ItemUseResult::Handled
}

pub(crate) fn use_on_block(context: &mut UseOnBlock<'_>, content: Content) -> UseResult {
    if let Some(player) = context.player
        && let Some(target) = curve_target::pick(context.world, player, context.creative)
    {
        return if select_curve(
            context.world,
            content,
            &target,
            &mut context.stack,
            context.sneaking,
        ) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    match targeting::use_target(context, content, |world, selection| {
        available(world, content, selection)
    }) {
        TargetUse::Handled(result) => result,
        TargetUse::Place(target, clicked) => crate::with_world(context.world, |_| {
            let world = context.world;
            if !available(world, content, &target) {
                return UseResult::Fail;
            }
            let Some((position, previous, offsets)) =
                targeting::placement(context, content, &target, clicked)
            else {
                return UseResult::Fail;
            };
            let Some((shape, _)) = state_at(world, pos(target.target))
                .and_then(|state| runtime::track_state(content, state))
            else {
                return UseResult::Fail;
            };
            let ([axis], Some(off)) = (shape.axes(), states(content)[0]) else {
                return UseResult::Fail;
            };
            let binding = Binding {
                target: target.clone(),
                axis: [axis.x as i8, axis.y as i8, axis.z as i8],
            };
            targeting::place_block(context, &target, (position, previous, offsets), off, || {
                bind(world, position, &binding) && record_claim(world, content, position, &target)
            })
        }),
    }
}

fn bind(world: World<'_>, position: Pos, binding: &Binding) -> bool {
    let Some(mut fields) = world
        .entity(position)
        .and_then(|bytes| fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).ok())
    else {
        return false;
    };
    let Ok(value) = fastnbt::to_value(binding) else {
        return false;
    };
    fields.insert(BINDING.into(), value);
    if let Some(curve) = binding.target.curve {
        let key = std::array::from_fn::<_, 3, _>(|axis| curve.end[axis] - coords(position)[axis]);
        fields.insert(
            "Bezier".into(),
            fastnbt::nbt!({"Key": IntArray::new(key.to_vec()), "Segment": i32::from(curve.segment)}),
        );
    }
    fastnbt::to_bytes(&fields).is_ok_and(|bytes| world.set_entity(position, &bytes))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct TrackObserver {
    activated: i32,
    current_train: Option<[i32; 4]>,
    filter: HashMap<String, Value>,
}

impl TrackObserver {
    pub fn is_activated(&self) -> bool {
        self.activated > 0
    }

    // TrackObserver.keepAlive resets the pulse to eight graph ticks.
    pub fn keep_alive(&mut self, train: [i32; 4]) {
        self.activated = 8;
        self.current_train = Some(train);
    }

    // Java decrements before clearing the train on the final tick.
    pub fn tick(&mut self) {
        if self.is_activated() {
            self.activated -= 1;
        }
        if !self.is_activated() {
            self.current_train = None;
        }
    }

    /// Read only the observer-specific fields, leaving base TrackEdgePoint metadata to its codec.
    pub fn from_fields(nbt: &HashMap<String, Value>) -> Result<Self, String> {
        let activated = match nbt.get("Activated") {
            Some(Value::Int(v)) => *v,
            None => 0,
            _ => return Err("invalid TrackObserver Activated".into()),
        };
        let filter = match nbt.get("Filter") {
            Some(Value::Compound(v)) => v.clone(),
            None => HashMap::new(),
            _ => return Err("invalid TrackObserver Filter".into()),
        };
        let current_train = match nbt.get("TrainId") {
            Some(Value::IntArray(v)) => Some(
                <[i32; 4]>::try_from(v.as_ref())
                    .map_err(|_| "invalid TrackObserver TrainId UUID length")?,
            ),
            None => None,
            _ => return Err("invalid TrackObserver TrainId".into()),
        };
        Ok(Self {
            activated,
            current_train,
            filter,
        })
    }

    /// Update observer fields without deleting inherited edge-point NBT.
    pub fn write_fields(&self, nbt: &mut HashMap<String, Value>) {
        nbt.insert("Activated".into(), Value::Int(self.activated));
        nbt.insert("Filter".into(), Value::Compound(self.filter.clone()));
        if let Some(id) = self.current_train {
            nbt.insert(
                "TrainId".into(),
                Value::IntArray(IntArray::new(id.to_vec())),
            );
        } else {
            nbt.remove("TrainId");
        }
    }
}

struct LoadedObserver {
    incarnation: u64,
    binding: Binding,
    point: TrackObserver,
    preview: Option<TransportedItemStack>,
    overlay: ModelDisplay,
}

impl TrackObserver {
    fn cargo_filter(&self) -> Filter {
        let mut filter = Filter::default();
        if !self.filter.is_empty() {
            filter.stack = Some(Value::Compound(self.filter.clone()));
        }
        filter
    }
}

impl LoadedObserver {
    fn show_overlay(&mut self, world: World<'_>, edge: &TrackEdge) {
        let target = &self.binding.target;
        let direction = if target.front { 1.0 } else { -1.0 };
        let axis = self.binding.axis();
        let mut position = target.target.map(|axis| f64::from(axis) + 0.5);
        let mut diff = axis.scale(direction);
        let mut slope = axis.y != 0.0;
        if let (Some(curve), Some(turn)) = (target.curve, &edge.turn) {
            let geometry = &turn.geometry;
            let count = geometry.segment_count() as f64;
            let primary_t = f64::from(curve.segment + 1) / count;
            let t = if turn.record.primary {
                primary_t
            } else {
                1.0 - primary_t
            };
            let a = geometry.position(t - 1.0 / count);
            let b = geometry.position(t + 1.0 / count);
            diff = b.minus(a).scale(if target.front == turn.record.primary {
                1.0
            } else {
                -1.0
            });
            let anchor = geometry.position(t);
            position = [anchor.x, anchor.y + 0.5, anchor.z];
            slope = false;
        }
        let yaw = diff.x.atan2(diff.z);
        let pitch = -diff.y.atan2(diff.x.hypot(diff.z));
        let (sy, cy) = (yaw * 0.5).sin_cos();
        let (sx, cx) = (pitch * 0.5).sin_cos();
        let rotation = [cy * sx, sy * cx, -sy * sx, cy * cx].map(|axis| axis as f32);
        if slope {
            let (sin, cos) = pitch.sin_cos();
            let local_y = 7.0 / 16.0;
            let local_z = direction * 2.5 / 16.0;
            let z = local_y * sin + local_z * cos;
            position[0] += z * yaw.sin();
            position[1] += local_y * cos - local_z * sin;
            position[2] += z * yaw.cos();
        }
        self.overlay.show(
            world,
            "create:moddedmc/parts/track/observer_overlay",
            &ItemDisplay {
                position,
                rotation,
                scale: 1.0,
                context: 0,
                interpolation: 0,
            },
        );
    }

    fn show_preview(&mut self, world: World<'_>, pos: Pos) {
        let sample = self.point.cargo_filter();
        let half = std::f32::consts::FRAC_1_SQRT_2;
        filtering::render(
            world,
            sample.stack.as_ref(),
            &mut self.preview,
            ItemDisplay {
                position: [
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y) + 1.01,
                    f64::from(pos.z) + 0.5,
                ],
                rotation: [-half, 0.0, 0.0, half],
                scale: 0.4,
                context: 0,
                interpolation: 1,
            },
        );
    }

    fn clear_displays(&mut self, world: World<'_>) {
        self.overlay.clear(world);
        if let Some(display) = self.preview.take() {
            crate::belt_inventory::remove_display(world, &display);
        }
    }
}

pub(crate) fn use_block(context: &mut UseBlock<'_>, content: Content) -> Option<BlockUseResult> {
    powered(content, context.state)?;
    if context.face != 1
        || (context.hit[0] - 0.5).abs() > 0.19
        || (context.hit[2] - 0.5).abs() > 0.19
        || (!context.with_item && !context.sneaking)
    {
        return None;
    }
    Some(crate::with_world(context.world, |kinetics| {
        kinetics.train_runtime.use_observer_filter(context, content)
    }))
}

#[derive(Default)]
pub(super) struct ObserverRuntime {
    loaded: HashMap<Pos, LoadedObserver>,
    edge_points: HashMap<TrackNodeLocation, HashMap<TrackNodeLocation, Vec<(Pos, f64)>>>,
    revision: Option<u64>,
}

impl ObserverRuntime {
    pub(super) fn sync(&mut self, world: World<'_>, content: Content, events: &[ContentEvent]) {
        let mut removed = HashSet::new();
        for event in events {
            let position = event.position;
            if event.reason == content::UNLOADED {
                if let Some(mut observer) = self.loaded.remove(&position) {
                    observer.clear_displays(world);
                    self.revision = None;
                }
                continue;
            }
            if !matches!(
                event.reason,
                content::LOADED | content::STATE_CHANGED | content::MOVED_STATE_CHANGED
            ) || (powered(content, event.state).is_none()
                && powered(content, event.previous).is_none())
            {
                continue;
            }
            if state_at(world, position).is_some_and(|state| powered(content, state).is_none()) {
                removed.insert(coords(position));
                if let Some(mut observer) = self.loaded.remove(&position) {
                    if event.reason == content::STATE_CHANGED {
                        observer.point.cargo_filter().drop_item(world, position);
                    }
                    observer.clear_displays(world);
                    self.revision = None;
                }
                continue;
            }
            if !self.loaded.contains_key(&position) {
                self.load(world, content, position);
            }
        }
        if !removed.is_empty() {
            forget_claims(world, &removed);
        }
    }

    fn load(&mut self, world: World<'_>, content: Content, position: Pos) -> bool {
        let loaded = world.entity_snapshot(position).and_then(|snapshot| {
            let fields = fastnbt::from_bytes::<HashMap<String, Value>>(&snapshot.nbt).ok()?;
            let binding = fastnbt::from_value(fields.get(BINDING)?).ok()?;
            let point = TrackObserver::from_fields(&fields).ok()?;
            Some(LoadedObserver {
                incarnation: snapshot.incarnation,
                binding,
                point,
                preview: None,
                overlay: ModelDisplay::default(),
            })
        });
        if let Some(mut loaded) = loaded
            && record_claim(world, content, position, &loaded.binding.target)
        {
            loaded.show_preview(world, position);
            self.loaded.insert(position, loaded);
            self.revision = None;
            true
        } else {
            false
        }
    }

    pub(super) fn use_filter(
        &mut self,
        context: &mut UseBlock<'_>,
        content: Content,
    ) -> BlockUseResult {
        let position = context.position;
        let world = context.world;
        if !self.loaded.contains_key(&position) && !self.load(world, content, position) {
            return BlockUseResult::Pass;
        }
        let Some(observer) = self.loaded.get_mut(&position) else {
            return BlockUseResult::Pass;
        };
        let item = context
            .stack
            .read()
            .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok());
        let mut filter = observer.point.cargo_filter();
        if !filter.configure(context, item.as_ref(), 0.0, false) {
            return BlockUseResult::Pass;
        }
        let mut next = observer.point.clone();
        next.filter = filter
            .stack
            .as_ref()
            .and_then(filtering::compound)
            .cloned()
            .unwrap_or_default();
        if store_point(world, position, observer.incarnation, &next) {
            observer.point = next;
            observer.show_preview(world, position);
        }
        BlockUseResult::Success
    }

    pub(super) fn current_train(&self, position: Pos) -> Option<i32> {
        let observer = &self.loaded.get(&position)?.point;
        let [0, 0, 0, id] = observer.current_train? else {
            return None;
        };
        (observer.is_activated() && id > 0).then_some(id)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.loaded.is_empty()
    }

    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        content: Content,
        revision: u64,
        network: &RailwayData,
        trains: &[Train],
    ) {
        if self.loaded.is_empty() {
            return;
        }
        if self.revision != Some(revision) {
            self.edge_points.clear();
            for (&position, observer) in &mut self.loaded {
                let Some((edge, distance)) =
                    targeting::locate(network, &observer.binding.target, observer.binding.axis())
                else {
                    observer.overlay.clear(world);
                    continue;
                };
                observer.show_overlay(world, edge);
                for (from, to, distance) in [
                    (&edge.from, &edge.to, distance),
                    (&edge.to, &edge.from, edge.length() - distance),
                ] {
                    self.edge_points
                        .entry(from.clone())
                        .or_default()
                        .entry(to.clone())
                        .or_default()
                        .push((position, distance));
                }
            }
            self.revision = Some(revision);
        }

        let mut occupation = HashMap::new();
        for train in trains {
            let Some(graph) = train.graph(network) else {
                continue;
            };
            let mut positions = HashSet::new();
            if train.visit_track_spans(graph, |edge, start, end| {
                if let Some(points) = self
                    .edge_points
                    .get(&edge.from)
                    .and_then(|to| to.get(&edge.to))
                {
                    positions.extend(points.iter().filter_map(|&(position, distance)| {
                        (start..=end).contains(&distance).then_some(position)
                    }));
                }
            }) {
                for position in positions {
                    if matches_cargo(&self.loaded[&position].point, train) {
                        occupation.insert(position, train.id);
                    }
                }
            }
        }

        for (&position, observer) in &mut self.loaded {
            let before = (observer.point.activated, observer.point.current_train);
            observer.point.tick();
            if let Some(&train) = occupation.get(&position) {
                observer.point.keep_alive([0, 0, 0, train]);
            }
            observer.point.tick();
            if before != (observer.point.activated, observer.point.current_train)
                && !store_point(world, position, observer.incarnation, &observer.point)
            {
                (observer.point.activated, observer.point.current_train) = before;
                continue;
            }
            let active = observer.point.is_activated();
            if let (Some(from), Some(to)) = (
                state_at(world, position),
                states(content)[usize::from(active)],
            ) && powered(content, from) == Some(!active)
            {
                world.compare_state(position, from, to);
            }
        }
    }
}

fn store_point(world: World<'_>, position: Pos, incarnation: u64, point: &TrackObserver) -> bool {
    let Some(before) = world.entity_snapshot(position) else {
        return false;
    };
    if before.incarnation != incarnation {
        return false;
    }
    let Ok(mut fields) = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt) else {
        return false;
    };
    point.write_fields(&mut fields);
    fastnbt::to_bytes(&fields).is_ok_and(|bytes| world.compare_entity(position, &before, &bytes))
}

fn matches_cargo(observer: &TrackObserver, train: &Train) -> bool {
    if observer.filter.is_empty() {
        return true;
    }
    let filter = observer.cargo_filter();
    train.carriages.iter().any(|carriage| {
        let blocks = &carriage.blocks;
        blocks.block_list.iter().any(|block| {
            if blocks
                .palette
                .get(block.palette_index())
                .is_some_and(|entry| entry.name == crate::item_vault::ID)
            {
                return block.nbt.as_ref().is_some_and(|tag| {
                    crate::item_vault::mounted::any_item(tag, |item| filter.matches(item))
                });
            }
            if blocks
                .palette
                .get(block.palette_index())
                .is_some_and(|entry| entry.name == crate::creative_crate::ID)
            {
                return block
                    .nbt
                    .as_ref()
                    .and_then(crate::creative_crate::mounted_sample)
                    .is_some_and(|sample| filter.matches(sample));
            }
            block
                .nbt
                .as_ref()
                .and_then(|nbt| nbt.get("Items"))
                .is_some_and(|items| {
                    matches!(items, Value::List(items) if items.iter().any(|item| {
                        crate::belt_inventory::count(item) > 0
                            && filter.matches(item)
                    }))
                })
        }) || crate::fluids::mounted_tank::first_fluid(blocks)
            .is_some_and(|fluid| filter.matches_fluid(&fluid))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRAIN_A: [i32; 4] = [1, 2, -3, 4];
    const TRAIN_B: [i32; 4] = [5, 6, 7, 8];

    #[test]
    fn keep_alive_pulses_for_exactly_eight_graph_ticks() {
        let mut point = TrackObserver::default();
        point.keep_alive(TRAIN_A);
        for _ in 0..7 {
            assert!(point.is_activated());
            assert_eq!(point.current_train, Some(TRAIN_A));
            point.tick();
        }
        assert!(point.is_activated());
        point.tick();
        assert!(!point.is_activated());
        assert_eq!(point.current_train, None);
        point.tick();
        assert_eq!(point.activated, 0);
    }

    #[test]
    fn next_train_refreshes_pulse_and_replaces_current_id() {
        let mut point = TrackObserver::default();
        point.keep_alive(TRAIN_A);
        for _ in 0..5 {
            point.tick();
        }
        point.keep_alive(TRAIN_B);
        assert_eq!(point.activated, 8);
        assert_eq!(point.current_train, Some(TRAIN_B));
    }

    #[test]
    fn observer_fields_roundtrip_preserves_base_point_and_filter() {
        let mut fields = HashMap::from([
            ("Position".into(), Value::Double(7.5)),
            (
                "Filter".into(),
                Value::Compound(HashMap::from([
                    ("id".into(), Value::String("minecraft:coal".into())),
                    ("Count".into(), Value::Int(5)),
                ])),
            ),
        ]);
        let mut point = TrackObserver::from_fields(&fields).unwrap();
        point.keep_alive(TRAIN_A);
        point.write_fields(&mut fields);
        let bytes = fastnbt::to_bytes(&fields).unwrap();
        let decoded: HashMap<String, Value> = fastnbt::from_bytes(&bytes).unwrap();
        let loaded = TrackObserver::from_fields(&decoded).unwrap();
        assert_eq!(loaded.current_train, Some(TRAIN_A));
        assert_eq!(loaded.activated, 8);
        assert!(matches!(decoded.get("Position"), Some(Value::Double(7.5))));
        assert!(
            matches!(loaded.filter.get("id"), Some(Value::String(id)) if id == "minecraft:coal")
        );
        assert!(matches!(loaded.filter.get("Count"), Some(Value::Int(5))));
        point.tick();
    }

    #[test]
    fn absent_optional_fields_default_to_inactive_and_empty_filter() {
        let point = TrackObserver::from_fields(&HashMap::new()).unwrap();
        assert!(!point.is_activated());
        assert!(point.filter.is_empty());
        assert_eq!(point.current_train, None);
    }

    #[test]
    fn malformed_uuid_or_filter_is_rejected_without_loss() {
        let mut fields = HashMap::from([(
            "TrainId".into(),
            Value::IntArray(IntArray::new(vec![1, 2, 3])),
        )]);
        assert!(
            TrackObserver::from_fields(&fields)
                .unwrap_err()
                .contains("UUID")
        );
        fields.insert(
            "TrainId".into(),
            Value::IntArray(IntArray::new(vec![1, 2, 3, 4])),
        );
        fields.insert("Filter".into(), Value::String("invalid".into()));
        assert!(
            TrackObserver::from_fields(&fields)
                .unwrap_err()
                .contains("Filter")
        );
    }

    #[test]
    fn write_without_train_removes_stale_train_id() {
        let point = TrackObserver::default();
        let mut fields = HashMap::from([(
            "TrainId".into(),
            Value::IntArray(IntArray::new(TRAIN_A.to_vec())),
        )]);
        point.write_fields(&mut fields);
        assert!(!fields.contains_key("TrainId"));
        assert!(fields.contains_key("Filter"));
    }
}
