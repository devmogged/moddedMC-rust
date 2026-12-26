//! Read-only detailed rows for the ordinary placed, local owned Item Grid.
use super::{Network, Request, Runtime, StockScope, World, disk, stack, storage_policy};
use crate::network::Role;
use fastnbt::Value;
use std::collections::HashMap;

type Compound = HashMap<String, Value>;

// The existing visible-stock limit is 5,000. History is optional and must not
// allocate an unbounded union of every historical disk key just to paint a page.
const MAX_RECORDS: usize = 5_000;
const MAX_HISTORY_BYTES: usize = 512 * 1024;
const MAX_ROW_BYTES: usize = 4 * 1024;
const MAX_PAGE_BYTES: usize = 16 * 1024;
const KEY: &str = "refinedstorage:grid_history";
const SCREEN_STATE: &str = "moddedmc:screen_state";

#[derive(Default)]
pub(super) struct ViewHistory {
    pub active: bool,
    pub tracked: Option<Vec<disk::Tracked>>,
}

pub(super) fn ordinary(net: &Network, scope: StockScope, enabled: bool) -> bool {
    enabled
        && matches!(scope, StockScope::Source)
        && net.external.is_empty()
        && net.transmitters.is_empty()
        && net.bridges.is_empty()
        && net.nodes.values().all(|node| {
            !matches!(
                node.role,
                Role::External
                    | Role::Interface
                    | Role::DiskInterface
                    | Role::NetworkTransmitter
                    | Role::NetworkReceiver
                    | Role::Relay
            )
        })
}

/// Same native digital targets/records as `visible_stacks`, preserving their
/// existing extract order and row bound. Capture each provider's real tracker
/// in its same image, not a second potentially newer source observation.
pub(super) fn owned_stock(
    api: Runtime,
    world: World<'_>,
    net: &Network,
) -> Option<(Vec<(stack::Stack, u64)>, ViewHistory)> {
    let mut stocks = Vec::new();
    let mut tracked = Some(Vec::new());
    let mut bytes = 0usize;
    for target in storage_policy::targets(api, world, net, false)? {
        if target.is_interface() {
            return None;
        }
        let (records, history) = if tracked.is_some() {
            target.records_with_history(world)?
        } else {
            (target.records(world)?, Vec::new())
        };
        for record in records {
            if stocks.len() >= MAX_RECORDS {
                return None;
            }
            stocks.push((record.sample, record.count));
        }
        for entry in history {
            let size = entry
                .sample
                .raw
                .len()
                .saturating_add(entry.actor.len())
                .saturating_add(128);
            let fits = tracked.as_ref().is_some_and(|past| past.len() < MAX_RECORDS)
                && bytes.saturating_add(size) <= MAX_HISTORY_BYTES;
            if !fits {
                // A prefix is not the latest cross-provider tracker.
                tracked = None;
                break;
            }
            bytes += size;
            if let Some(past) = tracked.as_mut() {
                past.push(entry);
            }
        }
    }
    Some((
        stocks,
        ViewHistory {
            active: true,
            tracked,
        },
    ))
}

fn latest<'a>(
    sample: &stack::Stack,
    choices: impl Iterator<Item = &'a disk::Tracked>,
) -> Option<(u64, &'a str)> {
    let mut newest: Option<(u64, &str)> = None;
    let mut ambiguous = false;
    for entry in choices.filter(|entry| entry.sample.same_item(sample)) {
        match newest {
            Some((time, _)) if time > entry.time => {}
            Some((time, actor)) if time == entry.time => {
                ambiguous |= actor != entry.actor.as_str();
            }
            _ => {
                newest = Some((entry.time, &entry.actor));
                ambiguous = false;
            }
        }
    }
    let (time, actor) = newest?;
    (!ambiguous
        && time > 0
        && time <= i64::MAX as u64
        && !actor.is_empty()
        && actor.len() <= 256
        && !actor.chars().any(char::is_control))
    .then_some((time, actor))
}

