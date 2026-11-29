//! Released item port upgrade policy, independent of host transfer execution.
use crate::stack::Stack;
use fastnbt::Value;
use std::collections::HashMap;
type Compound = HashMap<String, Value>;
pub(crate) const POLICY: &str = "refinedstorage_port";

#[derive(Clone, Debug)]
pub struct Port {
    pub allowlist: bool,
    pub filters: Vec<Stack>,
    pub needs_signal: bool,
    pub rate: u32,
    pub upgrades: Vec<Upgrade>,
    pub regulators: Vec<Regulator>,
}

/// A configured regulator matches the complete resource identity, not just its item ID.
#[derive(Clone, Debug)]
pub struct Regulator {
    pub resource: Stack,
    pub desired: u64,
}

impl Regulator {
    fn decode(value: &Value) -> Option<Self> {
        let Value::Compound(fields) = value else {
            return None;
        };
        let Value::Compound(raw) = fields.get("resource")? else {
            return None;
        };
        let Value::Long(amount) = fields.get("desired")? else {
            return None;
        };
        let resource = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
        let desired = u64::try_from(*amount).ok()?;
        (resource.count == 1 && desired > 0).then_some(Self { resource, desired })
    }

    fn encode(&self) -> Option<Value> {
        if self.resource.count != 1 || self.desired == 0 {
            return None;
        }
        let resource = fastnbt::from_bytes::<Compound>(&self.resource.raw).ok()?;
        Some(Value::Compound(Compound::from([
            ("resource".into(), Value::Compound(resource)),
            (
                "desired".into(),
                Value::Long(i64::try_from(self.desired).ok()?),
            ),
        ])))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upgrade {
    Speed,
    Stack,
}

impl Upgrade {
    pub fn from_item(id: &str) -> Option<Self> {
        match id {
            "refinedstorage:speed_upgrade" => Some(Self::Speed),
            "refinedstorage:stack_upgrade" => Some(Self::Stack),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Speed => "refinedstorage:speed_upgrade",
            Self::Stack => "refinedstorage:stack_upgrade",
        }
    }
}
impl Port {
    fn speed_count(upgrades: &[Upgrade]) -> u32 {
        upgrades.iter().filter(|&&u| u == Upgrade::Speed).count() as u32
    }
    fn quota(upgrades: &[Upgrade]) -> u32 {
        if upgrades.contains(&Upgrade::Stack) {
            64
        } else {
            1
        }
    }
    pub fn interval(&self) -> u64 {
        9 - 2 * u64::from(Self::speed_count(&self.upgrades).min(4))
    }
    pub fn defaults(exporter: bool) -> Self {
        Self {
            allowlist: exporter,
            filters: Vec::new(),
            needs_signal: false,
            rate: 1,
            upgrades: Vec::new(),
            regulators: Vec::new(),
        }
    }
    pub fn install(&mut self, upgrade: Upgrade) -> bool {
        if self.upgrades.len() + self.regulators.len() >= 4
            || (upgrade == Upgrade::Stack && self.upgrades.contains(&upgrade))
        {
            return false;
        }
        self.upgrades.push(upgrade);
        self.rate = Self::quota(&self.upgrades);
        true
    }
    pub fn desired_amount(&self, item: &Stack) -> Option<u64> {
        self.regulators
            .iter()
            .find(|r| r.desired > 0 && r.resource.same_item(item))
            .map(|r| r.desired)
    }
    pub fn regulated_quota(&self, item: &Stack, current: u64, exporter: bool) -> u32 {
        let Some(desired) = self.desired_amount(item) else {
            return self.rate;
        };
        let remaining = if exporter {
            desired.saturating_sub(current)
        } else {
            current.saturating_sub(desired)
        };
        remaining.min(u64::from(self.rate)) as u32
    }
    pub fn allows(&self, item: &Stack) -> bool {
        let found = self.filters.iter().any(|pattern| pattern.same_item(item));
        if self.filters.is_empty() {
            return !self.allowlist;
        }
        if self.allowlist { found } else { !found }
    }
    pub fn add(&mut self, item: &Stack) -> bool {
        if self.filters.len() >= 9 || self.filters.iter().any(|entry| entry.same_item(item)) {
            return false;
        }
        let Some(raw) = item.with_count(1) else {
            return false;
        };
        let Some(item) = Stack::parse(&raw) else {
            return false;
        };
        self.filters.push(item);
        true
    }
    pub fn enabled(&self, signal: bool) -> bool {
        !self.needs_signal || signal
    }
    pub fn decode(root: &Compound, exporter: bool) -> Option<Self> {
        let Some(saved) = root.get(POLICY) else {
            return Some(Self::defaults(exporter));
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let (
            Some(Value::Byte(allow)),
            Some(Value::Byte(signal)),
            Some(Value::Int(rate)),
            Some(Value::List(items)),
        ) = (
            saved.get("allow"),
            saved.get("signal"),
            saved.get("rate"),
            saved.get("filters"),
        )
        else {
            return None;
        };
        let rate = u32::try_from(*rate).ok()?;
        if !(1..=64).contains(&rate) || items.len() > 9 {
            return None;
        }
        let mut upgrades = Vec::new();
        if let Some(upgrade_list) = saved.get("upgrades") {
            let Value::List(entries) = upgrade_list else {
                return None;
            };
            if entries.len() > 4 {
                return None;
            }
            for entry in entries {
                let Value::String(id) = entry else {
                    return None;
                };
                let upgrade = Upgrade::from_item(id)?;
                if upgrade == Upgrade::Stack && upgrades.contains(&upgrade) {
                    return None;
                }
                upgrades.push(upgrade);
            }
        }
        // The transfer rate must be fully explained by consumed upgrades.
        // A malformed saved rate cannot silently grant free throughput.
        let expected_rate = Self::quota(&upgrades);
        let legacy_rate = if upgrades.contains(&Upgrade::Stack) {
            64
        } else {
            4 * (1 + Self::speed_count(&upgrades))
        };
        if rate != expected_rate && rate != legacy_rate {
            return None;
        }
        let regulators = match saved.get("regulators") {
            None => Vec::new(),
            Some(Value::List(entries)) if entries.len() + upgrades.len() <= 4 => entries
                .iter()
                .map(Regulator::decode)
                .collect::<Option<Vec<_>>>()?,
            _ => return None,
        };
        let mut filters = Vec::with_capacity(items.len());
        for entry in items {
            let Value::Compound(raw) = entry else {
                return None;
            };
            let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
            if item.count != 1 || filters.iter().any(|prior: &Stack| prior.same_item(&item)) {
                return None;
            }
            filters.push(item);
        }
        Some(Self {
            allowlist: *allow != 0,
            filters,
            needs_signal: *signal != 0,
            rate: expected_rate,
            upgrades,
            regulators,
        })
    }
    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.filters.len() > 9
            || self.rate != Self::quota(&self.upgrades)
            || self.upgrades.len() + self.regulators.len() > 4
        {
            return None;
        }
        let filters = self
            .filters
            .iter()
            .map(|item| {
                let mut fields = item.key.clone();
                fields.insert("count".into(), Value::Int(1));
                Value::Compound(fields)
            })
            .collect();
        root.insert(
            POLICY.into(),
            Value::Compound(Compound::from([
                ("allow".into(), Value::Byte(i8::from(self.allowlist))),
                ("signal".into(), Value::Byte(i8::from(self.needs_signal))),
                ("rate".into(), Value::Int(i32::try_from(self.rate).ok()?)),
                (
                    "upgrades".into(),
                    Value::List(
                        self.upgrades
                            .iter()
                            .map(|upgrade| Value::String(upgrade.id().into()))
                            .collect(),
                    ),
                ),
                ("filters".into(), Value::List(filters)),
                (
                    "regulators".into(),
                    Value::List(
                        self.regulators
                            .iter()
                            .map(Regulator::encode)
                            .collect::<Option<Vec<_>>>()?,
                    ),
                ),
            ])),
        );
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_quota_and_intervals_round_trip() {
        for count in 0..=4 {
            for stack in [false, true] {
                let mut port = Port::defaults(false);
                for _ in 0..count {
                    assert!(port.install(Upgrade::Speed));
                }
                if stack && count == 4 {
                    assert!(!port.install(Upgrade::Stack));
                    continue;
                }
                if stack {
                    assert!(port.install(Upgrade::Stack));
                    assert!(!port.install(Upgrade::Stack));
                }
                assert_eq!(port.interval(), 9 - 2 * count);
                assert_eq!(port.rate, if stack { 64 } else { 1 });
                let mut root = Compound::new();
                port.encode(&mut root).unwrap();
                let restored = Port::decode(&root, false).unwrap();
                assert_eq!(restored.interval(), port.interval());
                assert_eq!(restored.rate, port.rate);
                if !stack {
                    if let Some(Value::Compound(saved)) = root.get_mut(POLICY) {
                        saved.insert("rate".into(), Value::Int(4 * (1 + count as i32)));
                    }
                    assert_eq!(Port::decode(&root, false).unwrap().rate, 1);
                }
                if let Some(Value::Compound(saved)) = root.get_mut(POLICY) {
                    saved.insert("rate".into(), Value::Int(63));
                }
                assert!(Port::decode(&root, false).is_none());
            }
        }
    }
}
