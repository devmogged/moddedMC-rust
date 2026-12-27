//! Create 6.0.10's item-holding, component-aware Placard.
use std::collections::{HashMap, HashSet};

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{
        self, Block, Content, ContentEvent, EntitySnapshot, Placement, ShapeBox, State, World,
    },
    effects::SOUND_BLOCKS,
    interaction::{BlockAttackStart, BlockUseResult, RedstoneQuery, UseBlock},
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    CONTENT, DIRECTIONS, EFFECTS, STACKS, StateIds,
    belt_inventory::{self, TransportedItemStack, count, with_count},
    belt_tunnel::{read, shift},
    filtering,
    kinetics::FACES,
    manual_machine_pickup,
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
        crate::release_support::PLACARD.check_shape(world, pos, self.support) == Some(true)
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
        Self::from_nbt(&world.entity(pos)?)
    }
    fn from_nbt(bytes: &[u8]) -> Option<Self> {
        let mut data: Self = fastnbt::from_bytes(bytes).ok()?;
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

fn update_timer(
    world: World<'_>,
    pos: Pos,
    expected: &EntitySnapshot,
    state: Placard,
    ticks: i32,
) -> bool {
    let Ok(mut fields) = fastnbt::from_bytes::<HashMap<String, Value>>(&expected.nbt) else {
        return false;
    };
    fields.insert("PoweredTicks".into(), Value::Int(ticks));
    let Ok(bytes) = fastnbt::to_bytes(&fields) else {
        return false;
    };
    let powered = ticks > 0;
    if state.powered == powered {
        return world.compare_entity(pos, expected, &bytes);
    }
    let Some(next) = CONTENT
        .get()
        .and_then(|&content| Placard { powered, ..state }.id(content))
    else {
        return false;
    };
    if !world.compare_replace_entity(pos, expected, next, Some(&bytes)) {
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

/// Work on the entire loaded image. Unknown keys and the exact loaded identity
/// are retained, not rebuilt from the typed display/timer view.
fn idle_fields(bytes: &[u8]) -> Option<HashMap<String, Value>> {
    let fields = fastnbt::from_bytes::<HashMap<String, Value>>(bytes).ok()?;
    matches!(fields.get("PoweredTicks"), None | Some(Value::Int(0))).then_some(fields)
}

fn canonical_paid(item: &Value) -> Option<Vec<u8>> {
    let bytes = fastnbt::to_bytes(item).ok()?;
    let stacks = STACKS.get()?;
    let info = stacks.info(&bytes)?;
    if !manual_machine_pickup::stack_shape(item)
        || u32::try_from(count(item)).ok() != Some(info.count)
        || info.count == 0
        || info.count > info.max_count
        || !stacks
            .damage(&bytes, 0)
            .is_some_and(|native| manual_machine_pickup::same_saved_stack(item, &native))
    {
        return None;
    }
    Some(bytes)
}

fn donation_image(bytes: &[u8], offered: &Value) -> Option<(Vec<u8>, Option<Value>)> {
    let mut fields = idle_fields(bytes)?;
    if fields.contains_key("Item") || !manual_machine_pickup::stack_shape(offered) {
        return None;
    }
    let amount = count(offered);
    fields.insert("Item".into(), with_count(offered, 1));
    Some((
        fastnbt::to_bytes(&fields).ok()?,
        (amount > 1).then(|| with_count(offered, amount - 1)),
    ))
}

fn return_image(bytes: &[u8]) -> Option<(Value, Vec<u8>)> {
    let mut fields = idle_fields(bytes)?;
    let item = fields.remove("Item")?;
    if !manual_machine_pickup::stack_shape(&item) || count(&item) != 1 {
        return None;
    }
    Some((item, fastnbt::to_bytes(&fields).ok()?))
}

fn survival(player: moddedmc_api::entities::Entity<'_>) -> bool {
    moddedmc_api::mobs::require()
        .ok()
        .and_then(|mobs| mobs.game_mode(player))
        == Some(0)
}

/// Select only the ordinary admitted main-hand donation. Once selected, a
/// stale hand or loaded cell refuses the operation instead of using the older write.
fn ordinary_donation(
    context: &UseBlock<'_>,
    state: Placard,
    expected: &EntitySnapshot,
    hand: &[u8],
    offered: &Value,
) -> Option<bool> {
    if state.powered
        || context.creative
        || !context.with_item
        || !context.main_hand
        || !survival(context.player?)
    {
        return None;
    }
    let (replacement, remainder) = donation_image(&expected.nbt, offered)?;
    canonical_paid(offered)?;
    let remainder = match remainder {
        Some(item) => canonical_paid(&item)?,
        None => Vec::new(),
    };
    Some(context.compare_hand_block(hand, &remainder, expected, &replacement))
}

/// The release returns the display sample at the start of an ordinary attack.
/// This observer deliberately does not consume the mining start: the native
/// owner still performs its normal start/abort/finish and destruction handling.
pub(crate) fn attack_start(context: &BlockAttackStart<'_>) {
    let Some(state) = crate::states()
        .and_then(|states| states.placards.get(&context.state))
    else {
        return;
    };
    if state.powered
        || context.sneaking
        || context.face >= 6
        || !context.stack_nbt.is_empty()
        || !context.player.may_build()
        || !survival(context.player)
        || context.player.player_inventory_item(40).is_some()
        || manual_machine_pickup::selected_empty(context.player) != Some(true)
        || !crate::CONTAINERS.get().is_some_and(|containers| {
            containers.player_may_access(context.world, context.player, context.position)
        })
    {
        return;
    }
    let world = context.world;
    let pos = context.position;
    crate::with_world(world, |kinetics| {
        let Some(expected) = world
            .entity_snapshot(pos)
            .filter(|snapshot| snapshot.state == context.state)
        else {
            return;
        };
        let Some((item, replacement)) = return_image(&expected.nbt) else {
            return;
        };
        if manual_machine_pickup::give(world, pos, context.player, &expected, &replacement, &item) {
            sound(world, pos, "minecraft:entity.item_frame.remove_item");
            kinetics.placards.displays.entry(pos).or_default();
            kinetics.placards.dirty.insert(pos);
        }
    });
}

pub(crate) fn use_block(
    context: &mut UseBlock<'_>,
    state: Placard,
    active: &mut Active,
) -> BlockUseResult {
    if context.sneaking {
        return BlockUseResult::Pass;
    }
    let Some(hand) = context.stack.read() else {
        return BlockUseResult::Fail;
    };
    let Ok(probe) = fastnbt::from_bytes::<Value>(&hand) else {
        return BlockUseResult::Fail;
    };
    if item_id(&probe).is_none() || count(&probe) <= 0 {
        return BlockUseResult::Fail;
    }
    let world = context.world;
    let pos = context.position;
    let Some(expected) = world.entity_snapshot(pos).filter(|snapshot| {
        CONTENT.get().and_then(|&content| state.id(content)) == Some(snapshot.state)
    }) else {
        return BlockUseResult::Fail;
    };
    let Some(mut data) = Data::from_nbt(&expected.nbt) else {
        return BlockUseResult::Fail;
    };
    if data.item.is_none() {
        if !context.player.is_some_and(|player| player.may_build()) {
            return BlockUseResult::Fail;
        }
        if let Some(committed) = ordinary_donation(context, state, &expected, &hand, &probe) {
            if !committed {
                return BlockUseResult::Fail;
            }
        } else {
            data.item = Some(with_count(&probe, 1));
            if !data.save(world, pos) {
                return BlockUseResult::Fail;
            }
            if !context.creative {
                context.stack.shrink(1);
            }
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
    if !update_timer(world, pos, &expected, state, PULSE) {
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
        let Some(expected) = world
            .entity_snapshot(pos)
            .filter(|snapshot| states.placards.get(&snapshot.state) == Some(&state))
        else {
            return true;
        };
        let Some(mut data) = Data::from_nbt(&expected.nbt) else {
            return true;
        };
        let expired = data.step();
        let changed = update_timer(world, pos, &expected, state, data.remaining);
        !expired || !changed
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
mod custody_tests {
    use super::*;

    fn marked(count: i32) -> Value {
        Value::Compound(HashMap::from([
            ("id".into(), Value::String("minecraft:emerald".into())),
            ("count".into(), Value::Int(count)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("PlacardPaid".into(), Value::Int(7))])),
                )])),
            ),
        ]))
    }

    #[test]
    fn ordinary_donation_and_return_preserve_the_full_loaded_image() {
        let before = HashMap::from([
            ("PoweredTicks".to_owned(), Value::Int(0)),
            ("Unrelated".to_owned(), Value::String("keep".into())),
        ]);
        let raw = fastnbt::to_bytes(&before).unwrap();
        let (after, remainder) = donation_image(&raw, &marked(2)).unwrap();
        let saved = fastnbt::from_bytes::<HashMap<String, Value>>(&after).unwrap();
        assert_eq!(remainder, Some(marked(1)));
        assert_eq!(saved.get("Item"), Some(&marked(1)));
        assert_eq!(saved.get("Unrelated"), before.get("Unrelated"));
        assert!(donation_image(&after, &marked(1)).is_none());
        let (item, returned) = return_image(&after).unwrap();
        assert_eq!(item, marked(1));
        assert_eq!(fastnbt::from_bytes::<HashMap<String, Value>>(&returned).unwrap(), before);
        assert!(return_image(&returned).is_none());
        let (_, remainder) = donation_image(&returned, &marked(1)).unwrap();
        assert_eq!(remainder, None);
    }

    #[test]
    fn active_or_invalid_images_are_not_admitted() {
        let active = fastnbt::to_bytes(&HashMap::from([("PoweredTicks", Value::Int(19))])).unwrap();
        assert!(donation_image(&active, &marked(1)).is_none());
        let invalid = fastnbt::to_bytes(&HashMap::from([("Item", marked(2))])).unwrap();
        assert!(return_image(&invalid).is_none());
        assert!(donation_image(&invalid, &marked(1)).is_none());
        let empty = fastnbt::to_bytes(&HashMap::<String, Value>::new()).unwrap();
        assert!(donation_image(&empty, &marked(0)).is_none());
    }
}
