//! Deposit upgrade policy shared by both tiers.
use super::{Bag, filters};

pub(super) fn filter(bag: &Bag, slot: usize) -> Option<filters::Filter> {
    if bag.infinity() != 0 {
        return None;
    }
    let raw = bag.upgrades.get(slot)?.as_deref()?;
    if filters::kind(raw)?.0 != filters::Kind::Deposit {
        return None;
    }
    filters::Filter::read(raw).filter(|filter| filter.enabled)
}

// DepositFilterType.next(): allow -> block -> inventory -> allow.
pub(super) fn cycle_mode(filter: &mut filters::Filter) {
    if filter.storage {
        filter.storage = false;
        filter.allow = true;
    } else if filter.allow {
        filter.allow = false;
    } else {
        filter.storage = true;
    }
}
