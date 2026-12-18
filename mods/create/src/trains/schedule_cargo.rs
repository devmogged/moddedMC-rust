//! Create's ItemThresholdCondition and FluidThresholdCondition share a 20-tick cadence.
use std::cmp::Ordering;

use super::{
    carriage::Train,
    schedule_conditions::{Progress, Settings, resource_id},
};
use crate::{
    belt_inventory::count,
    filtering::Filter,
    fluids::mounted_tank,
    millstone::max_count,
    portable_storage,
    release_factories::{FLUID_THRESHOLD, ITEM_THRESHOLD},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Items,
    Stacks,
    Buckets,
}

pub(super) struct Threshold {
    op: Ordering,
    target: i32,
    unit: Unit,
    filter: Filter,
}

const MAX_SAMPLE_BYTES: usize = 2048;

impl Threshold {
    pub(super) fn accepts_sample(id: &str) -> bool {
        id == ITEM_THRESHOLD.0 || id == FLUID_THRESHOLD.0
    }

    pub(super) fn snapshot(bytes: Vec<u8>) -> Option<Vec<i8>> {
        if bytes.is_empty() || bytes.len() > MAX_SAMPLE_BYTES {
            return None;
        }
        Some(bytes.into_iter().map(u8::cast_signed).collect())
    }

    pub(super) fn from_settings(settings: &Settings, fluid: bool) -> Option<Self> {
        let mut threshold = Self::parse(settings.value.trim(), fluid)?;
        if let Some(bytes) = settings.sample.as_deref() {
            if bytes.is_empty()
                || bytes.len() > MAX_SAMPLE_BYTES
                || threshold.filter.stack.is_some()
            {
                return None;
            }
            let bytes: Vec<_> = bytes.iter().copied().map(i8::cast_unsigned).collect();
            let sample: fastnbt::Value = fastnbt::from_bytes(&bytes).ok()?;
            let id = crate::processing_recipes::item_id(&sample)?;
            if count(&sample) <= 0 || max_count(&sample) <= 0 || id == "minecraft:air" {
                return None;
            }
            if fluid
                && id != crate::list_filter::ID
                && crate::fluids::item_drain::emptying(&sample).is_none()
            {
                return None;
            }
            threshold.filter.stack = Some(sample);
        }
        Some(threshold)
    }

    /// Examples: >10, =3 stacks minecraft:copper_ingot, <5 minecraft:water_bucket.
    pub(super) fn parse(text: &str, fluid: bool) -> Option<Self> {
        let (op, rest) = text.split_at_checked(1)?;
        let op = match op {
            ">" => Ordering::Greater,
            "<" => Ordering::Less,
            "=" => Ordering::Equal,
            _ => return None,
        };
        let mut fields = rest.split_ascii_whitespace().peekable();
        let target = fields.next()?.parse::<i32>().ok()?;
        let unit = if fluid {
            fields.next_if_eq(&"buckets");
            Unit::Buckets
        } else if fields.next_if_eq(&"stacks").is_some() {
            Unit::Stacks
        } else {
            fields.next_if_eq(&"items");
            Unit::Items
        };
        let mut filter = Filter::default();
        if let Some(id) = fields.next() {
            if fields.next().is_some() || !resource_id(id) {
                return None;
            }
            let sample = fastnbt::nbt!({"id":id,"count":1i32});
            if max_count(&sample) <= 0
                || (fluid && crate::fluids::item_drain::emptying(&sample).is_none())
            {
                return None;
            }
            filter.stack = Some(sample);
        }
        Some(Self {
            op,
            target,
            unit,
            filter,
        })
    }

    fn measure(&self, train: &Train) -> i32 {
        let mut found = 0i32;
        for carriage in &train.carriages {
            if self.unit == Unit::Buckets {
                mounted_tank::visit_fluids(&carriage.blocks, |fluid| {
                    if self.filter.matches_fluid(fluid) {
                        found = found.wrapping_add(fluid.amount as i32);
                    }
                });
            } else {
                portable_storage::visit_slots(&carriage.blocks, |_, item, creative| {
                    if self.filter.matches(item) {
                        let size = if creative || self.unit == Unit::Stacks {
                            max_count(item)
                        } else {
                            0
                        };
                        let amount = if creative { size } else { count(item) };
                        found = found.wrapping_add(self.contribution(amount, size));
                    }
                });
            }
        }
        found
    }

    fn contribution(&self, amount: i32, max: i32) -> i32 {
        if self.unit == Unit::Stacks {
            i32::from(amount > 0 && amount == max)
        } else {
            amount
        }
    }

