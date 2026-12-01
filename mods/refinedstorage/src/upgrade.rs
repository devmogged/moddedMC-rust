//! Source `StorageContainerUpgradeRecipe`: a lower-tier storage disk or Storage Block plus
//! a higher-tier storage part gives the higher tier, keeps the disk's contents and returns
//! the source's own storage part in its slot. The datapack declares these as shapeless
//! recipes with the source ingredients, because the host only loads vanilla recipe types.
//! `UpgradeWithEnchantedBookRecipe` is declared as its shaped pattern, and the finisher
//! checks the book's enchantment level.

use crate::{
    disk::{self, Tier},
    stack::Stack,
};
use fastnbt::Value;
use moddedmc_api::crafting::{Finish, Finished};
use std::collections::HashMap;

/// Older saves contain plain upgrade IDs. New saves retain all item components.
pub fn decode_installed(entry: &Value) -> Option<Stack> {
    let stack = match entry {
        Value::String(id) => Stack::of(id)?,
        Value::Compound(fields) => Stack::parse(&fastnbt::to_bytes(fields).ok()?)?,
        _ => return None,
    };
    (stack.count == 1).then_some(stack)
}

pub fn encode_installed(stack: &Stack) -> Value {
    let mut fields = stack.key.clone();
    fields.insert("count".into(), Value::Int(1));
    Value::Compound(fields)
}

pub const RECIPES: [&str; 16] = [
    "refinedstorage:4k_storage_disk_upgrade",
    "refinedstorage:16k_storage_disk_upgrade",
    "refinedstorage:64k_storage_disk_upgrade",
    "refinedstorage:4k_storage_block_upgrade",
    "refinedstorage:16k_storage_block_upgrade",
    "refinedstorage:64k_storage_block_upgrade",
    "refinedstorage:256b_fluid_storage_disk_upgrade",
    "refinedstorage:256b_fluid_storage_block_upgrade",
    "refinedstorage:1024b_fluid_storage_disk_upgrade",
    "refinedstorage:1024b_fluid_storage_block_upgrade",
    "refinedstorage:4096b_fluid_storage_disk_upgrade",
    "refinedstorage:4096b_fluid_storage_block_upgrade",
    "refinedstorage:fortune_1_upgrade",
    "refinedstorage:fortune_2_upgrade",
    "refinedstorage:fortune_3_upgrade",
    "refinedstorage:silk_touch_upgrade",
];

/// The datagen's `UpgradeWithEnchantedBookRecipe` arguments. Silk touch really is level 0
/// there, so it takes a book without silk touch; kept as released.
fn enchanted_book_upgrade(recipe: &str) -> Option<(&'static str, i64)> {
    Some(match recipe {
        "refinedstorage:fortune_1_upgrade" => ("minecraft:fortune", 1),
        "refinedstorage:fortune_2_upgrade" => ("minecraft:fortune", 2),
        "refinedstorage:fortune_3_upgrade" => ("minecraft:fortune", 3),
        "refinedstorage:silk_touch_upgrade" => ("minecraft:silk_touch", 0),
        _ => return None,
    })
}

/// `EnchantmentHelper.getEnchantmentsForCrafting(book).getLevel(enchantment)`.
fn stored_level(book: &Stack, enchantment: &str) -> i64 {
    let Some(Value::Compound(components)) = book.key.get("components") else {
        return 0;
    };
    let Some(Value::Compound(stored)) = components.get("minecraft:stored_enchantments") else {
        return 0;
    };
    match stored.get(enchantment) {
        Some(Value::Int(level)) => i64::from(*level),
        Some(Value::Short(level)) => i64::from(*level),
        Some(Value::Byte(level)) => i64::from(*level),
        _ => 0,
    }
}

pub fn finish(finish: &Finish<'_>) -> Option<Finished> {
    if let Some((enchantment, level)) = enchanted_book_upgrade(finish.recipe) {
        let book = finish
            .grid
            .iter()
            .filter_map(|raw| Stack::parse(raw))
            .find(|stack| stack.id == "minecraft:enchanted_book")?;
        return (stored_level(&book, enchantment) == level).then(|| Finished {
            result: finish.result.to_vec(),
            remainders: Vec::new(),
        });
    }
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
            if next.fluid() != contents.tier.fluid() {
                return None;
            }
            contents.tier = next;
            disk::cartridge_item(&contents)?
        }
    };
    let part = fastnbt::to_bytes(&HashMap::from([
        ("id".to_owned(), Value::String(tier.part()?)),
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
