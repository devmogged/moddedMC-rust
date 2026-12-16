//! Horizontal, waterloggable Create attachments with the Item Hatch outline.
use crate::{
    RegistrationError, Registry,
    content::{self, Block, Content, ShapeBox, State, placement},
};

const FACINGS: [&str; 4] = ["north", "south", "west", "east"];

fn properties(facing: usize, wet: bool) -> String {
    format!("facing={},waterlogged={wet}", FACINGS[facing])
}

pub fn shape(facing: usize) -> [ShapeBox; 4] {
    // Round the fractional depths out to whole sixteenths for SDK boxes.
    [
        (1, 0, 15, 16, 2),
        (2, 2, 14, 13, 4),
        (2, 4, 14, 11, 6),
        (2, 6, 14, 9, 8),
    ]
    .map(|(lo, y, hi, top, depth)| {
        let (min, max) = match facing {
            0 => ([lo, y, 0], [hi, top, depth]),
            1 => ([lo, y, 16 - depth], [hi, top, 16]),
            2 => ([0, y, lo], [depth, top, hi]),
            _ => ([16 - depth, y, lo], [16, top, hi]),
        };
        ShapeBox { min, max }
    })
}

#[derive(Clone, Copy)]
pub struct Hatch(pub &'static str);

impl Hatch {
    /// Index into north, south, west, east, pointing towards the attached block.
    pub fn facing(self, content: Content, state: u32) -> Option<usize> {
        let selector = content.describe_state(state)?;
        let props = selector
            .strip_prefix(self.0)?
            .strip_prefix('[')?
            .strip_suffix(']')?;
        let direction = props.split(',').find_map(|p| p.strip_prefix("facing="))?;
        FACINGS.iter().position(|&name| name == direction)
    }

    pub fn register(
        self,
        content: Content,
        registry: &mut Registry<'_>,
        name: &str,
    ) -> Result<(), RegistrationError> {
        let (namespace, path) = self
            .0
            .split_once(':')
            .ok_or(RegistrationError::InvalidDefinition)?;
        let model = format!("{namespace}:block/{path}");
        let item = format!("{namespace}:item/{path}");
        let rows: Vec<_> = (0..4)
            .flat_map(|facing| {
                [false, true].map(move |wet| {
                    (
                        facing,
                        properties(facing, wet),
                        format!("minecraft:iron_chain[axis=y,waterlogged={wet}]"),
                        shape(facing),
                    )
                })
            })
            .collect();
        let states: Vec<_> = rows
            .iter()
            .map(|(facing, properties, physical, shape)| State {
                properties,
                physical,
                model: &model,
                rotating_model: "",
                x: 0,
                y: [0, 180, 270, 90][*facing],
                orientation: [0., 0., 0., 1.],
                shape,
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: self.0,
                display_name: name,
                entity: self.0,
                item_model: &item,
                states: &states,
            },
            None,
        )?;
        let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        placement.set(registry, self.0, select, |_| false, true)?;
        for state in &states {
            placement.set_water_fill(
                registry,
                &format!("{}[{}]", self.0, state.properties),
                true,
            )?;
        }
        Ok(())
    }
}

// The context-rich selector can refuse vertical clicks before debiting the hand.
fn select(ctx: placement::Context<'_>) -> Option<u32> {
    let facing = usize::from((ctx.hit.clicked_face ^ 1).checked_sub(2)?);
    FACINGS.get(facing)?;
    let content = content::require().ok()?;
    let id = content.block_item(ctx.hit.default_state)?;
    content.state(&format!(
        "{id}[{}]",
        properties(facing, ctx.hit.water_source)
    ))
}
