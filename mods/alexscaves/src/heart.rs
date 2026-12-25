use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    abi::UNLOADED_STATE,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, NeighborShape, Placement, ShapeBox, State},
};

const ID: &str = "alexscaves:heart_of_iron";
const STRENGTH: f32 = 4.0;
// Resolve the source model's four hidden joint faces without copying its geometry.
const MODEL: &str = "alexscaves:moddedmc/heart_of_iron";

struct Axis {
    name: &'static str,
    x: i16,
    y: i16,
    shape: [ShapeBox; 4],
}

const fn bounds(min: [i16; 3], max: [i16; 3]) -> ShapeBox {
    ShapeBox { min, max }
}

// HeartOfIronBlock defaults to the Y axis.
const AXES: [Axis; 3] = [
    Axis {
        name: "y",
        x: 90,
        y: 0,
        shape: [
            bounds([0, 5, 0], [16, 11, 4]),
            bounds([0, 5, 12], [16, 11, 16]),
            bounds([0, 5, 4], [4, 11, 12]),
            bounds([12, 5, 4], [16, 11, 12]),
        ],
    },
    Axis {
        name: "x",
        x: 0,
        y: 90,
        shape: [
            bounds([5, 0, 0], [11, 4, 16]),
            bounds([5, 12, 0], [11, 16, 16]),
            bounds([5, 4, 0], [11, 12, 4]),
            bounds([5, 4, 12], [11, 12, 16]),
        ],
    },
    Axis {
        name: "z",
        x: 0,
        y: 0,
        shape: [
            bounds([0, 0, 5], [16, 4, 11]),
            bounds([0, 12, 5], [16, 16, 11]),
            bounds([0, 4, 5], [4, 12, 11]),
            bounds([12, 4, 5], [16, 12, 11]),
        ],
    },
];

static STATE_IDS: OnceLock<[[u32; 2]; 3]> = OnceLock::new();

fn properties(axis: &Axis, waterlogged: bool) -> String {
    format!("axis={},waterlogged={waterlogged}", axis.name)
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let descriptors: Vec<_> = AXES
        .iter()
        .flat_map(|axis| [false, true].map(move |wet| (axis, properties(axis, wet))))
        .map(|(axis, properties)| {
            let physical = format!("minecraft:iron_chain[{properties}]");
            (axis, properties, physical)
        })
        .collect();
    let states: Vec<_> = descriptors
        .iter()
        .map(|(axis, properties, physical)| State {
            properties,
            physical,
            model: MODEL,
            rotating_model: "",
            x: axis.x,
            y: axis.y,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &axis.shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Heart of Iron",
            entity: "",
            item_model: MODEL,
            states: &states,
        },
        Some(crate::place),
    )?;
    content.set_block_material(
        registry,
        ID,
        &BlockMaterial {
            template: "minecraft:cake",
            hardness: None,
            map_color: Some("raw_iron"),
        },
    )?;
    physics.set(
        registry,
        ID,
        STRENGTH,
        STRENGTH,
        true,
        "minecraft:iron_block",
    )
}

fn ids() -> Option<&'static [[u32; 2]; 3]> {
    let content = *crate::CONTENT.get()?;
    Some(STATE_IDS.get_or_init(|| {
        std::array::from_fn(|axis| {
            [false, true].map(|wet| {
                content
                    .state(&format!("{ID}[{}]", properties(&AXES[axis], wet)))
                    .unwrap_or(UNLOADED_STATE)
            })
        })
    }))
}

pub(crate) fn handles_state(state: u32) -> bool {
    state != UNLOADED_STATE && ids().is_some_and(|ids| ids.iter().flatten().any(|&id| id == state))
}

fn horizontal_axis(sin_yaw: f32, cos_yaw: f32) -> usize {
    if sin_yaw.abs() > cos_yaw.abs() { 1 } else { 2 }
}

/// The released detached Heart uses the defeated Magnetron's horizontal axis.
pub(crate) fn dry_horizontal(yaw: f32) -> Option<u32> {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let id = ids()?[horizontal_axis(sin, cos)][0];
    (id != UNLOADED_STATE).then_some(id)
}

pub(crate) fn place(placement: Placement<'_>) -> Option<u32> {
    let wet = placement.world.fluid_id(placement.position)?.as_str() == crate::WATER;
    let (sin_pitch, cos_pitch) = placement.pitch.to_radians().sin_cos();
    let (sin_yaw, cos_yaw) = placement.yaw.to_radians().sin_cos();
    let horizontal = sin_yaw.abs().max(cos_yaw.abs()) * cos_pitch;
    // Direction.orderedByNearest prefers horizontal axes at ties and Z over X.
    let axis = if sin_pitch.abs() > horizontal {
        0
    } else {
        horizontal_axis(sin_yaw, cos_yaw)
    };
    let id = ids()?[axis][usize::from(wet)];
    (id != UNLOADED_STATE).then_some(id)
}

pub(crate) fn update_shape(update: &NeighborShape<'_>) {
    if update.state != UNLOADED_STATE
        && ids().is_some_and(|ids| ids.iter().any(|axis| axis[1] == update.state))
        && let Some(fluids) = crate::FLUIDS.get()
    {
        fluids.schedule_default_tick(update.world, update.position, crate::WATER);
    }
}
