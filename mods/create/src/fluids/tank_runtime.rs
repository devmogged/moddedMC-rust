use std::collections::{HashMap, HashSet};

use fastnbt::{IntArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, State, World},
    effects::SOUND_BLOCKS,
    interaction::{BlockUseResult, UseBlock},
};

use super::{network::FluidHandler, smart_tank, tank::TankInventory};
use crate::{CONTENT, offset};

pub(crate) const ID: &str = "create:fluid_tank";
pub(crate) const CREATIVE_ID: &str = "create:creative_fluid_tank";

pub(crate) fn is_tank_id(id: &str) -> bool {
    matches!(id, ID | CREATIVE_ID) || super::addon_tanks::multiblocks().contains_key(id)
}
// Foreign declared families do not borrow Create's [fluids] options.
const ADDON_CAPACITY_PER_BLOCK: u32 = 8_000;
const ADDON_MAX_HEIGHT: u16 = 32;
const BUCKET: u32 = 1_000;
/// `SoundType.COPPER` from `SharedProperties.copperMetal`.
const PLACE_SOUND: &str = "minecraft:block.copper.place";
const SHAPES: [&str; 6] = [
    "window",
    "plain",
    "window_nw",
    "window_sw",
    "window_ne",
    "window_se",
];

fn variants(creative: bool) -> impl Iterator<Item = (String, String)> {
    [
        (true, true, "single"),
        (true, false, "top"),
        (false, true, "bottom"),
        (false, false, "middle"),
    ]
    .into_iter()
    .flat_map(move |(top, bottom, part)| {
        SHAPES.into_iter().map(move |shape| {
            let suffix = if shape == "plain" {
                String::new()
            } else {
                format!("_{shape}")
            };
            let prefix = if creative {
                "create:block/creative_"
            } else {
                "create:block/fluid_tank/block_"
            };
            (
                format!("bottom={bottom},shape={shape},top={top}"),
                format!("{prefix}{part}{suffix}"),
            )
        })
    })
}

pub fn state_ids(content: Content) -> HashSet<u32> {
    [ID, CREATIVE_ID]
        .into_iter()
        .chain(super::addon_tanks::multiblocks().keys().map(String::as_str))
        .flat_map(|id| variants(id == CREATIVE_ID).map(move |(properties, _)| (id, properties)))
        .filter_map(|(id, properties)| content.state(&format!("{id}[{properties}]")))
        .collect()
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for (id, name, model) in [
        (
            ID,
            "Fluid Tank",
            "create:block/fluid_tank/block_single_window",
        ),
        (
            CREATIVE_ID,
            "Creative Fluid Tank",
            "create:item/creative_fluid_tank",
        ),
    ] {
        register_tank(content, registry, id, name, model)?;
    }
    Ok(())
}

fn register_tank(
    content: Content,
    registry: &mut Registry<'_>,
    id: &str,
    display_name: &str,
    item_model: &str,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = variants(id == CREATIVE_ID).collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(properties, model)| State {
            properties,
            physical: "minecraft:copper_block",
            model,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id,
            display_name,
            entity: id,
            item_model,
            states: &states,
        },
        None,
    )
}

type TankTag = HashMap<String, Value>;

pub(super) fn new_tank(creative: bool) -> Option<TankInventory> {
    let (millibuckets, height) = crate::server_settings::fluid_tank();
    Some(
        TankInventory::new(millibuckets, height)
            .ok()?
            .creative(creative),
    )
}

pub(super) fn new_family(id: &str) -> Option<TankInventory> {
    if matches!(id, ID | CREATIVE_ID) {
        return new_tank(id == CREATIVE_ID);
    }
    let (name, &filter) = super::addon_tanks::multiblocks().get_key_value(id)?;
    Some(
        TankInventory::new(ADDON_CAPACITY_PER_BLOCK, ADDON_MAX_HEIGHT)
            .ok()?
            .addon(name, filter),
    )
}

