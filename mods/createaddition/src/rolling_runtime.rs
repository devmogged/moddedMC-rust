//! Rolling Mill's live inventory and rotation. Recipe resources are indexed on
//! datapack reload, not on every machine tick. The saved entity is the source
//! of truth for player/automation callbacks; writes compare its incarnation,
//! state and NBT so they cannot overwrite another callback's update.
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{
        self, Block, Content, ContentEvent, EntitySnapshot, Place, Placement, ShapeBox, State,
        World,
    },
    effects::{self, Effects},
    entities::{self, ENTITY_ALIVE, ENTITY_ITEM, Entities, EntitiesExtension},
    interaction::{self, BlockUseResult, Interaction, InteractionExtension, UseBlock},
    item_input::{self, ItemInput, Offer, Take},
    resources::{self, Resources},
    services,
    services::create_kinetics::{Drive, Kinetics},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use serde_json::Value as Json;

use crate::rolling_mill::{MISSING_RECIPE_RETRY, OUTPUT_SLOTS, RollingMill};

pub const ID: &str = "createaddition:rolling_mill";
const FACES: [&str; 4] = ["north", "south", "west", "east"];
const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
type Compound = HashMap<String, Value>;

static CONTENT: OnceLock<Content> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static PARTICLE_RANDOM: OnceLock<RandomState> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
static INPUT: OnceLock<ItemInput> = OnceLock::new();
static RESOURCES: OnceLock<Resources> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
// Create's direct transport service accepts a pure NBT proposal. Its caller
// commits the destination snapshot before debiting the transported stack.
type DirectOffer = unsafe extern "C" fn(abi::Str, abi::Str, u8, abi::Sink) -> u32;
#[repr(C)]
struct DirectInput {
    size: usize,
    declare: unsafe extern "C" fn(abi::Str, DirectOffer) -> bool,
}
static DIRECT_INPUT: OnceLock<&'static DirectInput> = OnceLock::new();
static STATES: OnceLock<[u32; 4]> = OnceLock::new();
// Failed registration must be retried even if no new block event arrives.
struct LoadedMill {
    incarnation: u64,
    face: u8,
    registered: bool,
    restore: bool,
    upper_shaft: crate::rolling_visual::UpperShaft,
}
type Loaded = HashMap<Pos, LoadedMill>;
static LOADED: Mutex<Option<HashMap<usize, Loaded>>> = Mutex::new(None);
static RECIPES: Mutex<Option<(u64, Arc<Book>)>> = Mutex::new(None);

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_replaced()?;
    let _ = CONTENT.set(content);
    let _ = STACKS.set(stacks::require()?);
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Players)?;
    let _ = ENTITIES.set(entities);
    let effects = effects::require()?;
    effects.require_item_stack_particles()?;
    let _ = EFFECTS.set(effects);
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    let _ = INTERACTION.set(interaction);
    let input = item_input::require()?;
    input.require_output()?;
    let _ = INPUT.set(input);
    let _ = RESOURCES.set(resources::require()?);
    let _ = TAGS.set(tags::require()?);
    crate::rolling_visual::require()?;
    // SAFETY: the name and version identify Create's immutable C table.
    let _ = DIRECT_INPUT.set(unsafe { services::require("create:direct_item_input", 1)? });
    Ok(())
}

fn states() -> Option<&'static [u32; 4]> {
    if let Some(states) = STATES.get() {
        return Some(states);
    }
    let api = CONTENT.get()?;
    let mut states = [0; 4];
    for (i, facing) in FACES.iter().enumerate() {
        states[i] = api.state(&format!("{ID}[facing={facing}]"))?;
    }
    Some(STATES.get_or_init(|| states))
}

fn facing(state: u32) -> Option<u8> {
    states()?
        .iter()
        .position(|id| *id == state)
        .map(|index| index as u8 + 2)
}

fn axis(face: u8) -> u8 {
    if face < 4 { 2 } else { 0 }
}
fn drive(face: u8) -> Drive {
    Drive::consumer(
        axis(face),
        3 << (face & !1),
        crate::config::get().rolling_stress as f32,
    )
}

