//! Compile supported NeoForge item ingredients before a processing recipe can claim a catalyst.
//! The outer map keeps simple recipes on one item-ID lookup per stack.
mod fluid;
mod plain;
mod tag_order;
pub use fluid::SizedFluidInput;
pub use plain::{
    append_legacy_processing, legacy_cooking_items, legacy_processing_id, ordered_plain_items,
    strict_item_tag_union,
};
pub use tag_order::pack_item_tag_order;

use std::collections::{HashMap, HashSet, hash_map::Entry};

use fastnbt::Value;
use moddedmc_api::stacks::ItemStacks;
use serde_json::{Map, Value as Json};

use std::sync::Arc;

type Encoder = fn(&Json, ItemStacks) -> Option<Vec<u8>>;
type Projection = fn(&str, &Json) -> Option<(String, Value, Option<bool>)>;
pub fn unchanged_component(key: &str, value: &Json) -> Option<(String, Value, Option<bool>)> {
    Some((key.to_owned(), json_to_nbt(value)?, None))
}

const MAX_DEPTH: usize = 12;
const MAX_NODES: usize = 64;
const MAX_ENTRIES: usize = 4096;

type Rules = HashMap<String, Rule>;

enum Components {
    Strict(Vec<u8>),
    Selected(Vec<(String, ComponentValue)>),
}

impl Components {
    fn matches(&self, actual: &[u8], stacks: ItemStacks) -> bool {
        match self {
            Self::Strict(template) => {
                stacks.matches_components(actual, template, true, true) == Some(true)
            }
            Self::Selected(parts) => parts.iter().all(|(key, value)| {
                stacks
                    .component(actual, key)
                    .is_some_and(|read| value.matches(&read))
                    && value.hidden.is_none_or(|expected| {
                        component_hidden(
                            stacks
                                .component(actual, "minecraft:tooltip_display")
                                .as_deref(),
                            key,
                        ) == Some(expected)
                    })
            }),
        }
    }
}

// Packet/NBT compound key order is not part of Minecraft's component value. The expected
// compound is decoded once at load; equal wire bytes still take the cheap path.
struct ComponentValue {
    bytes: Vec<u8>,
    decoded: Value,
    hidden: Option<bool>,
}

/// The native tooltip may be absent, have no hidden entries, hide this key, or hide
/// another key. Its separate whole-item hide flag did not belong to old enchantments.
fn component_hidden(bytes: Option<&[u8]>, key: &str) -> Option<bool> {
    let Some(bytes) = bytes else {
        return Some(false);
    };
    let mut root = fastnbt::from_bytes::<HashMap<String, Value>>(bytes).ok()?;
    let Value::Compound(tip) = root.remove("value")? else {
        return None;
    };
    match tip.get("hidden_components") {
        None => Some(false),
        Some(Value::List(keys)) if keys.iter().all(|k| matches!(k, Value::String(_))) => Some(
            keys.iter()
                .any(|k| matches!(k,Value::String(id) if id==key)),
        ),
        _ => None,
    }
}

impl ComponentValue {
    fn matches(&self, actual: &[u8]) -> bool {
        self.bytes == actual
            || fastnbt::from_bytes::<Value>(actual).is_ok_and(|v| v == self.decoded)
    }
}

enum Rule {
    Item,
    Components(Components),
    Any(Vec<Rule>),
    All(Vec<Rule>),
    Without(Box<Rule>, Box<Rule>),
}

impl Rule {
    fn either(self, right: Self) -> Self {
        match (self, right) {
            (Self::Item, _) | (_, Self::Item) => Self::Item,
            (Self::Any(mut children), right) => {
                children.push(right);
                Self::Any(children)
            }
            (left, right) => Self::Any(vec![left, right]),
        }
    }

    fn both(self, right: Self) -> Self {
        match (self, right) {
            (left, Self::Item) | (Self::Item, left) => left,
            (Self::All(mut children), right) => {
                children.push(right);
                Self::All(children)
            }
            (left, right) => Self::All(vec![left, right]),
        }
    }

    fn matches(&self, components: &impl Fn(&Components) -> bool) -> bool {
        match self {
            Self::Item => true,
            Self::Components(rule) => components(rule),
            Self::Any(children) => children.iter().any(|r| r.matches(components)),
            Self::All(children) => children.iter().all(|r| r.matches(components)),
            Self::Without(base, excluded) => {
                base.matches(components) && !excluded.matches(components)
            }
        }
    }
}

