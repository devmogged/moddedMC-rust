//! Released ValueListDisplaySource and FluidListDisplaySource component layouts.
use fastnbt::Value;
use serde_json::{Value as Component, json};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Items,
    Fluids,
}

pub(crate) struct Entry {
    pub amount: i32,
    pub name: Component,
}

pub(crate) struct ValueList {
    pub kind: Kind,
    pub full: bool,
    pub entries: Vec<Entry>,
}

impl ValueList {
    fn components(&self, entry: &Entry) -> Vec<Component> {
        let name = json!([entry.name, " "]);
        if self.kind == Kind::Fluids {
            let (number, unit) = fluid_number(entry.amount, self.full);
            return vec![json!(number), json!(unit), name];
        }
        if self.full {
            return vec![json!(format!("{} ", entry.amount)), name];
        }
        let (number, suffix) = shortened_number(entry.amount);
        vec![json!(number), json!(suffix), name]
    }

    /// Non-flap targets receive the combined components of each row.
    pub(crate) fn text_rows(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|entry| json!(self.components(entry)).to_string())
            .collect()
    }

    /// Every row uses the same section widths, computed from the largest count
    /// provided for this target, including the release's four-digit minimum.
    pub(crate) fn board_rows(&self, width: i32) -> Vec<Value> {
        let highest = self
            .entries
            .iter()
            .map(|entry| entry.amount)
            .max()
            .unwrap_or(0)
            .max(0);
        let max_chars = ((width * 16 - 6) * 2 / 7).max(0);
        let (key, sections) = if self.kind == Kind::Fluids {
            let (number, unit) = fluid_number(highest, self.full);
            let length = (number.len() + 1 + unit.len()) as i32;
            let value = max_chars.min((length - 2).max(3));
            let name = (max_chars - value - 2).max(0);
            (
                format!("FluidList_{length}"),
                vec![
                    Section::new(value, "number", false, false, true),
                    Section::new(2, "fluid_units", true, true, false),
                    Section::new(name, "alphabet", false, false, false),
                ],
            )
        } else {
            let format = if self.full {
                highest
                    .checked_ilog10()
                    .map_or(4, |n| (n as i32 + 1).max(4))
            } else {
                0
            };
            let number = max_chars.min(format.max(3));
            let name = (max_chars - number - i32::from(!self.full)).max(0);
            let mut sections = vec![Section::new(number, "number", false, self.full, true)];
            if !self.full {
                sections.push(Section::new(1, "shortened_numbers", false, true, false));
            }
            sections.push(Section::new(name, "alphabet", false, false, false));
            (format!("ValueList_true_{format}"), sections)
        };
        self.entries
            .iter()
            .map(|entry| {
                let components = self.components(entry);
                Value::Compound(HashMap::from([
                    ("Key".into(), Value::String(key.clone())),
                    (
                        "Sections".into(),
                        Value::List(
                            sections
                                .iter()
                                .zip(components)
                                .map(|(section, text)| section.save(&text))
                                .collect(),
                        ),
                    ),
                ]))
            })
            .collect()
    }
}

fn shortened_number(amount: i32) -> (String, &'static str) {
    if amount >= 1_000_000 {
        ((amount / 1_000_000).to_string(), "m ")
    } else if amount >= 1000 {
        ((amount / 1000).to_string(), "k ")
    } else {
        (amount.to_string(), " ")
    }
}

fn fluid_number(amount: i32, full: bool) -> (String, &'static str) {
    if !full && amount >= 1000 {
        (format!("{:.1}", f64::from(amount) / 1000.0), "B")
    } else {
        (amount.to_string(), "mB")
    }
}

struct Section {
    chars: i32,
    cycle: &'static str,
    single: bool,
    gap: bool,
    right: bool,
}
impl Section {
    fn new(chars: i32, cycle: &'static str, single: bool, gap: bool, right: bool) -> Self {
        Self {
            chars,
            cycle,
            single,
            gap,
            right,
        }
    }
    fn save(&self, component: &Component) -> Value {
        let mut fields = HashMap::from([
            ("Width".into(), Value::Float((self.chars * 7) as f32)),
            ("Cycle".into(), Value::String(self.cycle.into())),
            ("Text".into(), Value::String(component.to_string())),
        ]);
        for (key, enabled) in [
            ("SingleFlap", self.single),
            ("Gap", self.gap),
            ("RightAligned", self.right),
        ] {
            if enabled {
                fields.insert(key.into(), Value::Byte(1));
            }
        }
        Value::Compound(fields)
    }
}
