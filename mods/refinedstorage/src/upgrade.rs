//! Source `StorageContainerUpgradeRecipe`: a lower-tier storage disk or Storage Block plus
//! a higher-tier storage part gives the higher tier, keeps the disk's contents and returns
//! the source's own storage part in its slot. The datapack declares these as shapeless
//! recipes with the source ingredients, because the host only loads vanilla recipe types.

use crate::{
    disk::{self, Tier},
    stack::Stack,
};
use fastnbt::Value;
use moddedmc_api::crafting::{Finish, Finished};
use std::collections::HashMap;

pub const RECIPES: [&str; 6] = [
    "refinedstorage:4k_storage_disk_upgrade",
    "refinedstorage:16k_storage_disk_upgrade",
    "refinedstorage:64k_storage_disk_upgrade",
    "refinedstorage:4k_storage_block_upgrade",
    "refinedstorage:16k_storage_block_upgrade",
    "refinedstorage:64k_storage_block_upgrade",
];

pub fn finish(finish: &Finish<'_>) -> Option<Finished> {
    let result = Stack::parse(finish.result)?;
    let (slot, source, tier) = finish.grid.iter().enumerate().find_map(|(slot, raw)| {
        let stack = Stack::parse(raw)?;
        let tier = Tier::from_item(&stack.id).or_else(|| Tier::from_block(&stack.id))?;
        Some((slot, stack, tier))
    })?;
    let upgraded = match Tier::from_item(&result.id) {
        // Storage Block items carry no contents in this port; their cell stays in the block.
        None => finish.result.to_vec(),
        Some(next) => {
            let mut contents = disk::load_cartridge(&source)?;
            contents.tier = next;
            disk::cartridge_item(&contents)?
        }
    };
    let part = fastnbt::to_bytes(&HashMap::from([
        ("id".to_owned(), Value::String(tier.part())),
        ("count".to_owned(), Value::Int(1)),
    ]))
    .ok()?;
    Some(Finished {
        result: upgraded,
        remainders: vec![(slot, part)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: &str) -> Vec<u8> {
        fastnbt::to_bytes(&HashMap::from([
            ("id".to_owned(), Value::String(id.into())),
            ("count".to_owned(), Value::Int(1)),
        ]))
        .unwrap()
    }

    #[test]
    fn disk_upgrade_keeps_contents_and_returns_the_old_part() {
        let mut contents = disk::Disk::empty(Tier::OneK);
        let diamond = Stack::parse(&saved("minecraft:diamond")).unwrap();
        assert_eq!(contents.insert(&diamond, 1000), 1000);
        let source = disk::cartridge_item(&contents).unwrap();
        let part = saved("refinedstorage:16k_storage_part");
        let result = saved("refinedstorage:16k_storage_disk");
        let finished = finish(&Finish {
            recipe: RECIPES[1],
            grid: vec![&[], &part, &source, &[]],
            result: &result,
        })
        .unwrap();
        let upgraded = disk::load_cartridge(&Stack::parse(&finished.result).unwrap()).unwrap();
        assert_eq!(upgraded.tier, Tier::SixteenK);
        assert_eq!(upgraded.used(), 1000);
        assert_eq!(finished.remainders.len(), 1);
        assert_eq!(finished.remainders[0].0, 2);
        let returned = Stack::parse(&finished.remainders[0].1).unwrap();
        assert_eq!(returned.id, "refinedstorage:1k_storage_part");
    }
}