pub fn placement(args: Placement<'_>, kinetics: Kinetics) -> Option<u32> {
    facing(args.state)?;
    let mut preferred = None;
    for (face, step) in [
        (2, [0, 0, -1]),
        (3, [0, 0, 1]),
        (4, [-1, 0, 0]),
        (5, [1, 0, 0]),
    ] {
        let pos = Pos {
            x: args.position.x + step[0],
            y: args.position.y + step[1],
            z: args.position.z + step[2],
        };
        if kinetics.shaft_faces(args.world, pos) & (1 << (face ^ 1)) == 0 {
            continue;
        }
        if preferred.is_some_and(|previous| axis(previous) != axis(face)) {
            preferred = None;
            break;
        }
        preferred = Some(face);
    }
    let look = [3, 4, 2, 5][((args.yaw / 90.0 + 0.5).floor() as i32 & 3) as usize];
    Some(states()?[usize::from(preferred.unwrap_or(look ^ 1) - 2)])
}

pub fn register(registry: &mut Registry<'_>, place: Place) -> Result<(), RegistrationError> {
    let props = FACES.map(|name| format!("facing={name}"));
    let states = std::array::from_fn::<_, 4, _>(|i| State {
        properties: &props[i],
        physical: "minecraft:andesite",
        model: "createaddition:block/rolling_mill/block",
        rotating_model: "create:block/shaft",
        x: 0,
        y: [270, 90, 180, 0][i],
        orientation: if i < 2 {
            [HALF, 0.0, 0.0, HALF]
        } else {
            [0.0, 0.0, -HALF, HALF]
        },
        shape: &[
            ShapeBox {
                min: [0, 0, 0],
                max: [16, 5, 16],
            },
            ShapeBox {
                min: [2, 0, 2],
                max: [14, 16, 14],
            },
        ],
    });
    let content = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Rolling Mill",
            entity: ID,
            item_model: "createaddition:item/rolling_mill",
            states: &states,
        },
        Some(place),
    )?;
    content.on_replaced(registry, replaced)?;
    INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_use_block(registry, use_block)?;
    let input = INPUT.get().ok_or(RegistrationError::InvalidDefinition)?;
    input.register(registry, &[ID], offer)?;
    let direct = DIRECT_INPUT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for face in FACES {
        let selector = format!("{ID}[facing={face}]");
        // SAFETY: the selector is borrowed synchronously and the callback is static.
        if !unsafe { (direct.declare)(abi::Str::from(selector.as_str()), direct_offer) } {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    input.register_output(registry, ID, OUTPUT_SLOTS as u32, take)
}

fn count(item: &Value) -> i32 {
    let Value::Compound(data) = item else {
        return 0;
    };
    match data.get("count") {
        Some(Value::Int(n)) => *n,
        Some(Value::Byte(n)) => i32::from(*n),
        Some(Value::Short(n)) => i32::from(*n),
        None => 1,
        _ => 0,
    }
}

fn item_id(item: &Value) -> Option<&str> {
    let Value::Compound(data) = item else {
        return None;
    };
    let Value::String(id) = data.get("id")? else {
        return None;
    };
    Some(id)
}

fn with_count(item: &Value, n: i32) -> Value {
    let mut item = item.clone();
    if let Value::Compound(data) = &mut item {
        data.insert("count".into(), Value::Int(n));
    }
    item
}

fn same_item(a: &Value, b: &Value) -> bool {
    fn components(item: &Value) -> Option<&Value> {
        let Value::Compound(data) = item else {
            return None;
        };
        data.get("components")
            .filter(|value| !matches!(value,Value::Compound(map) if map.is_empty()))
    }
    item_id(a) == item_id(b) && components(a) == components(b)
}

fn max_count(item: &Value) -> i32 {
    fastnbt::to_bytes(item)
        .ok()
        .and_then(|bytes| STACKS.get()?.info(&bytes))
        .map_or(0, |info| info.max_count as i32)
}

#[derive(Clone)]
struct Product {
    item: Value,
    limit: i32,
}
#[derive(Default)]
struct Book {
    by_item: HashMap<String, Product>,
}

fn item_ids(ingredient: &Json, tag: &mut impl FnMut(&str) -> Vec<String>) -> Vec<String> {
    match ingredient {
        Json::String(id) => id.strip_prefix('#').map_or_else(|| vec![id.clone()], tag),
        Json::Array(list) => list.iter().flat_map(|entry| item_ids(entry, tag)).collect(),
        Json::Object(_) => {
            if let Some(id) = ingredient.get("item").and_then(Json::as_str) {
                vec![id.to_owned()]
            } else if let Some(id) = ingredient.get("tag").and_then(Json::as_str) {
                tag(id)
            } else {
                vec![]
            }
        }
        _ => vec![],
    }
}

impl Book {
    fn add(
        &mut self,
        raw: &Json,
        tags: &mut impl FnMut(&str) -> Vec<String>,
        max: impl Fn(&Value) -> i32,
    ) {
        if raw.get("type").and_then(Json::as_str) != Some("createaddition:rolling") {
            return;
        }
        let Some(ingredients) = raw.get("ingredients").and_then(Json::as_array) else {
            return;
        };
        let Some(results) = raw.get("results").and_then(Json::as_array) else {
            return;
        };
        if ingredients.len() != 1 || results.len() != 1 {
            return;
        }
        let result = &results[0];
        let Some(id) = result.get("id").and_then(Json::as_str) else {
            return;
        };
        // The published 1.7.2 rolling outputs have only id/count. Do not silently
        // discard components or interpret custom conditions as unconditional.
        if result.as_object().is_none_or(|fields| {
            fields
                .keys()
                .any(|key| !matches!(key.as_str(), "id" | "count"))
        }) {
            return;
        }
        if let Some(conditions) = raw.get("neoforge:conditions") {
            let Some(conditions) = conditions.as_array() else {
                return;
            };
            if !conditions.iter().all(|condition| {
                condition["type"] == "neoforge:mod_loaded"
                    && condition["modid"].as_str().is_some_and(|name| {
                        id.split_once(':')
                            .is_some_and(|(namespace, _)| namespace == name)
                    })
            }) {
                return;
            }
            // For the five source IE recipes, a registered IE output is the
            // local capability check; absent output => no usable recipe.
        }
        let amount = match result.get("count") {
            Some(value) => value
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .unwrap_or(0),
            None => 1,
        };
        if !(1..=64).contains(&amount) {
            return;
        }
        let item = Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(amount)),
        ]));
        let limit = max(&item);
        if limit <= 0 {
            return;
        }
        for input in item_ids(&ingredients[0], tags) {
            self.by_item.entry(input).or_insert_with(|| Product {
                item: item.clone(),
                limit,
            });
        }
    }
    fn find(&self, item: &Value) -> Option<&Product> {
        self.by_item.get(item_id(item)?)
    }
}

