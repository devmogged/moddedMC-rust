//! Create's ItemThresholdCondition and FluidThresholdCondition share a 20-tick cadence.
use std::cmp::Ordering;

use super::{
    carriage::Train,
    schedule_conditions::{Progress, resource_id},
};
use crate::{
    belt_inventory::count, filtering::Filter, fluids::mounted_tank, millstone::max_count,
    portable_storage,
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

impl Threshold {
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
