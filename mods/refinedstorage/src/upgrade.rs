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

pub fn finish(
    finish: &Finish<'_>,
    rule: &moddedmc_api::crafting::ReleasedFinisher,
) -> Option<Finished> {
    use moddedmc_api::crafting::FinisherKind;
    let result = Stack::parse(finish.result)?;
    if result.id != rule.output {
        return None;
    }
    if let FinisherKind::Book(enchantment, level) = rule.kind {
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
    let FinisherKind::Storage(required_part) = rule.kind else {
        return None;
    };
    if !finish
        .grid
        .iter()
        .filter_map(|raw| Stack::parse(raw))
        .any(|stack| stack.id == required_part)
    {
        return None;
    }
    let (slot, source, id, tier) = finish.grid.iter().enumerate().find_map(|(slot, raw)| {
        // Portable block cells can exceed the normal sample-item budget, up to the SDK limit.
        if raw.len() > moddedmc_api::stacks::MAX_STACK_BYTES {
            return None;
        }
        let fields: HashMap<String, Value> = fastnbt::from_bytes(raw).ok()?;
        let Value::String(id) = fields.get("id")? else {
            return None;
        };
        if !rule.accepts(id, |_, _| false) {
            return None;
        }
        let tier = Tier::from_item(id).or_else(|| Tier::from_block(id))?;
        Some((slot, *raw, id.clone(), tier))
    })?;
    let upgraded = match Tier::from_item(&result.id) {
        None => disk::upgraded_block(source, &id, &result, crate::RUNTIME.get()?.stacks)?,
        Some(next) => {
            let mut contents = disk::load_cartridge(&Stack::parse(source)?)?;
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
