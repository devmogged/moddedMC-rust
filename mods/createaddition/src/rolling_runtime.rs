//! Rolling Mill's live inventory and rotation. Recipe resources are indexed on
//! datapack reload, not on every machine tick. The saved entity is the source
//! of truth for player/automation callbacks; writes compare its incarnation,
//! state and NBT so they cannot overwrite another callback's update.
use std::{
    borrow::Cow,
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
    tags,
};
use serde_json::Value as Json;

use crate::{
    release_machine_recipes::rolling,
    rolling_mill::{MISSING_RECIPE_RETRY, OUTPUT_SLOTS, RollingMill},
};

pub const ID: &str = crate::release_machine_owners::ROLLING_MILL[0];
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
static HAS_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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
    tags::require()?;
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
    let (axis, mask) = crate::release_stress::ROLLING_MILL_SHAFT[usize::from(face)];
    Drive::consumer(
        axis,
        mask,
        crate::release_stress::impact(ID, crate::config::get()),
    )
}

pub fn placement(args: Placement<'_>, kinetics: Kinetics) -> Option<u32> {
    facing(args.state)?;
    let preferred = moddedmc_api::services::create_kinetics::preferred_horizontal_shaft(|face| {
        let [dx, dy, dz] = [[0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]][usize::from(face - 2)];
        let pos = Pos {
            x: args.position.x + dx,
            y: args.position.y + dy,
            z: args.position.z + dz,
        };
        kinetics.shaft_faces(args.world, pos) & (1 << (face ^ 1)) != 0
    });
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
    input.register_output(
        registry,
        ID,
        crate::release_layouts::ROLLING_OUTPUT.advertised(),
        take,
    )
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
pub(crate) struct Book {
    by_item: moddedmc_processing_ingredients::Candidates<Product>,
}

/// Retain the Rolling Mill's previously admitted plain string identifiers only
/// within an entirely untyped, valid plain operand. Other machine families
/// continue to use the strict object-only decoder, and typed operands are
/// handed to their existing component compiler without any conversion.
fn valid_rolling_id(id: &str) -> bool {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let valid = |byte: u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-' | b'.')
    };
    !namespace.is_empty()
        && !path.is_empty()
        && namespace.bytes().all(valid)
        && path.bytes().all(|byte| valid(byte) || byte == b'/')
}

fn normalize_rolling_plain(raw: &Json) -> Option<Cow<'_, Json>> {
    match raw {
        Json::String(value) => {
            if let Some(tag) = value.strip_prefix('#') {
                valid_rolling_id(tag).then(|| Cow::Owned(serde_json::json!({"tag": tag})))
            } else {
                valid_rolling_id(value).then(|| Cow::Owned(serde_json::json!({"item": value})))
            }
        }
        Json::Array(entries) => {
            let normalized = entries
                .iter()
                .map(normalize_rolling_plain)
                .collect::<Option<Vec<_>>>()?;
            if normalized
                .iter()
                .all(|entry| matches!(entry, Cow::Borrowed(_)))
            {
                Some(Cow::Borrowed(raw))
            } else {
                Some(Cow::Owned(Json::Array(
                    normalized.into_iter().map(Cow::into_owned).collect(),
                )))
            }
        }
        Json::Object(fields) => {
            let (key, value) = fields.iter().next()?;
            (fields.len() == 1
                && matches!(key.as_str(), "item" | "tag")
                && value.as_str().is_some_and(valid_rolling_id))
            .then_some(Cow::Borrowed(raw))
        }
        _ => None,
    }
}

fn rolling_input_source(raw: &Json) -> Cow<'_, Json> {
    // Never partially normalize a mixed typed, invalid, or unknown operand:
    // the original shared compiler stays solely responsible for that syntax.
    normalize_rolling_plain(raw).unwrap_or(Cow::Borrowed(raw))
}