pub(super) fn from_tag(data: &TankTag) -> Option<TankInventory> {
    let id = match data.get("id") {
        Some(Value::String(id)) => id.as_str(),
        None => ID,
        _ => return None,
    };
    let mut tank = new_family(id)?;
    if data.contains_key("TankContent") {
        tank.read_controller_nbt(data).ok()?;
    }
    Some(tank)
}

pub(super) fn controller_from_tag(data: &TankTag, pos: Pos) -> Option<Pos> {
    match data.get("Controller") {
        None => Some(pos),
        Some(Value::IntArray(array)) => {
            let &[x, y, z] = array.as_ref() else {
                return None;
            };
            Some(Pos { x, y, z })
        }
        _ => None,
    }
}

pub(super) fn read_tag(world: World<'_>, pos: Pos) -> Option<TankTag> {
    let data = smart_tank::read(world, pos)?;
    matches!(data.get("id"), Some(Value::String(id)) if is_tank_id(id)).then_some(data)
}

fn live_tag(world: World<'_>, pos: Pos) -> Option<TankTag> {
    let mut state = [content::UNLOADED_STATE];
    if !world.read(&[pos], &mut state) || !super::runtime::is_tank(state[0]) {
        return None;
    }
    read_tag(world, pos)
}

pub(crate) fn controller(world: World<'_>, pos: Pos) -> Option<Pos> {
    controller_from_tag(&live_tag(world, pos)?, pos)
}

pub fn load(world: World<'_>, pos: Pos) -> Option<TankInventory> {
    let data = live_tag(world, pos)?;
    if data.contains_key("Controller") {
        return None;
    }
    from_tag(&data)
}

pub(super) fn member_tag(mut data: TankTag, owner: Pos) -> TankTag {
    for key in ["TankContent", "Size", "Height", "Window", "Boiler"] {
        data.remove(key);
    }
    data.insert(
        "Controller".to_owned(),
        Value::IntArray(IntArray::new(vec![owner.x, owner.y, owner.z])),
    );
    data
}

pub fn save(world: World<'_>, pos: Pos, tank: &TankInventory) -> bool {
    let Some(data) = live_tag(world, pos) else {
        return false;
    };
    let old_amount = data
        .get("TankContent")
        .and_then(|tag| match tag {
            Value::Compound(content) => content.get("Fluid"),
            _ => None,
        })
        .and_then(|tag| match tag {
            Value::Compound(fluid) => fluid.get("amount"),
            _ => None,
        })
        .and_then(|tag| match tag {
            Value::Int(amount) => u32::try_from(*amount).ok(),
            _ => None,
        })
        .unwrap_or(0);
    let changed = matches!(tank.family(), ID | CREATIVE_ID)
        && crate::release_comparators::controller_signal(old_amount, tank.capacity())
            != crate::release_comparators::controller_signal(tank.amount(), tank.capacity());
    if !smart_tank::write(world, pos, &controller_tag(data, tank)) {
        return false;
    }
    if changed {
        for member in parts(pos, tank.width(), tank.height()) {
            if controller(world, member) == Some(pos) {
                world.update_comparator_output(member);
            }
        }
    }
    true
}

/// Serialize the already-virtual default only for a truly bare ordinary singleton.
fn fresh_singleton_tag(data: TankTag, pos: Pos, tank: &TankInventory) -> Option<TankTag> {
    if data.len() != 4
        || !matches!(data.get("id"), Some(Value::String(id)) if id == ID)
        || data.get("x") != Some(&Value::Int(pos.x))
        || data.get("y") != Some(&Value::Int(pos.y))
        || data.get("z") != Some(&Value::Int(pos.z))
        || tank.family() != ID
        || tank.width() != 1
        || tank.height() != 1
        || !tank.window()
        || tank.fluid().is_some()
    {
        return None;
    }
    Some(controller_tag(data, tank))
}

