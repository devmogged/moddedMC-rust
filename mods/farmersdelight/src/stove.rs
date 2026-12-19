use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{ItemDisplay, LOADED, MOVED_STATE_CHANGED, STATE_CHANGED, UNLOADED},
    block_physics,
    content::{
        Block, Content, ContentEvent, EntitySnapshot, Placement, State, World, WorldExtension,
    },
    effects::{self, Effects},
    entities::{self, ENTITY_LIVING, EntitiesExtension, Entity},
    interaction::{BlockUseResult, UseBlock},
    resources::{self, Resources},
    stacks::{self, Displays, ItemStacks},
    tags::{self, Tags},
};
use rand::Rng;
use serde::{Deserialize, Serialize};

use crate::{
    cooking::campfire_recipe,
    pot::{Inventory, SavedItem, Stack},
};

pub(super) const ID: &str = "farmersdelight:stove";
const SLOTS: usize = 6;
const DIRECTIONS: [&str; 4] = ["north", "east", "south", "west"];
const TOP_MIN: f64 = 3.0 / 16.0;
const TOP_MAX: f64 = 13.0 / 16.0;
const TOP_HEIGHT: f64 = 1.0 / 16.0;

struct Host {
    resources: Resources,
    tags: Tags,
    stacks: ItemStacks,
    displays: Displays,
    effects: Effects,
}

static HOST: OnceLock<Host> = OnceLock::new();
static STATES: OnceLock<[[Option<u32>; 2]; 4]> = OnceLock::new();
type Positions = HashMap<&'static str, HashSet<Pos>>;
type DisplayIds = HashMap<(&'static str, Pos), Vec<i32>>;
static ACTIVE: LazyLock<Mutex<Positions>> = LazyLock::new(Mutex::default);
static HAS_ACTIVE: AtomicBool = AtomicBool::new(false);
static DISPLAYS: LazyLock<Mutex<DisplayIds>> = LazyLock::new(Mutex::default);

#[derive(Deserialize, Serialize)]
struct Stove {
    #[serde(rename = "Inventory", default = "inventory")]
    inventory: Inventory,
    #[serde(rename = "CookingTimes", default = "times")]
    progress: IntArray,
    #[serde(rename = "CookingTotalTimes", default = "times")]
    total: IntArray,
    #[serde(flatten)]
    fields: HashMap<String, Value>,
}

fn inventory() -> Inventory {
    Inventory {
        size: SLOTS,
        items: Vec::new(),
    }
}

fn times() -> IntArray {
    IntArray::new(vec![0; SLOTS])
}

impl Stove {
    fn read(bytes: &[u8]) -> Option<Self> {
        let stove: Self = fastnbt::from_bytes(bytes).ok()?;
        let mut used = 0u8;
        if stove.progress.len() != SLOTS
            || stove.total.len() != SLOTS
            || stove.inventory.size != SLOTS
            || stove.inventory.items.len() > SLOTS
        {
            return None;
        }
        for stack in &stove.inventory.items {
            if stack.slot >= SLOTS || stack.stack.count != 1 || used & (1 << stack.slot) != 0 {
                return None;
            }
            used |= 1 << stack.slot;
        }
        Some(stove)
    }

    fn commit(&self, world: World<'_>, pos: Pos, before: &EntitySnapshot) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|bytes| world.compare_entity(pos, before, &bytes))
    }
}

pub(super) fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::CollisionShape)?;
    block_physics::require()?.require_step()?;
    entities::require()?.require_extension(EntitiesExtension::Damage)?;
    let _ = HOST.set(Host {
        resources: resources::require()?,
        tags: tags::require()?,
        stacks: stacks::require()?,
        displays: stacks::require_displays()?,
        effects: effects::require()?,
    });
    Ok(())
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let properties =
        DIRECTIONS.map(|dir| [false, true].map(|lit| format!("facing={dir},lit={lit}")));
    let states: Vec<_> = properties
        .iter()
        .enumerate()
        .flat_map(|(direction, lighting)| {
            lighting
                .iter()
                .enumerate()
                .map(move |(lit, properties)| State {
                    properties,
                    physical: if lit == 0 {
                        "minecraft:bricks"
                    } else {
                        "minecraft:blast_furnace[lit=true]"
                    },
                    model: if lit == 0 {
                        "farmersdelight:block/stove"
                    } else {
                        "farmersdelight:block/stove_on"
                    },
                    rotating_model: "",
                    x: 0,
                    y: direction as i16 * 90,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                })
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Stove",
            entity: ID,
            item_model: "farmersdelight:item/stove",
            states: &states,
        },
        Some(crate::place_block),
    )?;
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    physics.set(registry, ID, 2.0, 6.0, true, "minecraft:bricks")?;
    physics.on_step(registry, &[ID], step)
}

