//! Two-part placed pavises from PaviseItem and PaviseBlock (10.18).
use crate::{CONTENT, catalog, config};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, BlockUpdate, CloneItemResult, CollisionBox, ContentEvent,
        State, World, WorldExtension,
    },
    effects::{self, SOUND_BLOCKS},
    entities::EntitiesExtension,
    interaction::{self, InteractionExtension, PlayerWillDestroy, UseOnBlock, UseResult},
    stacks::{self, ItemDisplay},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

const UPPER: &str = "magistuarmory:pavise_upper_collision";
const MODEL: &str = "magistuarmory:block/pavise_carrier";
type Tag = HashMap<String, Value>;
type Cell = (usize, Pos);
static STATES: OnceLock<HashMap<u32, (bool, u8)>> = OnceLock::new();
static DISPLAYS: LazyLock<Mutex<HashMap<Cell, i32>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
// Breaking one half must remove the other. Defer the companion write until
// the native replacement callback has finished removing the original cell.
static REMOVALS: LazyLock<Mutex<Vec<(Cell, bool)>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn start() -> Result<(), InterfaceUnavailable> {
    let api = content::require()?;
    api.require_state_shapes()?;
    api.require_block_itemless()?;
    api.require_block_material()?;
    api.require_replaced()?;
    api.require_can_survive()?;
    api.require_clone_item()?;
    effects::require()?;
    for extension in [
        WorldExtension::CompareTransition,
        WorldExtension::DescribeState,
        WorldExtension::BlockEntities,
        WorldExtension::FaceSturdy,
        WorldExtension::Destroy,
        WorldExtension::MovementProperties,
        WorldExtension::FluidId,
    ] {
        api.require_extension(extension)?;
    }
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    interaction.require_extension(InteractionExtension::PlayerWillDestroy)?;
    moddedmc_api::entities::require()?.require_extension(EntitiesExtension::CollisionBox)?;
    stacks::require()?;
    stacks::require_displays()?;
    Ok(())
}

// RotationSegment.convertToSegment, as used by the original banner block.
fn rotation(yaw: f32) -> u8 {
    ((yaw * (16.0 / 360.0) + 0.5).floor() as i32 & 15) as u8
}

// PaviseItem.updateBlockStateFromTag applies the item's saved rotation after
// placement. The upper collision follows the resulting lower block rotation.
fn placed_rotation(yaw: f32, stack: &[u8]) -> u8 {
    let override_rotation = (|| {
        let stack: Tag = fastnbt::from_bytes(stack).ok()?;
        let Value::Compound(components) = stack.get("components")? else {
            return None;
        };
        let Value::Compound(state) = components.get("minecraft:block_state")? else {
            return None;
        };
        let Value::String(value) = state.get("rotation")? else {
            return None;
        };
        value.parse::<u8>().ok().filter(|r| *r < 16)
    })();
    override_rotation.unwrap_or_else(|| rotation(yaw))
}

// PaviseBlock.rotateAABB rotates the two opposite endpoints, clamps them,
// then AABB normalizes their order. The upper half is only eight pixels tall.
fn shape(rotation: u8, upper: bool) -> CollisionBox {
    let (s, c) = (-(f64::from(rotation)) * std::f64::consts::TAU / 16.0).sin_cos();
    let transform = |x: f64, z: f64| [0.5 + x * c + z * s, 0.5 - x * s + z * c];
    let [x0, z0] = transform(-0.5, -0.03125);
    let [x1, z1] = transform(0.5, 0.03125);
    let (x0, z0, x1, z1) = (x0.max(0.0), z0.max(0.0), x1.min(1.0), z1.min(1.0));
    CollisionBox {
        min: [x0.min(x1), 0.0, z0.min(z1)],
        max: [x0.max(x1), if upper { 0.5 } else { 1.0 }, z0.max(z1)],
    }
}