fn rolling_recipe_input(
    raw: &Json,
    tags: &mut impl FnMut(&str) -> Vec<String>,
) -> Option<moddedmc_processing_ingredients::RecipeInput> {
    crate::release_machine_recipes::recipe_input(&rolling_input_source(raw), tags)
}

/// The released RollingRecipe.getResultStack copies the first processing
/// output rather than rolling it. Preserve the old plain result and admit
/// the deterministic component-bearing subset of the shared item codec.
fn product_stack(result: &Json) -> Option<(Value, bool)> {
    let id = result.get("id")?.as_str()?;
    if result
        .as_object()?
        .keys()
        .any(|key| !matches!(key.as_str(), "id" | "count" | "components"))
    {
        return None;
    }
    let amount = match result.get("count") {
        Some(value) => i32::try_from(value.as_i64()?).ok()?,
        None => 1,
    };
    if !(1..=64).contains(&amount) {
        return None;
    }
    let Some(patch) = result.get("components") else {
        return Some((
            Value::Compound(HashMap::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(amount)),
            ])),
            false,
        ));
    };
    let stack = crate::release_machine_recipes::result_template(id, Some(patch))?;
    let bytes = moddedmc_processing_results::stack_bytes(stack, amount)?;
    Some((fastnbt::from_bytes(&bytes).ok()?, true))
}

impl Book {
    pub(crate) fn add(
        &mut self,
        _id: String,
        bytes: &[u8],
        mut tags: &mut dyn FnMut(&str) -> Vec<String>,
        valid: &dyn Fn(&[u8]) -> bool,
    ) -> Option<()> {
        let raw: Json = serde_json::from_slice(bytes).ok()?;
        let (ingredient, result) =
            crate::release_machine_recipes::native_enabled_single_pair(&raw)?;
        let (item, patched) = product_stack(result)?;
        if patched {
            let bytes = fastnbt::to_bytes(&item).ok()?;
            // A parsed but normalized output is not the declared physical
            // result. The existing pure native zero-wear roundtrip must
            // retain the complete saved component image.
            if !valid(&bytes)
                || STACKS
                    .get()?
                    .damage(&bytes, 0)
                    .and_then(|native| fastnbt::from_bytes::<Value>(&native).ok())
                    .as_ref()
                    != Some(&item)
            {
                return None;
            }
        }
        let limit = max_count(&item);
        if limit <= 0 {
            return None;
        }
        let input = rolling_recipe_input(ingredient, &mut tags)?;
        self.by_item.insert(input, Product { item, limit });
        Some(())
    }
    fn find(&self, item: &Value) -> Option<&Product> {
        self.by_item
            .matching(item_id(item)?, || {
                fastnbt::to_bytes(item).ok().map(Into::into)
            })
            .next()
    }
}

