//! Portable item storage proposals reuse the same cartridge codec and capacity
//! rules as a Disk Drive. The host of the cartridge owns the durable change.

use crate::{disk, stack::Stack};
use moddedmc_api::{
    RegistrationError, Registry,
    services::item_storage::{self, Contents},
};

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    item_storage::publish(registry, "refinedstorage", inspect, plan)
}

fn inspect(carrier: &[u8]) -> Option<Contents> {
    let disk = disk::load_cartridge(&Stack::parse(carrier)?)?;
    if disk.tier.fluid() {
        return None;
    }
    Some(Contents {
        capacity: disk.tier.capacity(),
        items: disk
            .items
            .into_iter()
            .map(|r| (r.sample.raw, r.count))
            .collect(),
    })
}

fn plan(carrier: &[u8], sample: &[u8], requested: u32, insert: bool) -> Option<(u32, Vec<u8>)> {
    let carrier = Stack::parse(carrier)?;
    let mut disk = disk::load_cartridge(&carrier)?;
    let sample = Stack::parse(sample)?;
    if sample.count != 1 || disk.tier.fluid() {
        return None;
    }
    let moved = if insert {
        disk.insert(&sample, requested)
    } else {
        disk.withdraw(&sample, requested)
    };
    if moved == 0 {
        return None;
    }
    let replacement = disk::replace_cartridge_contents(&carrier, &disk)?;
    Some((moved, replacement.raw))
}