fn block_id(item: &str) -> Option<String> {
    let tier = item
        .strip_prefix("magistuarmory:")?
        .strip_suffix("_pavese")?;
    catalog::TIERS
        .iter()
        .any(|t| t.id == tier)
        .then(|| format!("magistuarmory:{tier}_pavise"))
}

fn register_block(
    reg: &mut Registry<'_>,
    id: &str,
    upper: bool,
    alias: Option<&str>,
) -> Result<(), RegistrationError> {
    let api = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let props: Vec<_> = (0..16).map(|r| format!("rotation={r}")).collect();
    let states: Vec<_> = props
        .iter()
        .map(|properties| State {
            properties,
            physical: "minecraft:oak_fence",
            model: MODEL,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[],
        })
        .collect();
    api.add_block(
        reg,
        &Block {
            id,
            display_name: "Pavise",
            entity: if upper { "" } else { id },
            item_model: "",
            states: &states,
        },
        None,
    )?;
    api.set_block_itemless(reg, id, alias)?;
    api.set_block_material(
        reg,
        id,
        &BlockMaterial {
            template: "minecraft:oak_planks",
            hardness: Some(0.0),
            map_color: None,
        },
    )?;
    for r in 0..16 {
        let box_ = shape(r, upper);
        api.set_state_shapes(reg, &format!("{id}[rotation={r}]"), &[box_], &[box_], None)?;
    }
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mut any = false;
    for tier in catalog::TIERS {
        let item = format!("magistuarmory:{}_pavese", tier.id);
        if config::item_enabled(&item) {
            any = true;
            let block = block_id(&item).ok_or(RegistrationError::InvalidDefinition)?;
            register_block(reg, &block, false, Some(&item))?;
        }
    }
    if any {
        register_block(reg, UPPER, true, None)?;
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_replaced(reg, replaced)?;
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_can_survive(reg, can_survive)?;
        CONTENT
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .on_clone_item(reg, clone_item)?;
        let interaction =
            interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        interaction.on_use_on_block(reg, place)?;
        interaction.on_player_will_destroy(reg, will_destroy)?;
    }
    Ok(())
}

fn offset(pos: Pos, direction: u8) -> Option<Pos> {
    let [x, y, z] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(direction))?;
    Some(Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    })
}

fn state(world: World<'_>, pos: Pos) -> Option<u32> {
    let mut state = [0];
    world.read(&[pos], &mut state).then_some(state[0])
}

fn can_survive(world: World<'_>, pos: Pos, candidate: u32) -> bool {
    // PaviseBlock inherits the standing banner's support requirement.
    // The upper collision block has no independent support check.
    kind(candidate).is_none_or(|(upper, _)| {
        upper || offset(pos, 0).is_some_and(|below| world.face_sturdy(below, 1))
    })
}

fn replaceable(world: World<'_>, pos: Pos) -> bool {
    world
        .block_movement_properties(pos)
        .is_some_and(|properties| properties.replaceable)
}

// PaviseItem.placeBlock permits ordinary air or a cell containing water
// above the lower block, not every replaceable block.
fn upper_available(state: &str, fluid: &str) -> bool {
    state == "minecraft:air" || matches!(fluid, "minecraft:water" | "minecraft:flowing_water")
}

fn kind(state: u32) -> Option<(bool, u8)> {
    let api = CONTENT.get()?;
    STATES
        .get_or_init(|| {
            let mut states = HashMap::new();
            for r in 0..16 {
                for tier in catalog::TIERS {
                    if let Some(id) =
                        api.state(&format!("magistuarmory:{}_pavise[rotation={r}]", tier.id))
                    {
                        states.insert(id, (false, r));
                    }
                }
                if let Some(id) = api.state(&format!("{UPPER}[rotation={r}]")) {
                    states.insert(id, (true, r));
                }
            }
            states
        })
        .get(&state)
        .copied()
}