pub struct ItemInput(Rules);

impl ItemInput {
    pub fn parse_with(
        raw: &Json,
        tags: &impl Fn(&str) -> Option<Vec<String>>,
        stacks: ItemStacks,
        encode: Encoder,
        project: Projection,
    ) -> Option<Self> {
        let mut budget = Budget::default();
        let rules = compile(
            raw,
            &Native {
                tags,
                stacks,
                encode,
                project,
            },
            &mut budget,
            0,
        )?;
        (!rules.is_empty()).then_some(Self(rules))
    }

    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    pub fn matches(&self, id: &str, saved: &[u8], stacks: ItemStacks) -> bool {
        self.0
            .get(id)
            .is_some_and(|r| r.matches(&|components| components.matches(saved, stacks)))
    }

    pub fn matching_defaults(
        &self,
        stacks: ItemStacks,
        encode: Encoder,
    ) -> Option<HashSet<String>> {
        self.select_defaults(|id, rule| {
            let stack = encode(&serde_json::json!({"id":id}), stacks)?;
            Some(rule.matches(&|components| components.matches(&stack, stacks)))
        })
    }

    fn select_defaults(
        &self,
        mut matches: impl FnMut(&str, &Rule) -> Option<bool>,
    ) -> Option<HashSet<String>> {
        let mut ids = HashSet::new();
        for (id, rule) in &self.0 {
            // Plain item membership is already validated. For predicates,
            // failure to read default components is not a negative match.
            if matches!(rule, Rule::Item) || matches(id, rule)? {
                ids.insert(id.clone());
            }
        }
        (!ids.is_empty()).then_some(ids)
    }
}

trait Lookup {
    fn tag(&self, key: &str) -> Option<Vec<String>>;
    fn item(&self, id: &str) -> bool;
    fn components(&self, id: &str, patch: &Map<String, Json>, strict: bool) -> Option<Components>;
}

struct Native<'a, F> {
    tags: &'a F,
    stacks: ItemStacks,
    encode: Encoder,
    project: Projection,
}

impl<F: Fn(&str) -> Option<Vec<String>>> Lookup for Native<'_, F> {
    fn tag(&self, key: &str) -> Option<Vec<String>> {
        (self.tags)(key)
    }

    fn item(&self, id: &str) -> bool {
        id != "minecraft:air" && self.stacks.registry_id(id).is_some()
    }

    fn components(&self, id: &str, patch: &Map<String, Json>, strict: bool) -> Option<Components> {
        let template = (self.encode)(
            &serde_json::json!({"id":id,"components":patch}),
            self.stacks,
        )?;
        if strict
            && self
                .stacks
                .matches_components(&template, &template, true, true)
                != Some(true)
        {
            return None;
        }
        let mut parts = Vec::new();
        for (key, expected) in patch {
            let (key, expected, hidden) = (self.project)(key, expected)?;
            let actual = self.stacks.component(&template, &key)?;
            let saved: HashMap<String, Value> = fastnbt::from_bytes(&actual).ok()?;
            // An ignored patch must not turn into a broader guard.
            if saved.get("value")? != &expected {
                return None;
            }
            parts.push((
                key.clone(),
                ComponentValue {
                    bytes: actual,
                    decoded: Value::Compound(saved),
                    hidden,
                },
            ));
        }
        Some(if strict {
            Components::Strict(template)
        } else {
            Components::Selected(parts)
        })
    }
}

struct Budget {
    nodes: usize,
    entries: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            nodes: MAX_NODES,
            entries: MAX_ENTRIES,
        }
    }
}

fn canonical(id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    if namespace.is_empty()
        || path.is_empty()
        || !namespace
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c))
        || !path
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-/".contains(&c))
    {
        return None;
    }
    Some(format!("{namespace}:{path}"))
}

fn literal(raw: &Json, lookup: &impl Lookup) -> Option<Vec<String>> {
    if let Some(id) = raw.as_str() {
        return match id.strip_prefix('#') {
            Some(tag) => lookup.tag(&canonical(tag)?),
            None => Some(vec![canonical(id)?]),
        };
    }
    if raw.as_object()?.len() != 1 {
        return None;
    }
    if let Some(item) = raw.get("item") {
        Some(vec![canonical(item.as_str()?)?])
    } else {
        lookup.tag(&canonical(raw.get("tag")?.as_str()?)?)
    }
}