fn step(_: World<'_>, pos: Pos, state: u32, entity: Entity<'_>, careful: bool) {
    if careful
        || !variant(state).is_some_and(|(_, lit)| lit)
        || !entity
            .view()
            .is_some_and(|view| view.kind & ENTITY_LIVING != 0)
    {
        return;
    }
    let Some(body) = entity.body() else {
        return;
    };
    let [x, y, z] = [f64::from(pos.x), f64::from(pos.y) + 1.0, f64::from(pos.z)];
    let min = [x + TOP_MIN, y, z + TOP_MIN];
    let max = [x + TOP_MAX, y + TOP_HEIGHT, z + TOP_MAX];
    if (0..3).all(|axis| body.max[axis] > min[axis] && body.min[axis] < max[axis]) {
        entity.hurt("farmersdelight:stove_burn", 1.0);
    }
}

fn variants() -> Option<&'static [[Option<u32>; 2]; 4]> {
    let content = crate::CONTENT.get()?;
    Some(STATES.get_or_init(|| {
        DIRECTIONS.map(|dir| {
            [false, true].map(|lit| content.state(&format!("{ID}[facing={dir},lit={lit}]")))
        })
    }))
}

fn variant(state: u32) -> Option<(usize, bool)> {
    variants()?.iter().enumerate().find_map(|(dir, lighting)| {
        lighting
            .iter()
            .position(|&value| value == Some(state))
            .map(|lit| (dir, lit == 1))
    })
}

