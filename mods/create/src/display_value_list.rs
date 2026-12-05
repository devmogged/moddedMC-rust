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

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(amount: i32) -> Entry {
        Entry {
            amount,
            name: json!("Iron"),
        }
    }

    #[test]
    fn released_number_components_and_layouts() {
        let mut list = ValueList {
            kind: Kind::Items,
            full: false,
            entries: vec![entry(1999), entry(1_999_999)],
        };
        assert_eq!(list.text_rows()[0], r#"["1","k ",["Iron"," "]]"#);
        assert_eq!(list.text_rows()[1], r#"["1","m ",["Iron"," "]]"#);
        let short = list.board_rows(2);
        let Value::Compound(first) = &short[0] else {
            panic!()
        };
        assert_eq!(first["Key"], Value::String("ValueList_true_0".into()));
        let Value::List(sections) = &first["Sections"] else {
            panic!()
        };
        assert_eq!(
            sections[0],
            Section::new(3, "number", false, false, true).save(&json!("1"))
        );
        assert_eq!(
            sections[1],
            Section::new(1, "shortened_numbers", false, true, false).save(&json!("k "))
        );
        assert_eq!(
            sections[2],
            Section::new(3, "alphabet", false, false, false).save(&json!(["Iron", " "]))
        );
        list.full = true;
        let full = list.board_rows(2);
        let Value::Compound(first) = &full[0] else {
            panic!()
        };
        assert_eq!(first["Key"], Value::String("ValueList_true_7".into()));
        let Value::List(sections) = &first["Sections"] else {
            panic!()
        };
        assert_eq!(sections.len(), 2);
        assert_eq!(
            sections[0],
            Section::new(7, "number", false, true, true).save(&json!("1999 "))
        );
    }

    #[test]
    fn fluid_units_use_single_flap_and_shared_width() {
        let list = ValueList {
            kind: Kind::Fluids,
            full: false,
            entries: vec![entry(1000), entry(200)],
        };
        let rows = list.board_rows(2);
        let Value::Compound(first) = &rows[0] else {
            panic!()
        };
        assert_eq!(first["Key"], Value::String("FluidList_5".into()));
        let Value::List(sections) = &first["Sections"] else {
            panic!()
        };
        assert_eq!(
            sections[1],
            Section::new(2, "fluid_units", true, true, false).save(&json!("B"))
        );
    }
}
