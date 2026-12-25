//! Create 6.0.10's CrushingWheelBlock and CrushingWheelControllerBlockEntity.

mod visual;
pub(crate) use visual::WheelDisplay;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{
        self, Block, BlockUpdate, Content, ContentEvent, Difficulty, EntitySnapshot, ShapeBox,
        State, World,
    },
    entities::{
        self, ENTITY_ALIVE, ENTITY_ITEM, ENTITY_LIVING, ENTITY_PLAYER, ENTITY_SNEAKING, Entity,
        EntityChange, SET_MOTION, StuckMovement,
    },
    items::Item,
    mobs::{self, Mobs},
    services::{
        self,
        create_crusher_kills::{Killed, NAME, Table, VERSION},
    },
};
use serde::{Deserialize, Serialize};

use crate::{
    AXES, CRAFTING, DIRECTIONS, ENTITIES, ITEMS, STACKS, STONE, StateIds,
    belt_inventory::{self, TransportedItemStack, count, with_count},
    kinetics::{FACES, Kind, Kinetics, face_axis, offset, positive},
    millstone::InventoryData,
    processing_recipes::{Process, Recipe, RecipeBook, add_product},
};

pub const ID: &str = "create:crushing_wheel";
const CONTROLLER: &str = crate::release_machine_owners::CRUSHING_WHEEL_CONTROLLER[0];
const DOWN: u8 = 0;
const UP: u8 = 1;
const SLOTS: usize = 32;
const NO_RECIPE_TIME: f32 = 100.0;
/// CKinetics `crushingDamage` default.
const CRUSHING_DAMAGE: f32 = 4.0;
const CRUSH: &str = crate::release_damage_keys::CRUSH;
const CREATIVE: i32 = 1;

static MOBS: OnceLock<Mobs> = OnceLock::new();
static STUCK: OnceLock<StuckMovement> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = MOBS.set(mobs::require()?);
    let _ = STUCK.set(entities::require_stuck_movement()?);
    Ok(())
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let props = AXES.map(|axis| format!("axis={axis}"));
    let states = std::array::from_fn::<_, 3, _>(|axis| State {
        properties: &props[axis],
        physical: STONE,
        // A small stock-client axle fits inside the rotating release mesh.
        // The old cube masked the released spokes and end plates.
        model: "create:block/moddedmc/crusher/axle_fallback",
        rotating_model: "",
        x: if axis == 1 { 0 } else { 90 },
        y: if axis == 0 { 90 } else { 0 },
        orientation: crate::relay_orientation(axis as u8),
        shape: &[],
    });
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Crushing Wheel",
            entity: ID,
            item_model: "create:block/moddedmc/mesh_item/crushing_wheel",
            states: &states,
        },
        Some(crate::placed_state),
    )?;
    let rows: [(String, [ShapeBox; 1]); 12] = std::array::from_fn(|i| {
        let face = (i / 2) as u8;
        let mut min = [0; 3];
        let mut max = [16; 3];
        if positive(face) {
            min[usize::from(face_axis(face))] = 3;
        } else {
            max[usize::from(face_axis(face))] = 13;
        }
        (
            format!(
                "facing={},valid={}",
                DIRECTIONS[usize::from(face)],
                i % 2 != 0
            ),
            [ShapeBox { min, max }],
        )
    });
    let states = rows.each_ref().map(|(properties, shape)| State {
        properties,
        physical: "minecraft:structure_void",
        model: "moddedmc:block/empty",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0.0, 0.0, 0.0, 1.0],
        shape,
    });
    content.add_block(
        registry,
        &Block {
            id: CONTROLLER,
            display_name: "Crushing Wheel Controller",
            entity: CONTROLLER,
            item_model: "",
            states: &states,
        },
        None,
    )?;
    let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (path, name) in [
        ("cinder_flour", "Cinder Flour"),
        ("copper_nugget", "Copper Nugget"),
        ("crushed_raw_aluminum", "Crushed Raw Aluminum"),
        ("crushed_raw_copper", "Crushed Raw Copper"),
        ("crushed_raw_gold", "Crushed Raw Gold"),
        ("crushed_raw_iron", "Crushed Raw Iron"),
        ("crushed_raw_lead", "Crushed Raw Lead"),
        ("crushed_raw_nickel", "Crushed Raw Nickel"),
        ("crushed_raw_osmium", "Crushed Raw Osmium"),
        ("crushed_raw_platinum", "Crushed Raw Platinum"),
        ("crushed_raw_quicksilver", "Crushed Raw Quicksilver"),
        ("crushed_raw_silver", "Crushed Raw Silver"),
        ("crushed_raw_tin", "Crushed Raw Tin"),
        ("crushed_raw_uranium", "Crushed Raw Uranium"),
        ("crushed_raw_zinc", "Crushed Raw Zinc"),
        ("powdered_obsidian", "Powdered Obsidian"),
        ("zinc_nugget", "Zinc Nugget"),
        ("dough", "Dough"),
    ] {
        items.add_item(
            registry,
            &Item {
                id: &format!("create:{path}"),
                display_name: name,
                carrier: "minecraft:paper",
                model: &format!("create:item/{path}"),
            },
        )?;
    }
    Ok(())
}

