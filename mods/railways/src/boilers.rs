//! Locometal BoilerBlock states, placement assistance, and wrench controls.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_physics::{BlockPhysics, StatePredicates},
    content::{self, Block, BlockMaterial, BlockUpdate, CollisionBox, Content, Placement, State},
    effects::{self, SOUND_BLOCKS},
    interaction::{BlockUseResult, UseBlock},
};
use serde::Deserialize;
use std::{
    cell::Cell,
    hash::{BuildHasher, RandomState},
};

const BOILERS: &[(&str, &str)] = &[
    ("locometal_boiler", ""),
    ("brass_wrapped_locometal_boiler", "Brass Wrapped"),
    ("copper_wrapped_locometal_boiler", "Copper Wrapped"),
    ("iron_wrapped_locometal_boiler", "Iron Wrapped"),
];
const STYLES: [&str; 3] = ["flat", "gullet", "smokebox"];
const PLACEMENT_ASSIST_RANGE: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Z,
}

impl Axis {
    const fn key(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Z => "z",
        }
    }

    const fn directions(self) -> [u8; 2] {
        match self {
            Self::X => [4, 5],
            Self::Z => [2, 3],
        }
    }

    const fn perpendicular(self) -> Self {
        match self {
            Self::X => Self::Z,
            Self::Z => Self::X,
        }
    }

    fn step(self, pos: Pos, direction: u8) -> Option<Pos> {
        let delta = if direction.is_multiple_of(2) { -1 } else { 1 };
        match self {
            Self::X => Some(Pos {
                x: pos.x.checked_add(delta)?,
                ..pos
            }),
            Self::Z => Some(Pos {
                z: pos.z.checked_add(delta)?,
                ..pos
            }),
        }
    }
}

thread_local! {
    static ASSISTED: Cell<Option<(Pos, Axis, bool)>> = const { Cell::new(None) };
}

fn properties(axis: Axis, raised: bool, style: &str) -> String {
    format!("axis={},raised={raised},style={style}", axis.key())
}

pub(super) fn boiler_id(id: &str) -> bool {
    id.starts_with("railways:") && id.ends_with("locometal_boiler")
}

fn describe(state: &str) -> Option<(&str, Axis, bool, &str)> {
    let (id, properties) = state.strip_suffix(']')?.split_once('[')?;
    if !boiler_id(id) {
        return None;
    }
    let mut axis = None;
    let mut raised = None;
    let mut style = None;
    for property in properties.split(',') {
        match property.split_once('=')? {
            ("axis", "x") => axis = Some(Axis::X),
            ("axis", "z") => axis = Some(Axis::Z),
            ("raised", "true") => raised = Some(true),
            ("raised", "false") => raised = Some(false),
            ("style", value) => style = Some(value),
            _ => return None,
        }
    }
    Some((id, axis?, raised?, style?))
}

fn shape(axis: Axis, raised: bool) -> [CollisionBox; 10] {
    let offset = if raised { 8.0 } else { 0.0 };
    std::array::from_fn(|step| {
        let step = f64::from(u8::try_from(step).unwrap_or_default());
        let mut min = [0.0, -8.0 + offset + step, 1.0 - step];
        let mut max = [16.0, 24.0 + offset - step, 15.0 + step];
        if axis == Axis::Z {
            min.swap(0, 2);
            max.swap(0, 2);
        }
        CollisionBox {
            min: min.map(|v| v / 16.0),
            max: max.map(|v| v / 16.0),
        }
    })
}

pub(super) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for &(color, label, map_color) in super::palettes::COLORS {
        for &(style, wrapping) in BOILERS {
            let path = if label.is_empty() {
                style.to_owned()
            } else {
                format!("{color}_{style}")
            };
            let id = format!("railways:{path}");
            let name = [label, wrapping, "Locometal Boiler"]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let mut variants = Vec::with_capacity(12);
            for axis in [Axis::X, Axis::Z] {
                for raised in [false, true] {
                    for kind in STYLES {
                        let suffix = if raised { "_raised" } else { "" };
                        let model = format!(
                            "railways:block/palettes/{color}/{style}_{kind}_{}{suffix}",
                            axis.key()
                        );
                        variants.push((properties(axis, raised, kind), model, shape(axis, raised)));
                    }
                }
            }
            let states = variants
                .iter()
                .map(|(props, model, _)| State {
                    properties: props,
                    physical: "minecraft:gold_block",
                    model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                })
                .collect::<Vec<_>>();
            content
                .add_block(
                    registry,
                    &Block {
                        id: &id,
                        display_name: &name,
                        entity: "",
                        item_model: &format!("railways:item/{path}"),
                        states: &states,
                    },
                    Some(super::palettes::place),
                )
                .inspect_err(|error| {
                    moddedmc_api::warn(&format!("Could not register {id}: {error:?}"))
                })?;
            content
                .set_block_material(
                    registry,
                    &id,
                    &BlockMaterial {
                        template: "minecraft:gold_block",
                        hardness: None,
                        map_color: Some(map_color),
                    },
                )
                .inspect_err(|error| {
                    moddedmc_api::warn(&format!("Could not set {id} material: {error:?}"))
                })?;
            physics.set(registry, &id, 3.0, 6.0, true, "minecraft:netherite_block")?;
            for (properties, _, shape) in &variants {
                let selector = format!("{id}[{properties}]");
                content
                    .set_state_shapes(registry, &selector, shape, shape, None)
                    .inspect_err(|error| {
                        moddedmc_api::warn(&format!("Could not set {selector} shape: {error:?}"))
                    })?;
                physics
                    .set_state_predicates(
                        registry,
                        &selector,
                        StatePredicates {
                            conductor: Some(false),
                            solid_render: Some(false),
                            can_occlude: Some(false),
                            opacity: Some(0),
                            ..StatePredicates::default()
                        },
                    )
                    .inspect_err(|error| {
                        moddedmc_api::warn(&format!(
                            "Could not set {selector} predicates: {error:?}"
                        ))
                    })?;
            }
        }
    }
    Ok(())
}