fn holders(raw: &Json, lookup: &impl Lookup) -> Option<Vec<String>> {
    if let Some(items) = raw.as_array() {
        if items.is_empty() || items.len() > MAX_ENTRIES {
            return None;
        }
        return items
            .iter()
            .map(|value| canonical(value.as_str()?))
            .collect();
    }
    raw.as_str()?;
    literal(raw, lookup)
}

fn leaf(
    items: Vec<String>,
    lookup: &impl Lookup,
    budget: &mut Budget,
    mut create: impl FnMut(&str) -> Option<Rule>,
) -> Option<Rules> {
    budget.entries = budget.entries.checked_sub(items.len())?;
    items
        .into_iter()
        .map(|id| {
            lookup.item(&id).then_some(())?;
            let rule = create(&id)?;
            Some((id, rule))
        })
        .collect()
}

fn combine(
    children: &[Json],
    all: bool,
    lookup: &impl Lookup,
    budget: &mut Budget,
    depth: usize,
) -> Option<Rules> {
    let Some((first, rest)) = children.split_first() else {
        return Some(HashMap::new());
    };
    let mut out = compile(first, lookup, budget, depth + 1)?;
    for child in rest {
        // Validate every branch, even if the remaining possible IDs are
        // already empty or a previous union operand matched everything.
        let mut rhs = compile(child, lookup, budget, depth + 1)?;
        if all {
            out = out
                .into_iter()
                .filter_map(|(id, left)| {
                    let right = rhs.remove(&id)?;
                    Some((id, left.both(right)))
                })
                .collect();
        } else {
            for (id, right) in rhs {
                match out.entry(id) {
                    Entry::Occupied(mut entry) => {
                        let left = std::mem::replace(entry.get_mut(), Rule::Item);
                        *entry.get_mut() = left.either(right);
                    }
                    Entry::Vacant(entry) => {
                        entry.insert(right);
                    }
                }
            }
        }
    }
    Some(out)
}

fn compile(raw: &Json, lookup: &impl Lookup, budget: &mut Budget, depth: usize) -> Option<Rules> {
    if depth > MAX_DEPTH {
        return None;
    }
    budget.nodes = budget.nodes.checked_sub(1)?;
    if let Some(alternatives) = raw.as_array() {
        return combine(alternatives, false, lookup, budget, depth);
    }
    let Some(kind) = raw.get("type") else {
        return leaf(literal(raw, lookup)?, lookup, budget, |_| Some(Rule::Item));
    };
    let fields = raw.as_object()?;
    let kind = kind.as_str()?;
    match kind {
        "neoforge:components" => {
            if fields
                .keys()
                .any(|k| !matches!(k.as_str(), "type" | "items" | "components" | "strict"))
            {
                return None;
            }
            let patch = raw.get("components")?.as_object()?;
            let strict = raw.get("strict").map_or(Some(false), Json::as_bool)?;
            leaf(holders(raw.get("items")?, lookup)?, lookup, budget, |id| {
                lookup.components(id, patch, strict).map(Rule::Components)
            })
        }
        "neoforge:compound" | "neoforge:intersection" => {
            if fields.len() != 2 {
                return None;
            }
            let all = kind == "neoforge:intersection";
            let children = if all {
                raw.get("children")
            } else {
                raw.get("children").or_else(|| raw.get("ingredients"))
            }?
            .as_array()?;
            if children.is_empty() {
                return None;
            }
            combine(children, all, lookup, budget, depth)
        }
        "neoforge:difference" => {
            if fields.len() != 3 {
                return None;
            }
            let left = compile(raw.get("base")?, lookup, budget, depth + 1)?;
            let mut right = compile(raw.get("subtracted")?, lookup, budget, depth + 1)?;
            Some(
                left.into_iter()
                    .filter_map(|(id, base)| {
                        let rule = match right.remove(&id) {
                            Some(Rule::Item) => return None,
                            Some(excluded) => Rule::Without(Box::new(base), Box::new(excluded)),
                            None => base,
                        };
                        Some((id, rule))
                    })
                    .collect(),
            )
        }
        _ => None,
    }
}