fn current() -> Option<Arc<Book>> {
    let resources = *RESOURCES.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = RECIPES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((g, book)) = &*cache
        && *g == generation
    {
        return Some(Arc::clone(book));
    }
    let mut book = Book::default();
    let mut tag_cache = HashMap::<String, Vec<String>>::new();
    let tags = *TAGS.get()?;
    for path in resources.list("recipe")? {
        let Some(bytes) = resources.read(&path) else {
            continue;
        };
        let Ok(raw) = serde_json::from_slice::<Json>(&bytes) else {
            continue;
        };
        book.add(
            &raw,
            &mut |tag| {
                tag_cache
                    .entry(tag.to_owned())
                    .or_insert_with(|| tags.values("item", tag).unwrap_or_default())
                    .clone()
            },
            max_count,
        );
    }
    let book = Arc::new(book);
    *cache = Some((generation, Arc::clone(&book)));
    Some(book)
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Mill {
    timer: i32,
    input: Option<Value>,
    output: [Option<Value>; OUTPUT_SLOTS],
}

fn load_slots<const N: usize>(data: Option<&Value>) -> [Option<Value>; N] {
    let mut slots = std::array::from_fn(|_| None);
    if let Some(Value::Compound(data)) = data
        && let Some(Value::List(items)) = data.get("Items")
    {
        for mut item in items.iter().cloned() {
            let Value::Compound(fields) = &mut item else {
                continue;
            };
            let Some(Value::Int(index)) = fields.remove("Slot") else {
                continue;
            };
            if let Some(slot) = usize::try_from(index).ok().and_then(|i| slots.get_mut(i))
                && count(&item) > 0
                && item_id(&item).is_some()
            {
                *slot = Some(item);
            }
        }
    }
    slots
}

fn save_slots(slots: &[Option<Value>]) -> Value {
    let items = slots
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let Value::Compound(mut item) = item.clone()? else {
                return None;
            };
            item.insert("Slot".into(), Value::Int(index as i32));
            Some(Value::Compound(item))
        })
        .collect();
    Value::Compound(HashMap::from([
        ("Size".into(), Value::Int(slots.len() as i32)),
        ("Items".into(), Value::List(items)),
    ]))
}

