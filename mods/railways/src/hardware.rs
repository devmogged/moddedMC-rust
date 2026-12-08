//! Registry data and placement for the released railway hardware.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_physics::{BlockPhysics, StatePredicates},
    content::{self, Block, CollisionBox, Content, Placement, State, World},
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    items::{Item, Items},
};

mod catalog;

const BUFFER: &str = "railways:buffer";
const BOTTOM_SLAB: CollisionBox = CollisionBox {
    min: [0.0; 3],
    max: [1.0, 0.5, 1.0],
};
const BOGEY: CollisionBox = CollisionBox {
    min: [0.0, 7.0 / 16.0, 0.0],
    max: [1.0; 3],
};
const BLOCK: CollisionBox = CollisionBox {
    min: [0.0; 3],
    max: [1.0; 3],
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Bogey,
    CasingCollision,
    Decoration,
    FullTank,
    Handcar,
    TrackBuffer,
    Vent,
    WhistleFlag,
}

pub(super) struct BlockDef {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) item: Option<&'static str>,
    pub(super) kind: Kind,
    pub(super) states: &'static [Variant],
}

pub(super) struct ItemDef {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) model: &'static str,
    pub(super) placement: Option<(&'static str, &'static str)>,
}

pub(super) struct Variant {
    pub(super) properties: &'static str,
    pub(super) model: &'static str,
    pub(super) x: i16,
    pub(super) y: i16,
    pub(super) shape: &'static [CollisionBox],
}

impl Variant {
    fn rotation_x(&self, block: &BlockDef) -> i16 {
        if block.kind == Kind::Bogey && property(self.properties, "upside_down") == Some("true") {
            (self.x + 180).rem_euclid(360)
        } else {
            self.x
        }
    }

    fn shapes(&self, block: &BlockDef) -> (Vec<CollisionBox>, Vec<CollisionBox>) {
        let boxes = self
            .shape
            .iter()
            .map(|&shape| rotate(shape, self.rotation_x(block), self.y))
            .collect::<Vec<_>>();
        match block.kind {
            Kind::TrackBuffer | Kind::WhistleFlag => (Vec::new(), boxes),
            Kind::CasingCollision => (vec![BOTTOM_SLAB], Vec::new()),
            Kind::Bogey => {
                let bounds = rotate(BOGEY, self.rotation_x(block), self.y);
                (vec![bounds], vec![bounds])
            }
            Kind::FullTank | Kind::Vent => (vec![BLOCK], vec![BLOCK]),
            Kind::Decoration | Kind::Handcar => (boxes.clone(), boxes),
        }
    }

    fn physical(properties: &str) -> &'static str {
        if properties.contains("waterlogged=true") {
            "minecraft:cut_copper_slab[type=bottom,waterlogged=true]"
        } else {
            "minecraft:cut_copper_slab[type=bottom,waterlogged=false]"
        }
    }
}

fn rotate(mut shape: CollisionBox, x: i16, y: i16) -> CollisionBox {
    for _ in 0..(x.rem_euclid(360) / 90) {
        let [min_x, min_y, min_z] = shape.min;
        let [max_x, max_y, max_z] = shape.max;
        shape.min = [min_x, min_z, 1.0 - max_y];
        shape.max = [max_x, max_z, 1.0 - min_y];
    }
    for _ in 0..(y.rem_euclid(360) / 90) {
        let [min_x, min_y, min_z] = shape.min;
        let [max_x, max_y, max_z] = shape.max;
        shape.min = [1.0 - max_z, min_y, min_x];
        shape.max = [1.0 - min_z, max_y, max_x];
    }
    shape
}