fn saved_stack(raw: &[u8]) -> Option<Vec<u8>> {
    let mut stack: Tag = fastnbt::from_bytes(raw).ok()?;
    stack.insert("count".into(), Value::Int(1));
    fastnbt::to_bytes(&crate::map([("ItemStack", Value::Compound(stack))])).ok()
}

fn recovered_stack(raw: &[u8]) -> Option<Vec<u8>> {
    let tag: Tag = fastnbt::from_bytes(raw).ok()?;
    let Value::Compound(stack) = tag.get("ItemStack")? else {
        return None;
    };
    let Value::String(id) = stack.get("id")? else {
        return None;
    };
    block_id(id)?;
    fastnbt::to_bytes(stack).ok()
}

fn clone_item(world: World<'_>, pos: Pos, candidate: u32, _: bool) -> CloneItemResult {
    let Some((upper, _)) = kind(candidate) else {
        return CloneItemResult::Default;
    };
    let lower = if upper { offset(pos, 0) } else { Some(pos) };
    lower
        .filter(|&lower| {
            state(world, lower)
                .and_then(kind)
                .is_some_and(|(upper, _)| !upper)
        })
        .and_then(|lower| world.entity(lower))
        .and_then(|raw| recovered_stack(&raw))
        .map_or(CloneItemResult::Empty, CloneItemResult::Stack)
}

fn center(pos: Pos) -> [f64; 3] {
    [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5)
}

fn change(world: World<'_>, pos: Pos, old: u32, new: u32) -> bool {
    world.compare_transition(
        BlockUpdate {
            position: pos,
            state: new,
            flags: content::UPDATE_ALL,
        },
        old,
        None,
    )
}

fn place(ctx: &mut UseOnBlock<'_>) -> UseResult {
    let Some(block) = block_id(ctx.item) else {
        return UseResult::Pass;
    };
    let Some(api) = CONTENT.get() else {
        return UseResult::Fail;
    };
    let Some(player) = ctx.player else {
        return UseResult::Fail;
    };
    let Some(view) = player.view() else {
        return UseResult::Fail;
    };
    if !player.may_build() || ctx.stack.count() == 0 {
        return UseResult::Fail;
    }
    let pos = if replaceable(ctx.world, ctx.position) {
        ctx.position
    } else if let Some(pos) = offset(ctx.position, ctx.face) {
        pos
    } else {
        return UseResult::Fail;
    };
    let (Some(top), Some(below)) = (offset(pos, 1), offset(pos, 0)) else {
        return UseResult::Fail;
    };
    let (Some(old), Some(old_top)) = (state(ctx.world, pos), state(ctx.world, top)) else {
        return UseResult::Fail;
    };
    if !replaceable(ctx.world, pos)
        || !api.describe_state(old_top).is_some_and(|state| {
            upper_available(&state, &ctx.world.fluid_id(top).unwrap_or_default())
        })
        || !ctx.world.face_sturdy(below, 1)
    {
        return UseResult::Fail;
    }
    let Some(raw) = ctx.stack.read() else {
        return UseResult::Fail;
    };
    let r = placed_rotation(view.yaw, &raw);
    let (Some(lower), Some(upper)) = (
        api.state(&format!("{block}[rotation={r}]")),
        api.state(&format!("{UPPER}[rotation={r}]")),
    ) else {
        return UseResult::Fail;
    };
    // Java checks only the initial lower placement shape. The saved
    // BLOCK_STATE rotation and upper collision are applied after admission.
    let bounds = shape(rotation(view.yaw), false);
    let origin = [pos.x, pos.y, pos.z].map(f64::from);
    let min = std::array::from_fn(|i| origin[i] + bounds.min[i]);
    let max = std::array::from_fn(|i| origin[i] + bounds.max[i]);
    if player.collision_box_clear(center(pos), min, max) != Some(true) {
        return UseResult::Fail;
    }
    let Some(saved) = saved_stack(&raw) else {
        return UseResult::Fail;
    };
    if !change(ctx.world, pos, old, lower) {
        return UseResult::Fail;
    }
    if !change(ctx.world, top, old_top, upper) {
        change(ctx.world, pos, lower, old);
        return UseResult::Fail;
    }
    if !ctx.world.set_entity(pos, &saved) {
        change(ctx.world, top, upper, old_top);
        change(ctx.world, pos, lower, old);
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    ctx.world
        .emit_game_event("minecraft:block_place", center(pos), Some(player.id()));
    if let Ok(effects) = effects::require() {
        effects.play_sound(
            ctx.world,
            center(pos),
            "minecraft:block.wood.place",
            SOUND_BLOCKS,
            1.0,
            0.8,
        );
    }
    show(ctx.world, pos, r);
    UseResult::Success
}

fn hide(world: World<'_>, pos: Pos) {
    let id = DISPLAYS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&(world.id(), pos));
    if let Some(id) = id
        && let Ok(displays) = stacks::require_displays()
    {
        displays.remove(world, id);
    }
}

