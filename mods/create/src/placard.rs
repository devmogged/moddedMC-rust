//! Create 6.0.10's item-holding, component-aware Placard.
use std::collections::{HashMap, HashSet};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, RedstoneQuery, UseBlock},
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, STACKS, StateIds,
    belt_inventory::{self, TransportedItemStack, count, with_count},
    belt_tunnel::{read, shift},
    filtering,
    kinetics::FACES,
    processing_recipes::item_id,
    steam_engine::{compose, spin},
};

pub(crate) const ID: &str = "create:placard";
const PULSE: i32 = 19;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placard {
    support: u8,
    facing: u8,
    wet: bool,
    powered: bool,
}

impl Placard {
    fn all() -> impl Iterator<Item = Self> {
        (2..6).flat_map(|facing| {
            [0, 1, facing ^ 1].into_iter().flat_map(move |support| {
                (0..4).map(move |bits| Self {
                    support,
                    facing,
                    wet: bits & 1 != 0,
                    powered: bits & 2 != 0,
                })
            })
        })
    }
    fn properties(self) -> String {
        let face = match self.support {
            0 => "floor",
            1 => "ceiling",
            _ => "wall",
        };
        format!(
            "face={face},facing={},powered={},waterlogged={}",
            DIRECTIONS[self.facing as usize], self.powered, self.wet
        )
    }
    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.properties()))
    }
    fn rotations(self) -> (i16, i16) {
        let yaw = match self.facing {
            2 => 0,
            3 => 180,
            4 => 270,
            _ => 90,
        };
        match self.support {
            0 => (0, yaw),
            1 => (180, (yaw + 180) % 360),
            _ => (90, yaw),
        }
    }
    fn shape(self) -> [ShapeBox; 1] {
        let (min, max) = match self.support {
            0 => ([2, 0, 2], [14, 3, 14]),
            1 => ([2, 13, 2], [14, 16, 14]),
            2 => ([2, 2, 0], [14, 14, 3]),
            3 => ([2, 2, 13], [14, 14, 16]),
            4 => ([0, 2, 2], [3, 14, 14]),
            _ => ([13, 2, 2], [16, 14, 14]),
        };
        [ShapeBox { min, max }]
    }
    fn supported(self, world: World<'_>, pos: Pos) -> bool {
        world
            .collision_shape(shift(pos, self.support))
            .is_some_and(|boxes| !boxes.is_empty())
    }
    fn display(self, pos: Pos, block: bool) -> ItemDisplay {
        let yaw: f32 = [0.0, 180.0, -90.0, 90.0][(self.facing - 2) as usize];
        let yaw = if self.support == 1 { yaw + 180.0 } else { yaw };
        let pitch: f32 = match self.support {
            0 => 90.0,
            1 => -90.0,
            _ => 0.0,
        };
        let normal = FACES[(self.support ^ 1) as usize];
        let origin = [pos.x, pos.y, pos.z];
        ItemDisplay {
            position: std::array::from_fn(|i| {
                f64::from(origin[i]) + 0.5 - f64::from(normal[i]) * 4.5 / 16.0
            }),
            rotation: compose(spin(1, yaw.to_radians()), spin(0, pitch.to_radians())),
            scale: if block { 0.5 } else { 0.375 },
            ..belt_inventory::item_display([0.0; 3], 0, true)
        }
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Placard::all()
        .map(|state| {
            (
                state,
                state.properties(),
                format!("minecraft:iron_chain[axis=y,waterlogged={}]", state.wet),
                state.shape(),
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(state, properties, physical, shape)| {
            let (x, y) = state.rotations();
            State {
                properties,
                physical,
                model: "",
                rotating_model: "create:block/placard",
                x: 0,
                y: 0,
                orientation: crate::directed_detector::orientation(x, y),
                shape,
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Placard",
            entity: ID,
            item_model: "create:item/placard",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for state in Placard::all() {
        states.add(content, ID, &state.properties(), None);
        if let Some(id) = state.id(content) {
            states.placards.insert(id, state);
        }
    }
}

pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    if args.face >= 6 {
        return None;
    }
    let horizontal = crate::nearest_looking_direction(args.yaw, 0.0);
    let state = Placard {
        support: args.face,
        facing: match args.face {
            0 => horizontal ^ 1,
            1 => horizontal,
            _ => args.face ^ 1,
        },
        powered: false,
        wet: args.world.fluid_id(args.position).as_deref() == Some("minecraft:water"),
    };
    state
        .supported(args.world, args.position)
        .then(|| state.id(*CONTENT.get()?))
        .flatten()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    #[serde(rename = "PoweredTicks")]
    remaining: i32,
    #[serde(rename = "Item", skip_serializing_if = "Option::is_none")]
    item: Option<Value>,
}

impl Data {
    fn load(world: World<'_>, pos: Pos) -> Option<Self> {
        let mut data: Self = fastnbt::from_bytes(&world.entity(pos)?).ok()?;
        data.remaining = data.remaining.clamp(0, PULSE);
        if data.item.as_ref().is_some_and(|item| {
            item_id(item).is_none_or(|id| id == "minecraft:air") || count(item) <= 0
        }) {
            data.item = None;
        }
        Some(data)
    }
    fn save(&self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(self).is_ok_and(|bytes| world.set_entity(pos, &bytes))
    }
    fn accepts(&self, probe: &Value) -> bool {
        self.item
            .as_ref()
            .is_some_and(|sample| filtering::matches_sample(sample, probe, true, 16))
    }
    fn step(&mut self) -> bool {
        self.remaining = (self.remaining - 1).max(0);
        self.remaining == 0
    }
}

#[derive(Default)]
pub(crate) struct Active {
    displays: HashMap<Pos, Option<TransportedItemStack>>,
    pending: HashSet<Pos>,
    dirty: HashSet<Pos>,
}

fn notify(world: World<'_>, pos: Pos, state: Placard) {
    world.update_neighbors(pos);
    world.update_neighbors(shift(pos, state.support));
}

fn power(world: World<'_>, pos: Pos, state: Placard, value: bool) -> bool {
    if state.powered == value {
        return true;
    }
    let Some(id) = CONTENT.get().and_then(|&content| {
        Placard {
            powered: value,
            ..state
        }
        .id(content)
    }) else {
        return false;
    };
    if world.write(&[BlockUpdate {
        position: pos,
        state: id,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return false;
    }
    notify(world, pos, state);
    true
}

pub(crate) fn signal(state: Placard, query: &RedstoneQuery<'_>) -> u8 {
    if state.powered && (!query.direct || query.direction == state.support ^ 1) {
        15
    } else {
        0
    }
}

fn sound(world: World<'_>, pos: Pos, name: &str) {
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            name,
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
}

pub(crate) fn use_block(
    context: &mut UseBlock<'_>,
    state: Placard,
    active: &mut Active,
) -> BlockUseResult {
    if context.sneaking {
        return BlockUseResult::Pass;
    }
    let Some(probe) = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<Value>(&bytes).ok())
    else {
        return BlockUseResult::Fail;
    };
    if item_id(&probe).is_none() || count(&probe) <= 0 {
        return BlockUseResult::Fail;
    }
    let world = context.world;
    let pos = context.position;
    let Some(mut data) = Data::load(world, pos) else {
        return BlockUseResult::Fail;
    };
    if data.item.is_none() {
        if !context.player.is_some_and(|player| player.may_build()) {
            return BlockUseResult::Fail;
        }
        data.item = Some(with_count(&probe, 1));
        if !data.save(world, pos) {
            return BlockUseResult::Fail;
        }
        if !context.creative {
            context.stack.shrink(1);
        }
        sound(world, pos, "minecraft:entity.item_frame.add_item");
        active.displays.entry(pos).or_default();
        active.dirty.insert(pos);
        return BlockUseResult::Success;
    }
    if state.powered {
        return BlockUseResult::Fail;
    }
    if !data.accepts(&probe) {
        sound(world, pos, "create:deny");
        return BlockUseResult::Success;
    }
    data.remaining = PULSE;
    if !data.save(world, pos) {
        return BlockUseResult::Fail;
    }
    if !power(world, pos, state, true) {
        data.remaining = 0;
        data.save(world, pos);
        return BlockUseResult::Fail;
    }
    active.pending.insert(pos);
    sound(world, pos, "create:confirm");
    BlockUseResult::Success
}

pub(crate) fn event(
    world: World<'_>,
    states: &StateIds,
    active: &mut Active,
    event: &ContentEvent,
) {
    let pos = event.position;
    let state = (event.reason != content::UNLOADED)
        .then(|| states.placards.get(&read(world, pos)).copied())
        .flatten();
    if let Some(state) = state {
        active.displays.entry(pos).or_default();
        active.dirty.insert(pos);
        if state.powered {
            active.pending.insert(pos);
        } else {
            active.pending.remove(&pos);
        }
        if event.reason == content::NEIGHBOR_CHANGED
            && read(world, shift(pos, state.support)) != content::UNLOADED_STATE
            && !state.supported(world, pos)
        {
            world.destroy(pos, true);
        }
    } else {
        active.pending.remove(&pos);
        active.dirty.remove(&pos);
        if let Some(Some(display)) = active.displays.remove(&pos) {
            belt_inventory::remove_display(world, &display);
        }
        if event.reason != content::UNLOADED
            && let Some(&old) = states.placards.get(&event.previous)
            && old.powered
        {
            notify(world, pos, old);
        }
    }
}

pub(crate) fn tick(world: World<'_>, states: &StateIds, active: &mut Active) {
    active.pending.retain(|&pos| {
        let Some(&state) = states.placards.get(&read(world, pos)) else {
            return false;
        };
        if !state.powered {
            return false;
        }
        let Some(mut data) = Data::load(world, pos) else {
            return true;
        };
        if data.step() {
            if !data.save(world, pos) {
                return true;
            }
            !power(world, pos, state, false)
        } else {
            data.save(world, pos);
            true
        }
    });
    for pos in active.dirty.drain() {
        let Some(&state) = states.placards.get(&read(world, pos)) else {
            continue;
        };
        let Some(visible) = active.displays.get_mut(&pos) else {
            continue;
        };
        let Some(data) = Data::load(world, pos) else {
            continue;
        };
        let block = data
            .item
            .as_ref()
            .and_then(|item| fastnbt::to_bytes(item).ok())
            .and_then(|bytes| STACKS.get()?.info(&bytes))
            .is_some_and(|info| info.block);
        filtering::render(
            world,
            data.item.as_ref(),
            visible,
            state.display(pos, block),
        );
    }
}

pub(crate) fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some(states) = crate::states() else {
        return;
    };
    if matches!(
        event.reason,
        content::UNLOADED | content::MOVED_STATE_CHANGED
    ) || !states.placards.contains_key(&event.previous)
        || states.placards.contains_key(&event.state)
    {
        return;
    }
    let Some(item) = Data::load(world, event.position).and_then(|data| data.item) else {
        return;
    };
    if let (Some(stacks), Ok(bytes)) = (STACKS.get(), fastnbt::to_bytes(&item)) {
        let center =
            [event.position.x, event.position.y, event.position.z].map(|v| f64::from(v) + 0.5);
        stacks.spawn(world, center, [0.0, 0.125, 0.0], &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_states_and_attached_shapes() {
        assert_eq!(
            Placard::all()
                .map(Placard::properties)
                .collect::<HashSet<_>>()
                .len(),
            48
        );
        for state in Placard::all() {
            let shape = state.shape()[0];
            let axis = crate::kinetics::face_axis(state.support) as usize;
            assert_eq!(shape.max[axis] - shape.min[axis], 3);
            if state.support % 2 == 0 {
                assert_eq!(shape.min[axis], 0);
            } else {
                assert_eq!(shape.max[axis], 16);
            }
        }
    }
    #[test]
    fn probe_matches_exact_components_without_consuming_displayed_item() {
        let item = fastnbt::nbt!({"id":"minecraft:shears","count":1i32,"components":{"minecraft:damage":5i32}});
        let different = fastnbt::nbt!({"id":"minecraft:shears","count":1i32,"components":{"minecraft:damage":6i32}});
        let data = Data {
            item: Some(item.clone()),
            remaining: PULSE,
        };
        assert!(data.accepts(&item));
        assert!(!data.accepts(&different));
        assert_eq!(data.item, Some(item));
        let mut restored: Data = fastnbt::from_bytes(&fastnbt::to_bytes(&data).unwrap()).unwrap();
        for _ in 0..18 {
            assert!(!restored.step());
        }
        assert!(restored.step());
        assert_eq!(restored.item, data.item);
    }
}