pub(super) fn register(
    content: Content,
    physics: BlockPhysics,
    items: Items,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for entry in catalog::ITEMS.iter().chain(super::release_hardware::ITEMS) {
        if matches!(
            entry.id,
            "railways:conductor_whistle" | "railways:copycat_headstock" | "railways:link_and_pin"
        ) {
            continue;
        }
        let item = Item {
            id: entry.id,
            display_name: entry.name,
            carrier: "minecraft:paper",
            model: entry.model,
        };
        items.add_item(registry, &item).inspect_err(|error| {
            moddedmc_api::warn(&format!("Could not register {}: {error:?}", entry.id))
        })?;
    }

    for (block, original_item_model) in catalog::BLOCKS.iter().map(|block| (block, false)).chain(
        super::release_hardware::BLOCKS
            .iter()
            .map(|block| (block, true)),
    ) {
        let path = block
            .id
            .strip_prefix("railways:")
            .ok_or(RegistrationError::InvalidDefinition)?;
        let flag_models: Vec<_> = if block.kind == Kind::WhistleFlag {
            super::caps::COLORS
                .iter()
                .filter(|&&(color, _)| color != "red")
                .map(|&(color, _)| {
                    (
                        format!("color={color}"),
                        format!("railways:block/hardware/conductor_whistle_{color}"),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let variants =
            block
                .states
                .iter()
                .flat_map(|variant| {
                    super::smokestacks::properties(block.id, variant.properties)
                        .into_iter()
                        .map(move |properties| (properties, variant, variant.model))
                })
                .chain(flag_models.iter().map(|(properties, model)| {
                    (properties.clone(), &block.states[0], model.as_str())
                }))
                .collect::<Vec<_>>();
        let states = variants
            .iter()
            .map(|(properties, variant, model)| State {
                properties,
                physical: Variant::physical(properties),
                model,
                rotating_model: "",
                x: variant.rotation_x(block),
                y: variant.y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            })
            .collect::<Vec<_>>();
        let has_block_item =
            block.item == Some(block.id) || block.id == "railways:conductor_whistle";
        let item_model = if original_item_model {
            format!("railways:item/{path}")
        } else {
            format!("railways:item/hardware/{path}")
        };
        content
            .add_block(
                registry,
                &Block {
                    id: block.id,
                    display_name: block.name,
                    entity: if matches!(
                        block.id,
                        super::copycat::ID
                            | super::vent::ID
                            | super::fuel::TANK
                            | super::fuel::PORT
                    ) || block.kind == Kind::Bogey
                    {
                        block.id
                    } else {
                        super::smokestacks::entity_type(block.id)
                    },
                    item_model: &item_model,
                    states: &states,
                },
                has_block_item.then_some(super::palettes::place),
            )
            .inspect_err(|error| {
                moddedmc_api::warn(&format!("Could not register {}: {error:?}", block.id))
            })?;
        if !has_block_item {
            content.set_block_itemless(
                registry,
                block.id,
                block.item.filter(|&id| id != block.id),
            )?;
        }
        if block.id == super::copycat::ID || block.kind == Kind::Bogey {
            content.allow_sneak_use(registry, block.id)?;
        }
        let tracks = *super::TRACKS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?;
        match block.kind {
            Kind::TrackBuffer if !tracks.add_buffer(block.id) => {
                return Err(RegistrationError::InvalidDefinition);
            }
            Kind::Bogey => {
                use moddedmc_api::services::create_tracks::Gauge;
                let gauge = if block.id.contains("mono_bogey") {
                    Gauge::Monorail
                } else if block.id.contains("narrow") {
                    Gauge::Narrow
                } else if block.id.contains("wide") {
                    Gauge::Wide
                } else {
                    Gauge::Standard
                };
                if !tracks.add_bogey(block.id, gauge, 2.0) {
                    return Err(RegistrationError::InvalidDefinition);
                }
                if matches!(
                    block.id,
                    "railways:invisible_bogey" | "railways:invisible_mono_bogey"
                ) && tracks.set_bogey_pathfinding_gauges(
                    block.id,
                    &[Gauge::Standard, Gauge::Narrow, Gauge::Wide, Gauge::Monorail],
                ) == Some(false)
                {
                    return Err(RegistrationError::InvalidDefinition);
                }
            }
            _ => {}
        }
        let (hardness, resistance, needs_tool, sound) = match block.kind {
            Kind::CasingCollision | Kind::WhistleFlag => (0.0, 0.0, false, "minecraft:oak_planks"),
            Kind::TrackBuffer => (3.0, 6.0, false, "minecraft:netherite_block"),
            Kind::Bogey => (3.0, 6.0, false, "minecraft:iron_block"),
            Kind::Decoration | Kind::Vent => (3.0, 6.0, false, "minecraft:copper_block"),
            Kind::FullTank => (3.0, 6.0, true, "minecraft:netherite_block"),
            Kind::Handcar => (2.0, 3.0, false, "minecraft:oak_planks"),
        };
        physics.set(registry, block.id, hardness, resistance, needs_tool, sound)?;
        if super::smokestacks::is_stack(block.id) {
            content.allow_sneak_use(registry, block.id)?;
        }
        for (properties, variant, _) in &variants {
            let name = selector(block.id, properties);
            if block.id == super::fuel::PORT {
                content.set_comparator_output(
                    registry,
                    &name,
                    if property(properties, "connected").is_some() {
                        15
                    } else {
                        0
                    },
                )?;
            }
            let (collision, outline) = variant.shapes(block);
            content
                .set_state_shapes(registry, &name, &collision, &outline, None)
                .inspect_err(|error| {
                    moddedmc_api::warn(&format!("Could not set shapes for {name}: {error:?}"))
                })?;
            physics.set_state_predicates(
                registry,
                &name,
                StatePredicates {
                    solid: Some(false),
                    conductor: Some(false),
                    solid_render: Some(false),
                    can_occlude: Some(false),
                    ..StatePredicates::default()
                },
            )?;
        }
    }
    use moddedmc_api::services::create_tracks::Gauge;
    let tracks = super::TRACKS
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for (gauge, small, large) in [
        (
            Gauge::Narrow,
            "railways:narrow_small_bogey",
            "railways:narrow_scotch_bogey",
        ),
        (
            Gauge::Wide,
            "railways:wide_doubleaxle_bogey",
            "railways:wide_scotch_bogey",
        ),
        (Gauge::Monorail, "railways:mono_bogey", ""),
    ] {
        if !tracks.add_bogey_sizes(gauge, small, large) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    Ok(())
}

fn selector(id: &str, properties: &str) -> String {
    if properties.is_empty() {
        id.to_owned()
    } else {
        format!("{id}[{properties}]")
    }
}

pub(super) fn property<'a>(properties: &'a str, key: &str) -> Option<&'a str> {
    properties.split(',').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key).then_some(value)
    })
}

