use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        EXTERNAL_NBT_CHANGED, LOADED, MOVED_STATE_CHANGED, NEIGHBOR_CHANGED, STATE_CHANGED,
        ShapeBox, UNLOADED,
    },
    block_physics,
    containers::{self, GroundBlockEntityInsert},
    content::{Block, Content, ContentEvent, Placement, State, World, WorldExtension},
    fluid_world::{self, FluidWorld},
    player_transactions::BlockEntityEdit,
    stacks::{self, GroundEntities},
};

use super::{HOST as STORAGE, Saved, Slots, Stack, refresh_slots};

pub(crate) const IDS: [&str; 2] = [
    "farmersdelight:wooden_basket",
    "farmersdelight:bamboo_basket",
];
const WOODS: [(&str, &str); 2] = [
    ("Wooden Basket", "minecraft:oak_planks"),
    ("Bamboo Basket", "minecraft:bamboo_planks"),
];
const FACINGS: [&str; ROTATIONS.len()] = ["down", "up", "north", "south", "west", "east"];
const ROTATIONS: [(i16, i16); 6] = [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)];
const AXIS: [usize; 6] = [1, 1, 2, 2, 0, 0];
pub(super) const TRANSFER_COOLDOWN: i32 = 8;

struct Host {
    ground: GroundEntities,
    insert: GroundBlockEntityInsert,
    fluids: FluidWorld,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct BasketTrack {
    state: u32,
    incarnation: u64,
    cooldown: i32,
    awaiting_loot: bool,
    synced: bool,
}

static HOST: OnceLock<Host> = OnceLock::new();
type Baskets = HashMap<&'static str, HashMap<Pos, BasketTrack>>;
static LOADED_BASKETS: LazyLock<Mutex<Baskets>> = LazyLock::new(Mutex::default);
static HAS_LOADED_BASKETS: AtomicBool = AtomicBool::new(false);

fn mark_dirty(positions: &mut HashMap<Pos, BasketTrack>, pos: Pos) {
    if let Some(track) = positions.get_mut(&pos) {
        track.synced = false;
    }
}

pub(super) fn note_dirty(world: World<'_>, pos: Pos) {
    if !HAS_LOADED_BASKETS.load(Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    if let Some(positions) = LOADED_BASKETS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_mut(&dimension)
    {
        mark_dirty(positions, pos);
    }
}

fn external_basket_position(
    event: &ContentEvent,
    is_basket: impl FnOnce(u32) -> bool,
) -> Option<Pos> {
    (event.reason == EXTERNAL_NBT_CHANGED && is_basket(event.state)).then_some(event.position)
}

pub(crate) fn note_external_change(world: World<'_>, event: &ContentEvent) {
    if let Some(pos) = external_basket_position(event, |state| variant(state).is_some()) {
        note_dirty(world, pos);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Basket {
    variant: usize,
    face: usize,
    enabled: bool,
    wet: bool,
}

impl Basket {
    fn properties(self) -> String {
        format!(
            "enabled={},facing={},waterlogged={}",
            self.enabled, FACINGS[self.face], self.wet
        )
    }

    fn state(self, content: Content) -> Option<u32> {
        content.state(&format!("{}[{}]", IDS[self.variant], self.properties()))
    }

    pub(super) fn id(self) -> &'static str {
        IDS[self.variant]
    }

    fn collection_box(self, pos: Pos) -> ([f64; 3], [f64; 3]) {
        let mut min = [pos.x, pos.y, pos.z].map(f64::from);
        let mut max = min.map(|n| n + 1.0);
        let axis = AXIS[self.face];
        if self.face.is_multiple_of(2) {
            min[axis] -= 1.0;
        } else {
            max[axis] += 1.0;
        }
        (min, max)
    }
}

fn states(variant: usize) -> impl Iterator<Item = Basket> {
    // Register the released unpowered, dry, upward-facing default first.
    [1, 0, 2, 3, 4, 5].into_iter().flat_map(move |face| {
        [true, false].into_iter().flat_map(move |enabled| {
            [false, true].map(|wet| Basket {
                variant,
                face,
                enabled,
                wet,
            })
        })
    })
}

pub(super) fn variant(id: u32) -> Option<Basket> {
    static STATES: OnceLock<HashMap<u32, Basket>> = OnceLock::new();
    let content = *crate::CONTENT.get()?;
    STATES
        .get_or_init(|| {
            (0..IDS.len())
                .flat_map(states)
                .filter_map(|basket| Some((basket.state(content)?, basket)))
                .collect()
        })
        .get(&id)
        .copied()
}

pub(crate) fn start(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::NeighborSignal)?;
    let _ = HOST.set(Host {
        ground: stacks::require_ground_entities()?,
        insert: containers::require_ground_block_entity_insert()?,
        fluids: fluid_world::require()?,
    });
    Ok(())
}

fn hollow_shape(face: usize) -> Vec<ShapeBox> {
    let mut min = [2; 3];
    let mut max = [14; 3];
    if face.is_multiple_of(2) {
        min[AXIS[face]] = 0;
    } else {
        max[AXIS[face]] = 16;
    }
    let mut exterior = ShapeBox {
        min: [0; 3],
        max: [16; 3],
    };
    let mut shape = Vec::with_capacity(5);
    for axis in 0..3 {
        if min[axis] != 0 {
            let mut wall = exterior;
            wall.max[axis] = min[axis];
            shape.push(wall);
        }
        if max[axis] != 16 {
            let mut wall = exterior;
            wall.min[axis] = max[axis];
            shape.push(wall);
        }
        exterior.min[axis] = min[axis];
        exterior.max[axis] = max[axis];
    }
    shape
}

pub(crate) fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let shapes = std::array::from_fn::<_, 6, _>(hollow_shape);
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (index, (name, material)) in WOODS.into_iter().enumerate() {
        let id = IDS[index];
        let path = id.trim_start_matches("farmersdelight:");
        let model = format!("farmersdelight:block/{path}");
        let definitions: Vec<_> = states(index)
            .map(|state| (state, state.properties()))
            .collect();
        let states: Vec<_> = definitions
            .iter()
            .map(|(state, properties)| {
                let (x, y) = ROTATIONS[state.face];
                let physical = if state.wet {
                    "minecraft:oak_slab[type=bottom,waterlogged=true]"
                } else {
                    "minecraft:oak_slab[type=bottom,waterlogged=false]"
                };
                State {
                    properties,
                    model: &model,
                    physical,
                    rotating_model: "",
                    x,
                    y,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &shapes[state.face],
                }
            })
            .collect();
        content.add_block(
            reg,
            &Block {
                id,
                display_name: name,
                entity: "farmersdelight:basket",
                item_model: &format!("farmersdelight:item/{path}"),
                states: &states,
            },
            Some(crate::place_block),
        )?;
        physics.set(reg, id, 1.5, 1.5, false, material)?;
    }
    Ok(())
}

fn opening_facing(yaw: f32, pitch: f32) -> usize {
    let (sin_pitch, cos_pitch) = pitch.to_radians().sin_cos();
    let (sin_yaw, cos_yaw) = yaw.to_radians().sin_cos();
    let x_wins = sin_yaw.abs() > cos_yaw.abs();
    let horizontal = if x_wins { sin_yaw.abs() } else { cos_yaw.abs() };
    if sin_pitch.abs() > horizontal * cos_pitch {
        usize::from(sin_pitch >= 0.0)
    } else if x_wins {
        4 + usize::from(sin_yaw > 0.0)
    } else {
        2 + usize::from(cos_yaw < 0.0)
    }
}

pub(crate) fn place(context: Placement<'_>) -> Option<u32> {
    let initial = variant(context.state)?;
    let face = opening_facing(context.yaw, context.pitch);
    let wet = context.world.fluid_id(context.position).as_deref() == Some("minecraft:water");
    Basket {
        face,
        wet,
        ..initial
    }
    .state(*crate::CONTENT.get()?)
}

fn insert(slots: &mut Slots, item: &Stack, limit: u32) -> u32 {
    let mut remaining = item.count;
    for slot in slots {
        let amount = match slot {
            Some(stored) if stored.same_item(item) => limit.saturating_sub(stored.count),
            None => limit,
            _ => continue,
        }
        .min(remaining);
        if amount == 0 {
            continue;
        }
        let previous = slot.as_ref().map_or(0, |stack| stack.count);
        *slot = Some(item.clone().with_count(previous + amount));
        remaining -= amount;
        if remaining == 0 {
            break;
        }
    }
    item.count - remaining
}

fn collect(world: World<'_>, pos: Pos, host: &Host, track: &mut BasketTrack) -> Option<()> {
    let storage = STORAGE.get()?;
    let basket = if !track.synced || track.cooldown > 0 {
        let snapshot = world.entity_snapshot(pos)?;
        let basket = variant(snapshot.state)?;
        let (mut data, slots) = Saved::decode(&snapshot.nbt)?;
        let cooldown = data.cooldown.unwrap_or_default();
        let awaiting_loot = data.table.is_some();
        track.state = snapshot.state;
        track.incarnation = snapshot.incarnation;
        track.awaiting_loot = awaiting_loot;
        track.synced = true;
        if cooldown > 0 {
            data.cooldown = Some(cooldown - 1);
            if !world.compare_entity(pos, &snapshot, &data.encode(&slots)?) {
                track.synced = false;
                return Some(());
            }
            track.cooldown = cooldown - 1;
            if cooldown > 1 {
                return Some(());
            }
        } else {
            track.cooldown = 0;
        }
        if !basket.enabled || awaiting_loot {
            return Some(());
        }
        basket
    } else {
        let basket = variant(track.state)?;
        if !basket.enabled || track.awaiting_loot {
            return Some(());
        }
        basket
    };
    let (min, max) = basket.collection_box(pos);
    let items = host.ground.query(world, min, max, false);
    if items.is_empty() {
        return Some(());
    }
    let expected_state = track.state;
    let expected_incarnation = track.incarnation;
    for id in items {
        let mut stale = false;
        let result = storage.entities.with_entity(world, id, |entity| {
            let current = world.entity_snapshot(pos)?;
            if current.state != expected_state || current.incarnation != expected_incarnation {
                stale = true;
                return None;
            }
            let (mut data, mut slots) = Saved::decode(&current.nbt)?;
            if data.cooldown.unwrap_or_default() > 0 || data.table.is_some() {
                stale = true;
                return None;
            }
            let stack = storage.stacks.entity_stack(entity)?;
            let item = Stack::read(&stack)?;
            let limit = storage.stacks.info(&stack)?.max_count;
            let amount = insert(&mut slots, &item, limit);
            if amount == 0 {
                return None;
            }
            let full = amount == item.count;
            if full {
                data.cooldown = Some(TRANSFER_COOLDOWN);
            }
            let saved = data.encode(&slots)?;
            refresh_slots(world, pos, &current, &slots, || {
                host.insert.compare(
                    world,
                    entity,
                    &stack,
                    amount,
                    BlockEntityEdit {
                        position: pos,
                        expected: &current,
                        replacement: &saved,
                    },
                )
            })?;
            Some(full)
        });
        if stale {
            track.synced = false;
            break;
        }
        if result == Some(Some(true)) {
            track.cooldown = TRANSFER_COOLDOWN;
            break;
        }
    }
    Some(())
}

pub(crate) fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_LOADED_BASKETS.load(Ordering::Acquire) {
        return;
    }
    let Some((host, dimension)) = HOST.get().zip(world.dimension_id()) else {
        return;
    };
    let mut redstone_updates = Vec::new();
    for event in events {
        if !matches!(
            event.reason,
            NEIGHBOR_CHANGED | LOADED | STATE_CHANGED | MOVED_STATE_CHANGED
        ) || variant(event.state).is_none()
        {
            continue;
        }
        let Some(state) = crate::crops::at(world, event.position).filter(|&id| id == event.state)
        else {
            continue;
        };
        let Some(basket) = variant(state) else {
            continue;
        };
        if basket.wet && event.reason == NEIGHBOR_CHANGED {
            host.fluids
                .schedule_default_tick(world, event.position, "minecraft:water");
        }
        let enabled = !world.has_neighbor_signal(event.position);
        if enabled != basket.enabled
            && let Some(next) = crate::CONTENT
                .get()
                .and_then(|&content| Basket { enabled, ..basket }.state(content))
            && world.compare_state(event.position, state, next)
        {
            redstone_updates.push((event.position, next));
        }
    }
    let mut positions: Vec<(Pos, BasketTrack)> = {
        let mut active = LOADED_BASKETS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if events.is_empty() {
            let Some(positions) = active.get(&dimension) else {
                return;
            };
            if positions.is_empty() {
                return;
            }
            positions
                .iter()
                .map(|(&pos, &track)| (pos, track))
                .collect()
        } else {
            let positions = active.entry(dimension).or_default();
            for event in events {
                if variant(event.state).is_none() && variant(event.previous).is_none() {
                    continue;
                }
                if event.reason == UNLOADED || variant(event.state).is_none() {
                    positions.remove(&event.position);
                } else if matches!(event.reason, LOADED | STATE_CHANGED | MOVED_STATE_CHANGED) {
                    positions.insert(
                        event.position,
                        BasketTrack {
                            state: event.state,
                            ..BasketTrack::default()
                        },
                    );
                }
            }
            for (pos, next_state) in redstone_updates {
                if let Some(track) = positions.get_mut(&pos) {
                    track.state = next_state;
                }
            }
            let collected: Vec<_> = positions
                .iter()
                .map(|(&pos, &track)| (pos, track))
                .collect();
            HAS_LOADED_BASKETS.store(
                active.values().any(|positions| !positions.is_empty()),
                Ordering::Release,
            );
            collected
        }
    };
    let mut changed = Vec::new();
    for (pos, track) in &mut positions {
        let before = *track;
        collect(world, *pos, host, track);
        if *track != before {
            changed.push((*pos, *track));
        }
    }
    if !changed.is_empty() {
        let mut active = LOADED_BASKETS
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(entries) = active.get_mut(&dimension) {
            for (pos, track) in changed {
                if let Some(entry) = entries.get_mut(&pos) {
                    *entry = track;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_basket_edits_only_dirty_existing_basket_cookies() {
        let pos = Pos { x: 1, y: 2, z: 3 };
        let other = Pos { x: 2, ..pos };
        let absent = Pos { x: 3, ..pos };
        let initial = BasketTrack {
            state: 7,
            incarnation: 18,
            cooldown: 6,
            awaiting_loot: true,
            synced: true,
        };
        let mut positions = HashMap::from([(pos, initial), (other, initial)]);
        let event = |position, state, reason| ContentEvent {
            position,
            previous: state,
            state,
            reason,
        };
        for event in [
            event(pos, 7, STATE_CHANGED),
            event(pos, 9, EXTERNAL_NBT_CHANGED),
            event(absent, 7, EXTERNAL_NBT_CHANGED),
        ] {
            if let Some(pos) = external_basket_position(&event, |state| state == 7) {
                mark_dirty(&mut positions, pos);
            }
            assert!(positions[&pos] == initial && positions[&other] == initial);
            assert_eq!(positions.len(), 2);
        }

        let position = external_basket_position(
            &event(pos, 7, EXTERNAL_NBT_CHANGED),
            |state| state == 7,
        )
        .unwrap();
        mark_dirty(&mut positions, position);
        assert!(
            positions[&pos]
                == BasketTrack {
                    synced: false,
                    ..initial
                }
        );
        assert!(positions[&other] == initial);
        assert_eq!(positions.len(), 2);
    }
}
