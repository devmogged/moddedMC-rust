//! Filter policy traced to SophisticatedCore FilterLogic, ContentsFilterLogic,
//! FilterUpgradeWrapper and FilteredItemHandler in the pinned release.
use super::{Stack, Value, custom_data, item_id, single_item_id, stack_fields};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const KEY: &str = "moddedmc:backpack_filter";
const FUEL_KEY: &str = "moddedmc:backpack_cooking_fuel_filter";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Primary {
    #[default]
    Item,
    Mod,
    Tags,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Direction {
    #[default]
    Both,
    Input,
    Output,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum VoidMode {
    #[default]
    Always,
    SlotOverflow,
    StorageOverflow,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Filter {
    pub enabled: bool,
    pub allow: bool,
    pub storage: bool,
    pub primary: Primary,
    pub durability: bool,
    pub components: bool,
    pub any_tag: bool,
    pub tags: Vec<String>,
    pub direction: Direction,
    pub templates: Vec<Stack>,
    // 0 = ANY, 1 = main hand, 2 = offhand, 3..=11 = hotbar 1..9.
    pub targets: Vec<u8>,
    pub block_pick: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub compact_non_reversible: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub compact_in_gui: bool,
    #[serde(default)]
    pub void_mode: VoidMode,
    #[serde(default, skip_serializing_if = "is_false")]
    pub void_in_gui: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Io,
    Pickup,
    Magnet,
    Refill,
    Restock,
    Deposit,
    Compacting,
    Void,
    CookingInput,
    CookingFuel,
}

pub(super) fn kind(raw: &[u8]) -> Option<(Kind, bool, usize)> {
    let id = single_item_id(raw)?;
    let name = id.strip_prefix(super::NS)?;
    let advanced = name.starts_with("advanced_");
    let kind = match name.strip_prefix("advanced_").unwrap_or(name) {
        "filter_upgrade" => Kind::Io,
        "pickup_upgrade" => Kind::Pickup,
        "magnet_upgrade" => Kind::Magnet,
        "refill_upgrade" => Kind::Refill,
        "restock_upgrade" => Kind::Restock,
        "deposit_upgrade" => Kind::Deposit,
        "compacting_upgrade" => Kind::Compacting,
        "void_upgrade" => Kind::Void,
        "auto_smelting_upgrade" | "auto_smoking_upgrade" | "auto_blasting_upgrade" => {
            return Some((Kind::CookingInput, true, 8));
        }
        _ => return None,
    };
    let slots = match (kind, advanced) {
        (Kind::Refill, false) => 6,
        (Kind::Refill, true) => 12,
        (_, false) => 9,
        (_, true) => 16,
    };
    Some((kind, advanced, slots))
}

pub(super) fn kind_for(raw: &[u8], fuel: bool) -> Option<(Kind, bool, usize)> {
    let kind = kind(raw)?;
    if fuel {
        (kind.0 == Kind::CookingInput).then_some((Kind::CookingFuel, false, 4))
    } else {
        Some(kind)
    }
}

pub(super) fn ghost(raw: &[u8]) -> Option<Vec<u8>> {
    let mut fields = stack_fields(raw)?;
    if !matches!(fields.get("count"), Some(Value::Int(n)) if *n > 0) {
        return None;
    }
    item_id(raw)?;
    fields.insert("count".into(), Value::Int(1));
    fastnbt::to_bytes(&fields).ok()
}

impl Filter {
    /// Auto cooking has distinct input and fuel allowlists. Only fuel treats
    /// an empty allowlist as unrestricted, as in AutoCookingUpgradeWrapper.
    pub fn cooking_matches(&self, raw: &[u8], fuel: bool, native: &impl Native) -> bool {
        if fuel && self.allow && self.templates.iter().all(Option::is_none) {
            return ghost(raw).is_some();
        }
        self.matches(raw, &[], &super::settings::Settings::default(), native) == Some(true)
    }

    pub fn read(raw: &[u8]) -> Option<Self> {
        Self::read_for(raw, false)
    }

    pub fn read_for(raw: &[u8], fuel: bool) -> Option<Self> {
        let (kind, advanced, slots) = kind_for(raw, fuel)?;
        let key = if fuel { FUEL_KEY } else { KEY };
        let mut settings = match custom_data(raw).and_then(|mut data| data.remove(key)) {
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<u8> = bytes.iter().map(|b| *b as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            Some(_) => return None,
            None => Self {
                enabled: true,
                allow: matches!(
                    kind,
                    Kind::Refill | Kind::Void | Kind::CookingInput | Kind::CookingFuel
                ),
                storage: false,
                primary: Primary::Item,
                durability: false,
                components: false,
                any_tag: true,
                tags: Vec::new(),
                direction: Direction::Both,
                templates: vec![],
                targets: vec![],
                block_pick: false,
                compact_non_reversible: false,
                compact_in_gui: false,
                void_mode: VoidMode::Always,
                void_in_gui: false,
            },
        };
        if settings.templates.len() > slots
            || settings.targets.len() > slots
            || settings.targets.iter().any(|&t| t > 11)
            || settings
                .templates
                .iter()
                .flatten()
                .any(|s| single_item_id(s).is_none())
        {
            return None;
        }
        // Tier recipes preserve the component patch; expand new slots without
        // replacing existing templates.
        settings.templates.resize(slots, None);
        settings.targets.resize(slots, 0);
        if !advanced {
            settings.primary = Primary::Item;
            settings.durability = false;
            settings.components = false;
            settings.targets.fill(0);
            settings.block_pick = false;
        }
        if matches!(
            kind,
            Kind::Compacting | Kind::Void | Kind::CookingInput | Kind::CookingFuel
        ) {
            settings.storage = false;
        }
        if kind == Kind::CookingFuel {
            settings.enabled = true;
        }
        Some(settings)
    }

    pub fn write(&self, raw: &[u8]) -> Option<Vec<u8>> {
        self.write_for(raw, false)
    }

    pub fn write_for(&self, raw: &[u8], fuel: bool) -> Option<Vec<u8>> {
        kind_for(raw, fuel)?;
        let mut fields = stack_fields(raw)?;
        let Value::Compound(components) = fields
            .entry("components".into())
            .or_insert_with(|| Value::Compound(HashMap::new()))
        else {
            return None;
        };
        components.remove("!minecraft:custom_data");
        let Value::Compound(custom) = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(HashMap::new()))
        else {
            return None;
        };
        custom.insert(
            if fuel { FUEL_KEY.into() } else { KEY.into() },
            Value::ByteArray(fastnbt::ByteArray::new(
                serde_json::to_vec(self)
                    .ok()?
                    .into_iter()
                    .map(|b| b as i8)
                    .collect(),
            )),
        );
        let bytes = fastnbt::to_bytes(&fields).ok()?;
        if bytes.len() > moddedmc_api::stacks::MAX_STACK_BYTES {
            return None;
        }
        Self::read_for(&bytes, fuel)?;
        Some(bytes)
    }

    pub fn set_template(&mut self, slot: usize, raw: Option<&[u8]>) -> bool {
        if slot >= self.templates.len() {
            return false;
        }
        let template = match raw {
            Some(raw) => match ghost(raw) {
                Some(s) => Some(s),
                None => return false,
            },
            None => None,
        };
        if let Some(ref template) = template
            && self
                .templates
                .iter()
                .enumerate()
                .any(|(i, s)| i != slot && super::same_stack(s, &Some(template.clone())))
        {
            return false;
        }
        self.templates[slot] = template;
        if self.templates[slot].is_none() {
            self.targets[slot] = 0;
        }
        true
    }

    fn resource_matches(&self, template: &[u8], raw: &[u8], native: &impl Native) -> Option<bool> {
        let a = item_id(template)?;
        let b = item_id(raw)?;
        let primary = match self.primary {
            Primary::Item => a == b,
            Primary::Mod => a.split(':').next() == b.split(':').next(),
            // Storage mode uses stackMatchesFilter directly, not the tag predicate.
            Primary::Tags => true,
        };
        if !primary {
            return Some(false);
        }
        if self.components || self.durability {
            native.components(template, raw, self.components, self.durability)
        } else {
            Some(true)
        }
    }

    pub fn matches(
        &self,
        raw: &[u8],
        storage: &[Stack],
        memory: &super::settings::Settings,
        native: &impl Native,
    ) -> Option<bool> {
        ghost(raw)?;
        if self.storage {
            for template in storage.iter().flatten() {
                if self.resource_matches(template, raw, native)? {
                    return Some(true);
                }
            }
            for template in memory.memory.values() {
                if memory.matches(template, raw, native) {
                    return Some(true);
                }
            }
            return Some(false);
        }
        let matched = if self.primary == Primary::Tags {
            let mut matched = !self.any_tag;
            for tag in &self.tags {
                let member = native.tag(raw, tag)?;
                if self.any_tag && member {
                    matched = true;
                    break;
                }
                if !self.any_tag && !member {
                    matched = false;
                    break;
                }
            }
            matched
        } else {
            let mut matched = false;
            for template in self.templates.iter().flatten() {
                if self.resource_matches(template, raw, native)? {
                    matched = true;
                    break;
                }
            }
            matched
        };
        Some(matched == self.allow)
    }
}

pub(super) trait Native {
    fn components(&self, a: &[u8], b: &[u8], components: bool, damage: bool) -> Option<bool>;
    fn tag(&self, raw: &[u8], tag: &str) -> Option<bool>;
}

impl Native for moddedmc_api::stacks::ItemStacks {
    fn components(&self, a: &[u8], b: &[u8], components: bool, damage: bool) -> Option<bool> {
        self.matches_components(a, b, components, damage)
    }
    fn tag(&self, raw: &[u8], tag: &str) -> Option<bool> {
        self.in_tag(raw, tag)
    }
}

/// Multiple enabled I/O filters: OR for all allowlists, AND if any blocklist.
pub(super) fn io_allowed(
    upgrades: &[Stack],
    raw: &[u8],
    input: bool,
    storage: &[Stack],
    memory: &super::settings::Settings,
    native: &impl Native,
) -> bool {
    let mut filters = Vec::new();
    for upgrade in upgrades.iter().flatten() {
        if kind(upgrade).is_some_and(|(k, _, _)| k == Kind::Io) {
            let Some(filter) = Filter::read(upgrade) else {
                return false;
            };
            if filter.enabled
                && (filter.direction == Direction::Both
                    || (input && filter.direction == Direction::Input)
                    || (!input && filter.direction == Direction::Output))
            {
                filters.push(filter);
            }
        }
    }
    if filters.is_empty() {
        return true;
    }
    let all = filters.iter().any(|f| !f.allow);
    let mut results = Vec::new();
    for f in filters {
        let Some(result) = f.matches(raw, storage, memory, native) else {
            return false;
        };
        results.push(result);
    }
    if all {
        results.into_iter().all(|m| m)
    } else {
        results.into_iter().any(|m| m)
    }
}

#[cfg(test)]
mod tests {
    use super::super::settings::Settings;
    use super::*;
    struct Fake;
    impl Native for Fake {
        fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
            Some(ghost(a)? == ghost(b)? || super::super::same_stack(&ghost(a), &ghost(b)))
        }
        fn tag(&self, raw: &[u8], tag: &str) -> Option<bool> {
            Some(item_id(raw)? == "minecraft:diamond" && tag == "c:gems")
        }
    }
    fn stack(id: &str) -> Vec<u8> {
        super::super::marker(id).unwrap()
    }
    #[test]
    fn persistent_templates_and_upgrade_tier_expansion() {
        let raw = stack("sophisticatedbackpacks:pickup_upgrade");
        let mut filter = Filter::read(&raw).unwrap();
        let diamond = stack("minecraft:diamond");
        assert!(
            filter
                .matches(&diamond, &[], &Settings::default(), &Fake)
                .unwrap()
        );
        filter.allow = true;
        assert!(
            !filter
                .matches(&diamond, &[], &Settings::default(), &Fake)
                .unwrap()
        );
        assert!(filter.set_template(0, Some(&diamond)));
        assert!(!filter.set_template(1, Some(&diamond)));
        let saved = filter.write(&raw).unwrap();
        assert_eq!(Filter::read(&saved), Some(filter.clone()));
        let mut fields = stack_fields(&saved).unwrap();
        fields.insert(
            "id".into(),
            Value::String("sophisticatedbackpacks:advanced_pickup_upgrade".into()),
        );
        let upgraded = Filter::read(&fastnbt::to_bytes(&fields).unwrap()).unwrap();
        assert_eq!(upgraded.templates.len(), 16);
        assert_eq!(upgraded.templates[0], filter.templates[0]);
        assert!(
            upgraded
                .matches(&diamond, &[], &Settings::default(), &Fake)
                .unwrap()
        );
    }
    #[test]
    fn mixed_allow_block_precedence_direction_and_tags() {
        let raw = stack("sophisticatedbackpacks:advanced_filter_upgrade");
        let diamond = stack("minecraft:diamond");
        let stone = stack("minecraft:stone");
        let mut a = Filter::read(&raw).unwrap();
        a.allow = true;
        a.direction = Direction::Input;
        a.primary = Primary::Tags;
        a.tags = vec!["c:gems".into()];
        let mut b = Filter::read(&raw).unwrap();
        b.set_template(0, Some(&stone));
        let upgrades = vec![a.write(&raw), b.write(&raw)];
        assert!(io_allowed(
            &upgrades,
            &diamond,
            true,
            &[],
            &Settings::default(),
            &Fake
        ));
        assert!(!io_allowed(
            &upgrades,
            &stone,
            true,
            &[],
            &Settings::default(),
            &Fake
        ));
        assert!(!io_allowed(
            &upgrades,
            &stone,
            false,
            &[],
            &Settings::default(),
            &Fake
        ));
        a.any_tag = false;
        a.tags.push("c:other".into());
        assert!(
            !a.matches(&diamond, &[], &Settings::default(), &Fake)
                .unwrap()
        );
    }
}
