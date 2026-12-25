//! Flat SizedFluidIngredient from NeoForge 21.1, and explicit mB-normalized legacy inputs.
//! Selection and debiting are deliberately separate: basins debit the recipe amount,
//! while the Crafts & Additions burner selects on one plain bucket and pays 100 mB.
use super::canonical;
use fastnbt::Value;
use serde_json::Value as Json;
use std::collections::{HashMap, HashSet};

pub struct SizedFluidInput {
    ids: HashSet<String>,
    components: Option<(HashMap<String, Value>, bool)>,
    pub amount: u32,
}

impl SizedFluidInput {
    pub fn is_fluid(raw: &Json) -> bool {
        match raw.get("type").and_then(Json::as_str) {
            // NeoForge uses this name for both item and fluid predicates.
            // An item holder belongs to the item decoder, which rejects mixed fields.
            Some("neoforge:components") => raw.get("items").is_none(),
            Some("neoforge:single" | "neoforge:tag" | "fluid_stack" | "fluid_tag") => true,
            _ => false,
        }
    }

    pub fn parse(raw: &Json, tag: impl FnOnce(&str) -> Option<Vec<String>>) -> Option<Self> {
        let kind = raw.get("type")?.as_str()?;
        if kind == "neoforge:components" && raw.get("items").is_some() {
            return None;
        }
        let legacy = matches!(kind, "fluid_stack" | "fluid_tag");
        let amount = match raw.get("amount") {
            None if !legacy => 1000,
            Some(value) => u32::try_from(i32::try_from(value.as_i64()?).ok()?).ok()?,
            _ => return None,
        };
        if amount == 0 {
            return None;
        }
        let direct = |id: &str| canonical(id).filter(|id| id != "minecraft:empty");
        let ids: HashSet<_> = match kind {
            "fluid_stack" | "neoforge:single" => {
                HashSet::from([direct(raw.get("fluid")?.as_str()?)?])
            }
            "fluid_tag" | "neoforge:tag" => tag(&canonical(raw.get("tag")?.as_str()?)?)?
                .into_iter()
                .collect(),
            "neoforge:components" => match raw.get("fluids")? {
                Json::String(id) => match id.strip_prefix('#') {
                    Some(key) => tag(&canonical(key)?)?.into_iter().collect(),
                    None => HashSet::from([direct(id)?]),
                },
                Json::Array(ids) => ids
                    .iter()
                    .map(|id| direct(id.as_str()?))
                    .collect::<Option<_>>()?,
                _ => return None,
            },
            _ => return None,
        };
        if ids.is_empty() {
            return None;
        }
        let components =
            if kind == "neoforge:components" || legacy && raw.get("components").is_some() {
                let strict = if legacy {
                    true
                } else {
                    match raw.get("strict") {
                        None => false,
                        Some(raw) => raw.as_bool()?,
                    }
                };
                let raw = raw.get("components")?;
                let Value::Compound(fields) = fastnbt::to_value(raw).ok()? else {
                    return None;
                };
                // The existing normalized legacy format uses an empty component
                // map as "no filter"; an explicitly strict NeoForge predicate is different.
                (!legacy || !fields.is_empty()).then_some((fields, strict))
            } else {
                None
            };
        Some(Self {
            ids,
            components,
            amount,
        })
    }

    /// Checks identity only. Spouts can hold an item waiting for more of the correct
    /// fluid; basins can drain from multiple compatible compartments.
    pub fn matches_kind(&self, id: &str, actual: Option<&Value>) -> bool {
        self.ids.contains(id) && self.matches_components(actual)
    }

    fn matches_components(&self, actual: Option<&Value>) -> bool {
        let Some((expected, strict)) = &self.components else {
            return true;
        };
        match actual {
            None => expected.is_empty(),
            Some(Value::Compound(fields)) => {
                (!strict || fields.len() == expected.len())
                    && expected.iter().all(|(k, v)| fields.get(k) == Some(v))
            }
            _ => false,
        }
    }

    /// Index exactly those plain fluid stacks on which the release would select this recipe.
    pub fn plain_ids_at(&self, sample: u32) -> impl Iterator<Item = &str> {
        let accepted = sample >= self.amount && self.matches_components(None);
        self.ids
            .iter()
            .filter(move |_| accepted)
            .map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bucket_sample_defaults_compares_and_never_pays_the_selector_amount() {
        let mut raw = json!({"type":"neoforge:tag","tag":"c:water"});
        for n in [
            None,
            Some(1),
            Some(375),
            Some(1000),
            Some(1001),
            Some(i32::MAX),
        ] {
            if let Some(n) = n {
                raw["amount"] = n.into();
            }
            let rule = SizedFluidInput::parse(&raw, |tag| {
                (tag == "c:water").then(|| vec!["minecraft:water".into()])
            })
            .unwrap();
            assert_eq!(
                rule.plain_ids_at(1000).count(),
                usize::from(n.unwrap_or(1000) <= 1000)
            );
        }
        for bad in [
            json!(0),
            json!(-1),
            json!(2147483648_u64),
            Json::Null,
            json!(0.5),
        ] {
            raw["amount"] = bad;
            assert!(
                SizedFluidInput::parse(&raw, |_| Some(vec!["minecraft:water".into()])).is_none()
            );
        }
    }

    #[test]
    fn component_item_holders_are_not_fluid_operands() {
        let item = json!({
            "type": "neoforge:components",
            "items": "minecraft:echo_shard",
            "components": {"minecraft:custom_data": {"grade": 9}},
            "strict": false
        });
        let fluid = json!({
            "type": "neoforge:components",
            "fluids": "minecraft:water",
            "amount": 250,
            "components": {},
            "strict": false
        });
        let mut mixed = fluid.clone();
        mixed["items"] = json!("minecraft:echo_shard");
        let mut missing = fluid.clone();
        let _ = missing.as_object_mut().unwrap().remove("fluids");
        let parse = |raw: &Json| SizedFluidInput::parse(raw, |_| panic!("direct holders"));
        assert!(!SizedFluidInput::is_fluid(&item));
        assert!(parse(&item).is_none());
        assert!(SizedFluidInput::is_fluid(&fluid));
        assert_eq!(parse(&fluid).unwrap().amount, 250);
        assert!(!SizedFluidInput::is_fluid(&mixed));
        assert!(parse(&mixed).is_none());
        assert!(SizedFluidInput::is_fluid(&missing));
        assert!(parse(&missing).is_none());
    }

    #[test]
    fn holder_choices_and_component_equality_do_not_strip_custom_state() {
        let mut raw = json!({"type":"neoforge:components","fluids":["water","minecraft:lava"],"components":{},"strict":true});
        let marked = fastnbt::to_value(json!({"test:colour":"red","test:other": 3})).unwrap();
        let parse = |raw: &Json| SizedFluidInput::parse(raw, |_| panic!("direct holders")).unwrap();
        let legacy = json!({"type":"fluid_stack","fluid":"water","amount":25,"components":{}});
        assert!(parse(&legacy).matches_kind("minecraft:water", Some(&marked)));
        let plain = parse(&raw);
        assert_eq!(plain.plain_ids_at(1000).count(), 2);
        assert!(!plain.matches_kind("minecraft:water", Some(&marked)));
        raw["strict"] = false.into();
        raw["components"] = json!({"test:colour":"red"});
        let selected = parse(&raw);
        assert_eq!(selected.plain_ids_at(1000).count(), 0);
        assert!(selected.matches_kind("minecraft:lava", Some(&marked)));
        assert!(!selected.matches_kind("minecraft:milk", Some(&marked)));
    }
}