pub fn add_states(content: Content, states: &mut StateIds) {
    for (axis, name) in AXES.iter().enumerate() {
        states.add(
            content,
            ID,
            &format!("axis={name}"),
            Some(Kind::Wheel(axis as u8)),
        );
    }
    for (face, name) in DIRECTIONS.iter().enumerate() {
        for valid in [false, true] {
            let properties = format!("facing={name},valid={valid}");
            states.add(content, CONTROLLER, &properties, None);
            if let Some(state) = states.lookup(&format!("{CONTROLLER}[{properties}]")) {
                states
                    .crusher_controllers
                    .insert(state, (face as u8, valid));
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Controller {
    facing: u8,
    speed: f32,
    contents: [Option<Value>; SLOTS],
    remaining_time: f32,
    applied_recipe: bool,
    processing_entity: Option<i32>,
    dirty: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct ControllerData {
    speed: f32,
    inventory: ProcessingInventory,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
struct ProcessingInventory {
    #[serde(flatten)]
    slots: InventoryData,
    processing_time: f32,
    recipe_time: f32,
    applied_recipe: bool,
}

impl Controller {
    fn load(world: World<'_>, pos: Pos, facing: u8) -> Self {
        let mut controller = Self {
            facing,
            speed: 0.0,
            contents: std::array::from_fn(|_| None),
            remaining_time: 0.0,
            applied_recipe: false,
            processing_entity: None,
            dirty: true,
        };
        if let Some(saved) = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes::<ControllerData>(&bytes).ok())
        {
            controller.speed = saved.speed;
            controller.contents = saved.inventory.slots.load();
            controller.remaining_time = saved.inventory.processing_time;
            controller.applied_recipe = saved.inventory.applied_recipe;
        }
        controller
    }

    fn saved(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&ControllerData {
            speed: self.speed,
            inventory: ProcessingInventory {
                slots: InventoryData::save(&self.contents),
                processing_time: self.remaining_time,
                recipe_time: 0.0,
                applied_recipe: self.applied_recipe,
            },
        })
        .ok()
    }

    fn save(&self, world: World<'_>, pos: Pos) -> bool {
        self.saved()
            .is_some_and(|bytes| world.set_entity(pos, &bytes))
    }

    pub(crate) fn prepare_basin_arrival(
        &self,
        facing: u8,
        before: &EntitySnapshot,
        item: &Value,
    ) -> Option<(i32, Vec<u8>, Self)> {
        if self.facing != facing || self.dirty || self.occupied() {
            return None;
        }
        let saved = fastnbt::from_bytes::<ControllerData>(&before.nbt).ok()?;
        if saved
            .inventory
            .slots
            .load::<SLOTS>()
            .iter()
            .any(Option::is_some)
        {
            return None;
        }
        let recipes = crate::processing_recipes::current()?;
        let accepted = count(item).min(crate::millstone::max_count(item));
        if accepted <= 0 {
            return None;
        }
        let mut next = self.clone();
        next.item_inserted(with_count(item, accepted), &recipes);
        // The ordinary save patches custom fields; a whole-cell settlement
        // requires the snapshotted entity identity, coordinates and other fields.
        let mut fields = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt).ok()?;
        let updates = fastnbt::from_bytes::<HashMap<String, Value>>(&next.saved()?).ok()?;
        fields.extend(updates);
        let replacement = fastnbt::to_bytes(&fields).ok()?;
        next.dirty = false; // The returned replacement persists the input.
        Some((accepted, replacement, next))
    }

    fn occupied(&self) -> bool {
        self.processing_entity.is_some() || self.contents.iter().any(Option::is_some)
    }

    fn item_inserted(&mut self, item: Value, recipes: &RecipeBook) {
        self.remaining_time =
            find_recipe(recipes, &item).map_or(NO_RECIPE_TIME, |recipe| recipe.duration as f32);
        self.applied_recipe = false;
        self.contents[0] = Some(item);
        self.dirty = true;
    }

    fn apply_recipe(&mut self, recipes: &RecipeBook) {
        if let Some(input) = self.contents[0].take()
            && let Some(recipe) = find_recipe(recipes, &input)
        {
            // ProcessingInventory.clear() also clears the timer before the output slots are filled.
            self.remaining_time = 0.0;
            let mut products = recipe.roll_results(count(&input));
            // Release 6.0.10 applies the crafting remainder to the original
            // intake stack once, after rolling the recipe for each input.
            if let Some((remaining, max)) = fastnbt::to_bytes(&input).ok().and_then(|bytes| {
                let remaining = CRAFTING.get()?.remainder(&bytes)?;
                let max = STACKS.get()?.info(&remaining)?.max_count.max(1);
                Some((
                    fastnbt::from_bytes(&remaining).ok()?,
                    i32::try_from(max).ok()?,
                ))
            }) {
                let _ = add_product(&mut products, &remaining, max, usize::MAX);
            }
            for (slot, item) in self.contents[1..].iter_mut().zip(products) {
                *slot = Some(item);
            }
        }
        self.applied_recipe = true;
        self.dirty = true;
    }

    fn tick_inventory(
        &mut self,
        world: World<'_>,
        kinetics: &mut Kinetics,
        pos: Pos,
        recipes: &RecipeBook,
    ) {
        let input = self.contents[0].as_ref().map_or(1, count);
        let divisor = if self.applied_recipe {
            1.0
        } else {
            (input as f32).log2()
        };
        self.remaining_time -= (self.speed * 4.0 / divisor).clamp(0.25, 20.0);
        self.dirty = true;
        if self.remaining_time < 20.0 && !self.applied_recipe {
            self.apply_recipe(recipes);
            return;
        }
        if self.remaining_time > 0.0 {
            return;
        }
        self.remaining_time = 0.0;
        let below = offset(pos, FACES[usize::from(DOWN)]);
        let target = if self.facing < 2 {
            below
        } else {
            offset(below, FACES[usize::from(self.facing)])
        };
        for slot in self.contents.iter_mut().filter(|slot| slot.is_some()) {
            let Some(item) = slot.as_ref() else { continue };
            if self.facing != UP
                && let Some(accepted) = crate::basin::insert(world, target, item, false)
            {
                // BasinBlockEntity registers DirectBeltInputBehaviour. An
                // occupied Basin is a refused insert, not a ground-drop route.
                let remaining = count(item) - accepted;
                *slot = (remaining > 0).then(|| with_count(item, remaining));
                continue;
            }
            let transported = TransportedItemStack::new(item.clone());
            if self.facing != UP
                && (kinetics.depots.contains_key(&target)
                    || kinetics.chutes.entries.contains_key(&target)
                    || matches!(kinetics.kind(target), Some(Kind::Belt(_) | Kind::Millstone)))
            {
                let accepted = if matches!(kinetics.kind(target), Some(Kind::Belt(_))) {
                    if belt_inventory::try_inserting_from_side(
                        world,
                        kinetics,
                        None,
                        target,
                        &transported,
                        self.facing,
                        false,
                    ) {
                        count(item)
                    } else {
                        0
                    }
                } else {
                    crate::funnel::insert(world, kinetics, target, self.facing, &transported, false)
                };
                let remaining = count(item) - accepted;
                *slot = (remaining > 0).then(|| with_count(item, remaining));
            } else if eject(world, pos, self.facing, item, true) {
                *slot = None;
            }
        }
    }

    /// The non-item branch of `CrushingWheelControllerBlockEntity.tick`.
    fn crush_entity(
        &self,
        entity: Entity<'_>,
        position: [f64; 3],
        midpoint: [f64; 3],
        axis: usize,
        sign: f64,
    ) -> Option<u32> {
        let offset = sign as f32;
        let sneaking = entity.flags() & ENTITY_SNEAKING != 0;
        let pull = |i: usize| {
            if sneaking {
                0.0
            } else {
                (midpoint[i] - position[i]) / 2.0
            }
        };
        let movement = f64::from((-self.speed).max(-0.5) * -offset);
        let mut motion = [pull(0), 0.0, pull(2)];
        motion[axis] = movement;
        entity.change(&EntityChange {
            mask: SET_MOTION,
            motion,
            ..EntityChange::default()
        });
        let mut out = midpoint;
        out[axis] += f64::from(0.55f32 * offset) + f64::from(0.5f32 * offset);
        // Create moves a living entity out before a hit that would kill it, so its drops land
        // at the output. `hurtTime` isn't exposed; a hit it would block reports false instead.
        let lethal = MOBS
            .get()
            .and_then(|mobs| mobs.health(entity))
            .is_some_and(|(health, _)| health - CRUSHING_DAMAGE <= 0.0);
        if lethal {
            entity.set_position(out);
        }
        let hurt = entity.hurt(CRUSH, CRUSHING_DAMAGE);
        if entity.flags() & ENTITY_ALIVE == 0 {
            entity.set_position(out);
            let living = entity
                .view()
                .is_some_and(|view| view.kind & ENTITY_LIVING != 0);
            return living.then(|| {
                crate::EFFECTS
                    .get()
                    .map_or(0, |effects| effects.mob_experience_reward(entity))
            });
        }
        if lethal && !hurt {
            entity.set_position(position);
        }
        None
    }

    fn tick_entity(&mut self, world: World<'_>, pos: Pos, id: i32, recipes: &RecipeBook) {
        let (Some(&entities), Some(&stacks)) = (ENTITIES.get(), STACKS.get()) else {
            return;
        };
        let midpoint = center(pos);
        let axis = usize::from(face_axis(self.facing));
        let sign = f64::from(FACES[usize::from(self.facing)][axis]);
        let mut killed = None;
        let active = entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else {
                return false;
            };
            if entity.flags() & ENTITY_ALIVE == 0
                || (0..3).any(|i| (view.position[i] - midpoint[i]).abs() > 1.0)
            {
                return false;
            }
            if view.kind & ENTITY_ITEM == 0 {
                killed = self.crush_entity(entity, view.position, midpoint, axis, sign);
                return true;
            }
            if (view.position[axis] - (midpoint[axis] - 0.25)) * sign <= 0.0 {
                let Some(item) = stacks
                    .entity_stack(entity)
                    .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
                else {
                    return false;
                };
                if stacks.set_entity_stack(entity, &[]) {
                    self.item_inserted(item, recipes);
                }
                return false;
            }
            // shortcut: move only the captured item through the controller until collision can exclude that entity.
            let mut step = view.position;
            for i in [0, 2] {
                step[i] += (midpoint[i] - step[i]) * 0.125;
            }
            step[axis] = view.position[axis] - sign * f64::from(self.speed.min(0.5)) * 0.05;
            entity.change(&EntityChange {
                mask: SET_MOTION,
                motion: [0.0; 3],
                ..EntityChange::default()
            });
            entity.set_position(step);
            true
        });
        if active != Some(true) {
            self.processing_entity = None;
        }
        if let Some(experience) = killed {
            // Observers may eject stacks, so they run after the entity borrow ends.
            for observer in kill_observers() {
                // SAFETY: the world is borrowed for this synchronous call.
                unsafe { observer(world.as_raw(), pos, self.facing, experience) };
            }
        }
    }
}

static KILL_OBSERVERS: Mutex<Vec<Killed>> = Mutex::new(Vec::new());
static KILL_TABLE: Table = Table {
    size: size_of::<Table>(),
    observe,
    eject: eject_from,
};

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the service table has process lifetime.
    unsafe { host.publish(registry, NAME, VERSION, (&raw const KILL_TABLE).cast()) }
}