pub fn json_to_nbt(value: &Json) -> Option<Value> {
    match value {
        Json::Null => None,
        Json::Bool(v) => Some(Value::Byte(i8::from(*v))),
        Json::Number(n) if n.is_f64() => Some(Value::Double(n.as_f64()?)),
        Json::Number(n) => {
            let n = n.as_i64()?;
            Some(i32::try_from(n).map_or(Value::Long(n), Value::Int))
        }
        Json::String(s) => Some(Value::String(s.clone())),
        Json::Array(values) => {
            let items = values.iter().map(json_to_nbt).collect::<Option<Vec<_>>>()?;
            // NBT lists carry a single element type.
            if items
                .windows(2)
                .any(|pair| std::mem::discriminant(&pair[0]) != std::mem::discriminant(&pair[1]))
            {
                return None;
            }
            Some(Value::List(items))
        }
        Json::Object(values) => Some(Value::Compound(
            values
                .iter()
                .map(|(key, value)| Some((key.clone(), json_to_nbt(value)?)))
                .collect::<Option<_>>()?,
        )),
    }
}

/// Only typed item predicates need host component lookup; ordinary inputs stay on the existing
/// inexpensive, release-specific item/tag decoder.
pub fn needs_predicate(raw: &Json) -> bool {
    raw.get("type").is_some()
        || raw
            .as_array()
            .is_some_and(|a| a.iter().any(needs_predicate))
}

/// Narrow once at book-load time; ordinary recipes never ask the host to encode or compare a stack.
pub struct RecipeInput {
    ids: Vec<String>,
    guard: Option<Arc<ItemInput>>,
}
impl RecipeInput {
    pub fn plain(ids: impl IntoIterator<Item = String>) -> Self {
        let mut ids: Vec<_> = ids.into_iter().collect();
        ids.sort_unstable();
        ids.dedup();
        Self { ids, guard: None }
    }
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Candidate IDs for a coarse recipe index, not proof of a stack match.
    #[must_use]
    pub fn candidate_ids(&self) -> &[String] {
        &self.ids
    }

    /// Ordinary item/tag alternatives, without misrepresenting component predicates.
    pub fn ordinary_items(&self) -> Option<&[String]> {
        self.guard.is_none().then_some(&self.ids)
    }

    /// Check one physical stack without encoding it for the ordinary item/tag case.
    pub fn matches_stack(&self, id: &str, saved: impl FnOnce() -> Option<Vec<u8>>) -> bool {
        self.ids
            .binary_search_by(|candidate| candidate.as_str().cmp(id))
            .is_ok()
            && self.guard.as_ref().is_none_or(|rule| {
                saved().is_some_and(|bytes| {
                    moddedmc_api::stacks::require().is_ok_and(|api| rule.matches(id, &bytes, api))
                })
            })
    }