fn display_color(value: &Value) -> Option<i32> {
    let Value::String(name) = value else {
        return None;
    };
    Some(match name.as_str() {
        "white" => 16383998,
        "orange" => 16351261,
        "magenta" => 13061821,
        "light_blue" => 3847130,
        "yellow" => 16701501,
        "lime" => 8439583,
        "pink" => 15961002,
        "gray" => 4673362,
        "light_gray" => 10329495,
        "cyan" => 1481884,
        "purple" => 8991416,
        "blue" => 3949738,
        "brown" => 8606770,
        "green" => 6192150,
        "red" => 11546150,
        "black" => 1908001,
        _ => return None,
    })
}

fn supported_pattern(name: &str) -> bool {
    matches!(
        name,
        "amphithere"
            | "base"
            | "bird"
            | "border"
            | "bricks"
            | "circle"
            | "creeper"
            | "cross"
            | "curly_border"
            | "diagonal_left"
            | "diagonal_right"
            | "diagonal_up_left"
            | "diagonal_up_right"
            | "dread"
            | "eye"
            | "fae"
            | "feather"
            | "fire"
            | "fire_head"
            | "flower"
            | "globe"
            | "gorgon"
            | "gradient"
            | "gradient_up"
            | "half_horizontal"
            | "half_horizontal_bottom"
            | "half_vertical"
            | "half_vertical_right"
            | "hippocampus"
            | "hippogryph_head"
            | "ice"
            | "ice_head"
            | "lighting"
            | "lighting_head"
            | "mermaid"
            | "mojang"
            | "piglin"
            | "rhombus"
            | "sea_serpent"
            | "skull"
            | "small_stripes"
            | "square_bottom_left"
            | "square_bottom_right"
            | "square_top_left"
            | "square_top_right"
            | "straight_cross"
            | "stripe_bottom"
            | "stripe_center"
            | "stripe_downleft"
            | "stripe_downright"
            | "stripe_left"
            | "stripe_middle"
            | "stripe_right"
            | "stripe_top"
            | "triangles_bottom"
            | "triangles_top"
            | "triangle_bottom"
            | "triangle_top"
            | "troll"
            | "unicorn"
            | "weezer"
            | "apostolic_cross"
            | "bowl"
            | "bull"
            | "chess"
            | "crusader_cross"
            | "dragon"
            | "eagle"
            | "horse"
            | "lily"
            | "lion1"
            | "lion2"
            | "orthodox_cross"
            | "snake"
            | "sun"
            | "swords"
            | "tower"
            | "tree"
            | "two_headed_eagle"
    )
}