impl Mill {
    fn load(data: &Compound) -> Self {
        let [input] = load_slots(data.get("InputInventory"));
        Self {
            timer: match data.get("Timer") {
                Some(Value::Int(n)) => *n,
                _ => 0,
            },
            input,
            output: load_slots(data.get("OutputInventory")),
        }
    }
    fn save(&self, data: &mut Compound) {
        data.insert("Timer".into(), Value::Int(self.timer));
        data.insert(
            "InputInventory".into(),
            save_slots(std::slice::from_ref(&self.input)),
        );
        data.insert("OutputInventory".into(), save_slots(&self.output));
    }
    fn insert(&mut self, item: &Value, limit: i32, book: &Book) -> i32 {
        if book.find(item).is_none() || self.input.as_ref().is_some_and(|old| !same_item(old, item))
        {
            return 0;
        }
        let held = self.input.as_ref().map_or(0, count);
        let accepted = count(item).min((limit - held).max(0)).max(0);
        if accepted > 0 {
            self.input = Some(with_count(item, held + accepted));
        }
        accepted
    }
    fn take(&mut self, index: usize, expected: Option<&Value>) -> Option<Value> {
        let slot = self.output.get_mut(index)?;
        let stack = slot.as_ref()?;
        let result = with_count(stack, 1);
        if let Some(expected) = expected {
            if count(expected) != 1 || !same_item(expected, &result) {
                return None;
            }
            let rest = count(stack) - 1;
            *slot = (rest > 0).then(|| with_count(stack, rest));
        }
        Some(result)
    }
    fn insert_product(&mut self, product: &Product) -> i32 {
        let mut rest = count(&product.item);
        for stack in self.output.iter_mut().flatten() {
            if same_item(stack, &product.item) {
                let amount = rest.min((product.limit - count(stack)).max(0));
                *stack = with_count(stack, count(stack) + amount);
                rest -= amount;
            }
        }
        for slot in self.output.iter_mut().filter(|slot| slot.is_none()) {
            if rest <= 0 {
                break;
            }
            let amount = rest.min(product.limit);
            *slot = Some(with_count(&product.item, amount));
            rest -= amount;
        }
        rest
    }
    fn can_process(&self, rpm: f32) -> bool {
        rpm != 0.0 && !self.output.iter().flatten().any(|item| count(item) == 64)
    }

    fn particle_input(&self, rpm: f32) -> Option<&Value> {
        if self.timer <= 0 || !self.can_process(rpm) {
            return None;
        }
        self.input.as_ref().filter(|item| count(item) > 0)
    }

    fn tick(&mut self, rpm: f32, book: &Book) -> bool {
        if !self.can_process(rpm) {
            return false;
        }
        if self.timer > 0 {
            self.timer -= RollingMill::processing_speed(rpm);
            if self.timer <= 0
                && let Some(input) = &self.input
                && let Some(product) = book.find(input)
            {
                let rest = count(input) - 1;
                self.input = (rest > 0).then(|| with_count(input, rest));
                // Java ignores the remainder when every slot is occupied by
                // nonmatching stacks; preserve that source edge case.
                let _ = self.insert_product(product);
            }
            return true;
        }
        let Some(input) = &self.input else {
            return false;
        };
        self.timer = if book.find(input).is_some() {
            crate::config::get().rolling_duration
        } else {
            MISSING_RECIPE_RETRY
        };
        true
    }
}

fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Compound, Mill)> {
    let snapshot = world.entity_snapshot(pos)?;
    facing(snapshot.state)?;
    let data = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
    let mill = Mill::load(&data);
    Some((snapshot, data, mill))
}

fn commit(
    world: World<'_>,
    pos: Pos,
    snapshot: &EntitySnapshot,
    mut data: Compound,
    mill: &Mill,
) -> bool {
    mill.save(&mut data);
    fastnbt::to_bytes(&data).is_ok_and(|bytes| world.compare_entity(pos, snapshot, &bytes))
}

fn offer(args: Offer<'_>) -> u32 {
    let Some(book) = current() else { return 0 };
    let Ok(item) = fastnbt::from_bytes::<Value>(args.stack) else {
        return 0;
    };
    let Some((snapshot, data, mut mill)) = snapshot(args.world, args.position) else {
        return 0;
    };
    if snapshot.state != args.state {
        return 0;
    }
    let accepted = mill.insert(&item, max_count(&item), &book);
    if accepted > 0 && (args.simulate || commit(args.world, args.position, &snapshot, data, &mill))
    {
        accepted as u32
    } else {
        0
    }
}