    pub fn compile<F: FnMut(&str) -> Vec<String>>(
        raw: &Json,
        tags: &mut F,
        plain: impl FnOnce(&Json, &mut F) -> Option<Vec<String>>,
        encode: Encoder,
        project: Projection,
    ) -> Option<Self> {
        if !needs_predicate(raw) {
            return Some(Self::plain(plain(raw, tags)?));
        }
        let tags = std::cell::RefCell::new(tags);
        let stacks = moddedmc_api::stacks::require().ok()?;
        let guard = Arc::new(ItemInput::parse_with(
            raw,
            &|tag| Some((tags.borrow_mut())(tag)),
            stacks,
            encode,
            project,
        )?);
        let mut result = Self::plain(guard.ids().cloned());
        result.guard = Some(guard);
        Some(result)
    }
}
/// A given ID may have several differently marked recipes, in release-resource order.
type Candidate<T> = (Option<Arc<ItemInput>>, Arc<T>);
pub struct Candidates<T>(HashMap<String, Vec<Candidate<T>>>);
impl<T> Default for Candidates<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}
impl<T> Candidates<T> {
    pub fn insert(&mut self, input: RecipeInput, recipe: T) {
        let recipe = Arc::new(recipe);
        for id in input.ids {
            self.0
                .entry(id)
                .or_default()
                .push((input.guard.clone(), recipe.clone()));
        }
    }
    pub fn matching<'s, 'q>(
        &'s self,
        id: &'q str,
        saved: impl FnOnce() -> Option<std::borrow::Cow<'q, [u8]>> + 'q,
    ) -> impl Iterator<Item = &'s T> + 'q
    where
        's: 'q,
    {
        let saved = std::cell::LazyCell::new(saved);
        self.0
            .get(id)
            .into_iter()
            .flatten()
            .filter(move |(guard, _)| {
                guard.as_ref().is_none_or(|rule| {
                    saved.as_deref().is_some_and(|stack| {
                        moddedmc_api::stacks::require()
                            .is_ok_and(|api| rule.matches(id, stack, api))
                    })
                })
            })
            .map(|(_, recipe)| recipe.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Test;

    impl Lookup for Test {
        fn tag(&self, key: &str) -> Option<Vec<String>> {
            match key {
                "example:sands" => Some(vec!["minecraft:sand".into(), "minecraft:red_sand".into()]),
                "example:empty" => Some(Vec::new()),
                _ => None,
            }
        }

        fn item(&self, id: &str) -> bool {
            matches!(
                id,
                "minecraft:sand" | "minecraft:red_sand" | "minecraft:gravel"
            )
        }

        fn components(
            &self,
            _: &str,
            patch: &Map<String, Json>,
            strict: bool,
        ) -> Option<Components> {
            let parts = patch
                .iter()
                .map(|(name, value)| {
                    Some((name.clone(), vec![u8::try_from(value.as_u64()?).ok()?]))
                })
                .collect::<Option<Vec<_>>>()?;
            if strict {
                Some(Components::Strict(
                    parts.iter().flat_map(|(_, v)| v.clone()).collect(),
                ))
            } else {
                Some(Components::Selected(
                    parts
                        .into_iter()
                        .map(|(k, bytes)| {
                            (
                                k,
                                ComponentValue {
                                    decoded: Value::Byte(bytes[0] as i8),
                                    hidden: None,
                                    bytes,
                                },
                            )
                        })
                        .collect(),
                ))
            }
        }
    }

    fn parse(raw: Json) -> Option<Rules> {
        compile(&raw, &Test, &mut Budget::default(), 0)
    }

    fn check(rules: &Rules, id: &str, mark: u8, cost: u8) -> bool {
        rules.get(id).is_some_and(|r| {
            r.matches(&|test| match test {
                Components::Strict(template) => cost == 0 && template == &[mark],
                Components::Selected(parts) => {
                    parts.iter().all(|(name, bytes)| match name.as_str() {
                        "mark" => bytes.bytes == [mark],
                        "cost" => bytes.bytes == [cost],
                        _ => false,
                    })
                }
            })
        })
    }

    #[test]
    fn nested_component_guards_keep_their_polarity() {
        let tagged =
            json!({"type":"neoforge:components","items":"#example:sands","components":{"mark":71}});
        let excluded =
            json!({"type":"neoforge:components","items":["sand"],"components":{"cost":4}});
        let input = json!({"type":"neoforge:difference","base":{
            "type":"neoforge:intersection","children":[{"tag":"example:sands"},tagged]
        },"subtracted":excluded});
        let rules = parse(input).unwrap();
        assert!(check(&rules, "minecraft:sand", 71, 3));
        assert!(!check(&rules, "minecraft:sand", 71, 4));
        assert!(check(&rules, "minecraft:red_sand", 71, 4));
        assert!(!check(&rules, "minecraft:red_sand", 70, 0));
        assert!(!check(&rules, "minecraft:gravel", 71, 3));
    }

    #[test]
    fn union_keeps_strict_and_plain_alternatives_in_both_forms() {
        let strict = json!({"type":"neoforge:components","items":"sand","components":{"mark":72},"strict":true});
        for input in [
            json!([{"item":"gravel"},strict]),
            json!({"type":"neoforge:compound","children":[{"item":"gravel"},strict]}),
            json!({"type":"neoforge:compound","ingredients":[{"item":"gravel"},strict]}),
        ] {
            let rules = parse(input).unwrap();
            assert!(check(&rules, "minecraft:gravel", 0, 0));
            assert!(check(&rules, "minecraft:sand", 72, 0));
            assert!(!check(&rules, "minecraft:sand", 72, 1));
            assert!(!check(&rules, "minecraft:sand", 71, 0));
        }
    }

    #[test]
    fn empty_membership_is_distinct_from_an_unverified_leaf() {
        let unknown = json!({"type":"example:custom","item":"sand"});
        for excluded in [
            unknown.clone(),
            json!({"tag":"example:unverified"}),
            json!({"item":"unregistered"}),
        ] {
            assert!(
                parse(json!({"type":"neoforge:difference","base":"sand","subtracted":excluded}))
                    .is_none()
            );
        }
        assert!(parse(json!(["sand", "sand", unknown])).is_none());
        let allowed = parse(json!({"type":"neoforge:difference","base":"sand","subtracted":{"tag":"example:empty"}})).unwrap();
        assert!(check(&allowed, "minecraft:sand", 0, 0));
        let none =
            parse(json!({"type":"neoforge:difference","base":"sand","subtracted":"sand"})).unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn default_stack_matching_preflights_policy_and_refuses_missing_data() {
        let input = ItemInput(parse(json!({"type":"neoforge:difference",
            "base":{"type":"neoforge:intersection","children":[
                {"tag":"example:sands"},
                {"type":"neoforge:components","items":"#example:sands","components":{"mark":0}}
            ]},
            "subtracted":{"type":"neoforge:components","items":"#example:sands","components":{"cost":4}}
        })).unwrap());
        let defaults = input
            .select_defaults(|id, _| {
                let cost = if id == "minecraft:red_sand" { 4 } else { 0 };
                Some(check(&input.0, id, 0, cost))
            })
            .unwrap();
        assert_eq!(defaults, HashSet::from(["minecraft:sand".to_owned()]));
        assert!(
            input
                .select_defaults(|id, _| (id == "minecraft:sand").then_some(true))
                .is_none()
        );
        assert!(input.select_defaults(|_, _| Some(false)).is_none());

        let plain = ItemInput(parse(json!({"item":"gravel"})).unwrap());
        assert_eq!(
            plain
                .select_defaults(|_, _| panic!("plain sets need no stack query"))
                .unwrap(),
            HashSet::from(["minecraft:gravel".to_owned()])
        );
    }

    #[test]
    fn selected_compound_components_compare_by_value_not_serialized_order() {
        let ab = b"\x0a\0\0\x0a\0\x05value\x01\0\x01a\x07\x01\0\x01b\x08\0\0";
        let ba = b"\x0a\0\0\x0a\0\x05value\x01\0\x01b\x08\x01\0\x01a\x07\0\0";
        assert_ne!(ab, ba);
        let expected = ComponentValue {
            bytes: ab.to_vec(),
            decoded: fastnbt::from_bytes(ab).unwrap(),
            hidden: None,
        };
        assert!(expected.matches(ba));
        let mut changed = *ba;
        changed[15] = 9; // a different value, not merely a different key order
        assert!(!expected.matches(&changed));
    }

    #[test]
    fn plain_candidates_keep_precedence_without_serializing_the_input() {
        let mut book = Candidates::default();
        let id = "minecraft:paper";
        let first = RecipeInput::plain([id.into(), id.into()]);
        assert_eq!(first.candidate_ids(), [id]);
        book.insert(first, "first");
        book.insert(RecipeInput::plain([id.into()]), "second");
        let got: Vec<_> = book
            .matching(id, || panic!("plain ID compared components"))
            .copied()
            .collect();
        assert_eq!(got, ["first", "second"]);
        assert!(!needs_predicate(&json!([{"item":id},{"tag":"c:paper"}])));
        assert!(needs_predicate(
            &json!([{"item":id},{"type":"unrecognized:kind","item":id}])
        ));
    }

    #[test]
    fn requires_unambiguous_shapes_and_bounds_expression_size() {
        for invalid in [
            json!({"type":"neoforge:compound","children":[]}),
            json!({"type":"neoforge:components","item":"sand"}),
            json!({"type":"neoforge:components","items":"sand","fluids":"minecraft:water","components":{"mark":1}}),
            json!({"item":"sand","tag":"example:sands"}),
            json!({"type":"neoforge:compound","children":["sand"],"ingredients":["sand"]}),
            json!({"type":"neoforge:intersection","ingredients":["sand"]}),
            json!({"type":"neoforge:components","items":["sand","#example:sands"],"components":{"mark":1}}),
            json!({"type":"neoforge:components","items":"sand","components":{"mark":null}}),
            json!(vec![json!("sand"); MAX_NODES]),
        ] {
            assert!(parse(invalid).is_none());
        }
        let mut deep = json!("sand");
        for _ in 0..=MAX_DEPTH {
            deep = json!([deep]);
        }
        assert!(parse(deep).is_none());
    }
}