// A vanilla carrier is used only for display. Never replace the saved shield
// with this visual stack: pick-block and breaking must retain all components.
fn display_stack(raw: &[u8]) -> Option<Vec<u8>> {
    let saved: Tag = fastnbt::from_bytes(raw).ok()?;
    let Value::String(id) = saved.get("id")? else {
        return None;
    };
    block_id(id)?;
    let material = id.strip_prefix("magistuarmory:")?.strip_suffix("_pavese")?;
    let components = match saved.get("components") {
        Some(Value::Compound(components)) => Some(components),
        _ => None,
    };
    let base = components
        .and_then(|c| c.get("minecraft:base_color"))
        .and_then(display_color);
    let mut colors = vec![base.unwrap_or(16777215)];
    let mut names = vec![material.to_owned()];
    if let Some(Value::List(layers)) = components.and_then(|c| c.get("minecraft:banner_patterns")) {
        for layer in layers {
            let Value::Compound(layer) = layer else {
                continue;
            };
            let Some(Value::String(pattern)) = layer.get("pattern") else {
                continue;
            };
            let name = pattern
                .split_once(':')
                .map_or(pattern.as_str(), |(_, path)| path);
            if !supported_pattern(name) {
                continue;
            }
            let Some(color) = layer.get("color").and_then(display_color) else {
                continue;
            };
            names.push(name.to_owned());
            colors.push(color);
            if names.len() == 18 {
                break;
            }
        }
    }
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:paper", "count": 1i32,
        "components": {
            "minecraft:item_model": "magistuarmory:moddedmc/parts/pavise",
            "minecraft:custom_model_data": {
                "flags": [i8::from(base.is_some())],
                "strings": names,
                "colors": colors
            }
        }
    }))
    .ok()
}

fn show(world: World<'_>, pos: Pos, r: u8) {
    let Some(stack) = world.entity(pos).and_then(|nbt| recovered_stack(&nbt)) else {
        return;
    };
    let Ok(displays) = stacks::require_displays() else {
        return;
    };
    hide(world, pos);
    let Some(stack) = display_stack(&stack) else {
        return;
    };
    // ItemDisplayRenderer adds a half-turn about Y before submitting its item.
    let (s, c) = ((8.0 - f32::from(r)) * std::f32::consts::PI / 16.0).sin_cos();
    let frame = ItemDisplay {
        position: center(pos),
        rotation: [0.0, s, 0.0, c],
        scale: 1.0,
        context: 0,
        interpolation: 0,
    };
    if let Some(id) = displays.spawn_item(world, &stack, &frame) {
        DISPLAYS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((world.id(), pos), id);
    }
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some((upper, _)) = kind(event.previous) else {
        return;
    };
    if kind(event.state).is_some_and(|(next_upper, _)| next_upper == upper)
        || matches!(
            event.reason,
            content::UNLOADED | content::MOVED_STATE_CHANGED
        )
    {
        return;
    }
    if !upper {
        hide(world, event.position);
        if let Some(stack) = world
            .block_entity(event.position)
            .and_then(|raw| recovered_stack(&raw))
            && let Ok(stacks) = stacks::require()
        {
            stacks.spawn(world, center(event.position), [0.0, 0.0, 0.0], &stack);
        }
    }
    REMOVALS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(((world.id(), event.position), upper));
}