pub(super) fn place(context: &Placement<'_>, content: Content, id: &str) -> Option<u32> {
    let assisted = ASSISTED.get().filter(|&(pos, ..)| pos == context.position);
    let (axis, raised) = if let Some((_, axis, raised)) = assisted {
        (axis, raised)
    } else {
        let axis = match context.face {
            4 | 5 => Axis::X,
            2 | 3 => Axis::Z,
            _ => {
                let quarter = (context.yaw / 90.0 + 0.5).floor() as i32;
                if quarter % 2 == 0 { Axis::Z } else { Axis::X }
            }
        };
        (axis, context.sneak)
    };
    content.state(&format!("{id}[{}]", properties(axis, raised, "flat")))
}

#[derive(Deserialize)]
struct Held {
    id: String,
}

fn wrench(
    context: &UseBlock<'_>,
    content: Content,
    id: &str,
    mut axis: Axis,
    raised: bool,
    style: &str,
) -> Option<BlockUseResult> {
    let mut style = style;
    if axis.directions().contains(&context.face) {
        let index = STYLES.iter().position(|entry| *entry == style)?;
        style = STYLES[(index + 1) % STYLES.len()];
    } else if context.face < 2 {
        axis = axis.perpendicular();
    } else {
        return Some(BlockUseResult::Success);
    }
    let state = content.state(&format!("{id}[{}]", properties(axis, raised, style)))?;
    if context.world.write_with_neighbor_shapes(&[BlockUpdate {
        position: context.position,
        state,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return Some(BlockUseResult::Fail);
    }
    if let Ok(effects) = effects::require() {
        let pos = context.position;
        let location = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
        let pitch = f32::from(RandomState::new().hash_one(pos) as u16) / 65_536.0;
        effects.play_sound(
            context.world,
            location,
            "minecraft:block.wooden_trapdoor.close",
            SOUND_BLOCKS,
            0.25,
            1.25 * (0.5 + pitch),
        );
    }
    Some(BlockUseResult::Success)
}

pub(super) fn use_block(context: &mut UseBlock<'_>) -> Option<BlockUseResult> {
    if !context.with_item
        || context.sneaking
        || !context.player.is_some_and(|player| player.may_build())
    {
        return None;
    }
    let content = content::require().ok()?;
    let clicked = content.describe_state(context.state)?;
    let (id, axis, raised, style) = describe(&clicked)?;
    let held = fastnbt::from_bytes::<Held>(&context.stack.read()?).ok()?;
    if held.id == "create:wrench" {
        return wrench(context, content, id, axis, raised, style);
    }
    if !boiler_id(&held.id) {
        return None;
    }
    let mut directions = axis.directions();
    let axis_hit = context.hit[if axis == Axis::X { 0 } else { 2 }];
    if axis_hit > 0.5 {
        directions.reverse();
    }
    for direction in directions {
        let mut previous = context.position;
        for _ in 0..PLACEMENT_ASSIST_RANGE {
            let target = axis.step(previous, direction)?;
            let mut state = [content::UNLOADED_STATE];
            if !context.world.read(&[target], &mut state) {
                break;
            }
            if content
                .describe_state(state[0])
                .as_deref()
                .and_then(describe)
                .is_some_and(|(_, neighbor_axis, ..)| neighbor_axis == axis)
            {
                previous = target;
                continue;
            }
            let placed = ASSISTED.with(|selection| {
                let old = selection.replace(Some((target, axis, raised)));
                let placed = context.place_held_block(previous, direction);
                selection.set(old);
                placed
            });
            if placed {
                if !context.creative {
                    context.stack.shrink(1);
                }
                return Some(BlockUseResult::Success);
            }
            break;
        }
    }
    None
}
