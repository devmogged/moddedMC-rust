//! Stage declarative rules with their owning mod. Resolve once after the
//! runtime block registry freezes; generation only reads exact state IDs.
use std::{collections::BTreeMap, io, sync::Mutex};

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_data::{Block, BlockStateId};
use pumpkin_world::generation::structure::replacement;

pub static TABLE: abi::WorldgenStructureReplacementsV1 = abi::WorldgenStructureReplacementsV1 {
    size: size_of::<abi::WorldgenStructureReplacementsV1>(),
    register,
};

static PENDING: Mutex<Vec<Rule>> = Mutex::new(Vec::new());

// Unlike native content IDs, structure and block references must accept minecraft.
fn resource_id(id: &str) -> bool {
    id.split_once(':').is_some_and(|(namespace, path)| {
        !namespace.is_empty()
            && !path.is_empty()
            && namespace.chars().all(crate::ns_char)
            && path.chars().all(|c| crate::ns_char(c) || c == '/')
    })
}

pub struct Rule {
    structure: String,
    source: String,
    properties: BTreeMap<String, String>,
    target: String,
}

fn parse_properties(text: &str) -> Option<BTreeMap<String, String>> {
    let mut properties = BTreeMap::new();
    if text.is_empty() {
        return Some(properties);
    }
    for pair in text.split(',') {
        let (key, value) = pair.split_once('=')?;
        if key.is_empty()
            || value.is_empty()
            || value.contains('=')
            || key.trim() != key
            || value.trim() != value
            || properties
                .insert(key.to_owned(), value.to_owned())
                .is_some()
        {
            return None;
        }
    }
    Some(properties)
}

impl Rule {
    fn overlaps(&self, other: &Self) -> bool {
        self.structure == other.structure
            && self.source == other.source
            && self
                .properties
                .iter()
                .all(|(key, value)| other.properties.get(key).is_none_or(|other| other == value))
    }

    fn matches(&self, block: &Block, state: BlockStateId) -> bool {
        if self.properties.is_empty() {
            return true;
        }
        if let Some(entry) = pumpkin_data::content::state(state.as_u32()) {
            return self
                .properties
                .iter()
                .all(|(key, value)| entry.properties.get(key) == Some(value));
        }
        self.properties.iter().all(|(key, value)| {
            block
                .property_values(state)
                .any(|property| property.key_str() == key && property.value_str() == value)
        })
    }
}

unsafe extern "C" fn register(
    reg: Reg,
    structure: Str,
    source: Str,
    properties: Str,
    target: Str,
) -> i32 {
    if crate::native::SERVER.get().is_some()
        || [structure, source, target].iter().any(|id| id.len > 256)
        || properties.len > 1024
    {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: all identifiers and the filter are borrowed from the caller.
    let (structure, source, target) = unsafe { (structure.str(), source.str(), target.str()) };
    if ![structure, source, target].iter().all(|id| resource_id(id)) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the bounded filter is borrowed for the registration call.
    let filter = unsafe { properties.str() };
    if properties.len != 0 && filter.is_empty() {
        return code::INVALID_DEFINITION;
    }
    let Some(properties) = parse_properties(filter) else {
        return code::INVALID_DEFINITION;
    };
    let rule = Rule {
        structure: structure.to_owned(),
        source: source.to_owned(),
        properties,
        target: target.to_owned(),
    };
    // SAFETY: reg refers to the current mod's live staging context.
    let staging = unsafe { crate::native::staging(reg) };
    if staging
        .structure_replacements
        .iter()
        .any(|other| rule.overlaps(other))
        || crate::lock(&PENDING)
            .iter()
            .any(|other| rule.overlaps(other))
    {
        return code::DUPLICATE_ID;
    }
    staging.structure_replacements.push(rule);
    code::OK
}

pub fn commit(rules: Vec<Rule>) {
    crate::lock(&PENDING).extend(rules);
}

fn block(id: &str) -> Option<&'static Block> {
    Block::from_name(id)
        .or_else(|| Block::from_registry_key(id.strip_prefix("minecraft:").unwrap_or(id)))
}

fn compile(rule: &Rule) -> io::Result<Vec<(String, BlockStateId, BlockStateId)>> {
    let source = block(&rule.source).ok_or_else(|| {
        io::Error::other(format!(
            "unknown structure replacement source {}",
            rule.source
        ))
    })?;
    let target = block(&rule.target).ok_or_else(|| {
        io::Error::other(format!(
            "unknown structure replacement target {}",
            rule.target
        ))
    })?;
    let entries: Vec<_> = source
        .states
        .iter()
        .filter(|state| rule.matches(source, state.id))
        .map(|state| {
            (
                rule.structure.clone(),
                state.id,
                target.with_properties_of(source, state.id),
            )
        })
        .collect();
    if entries.is_empty() {
        return Err(io::Error::other(format!(
            "structure replacement filter matches no states of {}",
            rule.source
        )));
    }
    Ok(entries)
}

pub fn install() -> io::Result<()> {
    let rules = std::mem::take(&mut *crate::lock(&PENDING));
    if rules.is_empty() {
        return Ok(());
    }
    let mut entries = Vec::new();
    for rule in &rules {
        entries.extend(compile(rule)?);
    }
    replacement::install(entries).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(filter: &str) -> io::Result<Rule> {
        let properties = parse_properties(filter)
            .ok_or_else(|| io::Error::other(format!("invalid test filter: {filter}")))?;
        Ok(Rule {
            structure: "minecraft:fortress".into(),
            source: "minecraft:nether_brick_fence".into(),
            properties,
            target: "minecraft:iron_bars".into(),
        })
    }

    #[test]
    fn copies_all_five_properties_for_every_fence_state() -> io::Result<()> {
        let entries = compile(&rule("")?)?;
        assert_eq!(entries.len(), 32);
        for (_, source, target) in entries {
            assert_eq!(target.to_block_id(), Block::IRON_BARS.id);
            for property in Block::NETHER_BRICK_FENCE.property_values(source) {
                assert!(
                    Block::IRON_BARS
                        .get_property(target, property.key())
                        .is_some_and(|actual| actual.matches_property(property))
                );
            }
        }
        Ok(())
    }

    #[test]
    fn filters_and_conflicts_are_deterministic() -> io::Result<()> {
        assert!(resource_id("minecraft:fortress"));
        assert!(resource_id("minecraft:nether_brick_fence"));
        assert!(resource_id("quark:gold_bars"));
        assert!(!resource_id("minecraft:"));
        assert!(!resource_id("minecraft:bad:identifier"));
        assert_eq!(compile(&rule("east=true,north=false")?)?.len(), 8);
        assert!(compile(&rule("east=bad")?).is_err());
        assert!(parse_properties("east=true,east=false").is_none());
        assert!(rule("")?.overlaps(&rule("east=false")?));
        assert!(rule("east=true")?.overlaps(&rule("north=true")?));
        assert!(!rule("east=true")?.overlaps(&rule("east=false")?));
        Ok(())
    }
}