/// The exact existing sort control, not a real sample stack, carries bounded
/// presentation metadata. Each row includes the actual full vanilla stack
/// witness and visible count; the client will compare it with the live slot.
pub(super) fn marker(sort: stack::Sort, visible: &[Request], history: ViewHistory) -> Option<Vec<u8>> {
    let icon = stack::Stack::of(sort.icon())?;
    let original = super::decorated(&icon, Some(sort.name()), &[], false)?;
    if !history.active {
        return Some(original);
    }
    let mut by_id: HashMap<&str, Vec<&disk::Tracked>> = HashMap::new();
    for entry in history.tracked.iter().flatten() {
        by_id.entry(&entry.sample.id).or_default().push(entry);
    }
    let mut rows = Vec::new();
    let mut budget = MAX_PAGE_BYTES;
    for (index, request) in visible.iter().take(45).enumerate() {
        if request.total == 0 || !request.sample.id.starts_with("minecraft:") {
            continue;
        }
        let Ok(total) = i64::try_from(request.total) else {
            continue;
        };
        let Some(sample) = request.sample.fields_with_count(request.total.min(64) as u32) else {
            continue;
        };
        let mut row = Compound::from([
            ("slot".into(), Value::Int(index as i32)),
            ("total".into(), Value::Long(total)),
            ("stack".into(), Value::Compound(sample)),
        ]);
        if let Some((time, actor)) = latest(
            &request.sample,
            by_id.get(request.sample.id.as_str()).into_iter().flatten().copied(),
        ) {
            row.insert("time".into(), Value::Long(time as i64));
            row.insert("actor".into(), Value::String(actor.into()));
        }
        let Some(size) = fastnbt::to_bytes(&row).ok().map(|raw| raw.len()) else {
            continue;
        };
        if size > MAX_ROW_BYTES || size > budget {
            continue;
        }
        budget -= size;
        rows.push(Value::Compound(row));
    }
    let attach = || {
        let mut fields: Compound = fastnbt::from_bytes(&original).ok()?;
        let Value::Compound(components) = fields.get_mut("components")? else {
            return None;
        };
        let Value::Compound(data) = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        let Value::Compound(state) = data
            .entry(SCREEN_STATE.into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        state.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("version".into(), Value::Int(1)),
                ("rows".into(), Value::List(rows)),
            ])),
        );
        // The actual complete decorated control, not just the sum of row
        // compounds, must fit the advertised wire metadata limit.
        fastnbt::to_bytes(&fields)
            .ok()
            .filter(|raw| raw.len() <= MAX_PAGE_BYTES)
    };
    Some(attach().unwrap_or(original))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_requires_exact_sample_and_unambiguous_latest_actor() -> Result<(), &'static str> {
        let gold = stack::Stack::of("minecraft:gold_ingot").ok_or("gold")?;
        let other = stack::Stack::of("minecraft:diamond").ok_or("diamond")?;
        let mut marked = gold.fields_with_count(1).ok_or("marked sample")?;
        marked.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("Paid".into(), Value::Int(7))])),
            )])),
        );
        let different_mark = stack::Stack::parse(
            &fastnbt::to_bytes(&marked).map_err(|_| "marked encode")?,
        )
        .ok_or("marked decode")?;
        let entry = |sample, time, actor: &str| disk::Tracked {
            sample,
            time,
            actor: actor.into(),
        };
        let mut entries = vec![
            entry(gold.clone(), 10, "First"),
            entry(gold.clone(), 20, "Latest"),
            entry(other, 100, "Other resource"),
            entry(different_mark, 200, "Different components"),
        ];
        assert_eq!(latest(&gold, entries.iter()), Some((20, "Latest")));
        entries.push(entry(gold.clone(), 20, "Ambiguous"));
        assert_eq!(latest(&gold, entries.iter()), None);
        entries.push(entry(gold.clone(), 21, "Newer"));
        assert_eq!(latest(&gold, entries.iter()), Some((21, "Newer")));
        assert!(latest(&gold, std::iter::empty()).is_none());
        Ok(())
    }

    #[test]
    fn ordinary_history_is_never_admitted_for_a_receiver_or_external_graph() {
        let pos = moddedmc_api::Pos { x: 0, y: 0, z: 0 };
        let mut net = Network {
            controller: pos,
            nodes: HashMap::from([(
                pos,
                crate::network::Node {
                    role: Role::Controller,
                    face: 0,
                    relay_open: false,
                    channel: None,
                },
            )]),
            drives: Vec::new(),
            storage_blocks: Vec::new(),
            external: Vec::new(),
            transmitters: Vec::new(),
            bridges: Vec::new(),
        };
        assert!(ordinary(&net, StockScope::Source, true));
        assert!(!ordinary(&net, StockScope::Source, false));
        assert!(!ordinary(&net, StockScope::Local, true));
        net.nodes.insert(
            moddedmc_api::Pos { x: 1, y: 0, z: 0 },
            crate::network::Node {
                role: Role::External,
                face: 5,
                relay_open: false,
                channel: None,
            },
        );
        assert!(!ordinary(&net, StockScope::Source, true));
    }

    #[test]
    fn marker_preserves_raw_rows_and_never_exports_unowned_or_ambiguous_trackers()
    -> Result<(), &'static str> {
        let raw = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String("minecraft:gold_ingot".into())),
            ("count".into(), Value::Int(8)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([("Paid".into(), Value::Int(42))])),
                )])),
            ),
        ]))
        .map_err(|_| "encode")?;
        let sample = stack::Stack::parse(&raw).ok_or("sample")?;
        let visible = [Request {
            sample: sample.clone(),
            total: 8,
            last_modified: 0,
            registry_id: None,
        }];
        let plain = marker(stack::Sort::Quantity, &visible, ViewHistory::default())
            .ok_or("plain marker")?;
        let data: Compound = fastnbt::from_bytes(&plain).map_err(|_| "decode plain")?;
        let Value::Compound(components) = data.get("components").ok_or("components")? else {
            return Err("components");
        };
        assert!(!components.contains_key("minecraft:custom_data"));
        let history = ViewHistory {
            active: true,
            tracked: Some(vec![disk::Tracked {
                sample: sample.clone(),
                time: 23,
                actor: "Paid player".into(),
            }]),
        };
        let marker = marker(stack::Sort::Quantity, &visible, history).ok_or("marker")?;
        let fields: Compound = fastnbt::from_bytes(&marker).map_err(|_| "decode marker")?;
        let mut path = &fields;
        for key in ["components", "minecraft:custom_data", SCREEN_STATE, KEY] {
            let Some(Value::Compound(next)) = path.get(key) else {
                return Err("typed marker");
            };
            path = next;
        }
        let Some(Value::List(rows)) = path.get("rows") else {
            return Err("rows");
        };
        let [Value::Compound(row)] = rows.as_slice() else {
            return Err("one row");
        };
        assert_eq!(row.get("slot"), Some(&Value::Int(0)));
        assert_eq!(row.get("total"), Some(&Value::Long(8)));
        assert_eq!(row.get("actor"), Some(&Value::String("Paid player".into())));
        assert_eq!(row.get("time"), Some(&Value::Long(23)));
        let expected = sample.fields_with_count(8).ok_or("expected row")?;
        assert_eq!(row.get("stack"), Some(&Value::Compound(expected)));
        assert_eq!(visible[0].sample.raw, raw);
        assert!(marker.len() <= MAX_PAGE_BYTES);
        Ok(())
    }

    #[test]
    fn complete_control_including_wrapper_stays_bounded() -> Result<(), &'static str> {
        let request = |index: i32, padding: usize| -> Result<Request, &'static str> {
            let raw = fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String("minecraft:gold_ingot".into())),
                ("count".into(), Value::Int(1)),
                ("components".into(), Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([
                        ("Row".into(), Value::Int(index)),
                        ("Padding".into(), Value::String("x".repeat(padding))),
                    ])),
                )]))),
            ])).map_err(|_| "encode witness")?;
            Ok(Request {
                sample: stack::Stack::parse(&raw).ok_or("witness")?,
                total: 1,
                last_modified: 0,
                registry_id: None,
            })
        };
        let row = |index, request: &Request| -> Result<Compound, &'static str> {
            Ok(Compound::from([
                ("slot".into(), Value::Int(index)),
                ("total".into(), Value::Long(1)),
                ("stack".into(), Value::Compound(
                    request.sample.fields_with_count(1).ok_or("row witness")?,
                )),
            ]))
        };
        let minimal = fastnbt::to_bytes(&row(0, &request(0, 0)?)?)
            .map_err(|_| "minimal row")?.len();
        let padding = (MAX_ROW_BYTES - 1).checked_sub(minimal).ok_or("padding")?;
        let mut visible = Vec::new();
        let mut rows = Vec::new();
        for index in 0i32..4 {
            let request = request(index, padding)?;
            let row = row(index, &request)?;
            assert_eq!(fastnbt::to_bytes(&row).map_err(|_| "row")?.len(), MAX_ROW_BYTES - 1);
            visible.push(request);
            rows.push(Value::Compound(row));
        }

        let plain = marker(stack::Sort::Quantity, &visible, ViewHistory::default())
            .ok_or("plain marker")?;
        let plain_fields: Compound = fastnbt::from_bytes(&plain).map_err(|_| "plain fields")?;
        let mut unbounded = plain_fields.clone();
        let Some(Value::Compound(components)) = unbounded.get_mut("components") else {
            return Err("components");
        };
        components.insert("minecraft:custom_data".into(), Value::Compound(Compound::from([(
            SCREEN_STATE.into(),
            Value::Compound(Compound::from([(
                KEY.into(),
                Value::Compound(Compound::from([
                    ("version".into(), Value::Int(1)),
                    ("rows".into(), Value::List(rows)),
                ])),
            )])),
        )])));
        assert!(fastnbt::to_bytes(&unbounded).map_err(|_| "full marker")?.len() > MAX_PAGE_BYTES);

        let bounded = marker(stack::Sort::Quantity, &visible, ViewHistory {
            active: true,
            tracked: None,
        }).ok_or("bounded marker")?;
        assert!(bounded.len() <= MAX_PAGE_BYTES);
        assert_eq!(fastnbt::from_bytes::<Compound>(&bounded).map_err(|_| "bounded fields")?, plain_fields);
        Ok(())
    }
}