const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

fn facing(face: u8, yaw: f32) -> Option<&'static str> {
    match face {
        0 | 1 => {
            let direction = ((yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4);
            Some(["north", "east", "south", "west"][direction as usize])
        }
        _ => FACES.get(usize::from(face)).copied(),
    }
}

pub(super) fn cycle_bogey(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !context.sneaking
        || !context.with_item
        || !context.player.is_some_and(|player| player.may_build())
    {
        return None;
    }
    let content = content::require().ok()?;
    let selector = content.describe_state(context.state)?;
    let (id, properties) = selector.strip_suffix(']')?.split_once('[')?;
    if block_definition(id)?.kind != Kind::Bogey
        || fastnbt::from_bytes::<HeldItem>(&context.stack.read()?)
            .ok()?
            .id
            != "create:wrench"
    {
        return None;
    }
    let gauge = |id: &str| {
        if id.contains("mono_bogey") {
            3
        } else if id.contains("narrow") {
            1
        } else if id.contains("wide") {
            2
        } else {
            0
        }
    };
    let styles = || {
        catalog::BLOCKS.iter().filter(|block| {
            block.kind == Kind::Bogey
                && gauge(block.id) == gauge(id)
                && block
                    .states
                    .iter()
                    .any(|state| state.properties == properties)
        })
    };
    let next = styles()
        .skip_while(|block| block.id != id)
        .nth(1)
        .or_else(|| styles().next())?;
    let state = content.state(&format!("{}[{properties}]", next.id))?;
    let update = content::BlockUpdate {
        position: context.position,
        state,
        flags: content::UPDATE_ALL,
    };
    Some(
        if context
            .world
            .compare_transition(update, context.state, None)
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        },
    )
}

fn block_definition(id: &str) -> Option<&'static BlockDef> {
    catalog::BLOCKS
        .iter()
        .chain(super::release_hardware::BLOCKS)
        .find(|block| block.id == id)
}

pub(super) fn place(args: &Placement<'_>, content: Content, id: &str) -> Option<u32> {
    if id == super::semaphores::ID {
        return super::semaphores::place(args, content);
    }
    let block = block_definition(id)?;
    let face = if id == super::fuel::PORT {
        let (sin_yaw, cos_yaw) = args.yaw.to_radians().sin_cos();
        let (sin_pitch, cos_pitch) = args.pitch.to_radians().sin_cos();
        let look = [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch];
        let axis = [0usize, 2, 1]
            .into_iter()
            .reduce(|a, b| if look[a].abs() >= look[b].abs() { a } else { b })?;
        let face = [[4, 5], [0, 1], [2, 3]][axis][usize::from(look[axis] > 0.0)];
        FACES[if args.sneak { face } else { face ^ 1 }]
    } else if id == "railways:smokestack_diesel" {
        FACES.get(usize::from(args.face ^ 1)).copied()?
    } else {
        facing(args.face ^ 1, args.yaw)?
    };
    let axis = if matches!(face, "east" | "west") {
        "x"
    } else {
        "z"
    };
    let wet = waterlogged(args.world, args.position);
    let state = block.states.iter().find(|variant| {
        let props = variant.properties;
        property(props, "facing").is_none_or(|value| value == face)
            && property(props, "axis").is_none_or(|value| value == axis)
            && property(props, "waterlogged").is_none_or(|value| value == wet)
            && property(props, "conductor_visible").is_none_or(|value| value == "true")
    })?;
    placement_state(
        content,
        args.world,
        args.position,
        block.id,
        state.properties,
    )
}

