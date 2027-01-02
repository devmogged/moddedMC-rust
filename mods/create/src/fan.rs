//! Create 6.0.10's EncasedFanBlock, AirCurrent and FanProcessing.

use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{Block, CollisionBox, Content, State, UNLOADED_STATE, World},
    entities::{
        ENTITY_ALIVE, ENTITY_FLYING, ENTITY_HANGING, ENTITY_ITEM, ENTITY_PUSH_IGNORED,
        ENTITY_SNEAKING, Entity, EntityChange, SET_MOTION,
    },
    items::Item,
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, ENTITIES, ITEMS, RESOURCES, STACKS, STONE, StateIds, TAGS,
    addon_fan::Catalyst,
    belt_inventory::{self, TransportedItemStack, count},
    kinetics::{FACES, Kind, Kinetics, face_axis, offset, positive},
    processing_recipes::{Process, RecipeBook},
};

pub const ID: &str = "create:encased_fan";
const ROTATIONS: [(i16, i16); 6] = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)];
const FAN_ROTATION_ARGMAX: f32 = 256.0;
const FAN_DISTANCE: usize = 20;
const FAN_PROCESSING_TIME: i32 = 150;
pub(crate) const FAN_BLOCK_CHECK_RATE: u8 = 30;
const ENTITY_SEARCH_COOLDOWN: u8 = 5;

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    ITEMS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .add_item(
            registry,
            &Item {
                id: "create:propeller",
                display_name: "Propeller",
                carrier: "minecraft:paper",
                model: "create:item/propeller",
            },
        )?;
    let properties = DIRECTIONS.map(|face| format!("facing={face}"));
    let states = std::array::from_fn::<_, 6, _>(|face| {
        let (x, y) = ROTATIONS[face];
        State {
            properties: &properties[face],
            physical: STONE,
            model: "create:block/encased_fan/block",
            rotating_model: "",
            x,
            y,
            orientation: crate::relay_orientation(face_axis(face as u8)),
            shape: &[],
        }
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Encased Fan",
            entity: ID,
            item_model: "create:item/encased_fan",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub fn add_states(content: Content, states: &mut StateIds) {
    for (face, name) in DIRECTIONS.iter().enumerate() {
        states.add(
            content,
            ID,
            &format!("facing={name}"),
            Some(Kind::Fan(face as u8)),
        );
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum FanProcessingType {
    Blasting,
    Smoking,
    Haunting,
    Splashing,
    Addon(String),
}

use FanProcessingType::{Blasting, Haunting, Smoking, Splashing};

impl From<String> for FanProcessingType {
    fn from(id: String) -> Self {
        match id.as_str() {
            "create:blasting" | "BLASTING" => Blasting,
            "create:smoking" | "SMOKING" => Smoking,
            "create:haunting" | "HAUNTING" => Haunting,
            "create:splashing" | "SPLASHING" => Splashing,
            _ => Self::Addon(id),
        }
    }
}

impl From<FanProcessingType> for String {
    fn from(kind: FanProcessingType) -> Self {
        match kind {
            Blasting => "create:blasting".into(),
            Smoking => "create:smoking".into(),
            Haunting => "create:haunting".into(),
            Splashing => "create:splashing".into(),
            FanProcessingType::Addon(id) => id,
        }
    }
}

impl FanProcessingType {
    const ALL: [Self; 4] = [Blasting, Smoking, Haunting, Splashing];

    const fn catalyst_tag(&self) -> &'static str {
        match self {
            Blasting => "create:fan_processing_catalysts/blasting",
            Smoking => "create:fan_processing_catalysts/smoking",
            Haunting => "create:fan_processing_catalysts/haunting",
            Splashing => "create:fan_processing_catalysts/splashing",
            Self::Addon(_) => "",
        }
    }

    const fn native_priority(&self) -> i32 {
        match self {
            Blasting => 100,
            Smoking => 200,
            Haunting => 300,
            Splashing => 400,
            Self::Addon(_) => i32::MIN,
        }
    }

    fn process(
        &self,
        recipes: &RecipeBook,
        item: &Value,
        catalyst: Option<&Catalyst>,
    ) -> Option<Vec<Value>> {
        let recipe = match self {
            Splashing => recipes.find(Process::Splashing, item)?,
            Haunting => recipes.find(Process::Haunting, item)?,
            Smoking => recipes.find(Process::Smoking, item)?,
            Self::Addon(id) => {
                return Some(
                    crate::addon_fan::recipe(id, catalyst?, item)?.roll_results(count(item)),
                );
            }
            Blasting => {
                let heat = recipes
                    .find(Process::Smelting, item)
                    .or_else(|| recipes.find(Process::Blasting, item));
                if let Some(recipe) = heat {
                    let smoke = recipes.find(Process::Smoking, item);
                    if smoke.is_none_or(|other| other.first_output() != recipe.first_output()) {
                        return Some(recipe.roll_results(count(item)));
                    }
                } else if is_fire_resistant(item) {
                    return None;
                }
                return Some(Vec::new());
            }
        };
        Some(recipe.roll_results(count(item)))
    }

    fn can_process(&self, recipes: &RecipeBook, item: &Value, catalyst: Option<&Catalyst>) -> bool {
        match self {
            Splashing => recipes.find(Process::Splashing, item).is_some(),
            Haunting => recipes.find(Process::Haunting, item).is_some(),
            Smoking => recipes.find(Process::Smoking, item).is_some(),
            Self::Addon(id) => {
                catalyst.is_some_and(|block| crate::addon_fan::recipe(id, block, item).is_some())
            }
            Blasting => {
                recipes.find(Process::Smelting, item).is_some()
                    || recipes.find(Process::Blasting, item).is_some()
                    || !is_fire_resistant(item)
            }
        }
    }

    fn flags(&self) -> u32 {
        match self {
            Self::Addon(id) => crate::addon_fan::flags(id),
            _ => 0,
        }
    }
}

fn is_fire_resistant(item: &Value) -> bool {
    fastnbt::to_bytes(item).is_ok_and(|bytes| crate::release_armor::fire_resistant(&bytes))
}

const MAX_CATALYST_STATE_CACHE: usize = 4096;

#[derive(Clone)]
struct CachedCatalystState {
    transparent: bool,
    block_kind: Option<FanProcessingType>,
    block_id: Box<str>,
}

#[derive(Default)]
struct Catalysts {
    generation: u64,
    blocks: HashMap<String, Vec<FanProcessingType>>,
    fluids: HashMap<String, FanProcessingType>,
    transparent: HashSet<String>,
    state_cache: HashMap<u32, CachedCatalystState>,
}

static CATALYSTS: Mutex<Option<Catalysts>> = Mutex::new(None);

impl Catalysts {
    fn load(generation: u64) -> Option<Self> {
        let tags = *TAGS.get()?;
        let mut catalysts = Self {
            generation,
            ..Self::default()
        };
        for kind in FanProcessingType::ALL {
            for id in tags
                .values("block", kind.catalyst_tag())
                .unwrap_or_default()
            {
                catalysts.blocks.entry(id).or_default().push(kind.clone());
            }
            for id in tags
                .values("fluid", kind.catalyst_tag())
                .unwrap_or_default()
            {
                catalysts.fluids.insert(id, kind.clone());
            }
        }
        catalysts.transparent.extend(
            tags.values("block", "create:fan_transparent")
                .unwrap_or_default(),
        );
        Some(catalysts)
    }

    fn block_kind(&self, selector: &str) -> Option<FanProcessingType> {
        let (id, properties) = selector
            .strip_suffix(']')
            .and_then(|selector| selector.split_once('['))
            .unwrap_or((selector, ""));
        if matches!(id, "minecraft:campfire" | "minecraft:soul_campfire")
            && properties.split(',').any(|prop| prop == "lit=false")
        {
            return None;
        }
        self.blocks
            .get(id)?
            .iter()
            .filter(|kind| {
                if id != "create:lit_blaze_burner" {
                    return true;
                }
                match kind {
                    FanProcessingType::Smoking => {
                        properties.split(',').any(|p| p == "flame_type=regular")
                    }
                    FanProcessingType::Haunting => {
                        properties.split(',').any(|p| p == "flame_type=soul")
                    }
                    _ => true,
                }
            })
            .max_by_key(|kind| kind.native_priority())
            .cloned()
    }

    fn state_info(&mut self, content: Content, state: u32) -> CachedCatalystState {
        if let Some(cached) = self.state_cache.get(&state) {
            return cached.clone();
        }
        let info = if let Some(selector) = content.describe_state(state) {
            let id = selector.split('[').next().unwrap_or(&selector);
            CachedCatalystState {
                transparent: self.transparent.contains(id),
                block_kind: self.block_kind(&selector),
                block_id: Box::from(id),
            }
        } else {
            CachedCatalystState {
                transparent: false,
                block_kind: None,
                block_id: Box::from(""),
            }
        };
        if self.state_cache.len() >= MAX_CATALYST_STATE_CACHE {
            self.state_cache.clear();
        }
        self.state_cache.insert(state, info.clone());
        info
    }

    fn kind_at_state(
        &mut self,
        world: World<'_>,
        content: Content,
        pos: Pos,
        state: u32,
    ) -> Option<FanProcessingType> {
        let info = self.state_info(content, state);
        let fluid = world
            .with_fluid_id(pos, |id| self.fluids.get(id).cloned())
            .flatten();
        // The original registry checks higher priorities first.
        let native = info
            .block_kind
            .into_iter()
            .chain(fluid)
            .max_by_key(FanProcessingType::native_priority);
        if let Some((id, priority)) = crate::addon_fan::best(world, pos, &info.block_id)
            && native
                .as_ref()
                .is_none_or(|kind| priority > kind.native_priority())
        {
            return Some(FanProcessingType::Addon(id.to_owned()));
        }
        native
    }
}

const DEPTH_TEST_COORDINATES: [[f64; 2]; 5] = [
    [0.25, 0.25],
    [0.25, 0.75],
    [0.5, 0.5],
    [0.75, 0.25],
    [0.75, 0.75],
];

fn find_max_depth(shape: &[CollisionBox], face: u8) -> Option<f64> {
    let axis = usize::from(face_axis(face));
    let u = (axis + 1) % 3;
    let v = (axis + 2) % 3;
    let mut max_depth: f64 = 0.0;
    for [a, b] in DEPTH_TEST_COORDINATES {
        let depth = shape
            .iter()
            .filter(|bnd| bnd.min[u] <= a && a < bnd.max[u] && bnd.min[v] <= b && b < bnd.max[v])
            .map(|bnd| {
                if positive(face) {
                    bnd.min[axis]
                } else {
                    1.0 - bnd.max[axis]
                }
            })
            .reduce(f64::min)?;
        max_depth = max_depth.max(depth);
    }
    Some(max_depth)
}

fn flow_limit(
    world: World<'_>,
    range: f32,
    face: u8,
    positions: &[Pos],
    states: &[u32],
    content: Content,
    catalysts: &mut Catalysts,
) -> f32 {
    for (i, (&pos, &state)) in positions.iter().zip(states).enumerate() {
        if catalysts.state_info(content, state).transparent {
            continue;
        }
        let Some(shape) = world.collision_shape(pos) else {
            return i as f32;
        };
        if matches!(shape.as_slice(), [one] if one.min == [0.0; 3] && one.max == [1.0; 3]) {
            return i as f32;
        }
        if let Some(depth) = find_max_depth(&shape, face) {
            return range.min(i as f32 + depth as f32 + 1.0 / 32.0);
        }
    }
    range
}

/// A Chute inherits the fan's transparent blocks and partial-shape obstruction rule.
pub(crate) fn chute_pull_limit(world: World<'_>, origin: Pos, range: f32) -> f32 {
    const BELOW: u8 = 0;
    let len = range.ceil() as usize;
    let positions: [Pos; 3] = std::array::from_fn(|i| offset(origin, [0, -(i as i32 + 1), 0]));
    let Some(positions) = positions.get(..len) else {
        return 0.0;
    };
    let (Some(content), Some(resources)) = (CONTENT.get(), RESOURCES.get()) else {
        return 0.0;
    };
    let mut states = [UNLOADED_STATE; 3];
    world.read(positions, &mut states[..len]);
    let mut cache = CATALYSTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_catalysts(&mut cache, resources.generation());
    cache.as_mut().map_or(0.0, |cat| {
        flow_limit(
            world,
            range,
            BELOW,
            positions,
            &states[..len],
            *content,
            cat,
        )
    })
}

fn refresh_catalysts(cache: &mut Option<Catalysts>, generation: u64) {
    if cache
        .as_ref()
        .is_none_or(|cache| cache.generation != generation)
    {
        *cache = Catalysts::load(generation);
    }
}

#[derive(Clone, Debug)]
pub struct AirCurrent {
    origin: Pos,
    face: u8,
    pushing: bool,
    distance: f32,
    types: Vec<Option<FanProcessingType>>,
    speed: f32,
    generation: u64,
    block_cooldown: u8,
    entity_cooldown: u8,
    caught_entities: Vec<i32>,
}

impl AirCurrent {
    fn rebuild(
        world: World<'_>,
        origin: Pos,
        face: u8,
        speed: f32,
        content: Content,
        catalysts: &mut Catalysts,
    ) -> Self {
        let range =
            3.0 + (FAN_DISTANCE as f32 - 3.0) * (speed.abs() / FAN_ROTATION_ARGMAX).min(1.0);
        let len = range.ceil() as usize;
        let direction = FACES[usize::from(face)];
        let positions: [Pos; FAN_DISTANCE] =
            std::array::from_fn(|i| offset(origin, direction.map(|axis| axis * (i as i32 + 1))));
        let mut states = [UNLOADED_STATE; FAN_DISTANCE];
        world.read(&positions[..len], &mut states[..len]);
        let distance = flow_limit(
            world,
            range,
            face,
            &positions[..len],
            &states[..len],
            content,
            catalysts,
        );
        let pushing = speed.is_sign_positive() == positive(face);
        let mut types: Vec<_> = states[..distance.ceil() as usize]
            .iter()
            .zip(positions)
            .map(|(&state, pos)| catalysts.kind_at_state(world, content, pos, state))
            .collect();
        if !pushing {
            types.reverse();
        }
        let mut active = None;
        for kind in &mut types {
            active = kind.clone().or(active);
            *kind = active.clone();
        }
        if !pushing {
            types.reverse();
        }
        Self {
            origin,
            face,
            pushing,
            distance,
            types,
            speed,
            generation: catalysts.generation,
            block_cooldown: FAN_BLOCK_CHECK_RATE,
            entity_cooldown: 0,
            caught_entities: Vec::new(),
        }
    }

    fn kind_at(&self, distance: f64) -> Option<FanProcessingType> {
        if !(0.0..=f64::from(self.distance)).contains(&distance) {
            return None;
        }
        let index = if self.pushing {
            (distance.ceil() as usize).saturating_sub(1)
        } else {
            (distance.floor() as usize).min(self.types.len().saturating_sub(1))
        };
        self.types.get(index).cloned().flatten()
    }

    /// CMR's released lookup searches back from the handler for pushing
    /// currents, and from the fan outward for pulling currents. Use live
    /// blocks, not the propagated processing type alone.
    fn catalyst(
        &self,
        world: World<'_>,
        kind: &FanProcessingType,
        distance: f64,
    ) -> Option<Catalyst> {
        let FanProcessingType::Addon(id) = kind else {
            return None;
        };
        let max = self.distance.ceil() as i32;
        let direction = FACES[usize::from(self.face)];
        let content = CONTENT.get()?;
        let scan = |i: i32| {
            let pos = offset(self.origin, direction.map(|step| step * i));
            let mut state = [UNLOADED_STATE];
            world.read(&[pos], &mut state).then_some(())?;
            let selector = content.describe_state(state[0])?;
            let block = selector.split('[').next()?;
            let catalyst = Catalyst::at(world, pos, block);
            crate::addon_fan::is_valid(id, &catalyst).then_some(catalyst)
        };
        if self.pushing {
            scan(0).or_else(|| (1..=(distance as i32).min(max)).rev().find_map(scan))
        } else {
            (0..max).find_map(scan)
        }
    }

    fn tick_entities(&mut self, world: World<'_>, recipes: &RecipeBook) {
        let Some(&entities) = ENTITIES.get() else {
            return;
        };
        if self.distance < 0.25 {
            return;
        }
        let axis = usize::from(face_axis(self.face));
        let direction = FACES[usize::from(self.face)].map(f64::from);
        let center =
            [self.origin.x, self.origin.y, self.origin.z].map(|coord| f64::from(coord) + 0.5);
        let near = center[axis] + direction[axis] * 0.5;
        let far = near + direction[axis] * f64::from(self.distance);
        let mut min = center.map(|c| c - 0.5);
        let mut max = center.map(|c| c + 0.5);
        min[axis] = near.min(far);
        max[axis] = near.max(far);
        if self.entity_cooldown == 0 {
            self.caught_entities = entities.entities_matching(
                world,
                min,
                max,
                0,
                ENTITY_HANGING | ENTITY_PUSH_IGNORED,
            );
            self.entity_cooldown = ENTITY_SEARCH_COOLDOWN;
        } else {
            self.entity_cooldown -= 1;
        }
        let mut caught = std::mem::take(&mut self.caught_entities);
        caught.retain(|&id| {
            entities
                .with_entity(world, id, |entity| {
                    let flags = entity.flags();
                    if flags & ENTITY_ALIVE == 0 || flags & ENTITY_FLYING != 0 {
                        return false;
                    }
                    if entity.body().is_none_or(|body| {
                        (0..3).any(|i| body.max[i] <= min[i] || body.min[i] >= max[i])
                    }) {
                        return false;
                    }
                    let Some(view) = entity.view() else {
                        return false;
                    };
                    let from_center =
                        std::array::from_fn::<_, 3, _>(|i| view.position[i] - center[i]);
                    let radius = from_center.iter().map(|x| x * x).sum::<f64>().sqrt();
                    if radius == 0.0 {
                        return true;
                    }
                    let sneak = if flags & ENTITY_SNEAKING == 0 {
                        512.0
                    } else {
                        4096.0
                    };
                    let acceleration = (f64::from(self.speed.abs() / sneak)
                        / (radius / f64::from(self.distance)))
                        as f32;
                    let motion = std::array::from_fn(|i| {
                        let target = if self.pushing {
                            direction[i]
                        } else {
                            -direction[i]
                        } * f64::from(acceleration);
                        view.motion[i] + (target - view.motion[i]).clamp(-5.0, 5.0) * 0.125
                    });
                    entity.change(&EntityChange {
                        mask: SET_MOTION,
                        motion,
                        ..EntityChange::default()
                    });
                    entity.reset_fall_distance();
                    if view.kind & ENTITY_ITEM != 0
                        && let Some(kind) =
                            self.kind_at((view.position[axis] - near) * direction[axis])
                    {
                        let distance = (view.position[axis] - near) * direction[axis];
                        let catalyst = || self.catalyst(world, &kind, distance);
                        process_entity(entity, &kind, recipes, catalyst, motion);
                    }
                    true
                })
                .unwrap_or(false)
        });
        self.caught_entities = caught;
    }
}

const fn processing_time(count: i32) -> i32 {
    FAN_PROCESSING_TIME * ((count - 1) / 16 + 1) + 1
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct EntityFanProcessing {
    #[serde(default)]
    create_data: EntityCreateData,
    #[serde(flatten)]
    other: HashMap<String, Value>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct EntityCreateData {
    processing: Option<EntityProcessingTimer>,
    #[serde(flatten)]
    other: HashMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct EntityProcessingTimer {
    #[serde(rename = "Type")]
    kind: FanProcessingType,
    time: i32,
}

fn process_entity(
    entity: Entity<'_>,
    kind: &FanProcessingType,
    recipes: &RecipeBook,
    catalyst: impl Fn() -> Option<Catalyst>,
    motion: [f64; 3],
) {
    let Some(stacks) = STACKS.get() else { return };
    let Some((source, item)) = stacks.entity_stack(entity).and_then(|bytes| {
        let item = fastnbt::from_bytes::<Value>(&bytes).ok()?;
        Some((bytes, item))
    }) else {
        return;
    };
    let mut data = entity
        .data("create")
        .and_then(|bytes| fastnbt::from_bytes::<EntityFanProcessing>(&bytes).ok())
        .unwrap_or_default();
    let old = data
        .create_data
        .processing
        .as_ref()
        .filter(|timer| &timer.kind == kind);
    let time = match old {
        Some(timer) if timer.time >= 0 => timer.time,
        Some(_) => return,
        None if kind.can_process(recipes, &item, catalyst().as_ref()) => {
            processing_time(count(&item))
        }
        None => return,
    } - 1;
    // The released add-on mixin runs before Create's normal entity pass.
    // The latter still decrements the same timer, but cannot produce output
    // for the custom processing type.
    let (saved_time, complete) = entity_timer_step(time, kind.flags());
    data.create_data.processing = Some(EntityProcessingTimer {
        kind: kind.clone(),
        time: saved_time,
    });
    let Ok(timer_bytes) = fastnbt::to_bytes(&data) else {
        return;
    };
    if !complete {
        entity.set_data("create", &timer_bytes);
        return;
    }
    let Some(products) = kind.process(recipes, &item, catalyst().as_ref()) else {
        entity.set_data("create", &timer_bytes);
        return;
    };
    let Ok(products) = products
        .iter()
        .map(fastnbt::to_bytes)
        .collect::<Result<Vec<_>, _>>()
    else {
        return;
    };
    let Ok(outputs) = moddedmc_api::stacks::require_ground_item_outputs() else {
        return;
    };
    let mut products = products.iter().map(Vec::as_slice);
    let first = products.next().unwrap_or_default();
    let drops: Vec<_> = products.map(|product| (product, motion)).collect();
    // Settle the first output in the original live entity with every remaining
    // drop from one exact source stack. Keep the release's completed timer
    // marker on the source, even if the host refuses this single payout.
    // Timer metadata itself is not part of the host output transaction.
    if entity.set_data("create", &timer_bytes) {
        outputs.replace(entity, &source, first, &drops);
    }
}

fn entity_timer_step(after_custom: i32, flags: u32) -> (i32, bool) {
    let saved = if flags & moddedmc_api::services::create_fan::DOUBLE_TICK != 0 && after_custom >= 0
    {
        after_custom - 1
    } else {
        after_custom
    };
    (saved, after_custom == 0)
}

/// Native Create handles transport before the add-on mixin. The extra
/// decrement occurs before the custom pass; if it reaches -1, the mixin
/// clears the timer and attempts a fresh match.
fn transport_timer_step(time: i32, flags: u32) -> (i32, bool, bool) {
    use moddedmc_api::services::create_fan::{DOUBLE_TICK, RETRY_TRANSPORT};
    let time = if flags & DOUBLE_TICK != 0 && time >= 0 {
        time - 1
    } else {
        time
    };
    if time == -1 {
        return (time, false, flags & RETRY_TRANSPORT != 0);
    }
    (time - 1, time == 0, false)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TransportedFanProcessing {
    #[serde(rename = "FanProcessingType")]
    kind: FanProcessingType,
    #[serde(rename = "FanProcessingTime")]
    time: i32,
}

/// A result of None may still change the serialized timer.
pub fn process_transported(
    kind: &FanProcessingType,
    recipes: &RecipeBook,
    catalyst: impl Fn() -> Option<Catalyst>,
    item: &mut TransportedItemStack,
) -> Option<Vec<Value>> {
    let flags = kind.flags();
    if let Some(timer) = item
        .fan_processing
        .as_mut()
        .filter(|timer| &timer.kind == kind)
    {
        let (time, complete, retry) = transport_timer_step(timer.time, flags);
        timer.time = time;
        if !retry {
            return complete
                .then(|| kind.process(recipes, &item.item, catalyst().as_ref()))
                .flatten();
        }
    }
    item.fan_processing = Some(TransportedFanProcessing {
        kind: kind.clone(),
        time: if kind.can_process(recipes, &item.item, catalyst().as_ref()) {
            processing_time(count(&item.item))
        } else {
            -1
        },
    });
    None
}

pub fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    if !kinetics.has_kind(crate::kinetics::KindBucket::Fan) {
        return;
    }
    let (Some(recipes), Some(content), Some(resources)) = (
        crate::processing_recipes::current(),
        CONTENT.get(),
        RESOURCES.get(),
    ) else {
        return;
    };
    let mut catalysts = CATALYSTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    refresh_catalysts(&mut catalysts, resources.generation());
    let Some(catalysts) = catalysts.as_mut() else {
        return;
    };
    let fans = kinetics.take_positions_of(crate::kinetics::KindBucket::Fan);
    for &origin in &fans {
        let Some(be) = kinetics.get_mut(origin) else {
            continue;
        };
        let Kind::Fan(face) = be.kind else { continue };
        let speed = be.get_speed();
        if speed == 0.0 {
            be.fan = None;
            continue;
        }
        let mut flow = be
            .fan
            .take()
            .filter(|flow| {
                flow.speed == speed
                    && flow.face == face
                    && flow.generation == catalysts.generation
                    && flow.block_cooldown > 0
            })
            .unwrap_or_else(|| {
                Box::new(AirCurrent::rebuild(
                    world, origin, face, speed, *content, catalysts,
                ))
            });
        flow.block_cooldown -= 1;
        flow.tick_entities(world, &recipes);
        for i in 1..=flow.types.len() {
            let here = offset(origin, FACES[usize::from(face)].map(|step| step * i as i32));
            let segment = flow.kind_at(i as f64 - 1.0);
            for below in 0..=i32::from(face_axis(face) != 1) {
                let pos = offset(here, [0, -below, 0]);
                let depot = kinetics
                    .depots
                    .get(&pos)
                    .is_some_and(|d| d.has_fan_processable_item());
                let belt = belt_inventory::has_fan_processable_item(kinetics, pos);
                if !depot && !belt {
                    continue;
                }
                let mut state = [UNLOADED_STATE];
                world.read(&[pos], &mut state);
                let Some(kind) = catalysts
                    .kind_at_state(world, *content, pos, state[0])
                    .or_else(|| segment.clone())
                else {
                    continue;
                };
                let catalyst = || flow.catalyst(world, &kind, i as f64);
                if depot && let Some(depot) = kinetics.depots.get_mut(&pos) {
                    depot.fan_process(world, pos, &kind, &recipes, &catalyst);
                }
                if belt {
                    belt_inventory::fan_process(world, kinetics, pos, &kind, &recipes, &catalyst);
                }
            }
        }
        if let Some(be) = kinetics.get_mut(origin) {
            be.fan = Some(flow);
        }
    }
    kinetics.recycle_positions(fans);
}