/// Persist released constructor fields for an unformed, empty ordinary default controller.
/// A changed cell, existing/custom payload, malformed tag or unavailable snapshot is untouched.
pub(super) fn initialize_idle_singleton(world: World<'_>, pos: Pos, state: u32) {
    let Some(default_state) = CONTENT
        .get()
        .and_then(|content| content.state("create:fluid_tank[bottom=true,shape=window,top=true]"))
    else {
        return;
    };
    if state != default_state {
        return;
    }
    let Some(snapshot) = world
        .entity_snapshot(pos)
        .filter(|snapshot| snapshot.state == default_state)
    else {
        return;
    };
    let Ok(data) = fastnbt::from_bytes(&snapshot.nbt) else {
        return;
    };
    let Some(tank) = new_tank(false) else {
        return;
    };
    let Some(replacement) = fresh_singleton_tag(data, pos, &tank) else {
        return;
    };
    if let Ok(bytes) = fastnbt::to_bytes(&replacement) {
        world.compare_entity(pos, &snapshot, &bytes);
    }
}

pub(crate) fn comparator_output(world: World<'_>, pos: Pos) -> u8 {
    canonical(world, pos).map_or(0, |(_, tank)| {
        crate::release_comparators::controller_signal(tank.amount(), tank.capacity())
    })
}

pub(super) fn controller_tag(mut data: TankTag, tank: &TankInventory) -> TankTag {
    data.remove("Controller");
    data.extend(tank.write_controller_nbt());
    data
}

pub(super) fn parts(origin: Pos, width: u8, height: u16) -> impl Iterator<Item = Pos> {
    let w = i32::from(width);
    (0..i32::from(height))
        .flat_map(move |y| (0..w).flat_map(move |x| (0..w).map(move |z| offset(origin, [x, y, z]))))
}

pub(super) fn part_states(
    origin: Pos,
    tank: &TankInventory,
    content: Content,
) -> Option<Vec<BlockUpdate>> {
    let width = tank.width();
    let height = tank.height();
    let id = tank.family();
    parts(origin, width, height)
        .map(|position| {
            let (x, z) = (position.x - origin.x, position.z - origin.z);
            let shape = match (tank.window(), width, x, z) {
                (true, 1, _, _) => "window",
                (true, 2, 0, 0) => "window_nw",
                (true, 2, 0, _) => "window_sw",
                (true, 2, _, 0) => "window_ne",
                (true, 2, _, _) => "window_se",
                (true, 3, _, _) if (x - z).abs() == 1 => "window",
                _ => "plain",
            };
            let bottom = position.y == origin.y;
            let top = position.y == origin.y + i32::from(height) - 1;
            let state = content.state(&format!("{id}[bottom={bottom},shape={shape},top={top}]"))?;
            Some(BlockUpdate {
                position,
                state,
                flags: content::UPDATE_CLIENTS,
            })
        })
        .collect()
}

pub(super) fn update_groups(world: World<'_>, groups: &[(Pos, TankInventory)]) -> bool {
    let Some(&content) = CONTENT.get() else {
        return false;
    };
    let mut updates = Vec::new();
    let mut tags = Vec::new();
    for (owner, tank) in groups {
        let Some(states) = part_states(*owner, tank, content) else {
            return false;
        };
        for state in &states {
            let pos = state.position;
            let Some(old) = live_tag(world, pos).filter(
                |tag| matches!(tag.get("id"), Some(Value::String(id)) if id == tank.family()),
            ) else {
                return false;
            };
            let new = if pos == *owner {
                controller_tag(old.clone(), tank)
            } else {
                member_tag(old.clone(), *owner)
            };
            tags.push((pos, old, new));
        }
        updates.extend(states);
    }
    let written = tags
        .iter()
        .take_while(|(pos, _, new)| smart_tank::write(world, *pos, new))
        .count();
    if written == tags.len() && world.write(&updates) == updates.len() {
        for (pos, old, new) in &tags {
            if matches!(new.get("id"), Some(Value::String(id)) if matches!(id.as_str(), ID | CREATIVE_ID))
                && ["Controller", "TankContent", "Size", "Height"]
                    .into_iter()
                    .any(|key| old.get(key) != new.get(key))
            {
                world.update_comparator_output(*pos);
            }
        }
        return true;
    }
    for (pos, old, _) in &tags[..written] {
        smart_tank::write(world, *pos, old);
    }
    false
}

