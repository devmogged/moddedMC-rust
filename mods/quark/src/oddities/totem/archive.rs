//! The Totem's archive owns the items; the actor and display are projections.
use std::collections::{BTreeSet, HashMap, HashSet};

use fastnbt::{ByteArray, Value};

pub(super) type Id = [u8; 16];
type Compound = HashMap<String, Value>;
const MAX_DROPS: usize = moddedmc_api::abi::FIRST_ADDITIONAL_DEATH_SLOT as usize
    + moddedmc_api::abi::MAX_ADDITIONAL_DEATH_DROPS;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Totem {
    pub id: Id,
    pub owner: Id,
    pub dimension: String,
    pub name: String,
    pub position: [f64; 3],
    /// Actor publication and the archive update share one journal decision.
    pub published: bool,
    /// Exact saved ItemStack bytes, in death-drop order.
    pub items: Vec<Vec<u8>>,
    /// Java's curiosList matches by item type. The stacks stay in `items`.
    pub curios: BTreeSet<String>,
    /// Already withdrawn items awaiting a durable ground publication. These
    /// are never eligible for Dark Souls destruction or another player's hit.
    pub overflow: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Archive {
    pub records: Vec<Totem>,
    pub latest: HashMap<Id, Id>,
}

/// Another player's immediate fatal damage is the only default exclusion.
pub(super) fn eligible(owner: Id, cause: Option<Id>, enable_on_pk: bool) -> bool {
    enable_on_pk || cause.is_none_or(|cause| cause == owner)
}

pub(super) fn hit_count(available: usize, drop_all: bool, roll: u8) -> usize {
    if drop_all {
        available
    } else {
        available.min(3 + usize::from(roll % 4))
    }
}

impl Archive {
    /// An eligible empty batch supersedes the last totem without creating one.
    /// An ineligible death never calls this operation.
    pub fn capture(&mut self, owner: Id, totem: Option<Totem>) -> bool {
        if let Some(totem) = totem {
            if totem.owner != owner || totem.items.is_empty() || self.get(totem.id).is_some() {
                return false;
            }
            self.latest.insert(owner, totem.id);
            self.records.push(totem);
        } else {
            self.latest.remove(&owner);
        }
        true
    }

    pub fn get(&self, id: Id) -> Option<&Totem> {
        self.records.iter().find(|totem| totem.id == id)
    }

    pub fn get_mut(&mut self, id: Id) -> Option<&mut Totem> {
        self.records.iter_mut().find(|totem| totem.id == id)
    }

    /// In the release, an older totem is destroyed only while its owner is
    /// online in this dimension. Checking that fact belongs to the actor tick.
    pub fn superseded(&self, id: Id) -> bool {
        self.get(id)
            .is_some_and(|totem| self.latest.get(&totem.owner) != Some(&id))
    }

    pub fn remove(&mut self, id: Id) -> Option<Totem> {
        let index = self.records.iter().position(|totem| totem.id == id)?;
        let record = self.records.remove(index);
        if self.latest.get(&record.owner) == Some(&id) {
            self.latest.remove(&record.owner);
        }
        Some(record)
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        let records = self
            .records
            .iter()
            .map(|totem| {
                Value::Compound(HashMap::from([
                    ("id".into(), bytes(&totem.id)),
                    ("owner".into(), bytes(&totem.owner)),
                    ("dimension".into(), Value::String(totem.dimension.clone())),
                    ("name".into(), Value::String(totem.name.clone())),
                    (
                        "position".into(),
                        Value::List(totem.position.map(Value::Double).to_vec()),
                    ),
                    ("published".into(), Value::Byte(i8::from(totem.published))),
                    (
                        "curios".into(),
                        Value::List(totem.curios.iter().cloned().map(Value::String).collect()),
                    ),
                    (
                        "items".into(),
                        Value::List(totem.items.iter().map(|stack| bytes(stack)).collect()),
                    ),
                    (
                        "overflow".into(),
                        Value::List(totem.overflow.iter().map(|stack| bytes(stack)).collect()),
                    ),
                ]))
            })
            .collect();
        let latest = self
            .latest
            .iter()
            .map(|(owner, id)| {
                Value::Compound(HashMap::from([
                    ("owner".into(), bytes(owner)),
                    ("id".into(), bytes(id)),
                ]))
            })
            .collect();
        let root = HashMap::from([
            ("records", Value::List(records)),
            ("latest", Value::List(latest)),
        ]);
        fastnbt::to_bytes(&root)
            .ok()
            .filter(|data| data.len() <= moddedmc_api::abi::MAX_SAVED_DATA_BYTES)
    }

    pub fn decode(data: &[u8]) -> Option<Self> {
        if data.len() > moddedmc_api::abi::MAX_SAVED_DATA_BYTES {
            return None;
        }
        let mut root: Compound = fastnbt::from_bytes(data).ok()?;
        let Value::List(records) = root.remove("records")? else {
            return None;
        };
        let Value::List(latest) = root.remove("latest")? else {
            return None;
        };
        let mut archive = Self::default();
        let mut seen = HashSet::new();
        for record in records {
            let Value::Compound(mut record) = record else {
                return None;
            };
            let id = decode_id(record.remove("id")?)?;
            let owner = decode_id(record.remove("owner")?)?;
            if id == [0; 16] || owner == [0; 16] || !seen.insert(id) {
                return None;
            }
            let Value::String(dimension) = record.remove("dimension")? else {
                return None;
            };
            let Value::String(name) = record.remove("name")? else {
                return None;
            };
            let Value::List(position) = record.remove("position")? else {
                return None;
            };
            let position: [Value; 3] = position.try_into().ok()?;
            let [Value::Double(x), Value::Double(y), Value::Double(z)] = position else {
                return None;
            };
            if ![x, y, z].iter().all(|n| n.is_finite()) {
                return None;
            }
            let Value::Byte(published) = record.remove("published")? else {
                return None;
            };
            if !matches!(published, 0 | 1) {
                return None;
            }
            let Value::List(items) = record.remove("items")? else {
                return None;
            };
            let Value::List(overflow) = record.remove("overflow")? else {
                return None;
            };
            if items.len() > MAX_DROPS || overflow.len() > MAX_DROPS {
                return None;
            }
            let curios = match record.remove("curios") {
                None => BTreeSet::new(),
                Some(Value::List(values)) if values.len() <= MAX_DROPS => values
                    .into_iter()
                    .map(|v| {
                        if let Value::String(s) = v {
                            Some(s)
                        } else {
                            None
                        }
                    })
                    .collect::<Option<_>>()?,
                _ => return None,
            };
            let decode_stacks = |values: Vec<Value>| {
                values
                    .into_iter()
                    .map(|value| {
                        let stack = unbytes(value)?;
                        (!stack.is_empty() && stack.len() <= moddedmc_api::abi::MAX_STACK_BYTES)
                            .then_some(stack)
                    })
                    .collect::<Option<Vec<_>>>()
            };
            archive.records.push(Totem {
                id,
                owner,
                dimension,
                name,
                position: [x, y, z],
                published: published == 1,
                curios,
                items: decode_stacks(items)?,
                overflow: decode_stacks(overflow)?,
            });
        }
        for entry in latest {
            let Value::Compound(mut entry) = entry else {
                return None;
            };
            let owner = decode_id(entry.remove("owner")?)?;
            let latest = decode_id(entry.remove("id")?)?;
            if archive
                .get(latest)
                .is_none_or(|record| record.owner != owner)
                || archive.latest.insert(owner, latest).is_some()
            {
                return None;
            }
        }
        Some(archive)
    }
}

fn bytes(value: &[u8]) -> Value {
    Value::ByteArray(ByteArray::new(
        value.iter().map(|value| *value as i8).collect(),
    ))
}

fn unbytes(value: Value) -> Option<Vec<u8>> {
    let Value::ByteArray(value) = value else {
        return None;
    };
    Some(
        value
            .into_inner()
            .into_iter()
            .map(|value| value as u8)
            .collect(),
    )
}

fn decode_id(value: Value) -> Option<Id> {
    unbytes(value)?.try_into().ok()
}