    fn result(&self, amount: i32) -> (bool, String) {
        let (scale, unit) = match self.unit {
            Unit::Items => (1, "Items"),
            Unit::Stacks => (1, "Stacks"),
            Unit::Buckets => (1000, "Buckets"),
        };
        let adjustment = match self.op {
            Ordering::Greater => 1,
            Ordering::Less => -1,
            Ordering::Equal => 0,
        };
        let display = self.target.wrapping_add(adjustment).max(0);
        // Only the display rounds to buckets. A partial bucket can satisfy a strict comparison.
        let ready = amount.cmp(&self.target.wrapping_mul(scale)) == self.op;
        (ready, format!("Cargo: {}/{display} {unit}", amount / scale))
    }

    // A stored item may contain nested components. On non-poll ticks, do not
    // decode, validate, or reserialize it just to advance the existing clock.
    pub(super) fn defer_sample_poll(progress: &mut Progress) -> bool {
        let Some(ticks) = progress.counter().filter(|ticks| !ticks.is_multiple_of(20)) else {
            return false;
        };
        progress.saved = (ticks % 20 + 1).to_string();
        true
    }

    pub(super) fn tick(&self, train: &Train, progress: &mut Progress) -> bool {
        let Some(ticks) = progress.counter() else {
            return progress.set_error("Invalid cargo wait");
        };
        // The polling phase alone does not dirty the entire train archive.
        progress.saved = (ticks % 20 + 1).to_string();
        if !ticks.is_multiple_of(20) {
            return false;
        }
        let (ready, status) = self.result(self.measure(train));
        let changed = ready || status != progress.status;
        progress.ready = ready;
        progress.status = status;
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[test]
    fn cargo_sample_round_trips_with_saved_wait_and_refuses_invalid_input() {
        let snapshot = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "create:filter", "count": 1i32,
            "components": {"minecraft:custom_data": {"create:list_filter": {
                "RespectComponents": 1i8, "Items": [
                    {"id": "minecraft:copper_ingot", "count": 1i32,
                     "components": {"minecraft:custom_data": {"Marker": 9i32}}}
                ]
            }}}
        }))
        .unwrap();
        let parsed: fastnbt::Value = fastnbt::from_bytes(&snapshot).unwrap();
        let mut filter = Filter::default();
        let _ = filter.stack.replace(parsed);
        assert!(filter.matches(&fastnbt::nbt!({
            "id": "minecraft:copper_ingot", "count": 14i32,
            "components": {"minecraft:custom_data": {"Marker": 9i32}}
        })));
        assert!(!filter.matches(&fastnbt::nbt!({
            "id": "minecraft:copper_ingot", "count": 30i32,
            "components": {"minecraft:custom_data": {"Marker": 8i32}}
        })));

        let step = Settings {
            id: ITEM_THRESHOLD.0.into(),
            value: ">10".into(),
            sample: Threshold::snapshot(snapshot),
        };
        let wrapped = crate::trains::schedule_groups::Waits::Single(step.clone()).start();
        let bytes = fastnbt::to_bytes(&wrapped).unwrap();
        let recovered: crate::trains::schedule_groups::Waits<Progress> =
            fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(
            recovered.settings(),
            crate::trains::schedule_groups::Waits::Single(step)
        );
        let mut progress = Progress::new(Settings {
            id: ITEM_THRESHOLD.0.into(),
            value: ">10".into(),
            sample: Some(vec![0]),
        });
        progress.saved = "19".into();
        assert!(Threshold::defer_sample_poll(&mut progress));
        assert_eq!(progress.saved, "20");
        assert!(!Threshold::defer_sample_poll(&mut progress));
        assert!(Threshold::snapshot(vec![0; MAX_SAMPLE_BYTES + 1]).is_none());
        assert!(
            Threshold::from_settings(
                &Settings {
                    id: ITEM_THRESHOLD.0.into(),
                    value: ">10".into(),
                    sample: Some(vec![0]),
                },
                false,
            )
            .is_none()
        );
    }

    #[test]
    fn fluid_comparison_precedes_display_rounding() {
        let condition = Threshold::parse(">1", true).unwrap();
        assert!(!condition.result(1000).0);
        assert_eq!(condition.result(1001), (true, "Cargo: 1/2 Buckets".into()));
        let exact = Threshold::parse("=1 buckets", true).unwrap();
        assert!(exact.result(1000).0);
        assert!(!exact.result(1001).0);
        assert!(Threshold::parse("<2 stacks", true).is_none());
    }

    #[test]
    fn partial_stacks_do_not_combine_and_limits_are_per_item() {
        let condition = Threshold::parse("<2 stacks", false).unwrap();
        assert_eq!(
            condition.contribution(32, 64) + condition.contribution(32, 64),
            0
        );
        assert_eq!(condition.contribution(16, 16), 1);
        assert_eq!(condition.contribution(1, 1), 1);
        assert!(condition.result(1).0);
        assert!(!condition.result(2).0);
        for invalid in [
            "",
            ">=3",
            ">1 buckets",
            "=3 stacks extra words",
            ">2147483648",
            "?",
        ] {
            assert!(Threshold::parse(invalid, false).is_none());
        }
    }
}
