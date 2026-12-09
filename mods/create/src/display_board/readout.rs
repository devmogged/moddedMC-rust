//! The steady text of a stationary board, anchored to its controller.
use super::{Board, MAX_DIM, flag, int};
use crate::{
    directed_detector::orientation,
    filtering::Compound,
    kinetics::FACES,
    nixie_tube::{illuminated_dye_color, literal_text},
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    abi::{BlockDisplay, TextDisplay, TextDisplayHandle},
    content::World,
    stacks::{TextDisplays, require_text_displays},
};

const DEFAULT_COLOR: u32 = 0xd3c6ba;
const FULL_BRIGHTNESS: i32 = (15 << 20) | (15 << 4);

struct Row {
    entity: TextDisplayHandle,
    text: String,
    color: u32,
    layout: TextDisplay,
}

#[derive(Default)]
pub(super) struct BoardReadout {
    rows: Vec<Option<Row>>,
}

impl BoardReadout {
    pub(super) fn clear(&mut self, world: World<'_>) {
        if let Ok(labels) = require_text_displays() {
            for row in self.rows.drain(..).flatten() {
                labels.remove(world, row.entity);
            }
        }
    }

    pub(super) fn sync(&mut self, world: World<'_>, pos: Pos, board: Board) {
        let Ok(labels) = require_text_displays() else {
            return;
        };
        let Some(fields) = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes::<Compound>(&bytes).ok())
        else {
            self.clear(world);
            return;
        };
        let width = int(&fields, "XSize", 1).clamp(1, MAX_DIM);
        let height = int(&fields, "YSize", 1).clamp(1, MAX_DIM);
        let row_count = height as usize * 2;
        if row_count < self.rows.len() {
            for row in self.rows.drain(row_count..).flatten() {
                labels.remove(world, row.entity);
            }
        }
        self.rows.resize_with(row_count, || None);
        for (index, row) in self.rows.iter_mut().enumerate() {
            let text = line_text(&fields, index, width);
            if text.trim().is_empty() {
                if let Some(previous) = row.take() {
                    labels.remove(world, previous.entity);
                }
                continue;
            }
            let color = match fields.get(&format!("Dye{index}")) {
                Some(Value::String(name)) => illuminated_dye_color(name).unwrap_or(DEFAULT_COLOR),
                _ => DEFAULT_COLOR,
            };
            let glowing = flag(&fields, &format!("GlowingLine{index}"));
            let layout = layout(pos, board, index, width, glowing, &text);
            sync_row(labels, world, row, text, color, layout);
        }
    }
}

fn line_text(fields: &Compound, index: usize, width: i32) -> String {
    let Some(Value::Compound(line)) = fields.get(&format!("Display{index}")) else {
        return String::new();
    };
    let Some(Value::List(sections)) = line.get("Sections") else {
        return String::new();
    };
    let limit = super::max_chars(width) as usize;
    let mut remaining = limit;
    let mut body = String::new();
    for entry in sections {
        let Value::Compound(section) = entry else {
            continue;
        };
        let Some(Value::String(text)) = section.get("Text") else {
            continue;
        };
        let Ok(component) = serde_json::from_str(text) else {
            continue;
        };
        let characters = match section.get("Width") {
            Some(Value::Float(pixels)) => (pixels / 7.0) as usize,
            _ => limit,
        };
        for glyph in literal_text(&component)
            .chars()
            .take(characters.min(remaining))
        {
            body.push(if glyph.is_control() { ' ' } else { glyph });
            remaining -= 1;
        }
        if remaining == 0 {
            break;
        }
    }
    body
}

fn layout(
    pos: Pos,
    board: Board,
    row: usize,
    width: i32,
    glowing: bool,
    text: &str,
) -> TextDisplay {
    let width_pixels = text
        .chars()
        .map(|glyph| if glyph.is_ascii() { 6 } else { 9 })
        .sum::<i32>()
        .max(1) as f32;
    let scale = ((width as f32 - 0.125) / (width_pixels * 0.025)).min(1.25);
    let normal = FACES[board.facing as usize].map(|axis| axis as f32);
    let right = FACES[(board.left() ^ 1) as usize].map(|axis| axis as f32);
    let offset = (width - 1) as f32 * 0.5;
    // Keep the entity in the controller's chunk, even when the board spans several chunks.
    let y = 0.5 - (row as f32 + 0.5) * 0.5 - 0.1125 * scale;
    TextDisplay {
        transform: BlockDisplay {
            position: [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5),
            translation: [
                normal[0] * 0.328125 + right[0] * offset,
                y,
                normal[2] * 0.328125 + right[2] * offset,
            ],
            rotation: orientation(0, board.yaw() + 180),
            scale: [scale; 3],
            transform_interpolation: 0,
            position_interpolation: 0,
            brightness: if glowing { FULL_BRIGHTNESS } else { -1 },
        },
        billboard: 0,
        alignment: 0,
        opacity: if glowing { 249 } else { 217 },
        flags: 0,
        background: 0,
        line_width: 4096,
    }
}

fn sync_row(
    labels: TextDisplays,
    world: World<'_>,
    row: &mut Option<Row>,
    text: String,
    color: u32,
    layout: TextDisplay,
) {
    if let Some(previous) = row.as_mut()
        && (previous.layout == layout || labels.update(world, previous.entity, &layout))
        && ((previous.text == text && previous.color == color)
            || labels.set_text(world, previous.entity, &text, color))
    {
        previous.layout = layout;
        previous.text = text;
        previous.color = color;
        return;
    }
    if let Some(previous) = row.take() {
        labels.remove(world, previous.entity);
    }
    *row = labels
        .spawn(world, &text, color, &layout)
        .map(|entity| Row {
            entity,
            text,
            color,
            layout,
        });
}