pub(super) fn place(context: Placement<'_>) -> Option<u32> {
    let direction = ((context.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
    variants()?[direction][1]
}

fn covered(world: World<'_>, pos: Pos) -> bool {
    world
        .collision_shape(Pos {
            y: pos.y + 1,
            ..pos
        })
        .is_none_or(|boxes| {
            boxes.iter().any(|b| {
                b.min[0] < TOP_MAX
                    && b.max[0] > TOP_MIN
                    && b.min[1] < TOP_HEIGHT
                    && b.max[1] > 0.0
                    && b.min[2] < TOP_MAX
                    && b.max[2] > TOP_MIN
            })
        })
}

fn update_active(world: World<'_>, pos: Pos, active: bool) {
    let Some(dim) = world.dimension_id() else {
        return;
    };
    let mut worlds = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let positions = worlds.entry(dim).or_default();
    if active {
        positions.insert(pos);
        HAS_ACTIVE.store(true, Ordering::Release);
    } else {
        positions.remove(&pos);
        HAS_ACTIVE.store(
            worlds.values().any(|positions| !positions.is_empty()),
            Ordering::Release,
        );
    }
}

// The release scales each horizontal draw by a widened Java float.
fn stove_drop_motion(cooked: bool, mut gaussian: impl FnMut() -> Option<f64>) -> [f64; 3] {
    if !cooked {
        return [0.0, 0.1, 0.0];
    }
    let scale = f64::from(0.01_f32);
    let x = gaussian().unwrap_or(0.0) * scale;
    let z = gaussian().unwrap_or(0.0) * scale;
    [x, 0.1, z]
}

fn position(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 1.0,
        f64::from(pos.z) + 0.5,
    ]
}

fn display(world: World<'_>, pos: Pos, direction: usize, stove: Option<&Stove>) {
    let Some((host, dim)) = HOST.get().zip(world.dimension_id()) else {
        return;
    };
    let mut displays = DISPLAYS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(old) = displays.remove(&(dim, pos)) {
        for id in old {
            host.displays.remove(world, id);
        }
    }
    let Some(stove) = stove else { return };
    let yaw = -(direction as f32) * std::f32::consts::FRAC_PI_2;
    let (sin, cos) = (yaw / 2.0).sin_cos();
    let half = std::f32::consts::FRAC_1_SQRT_2;
    let (turn_sin, turn_cos) = f64::from(yaw).sin_cos();
    let mut ids = Vec::new();
    for item in &stove.inventory.items {
        let [x, y, z] = position(pos);
        let px = 0.3 - (item.slot % 3) as f64 * 0.3;
        let pz = 0.2 - (item.slot / 3) as f64 * 0.4;
        if let Some(bytes) = item.stack.bytes()
            && let Some(id) = host.displays.spawn_item(
                world,
                &bytes,
                &ItemDisplay {
                    position: [
                        x + px * turn_cos - pz * turn_sin,
                        y + 0.02,
                        z + px * turn_sin + pz * turn_cos,
                    ],
                    rotation: [cos * half, sin * half, -sin * half, cos * half],
                    scale: 0.375,
                    context: 8,
                    interpolation: 0,
                },
            )
        {
            ids.push(id);
        }
    }
    if !ids.is_empty() {
        displays.insert((dim, pos), ids);
    }
}

pub(super) fn tick(world: World<'_>, events: &[ContentEvent]) {
    for event in events {
        if !matches!(
            event.reason,
            STATE_CHANGED | MOVED_STATE_CHANGED | LOADED | UNLOADED
        ) || (variant(event.state).is_none() && variant(event.previous).is_none())
        {
            continue;
        }
        let pos = event.position;
        if let Some((direction, _)) = variant(event.state)
            && event.reason != UNLOADED
        {
            let saved = world.entity(pos).and_then(|nbt| Stove::read(&nbt));
            update_active(
                world,
                pos,
                saved
                    .as_ref()
                    .is_some_and(|s| !s.inventory.items.is_empty()),
            );
            display(world, pos, direction, saved.as_ref());
        } else {
            update_active(world, pos, false);
            display(world, pos, 0, None);
        }
    }
    if !HAS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let Some(dim) = world.dimension_id() else {
        return;
    };
    let positions: Vec<_> = ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(dim)
        .into_iter()
        .flatten()
        .copied()
        .collect();
    for pos in positions {
        cook(world, pos);
    }
}

fn cook(world: World<'_>, pos: Pos) -> Option<()> {
    let host = HOST.get()?;
    let snapshot = world.entity_snapshot(pos)?;
    let (direction, lit) = variant(snapshot.state)?;
    let mut stove = Stove::read(&snapshot.nbt)?;
    let covered = covered(world, pos);
    let mut dropped = Vec::new();
    let mut changed = false;
    stove.inventory.items.retain(|item| {
        let slot = item.slot;
        if covered {
            dropped.push((item.stack.clone(), false));
            return false;
        }
        let progress = &mut stove.progress[slot];
        if !lit {
            let next = progress
                .saturating_sub(2)
                .clamp(0, stove.total[slot].max(0));
            changed |= *progress != next;
            *progress = next;
            return true;
        }
        changed = true;
        *progress = progress.saturating_add(1);
        if *progress < stove.total[slot] {
            return true;
        }
        let result = campfire_recipe(host.resources, host.tags, &item.stack.id)
            .and_then(|recipe| Stack::result(&recipe.result));
        let cooked = result.is_some();
        let stack = result.unwrap_or_else(|| item.stack.clone());
        if host.stacks.registry_id(&stack.id).is_none() {
            return true;
        }
        dropped.push((stack, cooked));
        false
    });
    if (changed || !dropped.is_empty()) && !stove.commit(world, pos, &snapshot) {
        return None;
    }
    if !dropped.is_empty() {
        for (item, cooked) in dropped {
            let bytes = item.bytes()?;
            let motion = stove_drop_motion(cooked, || world.random_gaussian());
            host.stacks.spawn(world, position(pos), motion, &bytes);
        }
        display(world, pos, direction, Some(&stove));
    }
    if stove.inventory.items.is_empty() {
        update_active(world, pos, false);
    } else if lit && rand::rng().random::<f32>() < 0.2 {
        host.effects.particles(
            world,
            "minecraft:smoke",
            position(pos),
            [0.3, 0.0, 0.2],
            0.0005,
            3,
        );
    }
    Some(())
}

pub(super) fn use_block(event: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    let (direction, lit) = variant(event.state)?;
    Some(use_stove(event, direction, lit).unwrap_or(BlockUseResult::Pass))
}

fn use_stove(event: &mut UseBlock<'_>, direction: usize, lit: bool) -> Option<BlockUseResult> {
    let host = HOST.get()?;
    let hand = event.stack.read()?;
    let item = Stack::read(&hand)?;
    let shovel = item.id.starts_with("minecraft:") && item.id.ends_with("_shovel");
    let toggle = match (lit, item.id.as_str()) {
        (false, "minecraft:flint_and_steel") => Some(("minecraft:item.flintandsteel.use", None)),
        (false, "minecraft:fire_charge") => Some((
            "minecraft:item.firecharge.use",
            Some(if item.count > 1 {
                item.clone().with_count(item.count - 1).bytes()?
            } else {
                Vec::new()
            }),
        )),
        (true, "minecraft:water_bucket") => Some((
            "minecraft:block.fire.extinguish",
            Some(Stack::plain("minecraft:bucket").bytes()?),
        )),
        (true, _) if shovel => Some(("minecraft:block.fire.extinguish", None)),
        _ => None,
    };
    if let Some((sound, replacement)) = toggle {
        if !event.world.compare_state(
            event.position,
            event.state,
            variants()?[direction][usize::from(!lit)]?,
        ) {
            return Some(BlockUseResult::Fail);
        }
        if !event.creative {
            let updated = replacement.or_else(|| host.stacks.damage(&hand, 1))?;
            event.stack.write(&updated);
        }
        host.effects.play_sound(
            event.world,
            position(event.position),
            sound,
            effects::SOUND_BLOCKS,
            1.0,
            1.0,
        );
        return Some(BlockUseResult::Success);
    }

    if covered(event.world, event.position) {
        return None;
    }
    let recipe = campfire_recipe(host.resources, host.tags, &item.id)?;
    let before = event.world.entity_snapshot(event.position)?;
    let mut stove = Stove::read(&before.nbt)?;
    let Some(slot) = empty_slot(&stove) else {
        return Some(BlockUseResult::Consume);
    };
    set_ingredient(&mut stove, slot, item.clone(), recipe.cook_time)?;
    let bytes = fastnbt::to_bytes(&stove).ok()?;
    let committed = if event.creative {
        event.world.compare_entity(event.position, &before, &bytes)
    } else {
        let remaining = if item.count == 1 {
            Vec::new()
        } else {
            let count = item.count - 1;
            item.with_count(count).bytes()?
        };
        event.compare_hand_block(&hand, &remaining, &before, &bytes)
    };
    if !committed {
        return Some(BlockUseResult::Fail);
    }
    update_active(event.world, event.position, true);
    display(event.world, event.position, direction, Some(&stove));
    host.effects.play_sound(
        event.world,
        position(event.position),
        "minecraft:block.lantern.place",
        effects::SOUND_BLOCKS,
        0.5,
        1.0,
    );
    Some(BlockUseResult::Success)
}

fn empty_slot(stove: &Stove) -> Option<usize> {
    (0..SLOTS).find(|slot| {
        stove
            .inventory
            .items
            .iter()
            .all(|entry| &entry.slot != slot)
    })
}

fn set_ingredient(stove: &mut Stove, slot: usize, item: Stack, cook_time: u32) -> Option<()> {
    stove.inventory.items.push(SavedItem {
        slot,
        stack: item.with_count(1),
    });
    stove.progress[slot] = 0;
    stove.total[slot] = i32::try_from(cook_time).ok()?;
    Some(())
}

pub(super) fn offer_food(
    world: World<'_>,
    pos: Pos,
    state: u32,
    bytes: &[u8],
    simulate: bool,
) -> Option<u32> {
    let (direction, _) = variant(state)?;
    if covered(world, pos) {
        return None;
    }
    let host = HOST.get()?;
    let item = Stack::read(bytes)?;
    let recipe = campfire_recipe(host.resources, host.tags, &item.id)?;
    let snapshot = world.entity_snapshot(pos)?;
    if snapshot.state != state {
        return None;
    }
    let mut stove = Stove::read(&snapshot.nbt)?;
    let slot = empty_slot(&stove)?;
    if !simulate {
        set_ingredient(&mut stove, slot, item, recipe.cook_time)?;
        let bytes = fastnbt::to_bytes(&stove).ok()?;
        world.compare_entity(pos, &snapshot, &bytes).then_some(())?;
        update_active(world, pos, true);
        display(world, pos, direction, Some(&stove));
    }
    Some(1)
}

pub(super) fn replaced(world: World<'_>, event: &ContentEvent) {
    if variant(event.previous).is_none()
        || variant(event.state).is_some()
        || matches!(event.reason, MOVED_STATE_CHANGED | UNLOADED)
    {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let Some(stove) = world
        .block_entity(event.position)
        .and_then(|nbt| Stove::read(&nbt))
    else {
        return;
    };
    for item in stove.inventory.items {
        if let Some(bytes) = item.stack.bytes() {
            host.stacks
                .spawn(world, position(event.position), [0.0, 0.1, 0.0], &bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::stove_drop_motion;

    #[test]
    fn cooked_output_maps_independent_draws_to_x_then_z() {
        let mut draws = [Some(-2.0), Some(3.0)].into_iter();
        let motion = stove_drop_motion(true, || draws.next().expect("two horizontal samples"));
        let scale = f64::from(0.01_f32);
        assert_eq!(motion, [-2.0 * scale, 0.1, 3.0 * scale]);
        assert_eq!(draws.next(), None);
    }

    #[test]
    fn uncooked_ejection_preserves_motion_without_sampling() {
        assert_eq!(
            stove_drop_motion(false, || panic!("raw ejection must not draw")),
            [0.0, 0.1, 0.0]
        );
    }

    #[test]
    fn missing_sampler_keeps_vertical_motion_and_does_not_reuse_other_axis() {
        let mut draws = [None, Some(-1.0)].into_iter();
        assert_eq!(
            stove_drop_motion(true, || draws.next().expect("two horizontal samples")),
            [0.0, 0.1, -f64::from(0.01_f32)]
        );
        assert_eq!(stove_drop_motion(true, || None), [0.0, 0.1, 0.0]);
    }
}