fn propose_input(saved: &[u8], item: &Value, book: &Book, limit: i32) -> Option<(u32, Vec<u8>)> {
    let mut data = fastnbt::from_bytes::<Compound>(saved).ok()?;
    let mut mill = Mill::load(&data);
    let accepted = mill.insert(item, limit, book);
    if accepted <= 0 {
        return None;
    }
    mill.save(&mut data);
    Some((accepted as u32, fastnbt::to_bytes(&data).ok()?))
}

unsafe extern "C" fn direct_offer(
    saved: abi::Str,
    item: abi::Str,
    face: u8,
    out: abi::Sink,
) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if face >= 6 {
            return 0;
        }
        // SAFETY: the caller borrows both byte strings for this synchronous call.
        let (saved, item) = unsafe { (saved.bytes(), item.bytes()) };
        let (Some(book), Ok(item)) = (current(), fastnbt::from_bytes::<Value>(item)) else {
            return 0;
        };
        let Some((accepted, next)) = propose_input(saved, &item, &book, max_count(&item)) else {
            return 0;
        };
        // SAFETY: Create owns the sink and copies the proposed NBT before returning.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(&next)) };
        accepted
    }))
    .unwrap_or(0)
}

fn take(args: Take<'_>) -> Option<Vec<u8>> {
    let expected = args
        .expected
        .map(fastnbt::from_bytes::<Value>)
        .transpose()
        .ok()?;
    let (snapshot, data, mut mill) = snapshot(args.world, args.position)?;
    if snapshot.state != args.state {
        return None;
    }
    let stack = mill.take(args.slot as usize, expected.as_ref())?;
    let bytes = fastnbt::to_bytes(&stack).ok()?;
    if expected.is_none() || commit(args.world, args.position, &snapshot, data, &mill) {
        Some(bytes)
    } else {
        None
    }
}

fn use_block(args: &mut UseBlock<'_>) -> BlockUseResult {
    if let Some(result) = crate::cake::use_block(args) {
        return result;
    }
    if let Some(result) = CONTENT
        .get()
        .and_then(|&api| crate::wrench::use_block(api, args))
    {
        return result;
    }
    let burner = crate::liquid_burner::use_block(args);
    if burner != BlockUseResult::Pass {
        return burner;
    }
    let servo = crate::machines::use_servo(args);
    if servo != BlockUseResult::Pass {
        return servo;
    }
    let machine = crate::machines::use_machine(args);
    if machine != BlockUseResult::Pass {
        return machine;
    }
    let wire = crate::wire_runtime::use_block(args);
    if wire != BlockUseResult::Pass {
        return wire;
    }
    if let Some(result) = crate::accumulator::use_block(args) {
        return result;
    }
    if facing(args.state).is_none() || !args.with_item {
        return BlockUseResult::Pass;
    }
    let Some((snapshot, data, before)) = snapshot(args.world, args.position) else {
        return BlockUseResult::Fail;
    };
    let mut after = before.clone();
    let mut removed = Vec::new();
    if after.output.iter().all(Option::is_none) {
        removed.extend(after.input.take());
    } else {
        for slot in &mut after.output {
            removed.extend(slot.take());
        }
    }
    if removed.is_empty() {
        return BlockUseResult::Success;
    }
    if !commit(args.world, args.position, &snapshot, data, &after) {
        return BlockUseResult::Fail;
    }
    for item in removed {
        if let Ok(bytes) = fastnbt::to_bytes(&item)
            && !args.give(&bytes)
        {
            // Give may fail if the player disappeared. A physical item drop
            // is the source's fallback when inventory insertion fails.
            drop_stack(args.world, args.position, &bytes);
        }
    }
    BlockUseResult::Success
}

