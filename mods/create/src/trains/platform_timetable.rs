//! Create 6.0.10 StationSummaryDisplaySource. The timetable is a flap-board
//! source, not a text source for signs. No schedule is advanced by reading it.
use super::display_data::{self, Prediction};
use crate::filtering::Compound;
use fastnbt::Value;
use serde_json::{Value as Text, json};
use std::collections::HashMap;

pub(crate) const SUMMARY: &str = "create:station_summary";
pub(crate) const STATUS: &str = "create:train_status";

pub(crate) fn configured(fields: &Compound) -> Option<&Compound> {
    let Value::Compound(source) = fields.get("Source")? else {
        return None;
    };
    matches!(source.get("Id"), Some(Value::String(id)) if id == SUMMARY).then_some(source)
}

#[derive(Clone, Copy)]
pub(crate) enum Field<'a> {
    Filter(&'a str),
    Name(i32),
    Platform(i32),
}
impl<'a> Field<'a> {
    pub(crate) fn parse(input: &'a str) -> Option<Self> {
        let (key, value) = input.split_once('/').unwrap_or((input, ""));
        match key {
            // StationSummaryDisplaySource uses a normal EditBox, not the
            // DestinationInstruction's separate three-asterisk validation.
            "clear_filter" if input == "clear_filter" => Some(Self::Filter("")),
            "filter"
                if value.encode_utf16().count() <= 32 && !value.chars().any(char::is_control) =>
            {
                Some(Self::Filter(value))
            }
            "name" => value
                .parse()
                .ok()
                .filter(|n| (0..=72).contains(n))
                .map(Self::Name),
            "platform" => value
                .parse()
                .ok()
                .filter(|n| (0..=15).contains(n))
                .map(Self::Platform),
            _ => None,
        }
    }
    pub(crate) fn apply(self, source: &mut Compound) {
        let (key, value) = match self {
            Self::Filter(value) => ("Filter", Value::String(value.into())),
            Self::Name(value) => ("NameColumn", Value::Int(value)),
            Self::Platform(value) => ("PlatformColumn", Value::Int(value)),
        };
        source.insert(key.into(), value);
    }
}

pub(crate) fn show(player: &moddedmc_api::Player<'_>, prefix: &str, source: &Compound) {
    use moddedmc_api::{Menu, MenuButton};
    let mut actions = std::collections::HashMap::new();
    let mut free_text = Vec::new();
    let mut rows = Vec::new();
    let mut buttons = Vec::new();
    for (key, label, stored) in [
        ("filter", "Station name filter", "Filter"),
        ("name", "Train column (%)", "NameColumn"),
        ("platform", "Platform column", "PlatformColumn"),
    ] {
        let action = format!("{prefix}/{key}");
        let current = match source.get(stored) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Int(i)) => i.to_string(),
            _ => String::new(),
        };
        let empty = if key == "filter" {
            free_text.push(action.clone());
            let clear = format!("{prefix}/clear_filter");
            actions.insert(clear.clone(), false);
            clear
        } else {
            action.clone()
        };
        rows.push(json!({"label":format!("{label}: {current}"),"action":empty,"typed":action,"free_text":key=="filter","close":true}));
        buttons.push(MenuButton {
            label: label.into(),
            tooltip: current,
            action: action.clone(),
        });
        actions.insert(action, true);
    }
    buttons.push(MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip: json!({"id":"create:station_timetable","state":{"rows":rows,"keyboard_rows":true},"actions":actions,"free_text_actions":free_text})
            .to_string(),
    });
    player.show_menu(&Menu {
        title: "Train Station Summary".into(),
        body: "Type a new value and select its row.".into(),
        buttons,
    });
}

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
            name_percent: int("NameColumn", 50).clamp(0, 72),
            platform_chars: int("PlatformColumn", 3).clamp(0, 15),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrival_flaps_use_release_thresholds_and_round_seconds_before_minutes() {
        assert_eq!(time(-1).1, json!(" ~"));
        assert_eq!(time(199).1["fallback"], "now");
        assert_eq!(time(200).1["with"][0], "15");
        assert_eq!(time(919).1["with"][0], "45");
        assert_eq!(time(920).0, json!("1"));
        assert_eq!(time(11_699).0, json!("9"));
        assert_eq!(time(11_700).1, json!(" ~"));
    }

    #[test]
    fn platform_column_strips_only_filter_literals_and_keeps_markup_as_text() {
        let table = Timetable {
            rows: vec![Prediction {
                train_id: 1,
                train_name: "A".into(),
                schedule_title: "<Depot>".into(),
                destination: "Iron 2 west".into(),
                ticks: 240,
            }],
            filter: "Iron * west".into(),
            name_percent: 50,
            platform_chars: 3,
        };
        let Value::Compound(line) = table.line(5, 0) else {
            panic!("missing line")
        };
        let Value::List(cols) = &line["Sections"] else {
            panic!("missing sections")
        };
        let Value::Compound(col) = &cols[4] else {
            panic!("missing platform")
        };
        assert_eq!(col["Text"], Value::String(json!("2").to_string()));
        assert_eq!(col["RightAligned"], Value::Byte(1));
        let Value::Compound(next) = table.line(5, 1) else {
            panic!("missing empty line")
        };
        assert_eq!(line["Key"], next["Key"]);
    }
}