fn placement_state(
    content: Content,
    world: World<'_>,
    position: Pos,
    id: &str,
    properties: &str,
) -> Option<u32> {
    content.state(&selector(
        id,
        &super::smokestacks::placement_properties(world, position, id, properties),
    ))
}

fn waterlogged(world: World<'_>, position: Pos) -> &'static str {
    if world.fluid_id(position).as_deref() == Some("minecraft:water") {
        "true"
    } else {
        "false"
    }
}

pub(super) fn state_at(world: World<'_>, position: Pos) -> Option<u32> {
    let mut states = [0];
    world.read(&[position], &mut states).then_some(states[0])
}

fn adjacent(position: Pos, face: u8) -> Option<Pos> {
    let [x, y, z] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: position.x.checked_add(x)?,
        y: position.y.checked_add(y)?,
        z: position.z.checked_add(z)?,
    })
}

fn available(content: Content, state: u32) -> bool {
    let Some(name) = content.describe_state(state) else {
        return false;
    };
    matches!(
        name.split('[').next().unwrap_or_default(),
        "minecraft:air"
            | "minecraft:cave_air"
            | "minecraft:void_air"
            | "minecraft:water"
            | "minecraft:short_grass"
            | "minecraft:fern"
            | "minecraft:snow"
            | "railways:casing_collision"
    )
}

fn item_placement(context: &mut UseOnBlock<'_>, id: &str, style: &str) -> Option<UseResult> {
    let content = content::require().ok()?;
    let player = context.player.filter(|player| player.may_build())?;
    let view = player.view()?;
    let face = facing(context.face, view.yaw)?;
    let clicked = state_at(context.world, context.position)?;
    let position = if available(content, clicked) {
        context.position
    } else {
        adjacent(context.position, context.face)?
    };
    let previous = state_at(context.world, position).filter(|&state| available(content, state))?;
    let block = block_definition(id)?;
    let wet = waterlogged(context.world, position);
    let upside = if context.face >= 2 && context.hit[1] < 0.5 {
        "true"
    } else {
        "false"
    };
    let variant = block.states.iter().find(|variant| {
        let props = variant.properties;
        property(props, "facing").is_none_or(|value| value == face)
            && property(props, "axis").is_none_or(|value| {
                value
                    == if matches!(face, "east" | "west") {
                        "x"
                    } else {
                        "z"
                    }
            })
            && property(props, "style") == Some(style)
            && property(props, "waterlogged").is_none_or(|value| value == wet)
            && property(props, "upside_down").is_none_or(|value| value == upside)
    })?;
    install(context, content, block, variant, position, previous)
}