fn current() -> Option<Arc<Book>> {
    rolling::current(*RESOURCES.get()?)
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Mill {
    timer: i32,
    input: Option<Value>,
    output: [Option<Value>; OUTPUT_SLOTS],
}

impl Mill {
    fn load(data: &Compound) -> Self {
        let read_item = |fields| {
            let item = Value::Compound(fields);
            (count(&item) > 0 && item_id(&item).is_some()).then_some(item)
        };
        let [input]: [_; crate::release_layouts::ROLLING_INPUT_SLOTS] =
            crate::release_layouts::ROLLING_SAVED_INPUT
                .read(data, read_item)
                .unwrap_or_default();
        Self {
            timer: match data.get("Timer") {
                Some(Value::Int(n)) => *n,
                _ => 0,
            },
            input,
            output: crate::release_layouts::ROLLING_SAVED_OUTPUT
                .read(data, read_item)
                .unwrap_or_default(),
        }
    }
    fn save(&self, data: &mut Compound) {
        data.insert("Timer".into(), Value::Int(self.timer));
        let _ = crate::release_layouts::ROLLING_SAVED_INPUT
            .store(data, std::slice::from_ref(&self.input));
        let _ = crate::release_layouts::ROLLING_SAVED_OUTPUT.store(data, &self.output);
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
    let (snapshot, data, mut mill) = snapshot(args.world, args.position)?;
    if snapshot.state != args.state {
        return None;
    }
    let proposal =
        crate::release_layouts::ROLLING_OUTPUT.quote(args.slot, &mill.output, args.expected)?;
    proposal.finish(|index, rest| {
        mill.output[index] = rest;
        commit(args.world, args.position, &snapshot, data, &mill).then_some(())
    })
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
    for id in entities.entities_matching(
        world,
        [x - 0.5, y - 0.125, z - 0.5],
        [x + 0.5, y + 0.55, z + 0.5],
        0,
        moddedmc_api::abi::ENTITY_HANGING
            | moddedmc_api::abi::ENTITY_PUSH_IGNORED
            | moddedmc_api::abi::ENTITY_IS_PLAYER,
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
    if events.is_empty() && !HAS_LOADED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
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
        HAS_LOADED.store(
            all.values().any(|l| !l.is_empty()),
            std::sync::atomic::Ordering::Relaxed,
        );
        return;
    }
    HAS_LOADED.store(true, std::sync::atomic::Ordering::Relaxed);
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
mod typed_recipe_tests {
    use super::*;

    fn fixture_tags(tag: &str) -> Vec<String> {
        match tag {
            "c:ingots/iron" => vec!["minecraft:iron_ingot".into()],
            "c:ingots/copper" => vec!["minecraft:copper_ingot".into()],
            _ => Vec::new(),
        }
    }

    #[test]
    fn rolling_legacy_plain_strings_tags_and_nested_unions_keep_first_candidate() {
        let json = serde_json::json!([
            "minecraft:iron_ingot",
            ["#c:ingots/copper", {"item": "minecraft:gold_ingot"}],
            {"tag": "c:ingots/iron"}
        ]);
        let from_legacy = rolling_recipe_input(&json, &mut fixture_tags).unwrap();
        let objects = serde_json::json!([
            {"item": "minecraft:iron_ingot"},
            [{"tag": "c:ingots/copper"}, {"item": "minecraft:gold_ingot"}],
            {"tag": "c:ingots/iron"}
        ]);
        let from_objects = rolling_recipe_input(&objects, &mut fixture_tags).unwrap();
        assert_eq!(from_legacy.ordinary_items(), from_objects.ordinary_items());
        let ids = from_legacy.ordinary_items().unwrap();
        assert_eq!(
            ids,
            [
                "minecraft:copper_ingot",
                "minecraft:gold_ingot",
                "minecraft:iron_ingot"
            ]
        );

        let direct = rolling_recipe_input(
            &serde_json::json!("minecraft:iron_ingot"),
            &mut fixture_tags,
        )
        .unwrap();
        let tag =
            rolling_recipe_input(&serde_json::json!("#c:ingots/iron"), &mut fixture_tags).unwrap();
        assert_eq!(direct.ordinary_items(), tag.ordinary_items());
        let mut book = moddedmc_processing_ingredients::Candidates::default();
        book.insert(from_legacy, 1);
        book.insert(direct, 2);
        book.insert(tag, 3);
        let encoded = std::cell::Cell::new(false);
        assert_eq!(
            book.matching("minecraft:iron_ingot", || {
                encoded.set(true);
                None
            })
            .next(),
            Some(&1)
        );
        assert!(!encoded.get());
    }

    #[test]
    fn rolling_never_partially_converts_malformed_or_typed_operands() {
        for raw in [
            serde_json::json!(""),
            serde_json::json!("#"),
            serde_json::json!("##c:ingots/iron"),
            serde_json::json!("Minecraft:iron_ingot"),
            serde_json::json!("minecraft:"),
            serde_json::json!("minecraft:a:b"),
            serde_json::json!("minecraft:iron ingot"),
            serde_json::json!(["minecraft:iron_ingot", null]),
            serde_json::json!(["minecraft:iron_ingot", {"unknown": "minecraft:gold_ingot"}]),
            serde_json::json!([
                "minecraft:iron_ingot",
                {"item": "minecraft:gold_ingot", "components": {}}
            ]),
            serde_json::json!(["minecraft:iron_ingot", {"item": "minecraft:"}]),
        ] {
            assert!(matches!(rolling_input_source(&raw), Cow::Borrowed(_)));
            assert!(rolling_recipe_input(&raw, &mut fixture_tags).is_none());
        }

        let typed = serde_json::json!({
            "type": "neoforge:components",
            "items": "minecraft:recovery_compass",
            "components": {"minecraft:custom_data": {"RollingInput": 981}},
            "strict": true
        });
        let unknown = serde_json::json!({"type": "unknown:item", "item": "minecraft:iron_ingot"});
        let mixed = serde_json::json!(["minecraft:iron_ingot", [typed.clone()]]);
        for raw in [&typed, &unknown, &mixed] {
            assert!(matches!(
                rolling_input_source(raw),
                Cow::Borrowed(original) if std::ptr::eq(original, raw)
            ));
        }
    }

    #[test]
    fn rolling_product_keeps_the_deterministic_component_patch_and_plain_result() {
        let raw: Json = serde_json::from_slice(include_bytes!(
            "../../../tests/fixtures/createaddition-rolling-components/data/typed_rolling/recipe/exact.json"
        ))
        .unwrap();
        let output = raw["results"].as_array().unwrap().first().unwrap();
        let (item, patched) = product_stack(output).unwrap();
        assert!(patched);
        assert_eq!(
            item,
            fastnbt::nbt!({"id": "minecraft:amethyst_shard", "count": 2_i32,
                "components": {"minecraft:custom_data": {"RollingProduct": 991_i32}}})
        );
        let (plain, patched) = product_stack(&serde_json::json!({
            "id": "createaddition:copper_rod", "count": 2
        }))
        .unwrap();
        assert!(!patched);
        assert_eq!(
            plain,
            fastnbt::nbt!({"id": "createaddition:copper_rod", "count": 2_i32})
        );
        let mut uncertain = output.clone();
        uncertain["chance"] = serde_json::json!(0.5);
        assert!(product_stack(&uncertain).is_none());
        let mut invalid = output.clone();
        invalid["count"] = serde_json::json!(0);
        assert!(product_stack(&invalid).is_none());
    }

    #[test]
    fn generated_native_recipe_envelope_preserves_single_pair_admission() {
        fn previous(raw: &Json) -> Option<(&Json, &Json)> {
            if raw.get("type")?.as_str()? != rolling::RECIPE_TYPE
                || !moddedmc_recipe_conditions::enabled(raw)
            {
                return None;
            }
            let [ingredient] = raw.get("ingredients")?.as_array()?.as_slice() else {
                return None;
            };
            let [result] = raw.get("results")?.as_array()?.as_slice() else {
                return None;
            };
            Some((ingredient, result))
        }

        let valid: Json = serde_json::from_slice(include_bytes!(
            "../../../tests/fixtures/createaddition-rolling-components/data/typed_rolling/recipe/exact.json"
        ))
        .unwrap();
        let mut wrong_type = valid.clone();
        wrong_type["type"] = serde_json::json!("createaddition:charging");
        let mut wrong_condition = valid.clone();
        wrong_condition["neoforge:conditions"] = serde_json::json!({"invalid": true});
        let mut extra_input = valid.clone();
        extra_input["ingredients"]
            .as_array_mut()
            .unwrap()
            .push(Json::Null);
        let mut empty_result = valid.clone();
        empty_result["results"] = serde_json::json!([]);
        for raw in [
            valid,
            wrong_type,
            wrong_condition,
            extra_input,
            empty_result,
        ] {
            assert_eq!(
                crate::release_machine_recipes::native_enabled_single_pair(&raw),
                previous(&raw)
            );
        }
    }
}
