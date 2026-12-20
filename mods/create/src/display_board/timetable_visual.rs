//! A ready platform row has a real in-world front, not just a saved text payload.
//! Use the same per-section widths, centre and gap rules as FlapDisplayRenderer.
use super::{Board, Compound, Value, flag};
use crate::kinetics::FACES;
use moddedmc_api::{
    Pos,
    abi::{BlockDisplay, TextDisplay, TextDisplayHandle},
    content::World,
    stacks::{self, TextDisplays},
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Visuals {
    shown: HashMap<Pos, HashMap<(i32, usize), Shown>>,
    source: HashMap<Pos, BoardImage>,
}
struct BoardImage {
    face: u8,
    width: i32,
    rows: Vec<(i32, Vec<Value>, u32, bool)>,
}
struct Reading<'a> {
    row: i32,
    cols: &'a Vec<Value>,
    color: u32,
    bright: bool,
}
fn readings(fields: &Compound, height: i32) -> Vec<Reading<'_>> {
    (0..height*2).filter_map(|row| {
        let Value::Compound(line)=fields.get(&format!("Display{row}"))? else {return None};
        if !matches!(line.get("Key"),Some(Value::String(key)) if key.starts_with("StationSummary")) {return None;}
        let Value::List(cols)=line.get("Sections")? else {return None};
        Some(Reading{row,cols,color:color(fields.get(&format!("Dye{row}"))),bright:flag(fields,&format!("GlowingLine{row}"))})
    }).collect()
}
impl BoardImage {
    fn same(&self, face: u8, width: i32, rows: &[Reading<'_>]) -> bool {
        self.face == face
            && self.width == width
            && self.rows.len() == rows.len()
            && self.rows.iter().zip(rows).all(|((i, cols, c, b), r)| {
                *i == r.row && cols == r.cols && *c == r.color && *b == r.bright
            })
    }
}
struct Shown {
    part: Part,
    id: TextDisplayHandle,
}
#[derive(PartialEq)]
struct Part {
    text: String,
    center: f32,
    face: u8,
    bright: bool,
    color: u32,
}
impl Visuals {
    pub(super) fn remove(&mut self, world: World<'_>, pos: Pos) {
        self.source.remove(&pos);
        if let Some(old) = self.shown.remove(&pos)
            && let Ok(api) = stacks::require_text_displays()
        {
            for shown in old.values() {
                api.remove(world, shown.id);
            }
        }
    }
    pub(super) fn sync(
        &mut self,
        world: World<'_>,
        pos: Pos,
        board: Board,
        fields: &Compound,
        width: i32,
        height: i32,
    ) {
        let rows = readings(fields, height);
        if rows.is_empty() {
            self.remove(world, pos);
            return;
        }
        if self
            .source
            .get(&pos)
            .is_some_and(|image| image.same(board.facing, width, &rows))
        {
            return;
        }
        let Ok(api) = stacks::require_text_displays() else {
            return;
        };
        let mut previous = self.shown.remove(&pos).unwrap_or_default();
        let mut next = HashMap::new();
        let mut complete = true;
        for reading in &rows {
            let row = reading.row;
            let columns = reading.cols;
            let parts: Vec<_> = columns
                .iter()
                .take(5)
                .filter_map(|col| {
                    let Value::Compound(c) = col else { return None };
                    let Value::Float(w) = c.get("Width")? else {
                        return None;
                    };
                    Some((
                        c,
                        w.clamp(0.0, (width * 32) as f32),
                        if flag(c, "Gap") { 8.0 } else { 1.0 },
                    ))
                })
                .collect();
            let total: f32 = parts.iter().map(|(_, w, g)| w + g).sum();
            let mut start = width as f32 * 16.0 - total / 2.0 + 1.0;
            for (i, (col, w, gap)) in parts.into_iter().enumerate() {
                let left = start;
                start += w + gap;
                let Some(Value::String(json)) = col.get("Text") else {
                    continue;
                };
                let Some((text, center)) = settled(col, json, left, w) else {
                    continue;
                };
                let part = Part {
                    text,
                    center,
                    face: board.facing,
                    bright: reading.bright,
                    color: reading.color,
                };
                if let Some(shown) = upsert(api, world, pos, row, part, previous.remove(&(row, i)))
                {
                    next.insert((row, i), shown);
                } else {
                    complete = false;
                }
            }
        }
        for shown in previous.values() {
            api.remove(world, shown.id);
        }
        if !next.is_empty() {
            self.shown.insert(pos, next);
        }
        if complete {
            self.source.insert(
                pos,
                BoardImage {
                    face: board.facing,
                    width,
                    rows: rows
                        .into_iter()
                        .map(|r| (r.row, r.cols.clone(), r.color, r.bright))
                        .collect(),
                },
            );
        } else {
            self.source.remove(&pos);
        }
    }
}
// FlapDisplaySection.refresh uppercases and clips the prefix before aligning
// it; a single arrival flap instead displays its whole translated word.
fn settled(col: &Compound, json: &str, left: f32, width: f32) -> Option<(String, f32)> {
    if width <= 0.0 {
        return None;
    }
    let mut text = literal(json);
    if text.trim().is_empty() {
        return None;
    }
    if flag(col, "SingleFlap") {
        return Some((text, left + width / 2.0));
    }
    let right = flag(col, "RightAligned");
    if right {
        text = text.trim().to_owned();
    }
    let chars = (width / 7.0) as usize;
    let mut cells = 0usize;
    let text: String = text
        .to_uppercase()
        .chars()
        .take_while(|c| {
            cells += c.len_utf16();
            cells <= chars
        })
        .collect();
    if text.is_empty() {
        return None;
    }
    let size = text.encode_utf16().count() as f32 * 7.;
    let center = if right {
        left + width - size / 2.
    } else {
        left + size / 2.
    };
    Some((text, center))
}
fn literal(json: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(json) {
        Ok(serde_json::Value::String(text)) => text,
        Ok(value) => {
            let text = value["fallback"]
                .as_str()
                .or_else(|| value["text"].as_str())
                .unwrap_or("");
            if let Some(arg) = value["with"][0].as_str() {
                text.replace("%1$s", arg)
            } else {
                text.into()
            }
        }
        _ => String::new(),
    }
}
fn upsert(
    api: TextDisplays,
    world: World<'_>,
    pos: Pos,
    row: i32,
    part: Part,
    old: Option<Shown>,
) -> Option<Shown> {
    if let Some(old) = old {
        if old.part == part {
            return Some(old);
        }
        if (old.part.center, old.part.face, old.part.bright)
            == (part.center, part.face, part.bright)
            && api.set_text(world, old.id, &part.text, part.color)
        {
            return Some(Shown { part, id: old.id });
        }
        api.remove(world, old.id);
    }
    let id = api.spawn(world, &part.text, part.color, &pose(pos, row, &part))?;
    Some(Shown { part, id })
}
fn pose(pos: Pos, row: i32, part: &Part) -> TextDisplay {
    let [x, _, z] = FACES[usize::from(part.face)].map(|n| n as f32);
    let along = part.center / 32.0 - 0.5;
    let yaw = x.atan2(z);
    let (sin, cos) = (yaw * 0.5).sin_cos();
    let transform = BlockDisplay {
        position: [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ],
        translation: [
            0.33 * x + along * z,
            0.11 - row as f32 * 0.5,
            0.33 * z - along * x,
        ],
        rotation: [0., sin, 0., cos],
        scale: [1.2, 1.2, 1.],
        transform_interpolation: 0,
        position_interpolation: 0,
        brightness: if part.bright { 0x00f0_00f0 } else { -1 },
    };
    TextDisplay {
        transform,
        billboard: 0,
        alignment: 0,
        opacity: 255,
        flags: 0,
        background: 0,
        line_width: 4096,
    }
}
// FlapDisplayBlockEntity.getLineColor uses DyeHelper's first (light) swatch.
fn color(value: Option<&Value>) -> u32 {
    match value
        .and_then(|v| {
            if let Value::String(s) = v {
                Some(s.as_str())
            } else {
                None
            }
        })
        .unwrap_or("")
    {
        "BLACK" => 0x45403b,
        "RED" => 0xb13937,
        "GREEN" => 0x208a46,
        "BROWN" => 0xac855c,
        "BLUE" => 0x5391e1,
        "GRAY" => 0x5d666f,
        "LIGHT_GRAY" => 0x95969b,
        "PURPLE" => 0x9f54ae,
        "CYAN" => 0x3eabb4,
        "PINK" => 0xd5a8cb,
        "LIME" => 0xa3df55,
        "YELLOW" => 0xe6d756,
        "LIGHT_BLUE" => 0x69ced2,
        "ORANGE" => 0xee9246,
        "MAGENTA" => 0xf062b0,
        "WHITE" => 0xedeae5,
        _ => 0xd3c6ba,
    }
}