fn kill_observers() -> Vec<Killed> {
    KILL_OBSERVERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

unsafe extern "C" fn observe(killed: Killed) -> bool {
    std::panic::catch_unwind(|| {
        KILL_OBSERVERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(killed);
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn eject_from(raw: abi::WorldRef, pos: Pos, facing: u8, stack: abi::Str) -> bool {
    crate::addon_kinetics::guarded(raw, |world| {
        // SAFETY: the caller lends the stack for this call.
        let Ok(item) = fastnbt::from_bytes::<Value>(unsafe { stack.bytes() }) else {
            return false;
        };
        usize::from(facing) < FACES.len() && eject(world, pos, facing, &item, true)
    })
}

fn find_recipe<'a>(recipes: &'a RecipeBook, item: &Value) -> Option<&'a Recipe> {
    recipes
        .find(Process::Crushing, item)
        .or_else(|| recipes.find(Process::Milling, item))
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

fn eject(world: World<'_>, pos: Pos, facing: u8, item: &Value, bypass: bool) -> bool {
    let (Some(&stacks), Ok(bytes)) = (STACKS.get(), fastnbt::to_bytes(item)) else {
        return false;
    };
    let direction = FACES[usize::from(facing)].map(f64::from);
    let mid = center(pos);
    let position = std::array::from_fn(|axis| mid[axis] + f64::from(0.55f32) * direction[axis]);
    let motion = [
        direction[0] * 0.25,
        direction[1].max(0.0) * 0.5,
        direction[2] * 0.25,
    ];
    let Some(id) = stacks.spawn(world, position, motion, &bytes) else {
        return false;
    };
    if bypass
        && let Some(&entities) = ENTITIES.get()
        && let Ok(data) = fastnbt::to_bytes(&BypassCrushingWheel::new(pos))
    {
        entities.with_entity(world, id, |entity| {
            entity.set_data("create_crushing_wheel", &data)
        });
    }
    true
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct BypassCrushingWheel {
    #[serde(rename = "BypassCrushingWheel")]
    position: [i32; 3],
}

impl BypassCrushingWheel {
    const fn new(pos: Pos) -> Self {
        Self {
            position: [pos.x, pos.y, pos.z],
        }
    }
}

pub fn entity_inside(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    state: u32,
    entity: Entity<'_>,
) {
    let Some(controller) = kinetics.crushers.get_mut(&pos) else {
        return;
    };
    check_entity_for_processing(world, controller, pos, entity);
    if controller.processing_entity == Some(entity.id())
        && let Some(stuck) = STUCK.get()
    {
        let axis = usize::from(face_axis(controller.facing));
        let multiplier = std::array::from_fn(|i| if i == axis { f64::from(0.05f32) } else { 0.25 });
        stuck.apply(entity, state, multiplier);
    }
}

fn check_entity_for_processing(
    world: World<'_>,
    controller: &mut Controller,
    pos: Pos,
    entity: Entity<'_>,
) {
    if controller.speed == 0.0 || entity.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    if entity
        .data("create_crushing_wheel")
        .and_then(|bytes| fastnbt::from_bytes::<BypassCrushingWheel>(&bytes).ok())
        .is_some_and(|data| data == BypassCrushingWheel::new(pos))
    {
        return;
    }
    if controller.occupied() {
        return;
    }
    if entity
        .view()
        .is_some_and(|view| view.kind & ENTITY_PLAYER != 0)
        && (MOBS.get().and_then(|mobs| mobs.game_mode(entity)) == Some(CREATIVE)
            || world.difficulty() == Some(Difficulty::Peaceful))
    {
        return;
    }
    controller.processing_entity = Some(entity.id());
}

fn accepts_direction(facing: u8, side: u8) -> bool {
    facing == DOWN || facing == side
}

pub fn is_controller(kinetics: &Kinetics, pos: Pos, side: u8) -> bool {
    kinetics
        .crushers
        .get(&pos)
        .is_some_and(|controller| accepts_direction(controller.facing, side))
}

pub(crate) fn basin_intake_facing(states: &StateIds, state: u32, side: u8) -> Option<u8> {
    let (facing, _) = *states.crusher_controllers.get(&state)?;
    accepts_direction(facing, side).then_some(facing)
}

pub fn insert(kinetics: &mut Kinetics, pos: Pos, item: &Value, simulate: bool) -> i32 {
    let Some(controller) = kinetics.crushers.get_mut(&pos) else {
        return 0;
    };
    if controller.occupied() {
        return 0;
    }
    let Some(recipes) = crate::processing_recipes::current() else {
        return 0;
    };
    let amount = count(item).min(crate::millstone::max_count(item));
    if !simulate && amount > 0 {
        controller.item_inserted(with_count(item, amount), &recipes);
    }
    amount
}

pub fn event(world: World<'_>, states: &StateIds, kinetics: &mut Kinetics, event: &ContentEvent) {
    let pos = event.position;
    if !kinetics.crusher_wheel_displays.is_empty()
        && (event.reason == content::UNLOADED
            || !matches!(states.kind(event.state), Some(Kind::Wheel(_))))
        && let Some(mut display) = kinetics.crusher_wheel_displays.remove(&pos)
    {
        display.clear(world);
    }
    match event.reason {
        content::STATE_CHANGED
            if let Some(Kind::Wheel(axis)) = states.kind(event.previous)
                && states.kind(event.state) != Some(Kind::Wheel(axis)) =>
        {
            if let Some(&air) = states.vanilla.get("minecraft:air") {
                for (face, step) in FACES.into_iter().enumerate() {
                    if face_axis(face as u8) == axis {
                        continue;
                    }
                    let position = offset(pos, step);
                    let mut block = [content::UNLOADED_STATE];
                    world.read(&[position], &mut block);
                    if states.crusher_controllers.contains_key(&block[0]) {
                        world.write(&[BlockUpdate {
                            position,
                            state: air,
                            flags: content::UPDATE_ALL,
                        }]);
                    }
                }
            }
        }
        content::UNLOADED => {
            kinetics.crushers.remove(&pos);
        }
        content::LOADED if let Some(&(face, _)) = states.crusher_controllers.get(&event.state) => {
            kinetics
                .crushers
                .insert(pos, Controller::load(world, pos, face));
        }
        content::STATE_CHANGED
            if !states.crusher_controllers.contains_key(&event.state)
                && let Some(controller) = kinetics.crushers.remove(&pos) =>
        {
            for item in controller.contents.into_iter().flatten() {
                eject(world, pos, UP, &item, false);
            }
        }
        _ => {}
    }
}

fn flow_direction(axis: u8, side: u8, speed: f32) -> u8 {
    let mut a = [0; 3];
    let mut b = [0; 3];
    a[usize::from(axis)] = if speed > 0.0 { 1 } else { -1 };
    b[usize::from(face_axis(side))] = if positive(side) { 1 } else { -1 };
    let cross =
        std::array::from_fn(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]);
    FACES
        .iter()
        .position(|&f| f == cross)
        .map_or(DOWN, |face| face as u8)
}

fn sync_controllers(world: World<'_>, states: &StateIds, kinetics: &mut Kinetics, time: u64) {
    if !kinetics.has_kind(crate::kinetics::KindBucket::Wheel) {
        return;
    }
    let wheels = kinetics.take_positions_of(crate::kinetics::KindBucket::Wheel);
    let mut seen = std::collections::HashSet::new();
    for &wheel in &wheels {
        let Some(be) = kinetics.get(wheel) else {
            continue;
        };
        let Kind::Wheel(axis) = be.kind else { continue };
        let speed = be.get_speed();
        if crate::DISPLAYS.get().is_some() {
            kinetics
                .crusher_wheel_displays
                .entry(wheel)
                .or_default()
                .tick(world, wheel, axis, speed, time);
        }
        for (side, step) in FACES.into_iter().enumerate() {
            let side = side as u8;
            if face_axis(side) == axis {
                continue;
            }
            let pos = offset(wheel, step);
            let other = offset(pos, step);
            let pair = kinetics
                .get(other)
                .filter(|be| be.kind == Kind::Wheel(axis));
            let Some(pair) = pair else { continue };
            if !seen.insert(pos) {
                continue;
            }
            let mut blocks = [content::UNLOADED_STATE];
            world.read(&[pos], &mut blocks);
            let existing = states.crusher_controllers.get(&blocks[0]).copied();
            if existing.is_none() && !states.replaceable.contains(&blocks[0]) {
                continue;
            }
            let other_speed = pair.get_speed();
            let valid = speed * other_speed < 0.0;
            let face = if valid {
                flow_direction(axis, side, speed)
            } else {
                DOWN
            };
            let crush_speed = if valid {
                (if positive(side) {
                    speed.abs()
                } else {
                    other_speed.abs()
                }) / 50.0
            } else {
                0.0
            };
            if existing != Some((face, valid)) {
                let Some(state) = states.lookup(&format!(
                    "{CONTROLLER}[facing={},valid={valid}]",
                    DIRECTIONS[usize::from(face)]
                )) else {
                    continue;
                };
                if state != blocks[0]
                    && world.write(&[BlockUpdate {
                        position: pos,
                        state,
                        flags: content::UPDATE_ALL,
                    }]) == 0
                {
                    continue;
                }
            }
            let controller = kinetics
                .crushers
                .entry(pos)
                .or_insert_with(|| Controller::load(world, pos, face));
            controller.dirty |= controller.facing != face || controller.speed != crush_speed;
            controller.facing = face;
            controller.speed = crush_speed;
        }
    }
    kinetics.recycle_positions(wheels);
}

pub fn tick(world: World<'_>, states: &StateIds, kinetics: &mut Kinetics, time: u64) {
    sync_controllers(world, states, kinetics, time);
    if kinetics.crushers.is_empty() {
        return;
    }
    let mut active = kinetics.take_scratch_positions();
    for (&pos, controller) in &kinetics.crushers {
        let needs_tick = controller.speed != 0.0
            && (controller.processing_entity.is_some() || controller.occupied());
        if needs_tick || controller.dirty {
            active.push(pos);
        }
    }
    if active.is_empty() {
        kinetics.recycle_positions(active);
        return;
    }
    let Some(recipes) = crate::processing_recipes::current() else {
        kinetics.recycle_positions(active);
        return;
    };
    for &pos in &active {
        let Some(mut controller) = kinetics.crushers.remove(&pos) else {
            continue;
        };
        if controller.speed != 0.0 {
            if let Some(id) = controller.processing_entity {
                controller.tick_entity(world, pos, id, &recipes);
            } else if controller.occupied() {
                controller.tick_inventory(world, kinetics, pos, &recipes);
            }
        }
        if controller.dirty {
            controller.dirty = !controller.save(world, pos);
        }
        kinetics.crushers.insert(pos, controller);
    }
    kinetics.recycle_positions(active);
}
