//! Create 6.0.10 StationSummaryDisplaySource. The timetable is a flap-board
//! source, not a text source for signs. No schedule is advanced by reading it.
use super::display_data::{self, Prediction};
use crate::filtering::Compound;
use fastnbt::Value;
use serde_json::{Value as Text, json};
use std::collections::HashMap;

pub(crate) const SUMMARY: &str = "create:station_summary";
pub(crate) const STATUS: &str = "create:train_status";

pub(crate) struct Timetable {
    rows: Vec<Prediction>,
    filter: String,
    name_percent: i32,
    platform_chars: i32,
}

pub(crate) fn populate(source: &mut Compound, name: Option<String>) {
    source.entry("NameColumn".into()).or_insert(Value::Int(50));
    source
        .entry("PlatformColumn".into())
        .or_insert(Value::Int(3));
    if let Some(name) = name {
        source.entry("Filter".into()).or_insert(Value::String(name));
    }
}

impl Timetable {
    pub(crate) fn read(source: &Compound, lines: usize) -> Self {
        let int = |key: &str, default| match source.get(key) {
            Some(Value::Int(v)) => *v,
            _ => default,
        };
        let filter = match source.get("Filter") {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        Self {
            rows: display_data::prepare(&filter, lines),
            filter,
            name_percent: int("NameColumn", 50).clamp(0, 100),
            platform_chars: int("PlatformColumn", 3).clamp(0, 32),
        }
    }

    pub(crate) fn line(&self, width: i32, row: usize) -> Value {
        let wildcard = self.filter.contains('*');
        let available = (width * 32 - 4 - 16 - 20 - 7).max(0);
        let platform = ((available - 8).max(0) / 7).min(self.platform_chars) * 7;
        let available = if wildcard && platform > 0 {
            available - platform - 8
        } else {
            available
        };
        let name = self.name_percent * available / 700 * 7;
        let title = (((100 - self.name_percent) * available + 350) / 700) * 7;
        let (n, u, train, dest, at) = self.rows.get(row).map_or_else(
            || (json!(" "), json!(" ."), "", "", String::from(" ")),
            |prediction| {
                let (n, u) = time(prediction.ticks);
                let mut at = prediction.destination.clone();
                if wildcard {
                    for part in self.filter.split('*').filter(|part| !part.is_empty()) {
                        at = at.replace(part, "");
                    }
                    at = at.replace('*', "?");
                }
                (
                    n,
                    u,
                    prediction.train_name.as_str(),
                    prediction.schedule_title.as_str(),
                    at,
                )
            },
        );
        let mut sections = vec![
            section(7, "numeric", n, &[]),
            section(20, "arrival_time", u, &["SingleFlap", "Gap"]),
            section(
                name,
                "alphabet",
                json!(train),
                if name > 0 { &["Gap"] } else { &[] },
            ),
            section(
                title,
                "alphabet",
                json!(dest),
                if wildcard && title > 0 && platform > 0 {
                    &["Gap"]
                } else {
                    &[]
                },
            ),
        ];
        if wildcard {
            sections.push(section(
                platform,
                "numeric",
                json!(at.trim()),
                &["RightAligned"],
            ));
        }
        Value::Compound(HashMap::from([
            (
                "Key".into(),
                Value::String(format!(
                    "StationSummary{}{wildcard}{}",
                    self.name_percent, self.platform_chars
                )),
            ),
            ("Sections".into(), Value::List(sections)),
        ]))
    }
}

fn section(width: i32, cycle: &str, text: Text, flags: &[&str]) -> Value {
    let mut fields = HashMap::from([
        ("Width".into(), Value::Float(width as f32)),
        ("Cycle".into(), Value::String(cycle.to_owned())),
        ("Text".into(), Value::String(text.to_string())),
    ]);
    fields.extend(
        flags
            .iter()
            .map(|flag| ((*flag).to_owned(), Value::Byte(1))),
    );
    Value::Compound(fields)
}

fn time(ticks: i32) -> (Text, Text) {
    let blank = json!(" ");
    if !(0..11700).contains(&ticks) {
        return (blank, json!(" ~"));
    }
    if ticks < 200 {
        return (
            blank,
            json!({"translate":"create.display_source.station_summary.now","fallback":"now"}),
        );
    }
    let minutes = ticks / 1200;
    let seconds = ((ticks / 20 % 60 + 14) / 15) * 15;
    let minutes = minutes + i32::from(seconds == 60);
    if minutes > 0 {
        (
            json!(minutes.to_string()),
            json!({"translate":"create.display_source.station_summary.minutes","fallback":" min"}),
        )
    } else {
        (
            blank,
            json!({"translate":"create.display_source.station_summary.seconds","fallback":"%1$ss","with":[seconds.to_string()]}),
        )
    }
}