pub(super) fn contains(origin: Pos, tank: &TankInventory, pos: Pos) -> bool {
    let width = i32::from(tank.width());
    (origin.x..origin.x + width).contains(&pos.x)
        && (origin.z..origin.z + width).contains(&pos.z)
        && (origin.y..origin.y + i32::from(tank.height())).contains(&pos.y)
}

pub fn canonical(world: World<'_>, pos: Pos) -> Option<(Pos, TankInventory)> {
    let data = live_tag(world, pos)?;
    let owner = controller_from_tag(&data, pos)?;
    let tank = if owner == pos {
        from_tag(&data)?
    } else {
        load(world, owner)?
    };
    (matches!(data.get("id"), Some(Value::String(id)) if id == tank.family())
        && contains(owner, &tank, pos))
    .then_some((owner, tank))
}

pub fn describe(tank: &TankInventory) -> String {
    let fluid = tank.fluid().map_or("empty", |fluid| fluid.id.as_str());
    format!(" Tank({fluid} {}/{} mB)", tank.amount(), tank.capacity())
}

/// Create 6.0.10 `FluidTankItem.tryMultiPlace`: a tank placed on the top or bottom face of a
/// wider tank fills that whole layer when every spot is free and the stack holds enough tanks.
/// `None` falls back to placing the single block.
fn multi_place(
    context: &mut UseBlock<'_>,
    connectivity: &super::tank_connectivity::Connectivity,
) -> Option<BlockUseResult> {
    let step = match context.face {
        0 => -1,
        1 => 1,
        _ => return None,
    };
    if context.player.is_none() || context.sneaking {
        return None;
    }
    let world = context.world;
    let (owner, tank) = canonical(world, context.position)?;
    if tank.width() == 1 || connectivity.pending(owner) {
        return None;
    }
    let y = if step < 0 {
        owner.y - 1
    } else {
        owner.y + i32::from(tank.height())
    };
    if context.position.y + step != y {
        return None;
    }
    let states = crate::STATES.get()?;
    let layer: Vec<_> = parts(Pos { y, ..owner }, tank.width(), 1).collect();
    let mut current = vec![content::UNLOADED_STATE; layer.len()];
    if !world.read(&layer, &mut current) {
        return None;
    }
    let destination = offset(context.position, [0, step, 0]);
    let mut positions = Vec::new();
    for (position, state) in layer.into_iter().zip(current) {
        if super::runtime::is_tank(state) {
            if position == destination
                || !matches!(live_tag(world, position).and_then(|mut tag| tag.remove("id")), Some(Value::String(id)) if id == tank.family())
            {
                return None;
            }
            continue;
        }
        if !states.replaceable.contains(&state) {
            return None;
        }
        positions.push(position);
    }
    let count = u32::try_from(positions.len()).ok()?;
    if !context.creative && context.stack.count() < count {
        return None;
    }
    if !context.place_held_block(context.position, context.face) {
        return Some(BlockUseResult::Fail);
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    for position in positions.into_iter().filter(|&pos| pos != destination) {
        let clicked = offset(position, [0, -step, 0]);
        if context.place_held_block(clicked, context.face) && !context.creative {
            context.stack.shrink(1);
        }
    }
    // BlockItem.place sounds once; Create silences the extra parts.
    if let Some(&effects) = crate::EFFECTS.get() {
        let center = [
            f64::from(destination.x) + 0.5,
            f64::from(destination.y) + 0.5,
            f64::from(destination.z) + 0.5,
        ];
        effects.play_sound(world, center, PLACE_SOUND, SOUND_BLOCKS, 1.0, 0.8);
    }
    Some(BlockUseResult::Success)
}

pub fn use_item_on(
    context: &mut UseBlock<'_>,
    connectivity: &super::tank_connectivity::Connectivity,
    boilers: &mut super::boiler::Boilers,
) -> BlockUseResult {
    let Some(stack) = context
        .stack
        .read()
        .and_then(|data| fastnbt::from_bytes::<HashMap<String, Value>>(&data).ok())
    else {
        return BlockUseResult::TryEmptyHand;
    };
    let Some(Value::String(id)) = stack.get("id") else {
        return BlockUseResult::Pass;
    };
    if is_tank_id(id) {
        if !matches!(live_tag(context.world, context.position).and_then(|mut tag| tag.remove("id")), Some(Value::String(block)) if block == *id)
        {
            return BlockUseResult::TryEmptyHand;
        }
        return multi_place(context, connectivity).unwrap_or(BlockUseResult::TryEmptyHand);
    }
    let world = context.world;
    let Some((pos, mut tank)) = canonical(world, context.position) else {
        return BlockUseResult::Fail;
    };
    if connectivity.pending(pos) {
        return BlockUseResult::Fail;
    }
    if id == crate::WRENCH {
        if boilers.active(pos) {
            return BlockUseResult::Success;
        }
        tank.set_window(!tank.window());
        return if parts(pos, tank.width(), tank.height())
            .all(|part| controller(world, part) == Some(pos))
            && update_groups(world, &[(pos, tank)])
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    if tank.is_creative() {
        return exchange_creative(context, pos, tank, Value::Compound(stack));
    }
    if !context.creative {
        return BlockUseResult::TryEmptyHand;
    }
    let item = Value::Compound(stack);
    if super::item_fluid::supported(&item) {
        let boiler = boilers.active(pos);
        let changed = if boiler {
            if let Some((fluid, _)) = super::item_fluid::drain(&item, u32::MAX)
                && fluid.id == "minecraft:water"
            {
                boilers.receive(pos, fluid.amount);
            }
            false
        } else if let Some((fluid, _)) =
            super::item_fluid::drain(&item, tank.capacity().saturating_sub(tank.amount()))
            && tank.fill(&fluid, true) == fluid.amount
        {
            tank.fill(&fluid, false) == fluid.amount
        } else if let Some((amount, _)) = tank
            .fluid()
            .and_then(|fluid| super::item_fluid::fill(&item, fluid))
        {
            tank.drain_any(amount, false).is_some()
        } else {
            false
        };
        return if changed && !save(world, pos, &tank) {
            BlockUseResult::Fail
        } else {
            BlockUseResult::Success
        };
    }
    let Some(id) = crate::processing_recipes::item_id(&item) else {
        return BlockUseResult::TryEmptyHand;
    };
    let offered = super::item_drain::filled_bucket(id);
    if id != "minecraft:bucket" && offered.is_none() {
        return BlockUseResult::TryEmptyHand;
    }
    if boilers.active(pos) {
        if offered.is_some_and(|fluid| fluid.id == "minecraft:water") {
            boilers.receive(pos, BUCKET);
        }
        return BlockUseResult::Success;
    }
    let changed = if let Some(offered) = offered {
        tank.fill(&offered, true) == BUCKET && tank.fill(&offered, false) == BUCKET
    } else {
        tank.amount() >= BUCKET && tank.drain_any(BUCKET, false).is_some()
    };
    if changed && !save(world, pos, &tank) {
        return BlockUseResult::Fail;
    }
    BlockUseResult::Success
}

fn exchange_creative(
    context: &mut UseBlock<'_>,
    owner: Pos,
    mut tank: TankInventory,
    stack: Value,
) -> BlockUseResult {
    let Some(id) = crate::processing_recipes::item_id(&stack) else {
        return BlockUseResult::TryEmptyHand;
    };
    let emptied = super::item_drain::emptying(&stack);
    let (next, output) = if let Some((fluid, output)) = emptied {
        (Some(fluid), output)
    } else if let Some(fluid) = tank.fluid()
        && let Some((amount, output)) = super::item_fluid::fill(&stack, fluid)
            .or_else(|| super::spout::filled_container(id, fluid))
        && fluid.amount >= amount
    {
        (None, output)
    } else {
        return if super::item_fluid::supported(&stack)
            || matches!(id, "minecraft:bucket" | "minecraft:glass_bottle")
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::TryEmptyHand
        };
    };
    let Ok(output) = fastnbt::to_bytes(&output) else {
        return BlockUseResult::Fail;
    };
    let previous = tank.fluid().cloned();
    tank.set_contained_fluid(next);
    if !save(context.world, owner, &tank) {
        return BlockUseResult::Fail;
    }
    let exchanged = if context.creative {
        true
    } else if context.stack.count() == 1 {
        context.stack.write(&output)
    } else if context.give(&output) {
        context.stack.shrink(1);
        true
    } else {
        false
    };
    if exchanged {
        BlockUseResult::Success
    } else {
        tank.set_contained_fluid(previous);
        save(context.world, owner, &tank);
        BlockUseResult::Fail
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare(pos: Pos) -> TankTag {
        HashMap::from([
            ("id".into(), Value::String(ID.into())),
            ("x".into(), Value::Int(pos.x)),
            ("y".into(), Value::Int(pos.y)),
            ("z".into(), Value::Int(pos.z)),
        ])
    }

    #[test]
    fn idle_ordinary_singleton_persists_released_defaults_once() {
        let pos = Pos {
            x: 4,
            y: 149,
            z: 4,
        };
        let tank = TankInventory::new(7_400, 16).unwrap();
        let initial = bare(pos);
        let saved = fresh_singleton_tag(initial.clone(), pos, &tank).unwrap();
        assert!(
            initial
                .iter()
                .all(|(key, value)| saved.get(key) == Some(value))
        );
        assert_eq!(saved.get("Size"), Some(&Value::Int(1)));
        assert_eq!(saved.get("Height"), Some(&Value::Int(1)));
        assert_eq!(saved.get("Window"), Some(&Value::Byte(1)));
        assert_eq!(
            saved.get("TankContent"),
            Some(&Value::Compound(HashMap::new()))
        );
        assert!(!saved.contains_key("Controller"));

        let mut restored = TankInventory::new(7_400, 16).unwrap();
        restored.read_controller_nbt(&saved).unwrap();
        assert_eq!(restored.capacity(), 7_400);
        assert_eq!(restored.amount(), 0);
        assert!(restored.window());
        assert!(fresh_singleton_tag(saved, pos, &tank).is_none());
    }

    #[test]
    fn idle_singleton_initialization_refuses_nonbare_or_other_controller_data() {
        let pos = Pos {
            x: 4,
            y: 149,
            z: 4,
        };
        let tank = TankInventory::new(8_000, 32).unwrap();
        for (key, value) in [
            ("Size", Value::Int(1)),
            ("Height", Value::Int(1)),
            ("Window", Value::Byte(0)),
            ("TankContent", Value::Compound(HashMap::new())),
            (
                "Controller",
                Value::IntArray(IntArray::new(vec![4, 148, 4])),
            ),
            ("Boiler", Value::Compound(HashMap::new())),
            ("CustomField", Value::Int(7)),
        ] {
            let mut tag = bare(pos);
            tag.insert(key.into(), value);
            assert!(fresh_singleton_tag(tag, pos, &tank).is_none(), "{key}");
        }
        for id in [CREATIVE_ID, "other:fluid_tank"] {
            let mut tag = bare(pos);
            tag.insert("id".into(), Value::String(id.into()));
            assert!(fresh_singleton_tag(tag, pos, &tank).is_none());
        }
        assert!(fresh_singleton_tag(bare(Pos { x: 5, ..pos }), pos, &tank).is_none());
        assert!(fresh_singleton_tag(bare(pos), pos, &tank.clone().creative(true)).is_none());
        let mut formed = tank.clone();
        formed.resize(1, 2).unwrap();
        assert!(fresh_singleton_tag(bare(pos), pos, &formed).is_none());
        formed.resize(1, 1).unwrap();
        formed.set_window(false);
        assert!(fresh_singleton_tag(bare(pos), pos, &formed).is_none());
    }
}