fn drop_stack(world: World<'_>, pos: Pos, bytes: &[u8]) {
    if let Some(stacks) = STACKS.get() {
        let _ = stacks.spawn(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            [0.0, 0.1, 0.0],
            bytes,
        );
    }
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    crate::wire_runtime::replaced(world, event);
    crate::accumulator::replaced(world, event);
    if facing(event.previous).is_none()
        || facing(event.state).is_some()
        || event.reason == content::MOVED_STATE_CHANGED
    {
        return;
    }
    let Some(data) = world
        .entity(event.position)
        .and_then(|bytes| fastnbt::from_bytes::<Compound>(&bytes).ok())
    else {
        return;
    };
    let mill = Mill::load(&data);
    // The host invokes this before removing the old entity. Do not enter the
    // Create service here: rotation propagation can itself break a block.
    for stack in mill
        .input
        .into_iter()
        .chain(mill.output.into_iter().flatten())
    {
        if let Ok(bytes) = fastnbt::to_bytes(&stack) {
            drop_stack(world, event.position, &bytes);
        }
    }
}

fn landed(world: World<'_>, pos: Pos, book: &Book) {
    let (Some(&entities), Some(&stacks)) = (ENTITIES.get(), STACKS.get()) else {
        return;
    };
    let [x, y, z] = [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5);
    for id in entities.entities_in(
        world,
        [x - 0.5, y - 0.125, z - 0.5],
        [x + 0.5, y + 0.55, z + 0.5],
        0,
    ) {
        entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else { return };
            if view.kind & ENTITY_ITEM == 0
                || entity.flags() & ENTITY_ALIVE == 0
                || !view.on_ground
                || view.position[0].floor() != f64::from(pos.x)
                || view.position[2].floor() != f64::from(pos.z)
            {
                return;
            }
            let Some(item) = stacks
                .entity_stack(entity)
                .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
            else {
                return;
            };
            let Some((snapshot, data, before)) = snapshot(world, pos) else {
                return;
            };
            let mut after = before.clone();
            let accepted = after.insert(&item, max_count(&item), book);
            if accepted <= 0 {
                return;
            }
            let rest = count(&item) - accepted;
            let remainder = if rest == 0 {
                Vec::new()
            } else {
                let Ok(bytes) = fastnbt::to_bytes(&with_count(&item, rest)) else {
                    return;
                };
                bytes
            };
            if !commit(world, pos, &snapshot, data, &after) {
                return;
            }
            if !stacks.set_entity_stack(entity, &remainder) {
                // Roll back only our fields, using a fresh guarded snapshot.
                if let Some((now, data, current)) = self::snapshot(world, pos)
                    && now.incarnation == snapshot.incarnation
                    && current == after
                {
                    if !commit(world, pos, &now, data, &before) {
                        moddedmc_api::error("rolling mill landed-item rollback failed");
                    }
                } else {
                    moddedmc_api::error("rolling mill landed-item rollback identity changed");
                }
            }
        });
    }
}

// The release emits a single input-stack particle on a radius-0.5 ring.
// Its velocity is the difference to a point rotated by signed 25 degrees,
// with independent 1/128-block jitter on all axes.
fn particle_pose(pos: Pos, rpm: f32, angle: f64, jitter: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let (s, c) = angle.sin_cos();
    let (target_s, target_c) = (angle + 25.0_f64.to_radians().copysign(f64::from(rpm))).sin_cos();
    (
        [
            f64::from(pos.x) + 0.5 + 0.5 * s,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5 + 0.5 * c,
        ],
        [
            0.5 * (target_s - s) + jitter[0],
            jitter[1],
            0.5 * (target_c - c) + jitter[2],
        ],
    )
}

fn particle_viewers(world: World<'_>) -> Vec<(i32, [f64; 3])> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    entities
        .players(world)
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |entity| {
                    entity.view().map(|view| (id, view.position))
                })
                .flatten()
        })
        .collect()
}

fn emit_particle(
    world: World<'_>,
    pos: Pos,
    rpm: f32,
    tick: u64,
    stack: &[u8],
    viewers: &[(i32, [f64; 3])],
) {
    let Some(effects) = EFFECTS.get() else { return };
    let random = PARTICLE_RANDOM.get_or_init(RandomState::new);
    let center = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
    for &(id, location) in viewers {
        if center
            .into_iter()
            .zip(location)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            > 32.0 * 32.0
        {
            continue;
        }
        let unit = |sample: u8| {
            (random.hash_one((pos, tick, id, sample)) >> 11) as f64 / (1_u64 << 53) as f64
        };
        let angle = unit(0) * std::f64::consts::TAU;
        let jitter = [1, 2, 3].map(|sample| (unit(sample) * 2.0 - 1.0) / 128.0);
        let (position, motion) = particle_pose(pos, rpm, angle, jitter);
        effects.item_stack_particles(world, stack, position, motion, 1.0, 0, Some(id));
    }
}