fn install(
    context: &mut UseOnBlock<'_>,
    content: Content,
    block: &BlockDef,
    variant: &Variant,
    position: Pos,
    previous: u32,
) -> Option<UseResult> {
    let player = context.player?;
    let state = placement_state(
        content,
        context.world,
        position,
        block.id,
        variant.properties,
    )?;
    let (collision, _) = variant.shapes(block);
    let anchor = [position.x, position.y, position.z].map(f64::from);
    if collision
        .iter()
        .any(|shape| player.collision_box_clear(anchor, shape.min, shape.max) != Some(true))
        || !context.world.compare_transition(
            content::BlockUpdate {
                position,
                state,
                flags: content::UPDATE_ALL,
            },
            previous,
            None,
        )
    {
        return Some(UseResult::Fail);
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    Some(UseResult::Success)
}

fn track_buffer(context: &mut UseOnBlock<'_>) -> Option<UseResult> {
    let player = context.player.filter(|player| player.may_build())?;
    let content = content::require().ok()?;
    let clicked = content.describe_state(state_at(context.world, context.position)?)?;
    let (track, properties) = clicked.strip_suffix(']')?.split_once('[')?;
    if track != "create:track" && !track.starts_with("railways:track_") {
        return None;
    }
    let shape = property(properties, "shape")?;
    let id = if track.ends_with("_narrow") {
        "railways:buffer_narrow"
    } else if track.ends_with("_wide") {
        "railways:buffer_wide"
    } else if track == "railways:track_monorail" {
        "railways:buffer_mono"
    } else {
        BUFFER
    };
    let yaw = player.view()?.yaw;
    let direction = facing(1, yaw)?;
    let (sin, cos) = yaw.to_radians().sin_cos();
    let (face, diagonal) = match shape {
        "xo" | "te" | "tw" => (if sin < 0.0 { "west" } else { "east" }, "false"),
        "zo" | "tn" | "ts" => (if cos < 0.0 { "south" } else { "north" }, "false"),
        "pd" | "nd" => (direction, "true"),
        _ => return Some(UseResult::Fail),
    };
    let upside = context.face == 0 && id == "railways:buffer_mono";
    let position = adjacent(context.position, u8::from(!upside))?;
    let previous = state_at(context.world, position).filter(|&state| available(content, state))?;
    let block = block_definition(id)?;
    let wet = waterlogged(context.world, position);
    let variant = block.states.iter().find(|variant| {
        let props = variant.properties;
        property(props, "facing") == Some(face)
            && property(props, "diagonal") == Some(diagonal)
            && property(props, "waterlogged") == Some(wet)
            && property(props, "style").is_none_or(|value| value == "standard")
            && property(props, "upside_down").is_none_or(|value| (value == "true") == upside)
    })?;
    install(context, content, block, variant, position, previous)
}

pub(super) fn use_on_block(context: &mut UseOnBlock<'_>) -> UseResult {
    if context.item == super::whistle::ID {
        return super::whistle::use_on_block(context);
    }
    if context.item == BUFFER {
        return track_buffer(context).unwrap_or(UseResult::Fail);
    }
    catalog::ITEMS
        .iter()
        .chain(super::release_hardware::ITEMS)
        .find(|item| item.id == context.item)
        .and_then(|item| item.placement)
        .map_or(UseResult::Pass, |(id, style)| {
            item_placement(context, id, style).unwrap_or(UseResult::Fail)
        })
}

#[derive(serde::Deserialize)]
struct HeldItem {
    id: String,
}

pub(super) fn wrench(context: &UseBlock<'_>) -> BlockUseResult {
    track_buffer_wrench(context).unwrap_or(BlockUseResult::Pass)
}

fn track_buffer_wrench(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    if !context.with_item || context.sneaking {
        return None;
    }
    let content = content::require().ok()?;
    let name = content.describe_state(context.state)?;
    let (id, properties) = name.strip_suffix(']')?.split_once('[')?;
    let styles = match id {
        BUFFER => &["standard", "short"][..],
        "railways:buffer_narrow" => &["standard", "mono"][..],
        "railways:buffer_mono" => &["standard", "mono", "side"][..],
        "railways:buffer_wide" => &[][..],
        _ => return None,
    };
    if fastnbt::from_bytes::<HeldItem>(&context.stack.read()?)
        .ok()?
        .id
        != "create:wrench"
    {
        return None;
    }
    if !context.player.is_some_and(|player| player.may_build()) {
        return Some(BlockUseResult::Fail);
    }

    let facing = property(properties, "facing")?;
    let (axis, opposite) = match facing {
        "north" => (2, "south"),
        "south" => (2, "north"),
        "west" => (4, "east"),
        "east" => (4, "west"),
        _ => return None,
    };
    let changed = if context.face & !1 == axis {
        if styles.is_empty() {
            return None;
        }
        let style = property(properties, "style")?;
        let index = styles.iter().position(|&value| value == style)?;
        properties.replace(
            &format!("style={style}"),
            &format!("style={}", styles[(index + 1) % styles.len()]),
        )
    } else {
        properties.replace(&format!("facing={facing}"), &format!("facing={opposite}"))
    };
    let state = content.state(&selector(id, &changed))?;
    let update = content::BlockUpdate {
        position: context.position,
        state,
        flags: content::UPDATE_ALL,
    };
    Some(
        if context
            .world
            .compare_transition(update, context.state, None)
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        },
    )
}
