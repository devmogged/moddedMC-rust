use super::{Record, Resource, Tracked};
use crate::{
    disk::{Disk, Drive},
    settings::Compound,
};
use fastnbt::Value;

const MAX_TYPES: usize = 1024;

pub fn track(disk: &mut Disk, resource: &Resource, actor: &str, time: u64) {
    if !disk.tier.fluid()
        || !resource.valid()
        || actor.is_empty()
        || actor.len() > 256
        || time > i64::MAX as u64
    {
        return;
    }
    let history = &mut disk.fluid_tracked;
    if let Some(existing) = history.iter_mut().find(|entry| entry.resource == *resource) {
        existing.actor = actor.into();
        existing.time = time;
        return;
    }
    if history.len() == MAX_TYPES
        && let Some((index, _)) = history.iter().enumerate().min_by_key(|(_, e)| e.time)
    {
        history.remove(index);
    }
    history.push(Tracked {
        resource: resource.clone(),
        time,
        actor: actor.into(),
    });
}

pub fn encode_history(history: &[Tracked], mut budget: usize) -> Value {
    let mut newest: Vec<_> = history.iter().collect();
    newest.sort_by_key(|entry| std::cmp::Reverse(entry.time));
    Value::List(
        newest
            .into_iter()
            .filter_map(|entry| {
                let fields = Compound::from([
                    ("id".into(), Value::String(entry.resource.id.clone())),
                    (
                        "components".into(),
                        Value::Compound(entry.resource.components.clone()),
                    ),
                    ("actor".into(), Value::String(entry.actor.clone())),
                    ("time".into(), Value::Long(i64::try_from(entry.time).ok()?)),
                ]);
                let size = fastnbt::to_bytes(&fields).ok()?.len();
                if size > budget {
                    return None;
                }
                budget -= size;
                Some(Value::Compound(fields))
            })
            .collect(),
    )
}

pub fn decode_history(value: &Value) -> Option<Vec<Tracked>> {
    let Value::List(entries) = value else {
        return None;
    };
    if entries.len() > MAX_TYPES {
        return None;
    }
    let mut history: Vec<Tracked> = Vec::new();
    for entry in entries {
        let Value::Compound(fields) = entry else {
            return None;
        };
        let (
            Some(Value::String(id)),
            Some(Value::Compound(components)),
            Some(Value::String(actor)),
            Some(Value::Long(time)),
        ) = (
            fields.get("id"),
            fields.get("components"),
            fields.get("actor"),
            fields.get("time"),
        )
        else {
            return None;
        };
        let resource = Resource {
            id: id.clone(),
            components: components.clone(),
        };
        if !resource.valid()
            || actor.is_empty()
            || actor.len() > 256
            || history.iter().any(|entry| entry.resource == resource)
        {
            return None;
        }
        history.push(Tracked {
            resource,
            time: u64::try_from(*time).ok()?,
            actor: actor.clone(),
        });
    }
    Some(history)
}

pub fn valid_records(records: &[Record], capacity: u64) -> bool {
    records.len() <= MAX_TYPES
        && records.iter().enumerate().all(|(i, record)| {
            record.amount > 0
                && record.amount <= i64::MAX as u64
                && record.resource.valid()
                && !records[..i]
                    .iter()
                    .any(|previous| previous.resource == record.resource)
        })
        && records
            .iter()
            .try_fold(0u64, |sum, entry| sum.checked_add(entry.amount))
            .is_some_and(|sum| sum <= capacity)
}

pub fn encode_records(records: &[Record]) -> Value {
    Value::List(
        records
            .iter()
            .map(|entry| {
                let mut fields = Compound::from([
                    ("id".into(), Value::String(entry.resource.id.clone())),
                    ("amount".into(), Value::Long(entry.amount as i64)),
                ]);
                if !entry.resource.components.is_empty() {
                    fields.insert(
                        "components".into(),
                        Value::Compound(entry.resource.components.clone()),
                    );
                }
                Value::Compound(fields)
            })
            .collect(),
    )
}

pub fn decode_records(value: &Value) -> Option<Vec<Record>> {
    let Value::List(entries) = value else {
        return None;
    };
    if entries.len() > MAX_TYPES {
        return None;
    }
    let records: Vec<_> = entries
        .iter()
        .map(|value| {
            let Value::Compound(fields) = value else {
                return None;
            };
            let (Some(Value::String(id)), Some(Value::Long(amount))) =
                (fields.get("id"), fields.get("amount"))
            else {
                return None;
            };
            let components = match fields.get("components") {
                None => Compound::new(),
                Some(Value::Compound(components)) => components.clone(),
                _ => return None,
            };
            Some(Record {
                resource: Resource {
                    id: id.clone(),
                    components,
                },
                amount: u64::try_from(*amount).ok()?,
            })
        })
        .collect::<Option<_>>()?;
    valid_records(&records, u64::MAX).then_some(records)
}

pub fn change_disk(disk: &mut Disk, resource: &Resource, amount: u64, insert: bool) -> u64 {
    if !disk.tier.fluid() || !resource.valid() || amount == 0 {
        return 0;
    }
    let index = disk
        .fluids
        .iter()
        .position(|entry| &entry.resource == resource);
    if insert {
        let accepted = amount.min(disk.remaining());
        if let Some(index) = index {
            let entry = &mut disk.fluids[index];
            let accepted = accepted.min((i64::MAX as u64).saturating_sub(entry.amount));
            entry.amount += accepted;
            accepted
        } else if accepted > 0 && disk.fluids.len() < MAX_TYPES {
            let accepted = accepted.min(i64::MAX as u64);
            disk.fluids.push(Record {
                resource: resource.clone(),
                amount: accepted,
            });
            accepted
        } else {
            0
        }
    } else {
        let Some(index) = index else {
            return 0;
        };
        let accepted = amount.min(disk.fluids[index].amount);
        disk.fluids[index].amount -= accepted;
        if disk.fluids[index].amount == 0 {
            disk.fluids.remove(index);
        }
        accepted
    }
}

pub fn change_drive(
    drive: &mut Drive,
    resource: &Resource,
    amount: u64,
    insert: bool,
    actor: Option<(&str, u64)>,
) -> u64 {
    let mut moved = 0;
    for disk in drive.disks.iter_mut().flatten() {
        let accepted = change_disk(disk, resource, amount - moved, insert);
        if accepted > 0
            && let Some((name, time)) = actor
        {
            track(disk, resource, name, time);
        }
        moved += accepted;
        if moved == amount {
            break;
        }
    }
    moved
}