fn will_destroy(event: &PlayerWillDestroy<'_>) {
    // Creative destruction of the lower block does not run playerDestroy in Java.
    if event.creative
        && kind(event.state).is_some_and(|(upper, _)| !upper)
        && let Ok(empty) = fastnbt::to_bytes(&Tag::new())
    {
        event.world.set_entity(event.position, &empty);
    }
}

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    let removals = {
        let mut pending = REMOVALS.lock().unwrap_or_else(PoisonError::into_inner);
        if pending.is_empty() {
            Vec::new()
        } else {
            let (ours, others): (Vec<_>, Vec<_>) = std::mem::take(&mut *pending)
                .into_iter()
                .partition(|((id, _), _)| *id == world.id());
            *pending = others;
            ours
        }
    };
    for ((_, pos), upper) in removals {
        if state(world, pos).and_then(kind).is_some() {
            continue;
        }
        if let Some(neighbor) = offset(pos, if upper { 0 } else { 1 })
            && state(world, neighbor)
                .and_then(kind)
                .is_some_and(|(neighbor_upper, _)| neighbor_upper != upper)
        {
            world.destroy(neighbor, false);
        }
    }
    for event in events {
        if event.reason == content::UNLOADED {
            hide(world, event.position);
        } else if event.reason == content::LOADED
            && let Some((false, r)) = kind(event.state)
        {
            show(world, event.position, r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upper_placement_requires_ordinary_air_or_water() {
        assert!(upper_available("minecraft:air", "minecraft:empty"));
        assert!(upper_available(
            "minecraft:water[level=1]",
            "minecraft:water"
        ));
        assert!(upper_available(
            "minecraft:oak_fence[waterlogged=true]",
            "minecraft:water"
        ));
        assert!(!upper_available("minecraft:short_grass", "minecraft:empty"));
        assert!(!upper_available("minecraft:cave_air", "minecraft:empty"));
        assert!(!upper_available(
            "minecraft:lava[level=0]",
            "minecraft:lava"
        ));
    }
    #[test]
    fn pavise_display_keeps_order_and_does_not_change_saved_stack() {
        let original = fastnbt::nbt!({
            "id":"magistuarmory:iron_pavese","count":1i32,
            "components":{"minecraft:damage":7i32,"minecraft:base_color":"red",
                "minecraft:banner_patterns":[
                    {"pattern":"example:unsupported","color":"black"},
                    {"pattern":"magistuarmory:lion1","color":"blue"},
                    {"pattern":"minecraft:cross","color":"white"}
                ]}
        });
        let raw = fastnbt::to_bytes(&original).unwrap();
        let visual: Value = fastnbt::from_bytes(&display_stack(&raw).unwrap()).unwrap();
        assert_eq!(
            visual,
            fastnbt::nbt!({
                "id":"minecraft:paper","count":1i32,
                "components":{"minecraft:item_model":"magistuarmory:moddedmc/parts/pavise",
                    "minecraft:custom_model_data":{"flags":[1i8],
                        "strings":["iron","lion1","cross"],"colors":[11546150i32,3949738i32,16383998i32]}}
            })
        );
        let recovered: Value = fastnbt::from_bytes(&raw).unwrap();
        assert_eq!(recovered, original);
    }
    #[test]
    fn item_block_state_rotation_overrides_placement_yaw() {
        for (value, expected) in [("13", 13), ("16", 4), ("invalid", 4)] {
            let stack = fastnbt::nbt!({"id":"magistuarmory:iron_pavese","count":1i32,"components":{"minecraft:block_state":{"rotation":value}}});
            let raw = fastnbt::to_bytes(&stack).unwrap();
            assert_eq!(placed_rotation(90.0, &raw), expected);
        }
        assert_eq!(placed_rotation(90.0, &[]), 4);
    }
    #[test]
    fn rotation_and_saved_stack_follow_release() {
        assert_eq!(rotation(90.0), 4);
        assert_eq!(rotation(-90.0), 12);
        assert_eq!(rotation(359.0), 0);
        let a = shape(0, false);
        assert_eq!(a.min, [0.0, 0.0, 7.5 / 16.0]);
        assert_eq!(a.max, [1.0, 1.0, 8.5 / 16.0]);
        let b = shape(4, true);
        assert!((b.max[0] - b.min[0] - 1.0 / 16.0).abs() < 1e-8);
        assert_eq!(b.max[1], 0.5);
        let original = fastnbt::nbt!({"id":"magistuarmory:iron_pavese","count":1i32,"components":{"minecraft:damage":7i32,"minecraft:base_color":"red"}});
        let raw = fastnbt::to_bytes(&original).unwrap();
        let saved = saved_stack(&raw).unwrap();
        let recovered: Value = fastnbt::from_bytes(&recovered_stack(&saved).unwrap()).unwrap();
        assert_eq!(original, recovered);
    }
}
