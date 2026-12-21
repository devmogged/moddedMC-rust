//! Create 6.0.10 fluid pipe block definitions. Runtime fluid handlers and
//! neighbor updates are provided after the generic fluid world ABI arrives.

use moddedmc_api::{
    RegistrationError, Registry,
    content::{Block, Content, Place, ShapeBox, State},
};

use crate::{DIRECTIONS, face_axis, motor_orientation};

use super::pipe_states::straight_pipe_axis;

pub(crate) const PIPE: &str = "create:fluid_pipe";
pub(crate) const ENCASED_PIPE: &str = "create:encased_fluid_pipe";
pub(crate) const GLASS_PIPE: &str = "create:glass_fluid_pipe";
pub(crate) const PUMP: &str = "create:mechanical_pump";

const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const CONNECTOR_STYLES: [&str; 4] = ["", "negative", "positive", "both"];
const PIPE_CORE: ShapeBox = ShapeBox {
    min: [4, 4, 4],
    max: [12, 12, 12],
};
const PIPE_ARMS: [ShapeBox; 6] = [
    ShapeBox {
        min: [4, 0, 4],
        max: [12, 4, 12],
    },
    ShapeBox {
        min: [4, 12, 4],
        max: [12, 16, 12],
    },
    ShapeBox {
        min: [4, 4, 0],
        max: [12, 12, 4],
    },
    ShapeBox {
        min: [4, 4, 12],
        max: [12, 12, 16],
    },
    ShapeBox {
        min: [0, 4, 4],
        max: [4, 12, 12],
    },
    ShapeBox {
        min: [12, 4, 4],
        max: [16, 12, 12],
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PipeState {
    pub openings: [bool; 6],
    pub wet: bool,
}

impl PipeState {
    pub(super) fn from_mask(mask: u8, wet: bool) -> Self {
        let openings = std::array::from_fn(|i| (mask & (1 << i)) != 0);
        Self { openings, wet }
    }

    pub(super) fn properties(self, waterlogged: bool) -> String {
        let [down, up, north, south, west, east] = self.openings;
        let connections =
            format!("down={down},up={up},north={north},south={south},west={west},east={east}");
        if waterlogged {
            format!("{connections},waterlogged={}", self.wet)
        } else {
            connections
        }
    }

    pub(super) fn connector_styles(self) -> std::ops::Range<usize> {
        let count = if straight_pipe_axis(self.openings).is_some() {
            CONNECTOR_STYLES.len()
        } else {
            1
        };
        0..count
    }

    pub(super) fn connector_properties(self, style: usize) -> String {
        let mut properties = self.properties(true);
        if style != 0 {
            properties.push_str(",detailed_connectors=");
            properties.push_str(CONNECTOR_STYLES[style]);
        }
        properties
    }

    fn collision_shape(self) -> Vec<ShapeBox> {
        let mut boxes = vec![PIPE_CORE];
        for (open, arm) in self.openings.into_iter().zip(PIPE_ARMS) {
            if open {
                boxes.push(arm);
            }
        }
        boxes
    }
}

struct RegisteredState {
    properties: String,
    physical: String,
    model: String,
    x: i16,
    y: i16,
    orientation: [f32; 4],
    shape: Vec<ShapeBox>,
}

fn register_block(
    content: Content,
    registry: &mut Registry<'_>,
    id: &'static str,
    name: &'static str,
    model: &'static str,
    rows: &[RegisteredState],
) -> Result<(), RegistrationError> {
    let rotating_model = if id == PUMP {
        "create:block/mechanical_pump/cog"
    } else {
        ""
    };
    let states: Vec<_> = rows
        .iter()
        .map(|row| State {
            properties: &row.properties,
            physical: &row.physical,
            model: &row.model,
            rotating_model,
            x: row.x,
            y: row.y,
            orientation: row.orientation,
            shape: &row.shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id,
            display_name: name,
            entity: id,
            item_model: model,
            states: &states,
        },
        (id != ENCASED_PIPE).then_some(crate::placed_state as Place),
    )
}

fn pipe_rows() -> Vec<RegisteredState> {
    (0..64u8)
        .flat_map(|mask| {
            [false, true].into_iter().flat_map(move |wet| {
                let state = PipeState::from_mask(mask, wet);
                state.connector_styles().map(move |style| RegisteredState {
                    properties: state.connector_properties(style),
                    physical: format!("minecraft:iron_chain[axis=y,waterlogged={wet}]"),
                    model: if style == 0 {
                        format!("create:block/fluid_pipe/body/{mask:02x}")
                    } else {
                        format!(
                            "create:block/fluid_pipe/body/{mask:02x}_detailed_{}",
                            CONNECTOR_STYLES[style]
                        )
                    },
                    x: 0,
                    y: 0,
                    orientation: IDENTITY,
                    shape: state.collision_shape(),
                })
            })
        })
        .collect()
}

fn encased_rows() -> Result<Vec<RegisteredState>, RegistrationError> {
    // Without the operator's local jar the host uses this vanilla fallback.
    let model = crate::release_models::local_multipart_model(ENCASED_PIPE)
        .ok_or(RegistrationError::InvalidDefinition)?;
    Ok((0..64u8)
        .map(|mask| RegisteredState {
            properties: PipeState::from_mask(mask, false).properties(false),
            physical: "minecraft:copper_block".into(),
            model: model.into(),
            x: 0,
            y: 0,
            orientation: IDENTITY,
            shape: Vec::new(),
        })
        .collect())
}

fn glass_rows() -> Vec<RegisteredState> {
    [
        ("y", [4, 0, 4], [12, 16, 12], 0, 0),
        ("x", [0, 4, 4], [16, 12, 12], 90, 90),
        ("z", [4, 4, 0], [12, 12, 16], 90, 0),
    ]
    .into_iter()
    .flat_map(|(axis, min, max, x, y)| {
        [false, true].into_iter().flat_map(move |alt| {
            [false, true].map(move |wet| RegisteredState {
                properties: format!("axis={axis},alt={alt},waterlogged={wet}"),
                physical: format!("minecraft:iron_chain[axis={axis},waterlogged={wet}]"),
                model: "create:block/fluid_pipe/window".into(),
                x,
                y,
                orientation: IDENTITY,
                shape: vec![ShapeBox { min, max }],
            })
        })
    })
    .collect()
}

fn pump_rows() -> Vec<RegisteredState> {
    [
        (2, 90, 0),
        (3, 90, 180),
        (4, 90, 270),
        (5, 90, 90),
        (1, 0, 0),
        (0, 180, 0),
    ]
    .into_iter()
    .flat_map(|(face, x, y)| {
        // AllShapes.PUMP is twelve voxels wide and spans its pipe axis.
        let mut min = [2, 0, 2];
        let mut max = [14, 16, 14];
        let axis = usize::from(face_axis(face));
        min.swap(1, axis);
        max.swap(1, axis);
        let orientation = motor_orientation(face);
        let face = DIRECTIONS[usize::from(face)];
        [false, true].map(move |wet| RegisteredState {
            properties: format!("facing={face},waterlogged={wet}"),
            physical: format!("minecraft:iron_chain[axis=y,waterlogged={wet}]"),
            model: "create:block/mechanical_pump/block".into(),
            x,
            y,
            orientation,
            shape: vec![ShapeBox { min, max }],
        })
    })
    .collect()
}

/// Register fluid content so its complete block-state IDs can be resolved.
/// Connections, persistence and fluid motion are still gated on the host ABI.
pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    register_block(
        content,
        registry,
        PIPE,
        "Fluid Pipe",
        "create:item/fluid_pipe",
        &pipe_rows(),
    )?;
    register_block(
        content,
        registry,
        ENCASED_PIPE,
        "Encased Fluid Pipe",
        "create:item/fluid_pipe",
        &encased_rows()?,
    )?;
    crate::release_models::register_local_multipart(content, registry)?;
    register_block(
        content,
        registry,
        GLASS_PIPE,
        "Glass Fluid Pipe",
        "create:item/fluid_pipe",
        &glass_rows(),
    )?;
    register_block(
        content,
        registry,
        PUMP,
        "Mechanical Pump",
        "create:item/mechanical_pump",
        &pump_rows(),
    )?;
    super::smart_pipe::register(content, registry)
}