pub fn tick(world: World<'_>, tick: u64, events: &[ContentEvent], kinetics: Kinetics) {
    let mut worlds = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let all = worlds.get_or_insert_with(HashMap::new);
    let loaded = if events.is_empty() {
        let Some(loaded) = all.get_mut(&world.id()) else {
            return;
        };
        if loaded.is_empty() {
            return;
        }
        loaded
    } else {
        all.entry(world.id()).or_default()
    };
    for event in events {
        let pos = event.position;
        if event.reason == content::UNLOADED {
            if let Some(mut old) = loaded.remove(&pos) {
                old.upper_shaft.clear(world);
                kinetics.unload(world, pos);
            }
        } else if matches!(
            event.reason,
            content::STATE_CHANGED | content::MOVED_STATE_CHANGED | content::LOADED
        ) && (facing(event.previous).is_some() || facing(event.state).is_some())
        {
            if let Some(snapshot) = world.entity_snapshot(pos)
                && let Some(face) = facing(snapshot.state)
            {
                let changed = loaded.get(&pos).is_some_and(|old| {
                    old.incarnation != snapshot.incarnation || axis(old.face) != axis(face)
                });
                if changed {
                    kinetics.remove(world, pos);
                    if let Some(mut old) = loaded.remove(&pos) {
                        old.upper_shaft.clear(world);
                    }
                }
                loaded.entry(pos).or_insert_with(|| LoadedMill {
                    incarnation: snapshot.incarnation,
                    face,
                    registered: false,
                    restore: event.reason == content::LOADED,
                    upper_shaft: Default::default(),
                });
            } else if let Some(mut old) = loaded.remove(&pos) {
                old.upper_shaft.clear(world);
                kinetics.remove(world, pos);
            }
        }
    }
    if loaded.is_empty() {
        return;
    }
    let Some(book) = current() else { return };
    let mut viewers = None;
    for (&pos, node) in loaded.iter_mut() {
        if let Some((snapshot, data, mut mill)) = snapshot(world, pos)
            && snapshot.incarnation == node.incarnation
        {
            if !node.registered {
                node.registered = kinetics.register(world, pos, drive(node.face), node.restore);
                if !node.registered {
                    continue;
                }
                node.restore = false;
            }
            let rpm = kinetics.read(world, pos).map_or(0.0, |reading| reading.rpm);
            node.upper_shaft
                .tick(world, pos, axis(node.face), rpm, tick);
            let particle = mill.particle_input(rpm).and_then(|input| {
                let viewers = viewers.get_or_insert_with(|| particle_viewers(world));
                (!viewers.is_empty())
                    .then(|| fastnbt::to_bytes(input).ok())
                    .flatten()
            });
            if mill.tick(rpm, &book)
                && commit(world, pos, &snapshot, data, &mill)
                && let Some(stack) = particle
            {
                emit_particle(
                    world,
                    pos,
                    rpm,
                    tick,
                    &stack,
                    viewers.as_deref().unwrap_or_default(),
                );
            }
            // Skip the world entity query when the input slot is already full.
            if mill
                .input
                .as_ref()
                .is_none_or(|item| count(item) < max_count(item))
            {
                landed(world, pos, &book);
            }
        } else {
            node.upper_shaft.clear(world);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: &str, n: i32) -> Value {
        Value::Compound(HashMap::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(n)),
        ]))
    }
    fn book() -> Book {
        let mut book = Book::default();
        let raw = serde_json::from_str(include_str!(
            "../../../tests/fixtures/ws4-createaddition/copper_ingot.json"
        ))
        .unwrap();
        book.add(
            &raw,
            &mut |tag| {
                if tag == "c:ingots/copper" {
                    vec!["minecraft:copper_ingot".into()]
                } else {
                    vec![]
                }
            },
            |_| 64,
        );
        book
    }
    #[test]
    fn particle_gate_and_signed_release_motion() {
        let mut mill = Mill::default();
        mill.insert(&item("minecraft:copper_ingot", 2), 64, &book());
        assert!(mill.particle_input(64.0).is_none());
        mill.tick(64.0, &book());
        assert!(mill.particle_input(0.0).is_none());
        assert_eq!(mill.particle_input(-64.0), mill.input.as_ref());
        mill.output[0] = Some(item("minecraft:stick", 64));
        assert!(mill.particle_input(64.0).is_none());
        mill.output[0] = None;
        mill.timer = 1;
        assert_eq!(mill.particle_input(64.0).map(count), Some(2));
        mill.tick(64.0, &book());
        assert!(mill.particle_input(64.0).is_none());
        assert_eq!(mill.input.as_ref().map(count), Some(1));

        let pos = Pos { x: 2, y: 4, z: -3 };
        for angle in [0.0, 0.9, 2.2, 5.0] {
            for rpm in [-64.0, 64.0] {
                let (p, v) = particle_pose(pos, rpm, angle, [0.0; 3]);
                let x = p[0] - 2.5;
                let z = p[2] + 2.5;
                assert!((x.hypot(z) - 0.5).abs() < 1e-12);
                assert_eq!(p[1], 4.5);
                assert_eq!(v[1], 0.0);
                assert!((v[0].hypot(v[2]) - 12.5_f64.to_radians().sin()).abs() < 1e-12);
                assert!((z * v[0] - x * v[2]).signum() == f64::from(rpm).signum());
            }
        }
    }
    #[test]
    fn exact_recipe_timer_and_restart() {
        let book = book();
        let mut mill = Mill::default();
        assert_eq!(
            mill.insert(&item("minecraft:copper_ingot", 2), 64, &book),
            2
        );
        assert!(!mill.tick(0.0, &book));
        assert!(mill.tick(-256.0, &book));
        assert_eq!(mill.timer, 120);
        for _ in 0..3 {
            mill.tick(-256.0, &book);
        }
        let mut data = Compound::from([("CreateKinetics".into(), Value::Int(123))]);
        mill.save(&mut data);
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let data: Compound = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(data["CreateKinetics"], Value::Int(123));
        mill = Mill::load(&data);
        assert_eq!(mill.timer, 72);
        for _ in 0..5 {
            mill.tick(-256.0, &book);
        }
        assert_eq!(mill.input, Some(item("minecraft:copper_ingot", 1)));
        assert_eq!(mill.output[0], Some(item("createaddition:copper_rod", 2)));
        let probe = mill.take(0, None).unwrap();
        assert_eq!(probe, item("createaddition:copper_rod", 1));
        assert!(mill.take(0, Some(&item("minecraft:stick", 1))).is_none());
        assert_eq!(mill.take(0, Some(&probe)), Some(probe));
        assert_eq!(mill.output[0], Some(item("createaddition:copper_rod", 1)));
    }
    #[test]
    fn simulation_distinguishes_nbt_and_full_output_gate() {
        let book = book();
        let mut mill = Mill::default();
        assert_eq!(mill.insert(&item("minecraft:stick", 1), 64, &book), 0);
        mill.insert(&item("minecraft:copper_ingot", 63), 64, &book);
        let Value::Compound(mut different) = item("minecraft:copper_ingot", 1) else {
            unreachable!()
        };
        different.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::String("named".into()),
            )])),
        );
        assert_eq!(mill.insert(&Value::Compound(different), 64, &book), 0);
        assert_eq!(
            mill.insert(&item("minecraft:copper_ingot", 2), 64, &book),
            1
        );
        mill.output[5] = Some(item("minecraft:stick", 64));
        let before = mill.clone();
        assert!(!mill.tick(256.0, &book));
        assert_eq!(before, mill);
    }

    #[test]
    fn direct_transport_proposal_preserves_saved_fields_and_partial_remainder() {
        let book = book();
        let mut mill = Mill::default();
        mill.insert(&item("minecraft:copper_ingot", 63), 64, &book);
        let mut data = Compound::from([("CreateKinetics".into(), Value::Int(123))]);
        mill.save(&mut data);
        let saved = fastnbt::to_bytes(&data).unwrap();
        let (accepted, next) =
            propose_input(&saved, &item("minecraft:copper_ingot", 3), &book, 64).unwrap();
        assert_eq!(accepted, 1);
        let next: Compound = fastnbt::from_bytes(&next).unwrap();
        assert_eq!(next["CreateKinetics"], Value::Int(123));
        assert_eq!(
            Mill::load(&next).input,
            Some(item("minecraft:copper_ingot", 64))
        );
        assert_eq!(
            Mill::load(&data).input,
            Some(item("minecraft:copper_ingot", 63))
        );
        assert!(propose_input(&saved, &item("minecraft:stick", 1), &book, 64).is_none());
    }
}
