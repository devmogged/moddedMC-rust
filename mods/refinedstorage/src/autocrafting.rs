//! The Autocrafter: nine crafting patterns resolved against their live recipe,
//! and the v3.2.1 autocrafting tasks whose root pattern it provides.

use crate::{
    craft::Pattern,
    processing::ProcessingPattern,
    release_saved_fields::{
        autocrafter_configuration as saved_configuration, autocrafter_state as saved_state,
    },
    special::{SmithingPattern, StonecutterPattern},
    stack::Stack,
    storage_policy::Redstone,
    task::{
        External, Ingredient, Layout, List, MappingId, Progress, SinkDetails, SinkResult, Task,
        TaskPattern, TaskState,
    },
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    crafting::RecipeMatch,
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

type Compound = HashMap<String, Value>;
const KEY: &str = "refinedstorage_autocrafting";
const VERSION: i32 = 2;
pub(crate) const MAX_PATTERNS: usize = 9;
const MAX_TASKS: usize = 32;
const MAX_ENTRIES: usize = 1024;
/// `UpgradeDestinations.AUTOCRAFTER` takes four speed upgrades.
pub const MAX_SPEED_UPGRADES: u8 = 4;
const SPEED_UPGRADE: &str = "refinedstorage:speed_upgrade";
const PROCESSING: &str = "processing";
const STONECUTTER: &str = "stonecutter";
const SMITHING_TABLE: &str = "smithingTable";

/// A Pattern item holding this mod data.
fn pattern_item(data: &[u8]) -> Option<Vec<u8>> {
    let raw = Compound::from([
        ("id".into(), Value::String("refinedstorage:pattern".into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([(
                    "moddedmc:data".into(),
                    Value::ByteArray(ByteArray::new(
                        data.iter().copied().map(|value| value as i8).collect(),
                    )),
                )])),
            )])),
        ),
    ]);
    fastnbt::to_bytes(&raw).ok()
}

#[derive(Clone, Debug)]
pub struct RecipePattern {
    pub grid: Pattern,
    pub result: Stack,
    pub id: Option<String>,
    pub serializer: String,
}

impl RecipePattern {
    pub fn from_live(grid: Pattern, recipe: &RecipeMatch) -> Option<Self> {
        if grid.slots.iter().all(Option::is_none) {
            return None;
        }
        let mut grid = grid;
        if !grid.remember_recipe(recipe) {
            return None;
        }
        let result = Stack::parse(&recipe.result)?;
        if recipe.serializer.is_empty()
            || recipe.serializer.len() > 256
            || recipe
                .id
                .as_ref()
                .is_some_and(|id| id.is_empty() || id.len() > 256)
        {
            return None;
        }
        Some(Self {
            grid,
            result,
            id: recipe.id.clone(),
            serializer: recipe.serializer.clone(),
        })
    }

    pub fn matches(&self, live: &RecipeMatch) -> bool {
        let Some(result) = Stack::parse(&live.result) else {
            return false;
        };
        self.result.same_item(&result)
            && self.result.count == result.count
            && self.id == live.id
            && self.serializer == live.serializer
    }

    fn fields(&self) -> Option<Compound> {
        let mut grid = Compound::new();
        self.grid.encode(&mut grid)?;
        let mut result = self.result.key.clone();
        result.insert(
            "count".into(),
            Value::Int(i32::try_from(self.result.count).ok()?),
        );
        let mut fields = Compound::from([
            ("version".into(), Value::Int(1)),
            ("grid".into(), Value::Compound(grid)),
            ("result".into(), Value::Compound(result)),
            ("serializer".into(), Value::String(self.serializer.clone())),
        ]);
        if let Some(id) = &self.id {
            fields.insert("id".into(), Value::String(id.clone()));
        }
        Some(fields)
    }

    fn decode(fields: &Compound) -> Option<Self> {
        if fields.get("version") != Some(&Value::Int(1)) {
            return None;
        }
        let (
            Some(Value::Compound(grid)),
            Some(Value::Compound(result)),
            Some(Value::String(serializer)),
        ) = (
            fields.get("grid"),
            fields.get("result"),
            fields.get("serializer"),
        )
        else {
            return None;
        };
        let id = match fields.get("id") {
            None => None,
            Some(Value::String(id)) if !id.is_empty() && id.len() <= 256 => Some(id.clone()),
            _ => return None,
        };
        let recipe = RecipeMatch {
            result: fastnbt::to_bytes(result).ok()?,
            id,
            serializer: serializer.clone(),
        };
        Self::from_live(Pattern::decode(grid)?, &recipe)
    }

    /// This is stored in the Pattern item's mod data, not an arbitrary
    /// unrestricted NBT payload. Every load revalidates bounds and structure.
    pub fn item_data(&self) -> Option<Vec<u8>> {
        let data = fastnbt::to_bytes(&self.fields()?).ok()?;
        (data.len() <= moddedmc_api::interaction::MAX_STACK_DATA).then_some(data)
    }
    pub fn item_stack(&self) -> Option<Vec<u8>> {
        pattern_item(&self.item_data()?)
    }

    pub fn same_recipe(&self, other: &Self) -> bool {
        self.id == other.id
            && self.serializer == other.serializer
            && self.grid.fuzzy == other.grid.fuzzy
            && self.result.same_item(&other.result)
            && self.result.count == other.result.count
            && self
                .grid
                .slots
                .iter()
                .zip(other.grid.slots.iter())
                .all(|(left, right)| match (left, right) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.same_item(b) && a.count == b.count,
                    _ => false,
                })
    }
}

/// A pattern installed in an Autocrafter.
#[derive(Clone, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "at most nine per Autocrafter, moved rarely"
)]
pub enum Installed {
    Crafting(RecipePattern),
    Processing(ProcessingPattern),
    Stonecutter(StonecutterPattern),
    SmithingTable(SmithingPattern),
}

impl Installed {
    /// Decode the card once: the very same layout and original UUID determine
    /// who may supply the running step. An explicit malformed mapping cannot
    /// silently become a legacy layout-only card.
    fn read_card(data: &[u8]) -> Option<(Self, Option<MappingId>)> {
        if data.len() > moddedmc_api::interaction::MAX_STACK_DATA {
            return None;
        }
        let mut fields: Compound = fastnbt::from_bytes(data).ok()?;
        let mapping = fields.remove("mapping");
        let recipe = if fields.contains_key(STONECUTTER) || fields.contains_key(SMITHING_TABLE) {
            Self::decode(&fields)?
        } else if let Some(crafting) = RecipePattern::decode(&fields) {
            Self::Crafting(crafting)
        } else {
            Self::Processing(ProcessingPattern::from_item_fields(&fields)?)
        };
        let id = match mapping {
            None => None,
            Some(Value::Compound(fields)) if fields.len() == 2 => {
                if !matches!(fields.get("type"), Some(Value::String(kind)) if kind == recipe.mapping_type())
                {
                    return None;
                }
                Some(mapping_id(fields.get("id")?)?)
            }
            Some(_) => return None,
        };
        Some((recipe, id))
    }

    const fn mapping_type(&self) -> &'static str {
        match self {
            Self::Crafting(_) => "crafting",
            Self::Processing(_) => PROCESSING,
            Self::Stonecutter(_) => STONECUTTER,
            Self::SmithingTable(_) => "smithing_table",
        }
    }
    /// The Pattern item's mod data.
    pub fn item_data(&self) -> Option<Vec<u8>> {
        match self {
            Self::Crafting(pattern) => pattern.item_data(),
            Self::Processing(pattern) => pattern.item_data(),
            Self::Stonecutter(_) | Self::SmithingTable(_) => {
                let data = fastnbt::to_bytes(&self.fields()?).ok()?;
                (data.len() <= moddedmc_api::interaction::MAX_STACK_DATA).then_some(data)
            }
        }
    }
    /// The original creates a new PatternState on every successful encode, even
    /// when replacing the output with a second mapping of the same recipe.
    pub fn fresh_item_data(&self) -> Option<Vec<u8>> {
        let mut data: Compound = fastnbt::from_bytes(&self.item_data()?).ok()?;
        let mut uuid = rand::random::<[u8; 16]>();
        uuid[6] = (uuid[6] & 0x0f) | 0x40;
        uuid[8] = (uuid[8] & 0x3f) | 0x80;
        data.insert(
            "mapping".into(),
            Value::Compound(Compound::from([
                (
                    "id".into(),
                    Value::IntArray(fastnbt::IntArray::new(
                        uuid.as_chunks::<4>()
                            .0
                            .iter()
                            .map(|v| i32::from_be_bytes(*v))
                            .collect(),
                    )),
                ),
                ("type".into(), Value::String(self.mapping_type().into())),
            ])),
        );
        let encoded = fastnbt::to_bytes(&data).ok()?;
        (encoded.len() <= moddedmc_api::interaction::MAX_STACK_DATA).then_some(encoded)
    }

    pub fn fresh_item_stack(&self) -> Option<Stack> {
        Stack::parse(&pattern_item(&self.fresh_item_data()?)?)
    }
    /// The output shown and requested for this pattern: a processing
    /// pattern's first output.
    pub fn result(&self) -> Option<&Stack> {
        match self {
            Self::Crafting(pattern) => Some(&pattern.result),
            Self::Processing(pattern) => pattern.outputs.iter().flatten().next()?.item(),
            Self::Stonecutter(pattern) => Some(&pattern.output),
            Self::SmithingTable(pattern) => Some(&pattern.result),
        }
    }
    pub(crate) fn result_resource(&self) -> Option<(Resource, u64)> {
        match self {
            Self::Processing(pattern) => pattern.outputs.iter().flatten().next()?.task_amount(),
            _ => {
                let item = self.result()?;
                Some((Resource::Item(item.clone()), u64::from(item.count)))
            }
        }
    }
    pub fn item_stack(&self) -> Option<Vec<u8>> {
        match self {
            Self::Crafting(pattern) => pattern.item_stack(),
            Self::Processing(pattern) => pattern.item_stack(),
            Self::Stonecutter(_) | Self::SmithingTable(_) => pattern_item(&self.item_data()?),
        }
    }
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Crafting(a), Self::Crafting(b)) => a.same_recipe(b),
            (Self::Processing(a), Self::Processing(b)) => a.same_pattern(b),
            (Self::Stonecutter(a), Self::Stonecutter(b)) => a.same(b),
            (Self::SmithingTable(a), Self::SmithingTable(b)) => a.same(b),
            _ => false,
        }
    }
    fn fields(&self) -> Option<Compound> {
        match self {
            Self::Crafting(pattern) => pattern.fields(),
            Self::Stonecutter(pattern) => Some(Compound::from([(
                STONECUTTER.into(),
                Value::Compound(pattern.fields()?),
            )])),
            Self::SmithingTable(pattern) => Some(Compound::from([(
                SMITHING_TABLE.into(),
                Value::Compound(pattern.fields()?),
            )])),
            Self::Processing(pattern) => Some(Compound::from([(
                PROCESSING.into(),
                Value::ByteArray(ByteArray::new(
                    pattern
                        .item_data()?
                        .iter()
                        .map(|&byte| byte as i8)
                        .collect(),
                )),
            )])),
        }
    }
    fn decode(fields: &Compound) -> Option<Self> {
        match (fields.get(STONECUTTER), fields.get(SMITHING_TABLE)) {
            (Some(Value::Compound(state)), None) => {
                return StonecutterPattern::decode(state).map(Self::Stonecutter);
            }
            (None, Some(Value::Compound(state))) => {
                return SmithingPattern::decode(state).map(Self::SmithingTable);
            }
            (None, None) => {}
            _ => return None,
        }
        match fields.get(PROCESSING) {
            Some(Value::ByteArray(data)) => ProcessingPattern::from_item_data(
                &data.iter().map(|&byte| byte as u8).collect::<Vec<_>>(),
            )
            .map(Self::Processing),
            Some(_) => None,
            None => RecipePattern::decode(fields).map(Self::Crafting),
        }
    }
}

/// A real installed item. Its recipe drives planning; the unmodified paid
/// stack drives all inventory, ejection and break paths. Old saves stored
/// recipe fields only, so they keep that representation until physically moved.
#[derive(Clone, Debug)]
pub(crate) struct MappedCard {
    pub recipe: Installed,
    pub mapping: Option<MappingId>,
    stack: Stack,
    legacy: bool,
}

impl std::ops::Deref for MappedCard {
    type Target = Installed;

    fn deref(&self) -> &Self::Target {
        &self.recipe
    }
}

impl MappedCard {
    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        let stack = Stack::parse(bytes)?;
        if stack.id != "refinedstorage:pattern"
            || stack.count != u32::from(crate::release_layouts::PATTERN_SLOT_LIMIT)
        {
            return None;
        }
        let Value::Compound(components) = stack.key.get("components")? else {
            return None;
        };
        let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
            return None;
        };
        let Value::ByteArray(bytes) = custom.get("moddedmc:data")? else {
            return None;
        };
        let data: Vec<_> = bytes.iter().copied().map(i8::cast_unsigned).collect();
        let (recipe, mapping) = Installed::read_card(&data)?;
        Some(Self {
            recipe,
            stack,
            mapping,
            legacy: false,
        })
    }

    fn from_legacy(recipe: Installed) -> Option<Self> {
        let stack = Stack::parse(&recipe.item_stack()?)?;
        Some(Self {
            recipe,
            stack,
            mapping: None,
            legacy: true,
        })
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.stack.raw
    }

    pub(crate) fn same(&self, other: &Self) -> bool {
        if self.legacy && other.legacy {
            self.recipe.same(&other.recipe)
        } else {
            self.stack.same_item(&other.stack)
        }
    }

    fn fields(&self) -> Option<Compound> {
        if self.legacy {
            return self.recipe.fields();
        }
        Some(Compound::from([(
            "card".into(),
            fastnbt::from_bytes(self.bytes()).ok()?,
        )]))
    }

    fn decode(fields: &Compound) -> Option<Self> {
        match fields.get("card") {
            None => Self::from_legacy(Installed::decode(fields)?),
            Some(value @ Value::Compound(_)) => Self::parse(&fastnbt::to_bytes(value).ok()?),
            Some(_) => None,
        }
    }
}

/// An autocrafting key has identity and components, not the job's quantity.
#[derive(Clone, Debug)]
pub enum Resource {
    Item(Stack),
    Fluid(crate::fluid_storage::Resource),
}

impl PartialEq for Resource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Item(left), Self::Item(right)) => left.same_item(right),
            (Self::Fluid(left), Self::Fluid(right)) => left == right,
            _ => false,
        }
    }
}

impl Resource {
    pub(crate) fn item(&self) -> Option<&Stack> {
        match self {
            Self::Item(item) => Some(item),
            Self::Fluid(_) => None,
        }
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Item(item) => item.sort_name(),
            Self::Fluid(fluid) => fluid.id.clone(),
        }
    }

    pub(crate) fn icon(&self, amount: u64) -> Option<Stack> {
        match self {
            Self::Item(item) => Some(item.clone()),
            Self::Fluid(resource) => crate::processing::Sample::Fluid {
                resource: resource.clone(),
                droplets: amount.checked_mul(crate::processing::DROPLETS_PER_MB)?,
            }
            .icon(*crate::RUNTIME.get()?),
        }
    }

    fn encode(&self) -> Value {
        match self {
            Self::Item(item) => Value::Compound(item.key.clone()),
            Self::Fluid(fluid) => Value::Compound(Compound::from([
                ("fluid".into(), Value::String(fluid.id.clone())),
                (
                    "components".into(),
                    Value::Compound(fluid.components.clone()),
                ),
            ])),
        }
    }

    fn decode(value: &Value) -> Option<Self> {
        let Value::Compound(key) = value else {
            return None;
        };
        if let Some(fluid) = key.get("fluid") {
            if key.len() != 2 {
                return None;
            }
            let (Value::String(id), Value::Compound(components)) = (fluid, key.get("components")?)
            else {
                return None;
            };
            let fluid = crate::fluid_storage::Resource {
                id: id.clone(),
                components: components.clone(),
            };
            return fluid.valid().then_some(Self::Fluid(fluid));
        }
        let mut nbt = key.clone();
        nbt.insert("count".into(), Value::Int(1));
        Stack::parse(&fastnbt::to_bytes(&nbt).ok()?).map(Self::Item)
    }
}

#[cfg(test)]
mod resource_tests {
    use super::*;

    #[test]
    fn released_autocrafter_defaults_preserve_native_flag_custody() {
        fn saved(root: &mut Compound) -> &mut Compound {
            let Value::Compound(fields) = root.get_mut(KEY).unwrap() else {
                panic!("autocrafter compound");
            };
            fields
        }

        let mut root = Compound::new();
        Autocrafter::default().encode(&mut root).unwrap();
        for key in ["locked", "wp", "vaum"] {
            saved(&mut root).remove(key);
        }
        let defaults = Autocrafter::decode(&root).unwrap();
        assert!(!defaults.locked && !defaults.was_powered && !defaults.hidden_from_manager);

        // Existing native nonzero-byte behavior, and only visibility treats a
        // malformed value as the released default. Do not coerce lock bits.
        saved(&mut root).insert("locked".into(), Value::Byte(-7));
        saved(&mut root).insert("wp".into(), Value::Byte(2));
        saved(&mut root).insert("vaum".into(), Value::Byte(0));
        let present = Autocrafter::decode(&root).unwrap();
        assert!(present.locked && present.was_powered && present.hidden_from_manager);
        saved(&mut root).insert("vaum".into(), Value::Int(0));
        assert!(!Autocrafter::decode(&root).unwrap().hidden_from_manager);
        for key in ["locked", "wp"] {
            let mut invalid = root.clone();
            saved(&mut invalid).insert(key.into(), Value::Int(0));
            assert!(Autocrafter::decode(&invalid).is_none());
        }

        let mut encoded = Compound::new();
        defaults.encode(&mut encoded).unwrap();
        for (key, value) in [("locked", 0), ("wp", 0), ("vaum", 1)] {
            assert_eq!(saved(&mut encoded).get(key), Some(&Value::Byte(value)));
        }
        present.encode(&mut encoded).unwrap();
        for (key, value) in [("locked", 1), ("wp", 1), ("vaum", 0)] {
            assert_eq!(saved(&mut encoded).get(key), Some(&Value::Byte(value)));
        }

        // The surgical lock writer canonicalizes its own bit, not any other
        // saved configuration or unrelated root field.
        root.insert("unrelated".into(), Value::Int(42));
        let raw = fastnbt::to_bytes(&root).unwrap();
        let changed = with_lock(&raw, true).unwrap();
        saved(&mut root).insert("locked".into(), Value::Byte(1));
        assert_eq!(fastnbt::from_bytes::<Compound>(&changed).unwrap(), root);
        assert_eq!(with_lock(&changed, true).unwrap(), changed);
    }

    #[test]
    fn pending_sink_ids_roundtrip_western_and_eastern_machines() {
        let west = crate::sink_id(moddedmc_api::Pos {
            x: -1,
            y: 150,
            z: 0,
        });
        let east = crate::sink_id(moddedmc_api::Pos { x: 1, y: 150, z: 0 });
        assert!(matches!(encode_sink_id(west), Value::Long(value) if value < 0));
        assert!(matches!(encode_sink_id(east), Value::Long(value) if value >= 0));
        assert_eq!(decode_sink_id(&encode_sink_id(west)), Some(west));
        assert_eq!(decode_sink_id(&encode_sink_id(east)), Some(east));
        assert_eq!(decode_sink_id(&Value::Int(-1)), None);
    }

    #[test]
    fn separately_encoded_cards_keep_distinct_v4_mapping_ids_and_paid_slots() {
        let check = || -> Option<()> {
            let recipe = super::Installed::Stonecutter(super::StonecutterPattern {
                input: Stack::of("minecraft:stone")?,
                output: Stack::of("minecraft:stone_slab")?,
            });
            let mapping = |bytes: &[u8]| {
                let root: Compound = fastnbt::from_bytes(bytes).ok()?;
                let Value::Compound(state) = root.get("mapping")? else {
                    return None;
                };
                assert_eq!(
                    state.get("type"),
                    Some(&Value::String("stonecutter".into()))
                );
                let Value::IntArray(id) = state.get("id")? else {
                    return None;
                };
                let bytes: Vec<_> = id.iter().flat_map(|x| x.to_be_bytes()).collect();
                assert_eq!(bytes.len(), 16);
                assert_eq!(bytes[6] >> 4, 4);
                assert_eq!(bytes[8] >> 6, 2);
                Some(bytes)
            };
            let a = recipe.fresh_item_data()?;
            let b = recipe.fresh_item_data()?;
            assert_ne!(mapping(&a)?, mapping(&b)?);
            let a = super::MappedCard::parse(&super::pattern_item(&a)?)?;
            let b = super::MappedCard::parse(&super::pattern_item(&b)?)?;
            assert!(a.recipe.same(&b.recipe));
            assert_ne!(a.mapping?, b.mapping?);
            assert!(!a.same(&b));
            let mut state = super::Autocrafter::default();
            assert!(state.install(a.clone()));
            assert!(state.install(b.clone()));
            let mut root = Compound::new();
            state.encode(&mut root)?;
            let mut reloaded = super::Autocrafter::decode(&root)?;
            assert!(reloaded.eject(1)?.same(&b));
            assert!(reloaded.eject(0)?.same(&a));
            Some(())
        };
        assert!(check().is_some());
    }

    #[test]
    fn running_pattern_mapping_survives_reload_and_only_missing_means_legacy()
    -> Result<(), &'static str> {
        let key = Resource::Item(Stack::of("minecraft:oak_log").ok_or("log")?);
        let result = Resource::Item(Stack::of("minecraft:oak_planks").ok_or("planks")?);
        let id = [-17, 1, 2, i32::MAX];
        let layout = Layout {
            ingredients: vec![Ingredient {
                amount: 1,
                inputs: vec![key],
            }],
            outputs: vec![(result.clone(), 4)],
            byproducts: Vec::new(),
            external: false,
        };
        let task = Task {
            resource: result,
            amount: 4,
            id: 1,
            started: 1,
            completed_weight: 0,
            initial_requirements: List::default(),
            internal: List::default(),
            state: TaskState::Running,
            cancelled: false,
            measured_chain: false,
            guarded_items: true,
            guarded_counted_items: false,
            patterns: vec![TaskPattern {
                mapping: Some(id),
                layout,
                root: true,
                ingredients: Default::default(),
                progress: Progress::Internal {
                    original: 1,
                    remaining: 1,
                },
            }],
        };
        let mut saved = encode_task(&task).ok_or("saved task")?;
        let mapped = decode_task(&saved).ok_or("mapped")?;
        assert_eq!(mapped.patterns[0].mapping, Some(id));
        assert!(mapped.guarded_items);
        assert!(!mapped.guarded_counted_items);
        let mut counted = task.clone();
        counted.guarded_counted_items = true;
        let mut counted = encode_task(&counted).ok_or("counted saved")?;
        assert!(
            decode_task(&counted)
                .ok_or("counted restored")?
                .guarded_counted_items
        );
        let Value::Compound(fields) = &mut counted else {
            return Err("counted fields");
        };
        fields.remove("guardedItems");
        assert!(decode_task(&counted).is_none());
        let Value::Compound(fields) = &mut saved else {
            return Err("saved fields");
        };
        assert!(!fields.contains_key("guardedCountedItems"));
        fields.insert("guardedCountedItems".into(), Value::Byte(0));
        assert!(
            !decode_task(&saved)
                .ok_or("explicit false counted flag")?
                .guarded_counted_items
        );
        let Value::Compound(fields) = &mut saved else {
            return Err("saved fields");
        };
        fields.insert("guardedCountedItems".into(), Value::Byte(2));
        assert!(decode_task(&saved).is_none());
        let Value::Compound(fields) = &mut saved else {
            return Err("saved fields");
        };
        fields.insert(
            "guardedCountedItems".into(),
            Value::String("invalid".into()),
        );
        assert!(decode_task(&saved).is_none());
        let Value::Compound(fields) = &mut saved else {
            return Err("saved fields");
        };
        fields.remove("guardedCountedItems");
        fields.insert("guardedItems".into(), Value::String("invalid".into()));
        assert!(decode_task(&saved).is_none());
        let Value::Compound(fields) = &mut saved else {
            return Err("saved fields");
        };
        fields.remove("guardedItems");
        assert!(
            !decode_task(&saved)
                .ok_or("legacy guarded flag")?
                .guarded_items
        );
        let change = |value: &mut Value, replacement: Option<Value>| -> Option<()> {
            let Value::Compound(root) = value else {
                return None;
            };
            let Value::List(rows) = root.get_mut("patterns")? else {
                return None;
            };
            let Value::Compound(row) = rows.first_mut()? else {
                return None;
            };
            row.remove("patternId");
            if let Some(new) = replacement {
                row.insert("patternId".into(), new);
            }
            Some(())
        };
        change(
            &mut saved,
            Some(Value::IntArray(fastnbt::IntArray::new(vec![2]))),
        )
        .ok_or("bad id")?;
        assert!(decode_task(&saved).is_none());
        change(&mut saved, None).ok_or("legacy")?;
        assert_eq!(
            decode_task(&saved).ok_or("loaded legacy task")?.patterns[0].mapping,
            None
        );
        Ok(())
    }

    #[test]
    fn same_fluid_id_with_different_components_stays_a_distinct_task_key() {
        let key = |potion: &str| {
            Resource::Fluid(crate::fluid_storage::Resource {
                id: "create:potion".into(),
                components: Compound::from([(
                    "minecraft:potion_contents".into(),
                    Value::Compound(Compound::from([(
                        "potion".into(),
                        Value::String(potion.into()),
                    )])),
                )]),
            })
        };
        let awkward = key("minecraft:awkward");
        let thick = key("minecraft:thick");
        assert_ne!(awkward, thick);
        assert_eq!(Resource::decode(&awkward.encode()), Some(awkward.clone()));
        assert_ne!(Resource::decode(&awkward.encode()), Some(thick));
        assert_ne!(
            awkward,
            Resource::Item(Stack::of("minecraft:potion").unwrap())
        );
    }
}

/// `LockMode`: when an Autocrafter refuses further iterations of external
/// patterns. The position in `ALL` is the `LockModeSettings` id it saves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LockMode {
    #[default]
    Never,
    UntilRedstonePulseReceived,
    UntilConnectedMachineIsEmpty,
    UntilAllOutputsAreReceived,
    UntilHighRedstoneSignal,
    UntilLowRedstoneSignal,
}

impl LockMode {
    pub const ALL: [Self; 6] = [
        Self::Never,
        Self::UntilRedstonePulseReceived,
        Self::UntilConnectedMachineIsEmpty,
        Self::UntilAllOutputsAreReceived,
        Self::UntilHighRedstoneSignal,
        Self::UntilLowRedstoneSignal,
    ];
    fn id(self) -> usize {
        Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0)
    }
    /// Unknown ids read as `Never`, as `LockModeSettings.getLockMode` does.
    fn from_id(id: i32) -> Self {
        usize::try_from(id)
            .ok()
            .and_then(|id| Self::ALL.get(id))
            .copied()
            .unwrap_or_default()
    }
    pub fn toggle(self) -> Self {
        Self::ALL[(self.id() + 1) % Self::ALL.len()]
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Never => "Never",
            Self::UntilRedstonePulseReceived => "Lock until redstone pulse is received",
            Self::UntilConnectedMachineIsEmpty => "Lock until connected machine is empty",
            Self::UntilAllOutputsAreReceived => "Lock until all outputs are received",
            Self::UntilHighRedstoneSignal => "Lock until high redstone signal",
            Self::UntilLowRedstoneSignal => "Lock until low redstone signal",
        }
    }
}

/// Replace only the released machine lock bit, retaining the other provider's
/// exact pattern, task and configuration payload.
pub(crate) fn with_lock(raw: &[u8], locked: bool) -> Option<Vec<u8>> {
    let mut root: Compound = fastnbt::from_bytes(raw).ok()?;
    let Value::Compound(saved) = root.get_mut(KEY)? else {
        return None;
    };
    if saved.get(saved_state::LOCKED_KEY) == Some(&Value::Byte(i8::from(locked))) {
        return Some(raw.to_vec());
    }
    saved_state::set_locked(saved, locked);
    fastnbt::to_bytes(&root).ok()
}

pub fn from_nbt(nbt: &[u8]) -> Option<Autocrafter> {
    Autocrafter::decode(&fastnbt::from_bytes(nbt).ok()?)
}

/// The Autocrafter's installed patterns and the tasks it owns, saved with it
/// like the source's `tasks` tag.
#[derive(Clone, Debug, Default)]
pub struct Autocrafter {
    pub patterns: Vec<MappedCard>,
    pub(crate) pattern_slots: Vec<u8>,
    pub(crate) hidden_from_manager: bool,
    pub(crate) priority: i32,
    pub tasks: Vec<Task<Resource>>,
    pub redstone: Redstone,
    pub lock_mode: LockMode,
    pub locked: bool,
    pub was_powered: bool,
    pub upgrades: Vec<Stack>,
}

impl Autocrafter {
    pub fn speed_upgrades(&self) -> u8 {
        self.upgrades.len() as u8
    }

    pub fn install_upgrade(&mut self, item: &Stack) -> bool {
        if item.id != SPEED_UPGRADE || self.speed_upgrades() >= MAX_SPEED_UPGRADES {
            return false;
        }
        let Some(item) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.upgrades.push(item);
        true
    }

    /// `getTickRate`: ticks between steps of this Autocrafter's patterns.
    pub fn tick_rate(&self) -> u64 {
        match self.speed_upgrades() {
            0 => 10,
            1 => 8,
            2 => 6,
            3 => 4,
            _ => 2,
        }
    }
    /// `getSteps`: how many times a pattern steps when it may.
    pub fn steps(&self) -> u32 {
        u32::from(self.speed_upgrades().min(MAX_SPEED_UPGRADES)) + 1
    }
    pub fn enabled(&self, powered: bool) -> bool {
        self.redstone.active(powered)
    }
    /// `setLockMode`.
    pub fn set_lock_mode(&mut self, mode: LockMode) {
        self.lock_mode = mode;
        self.locked = false;
        self.was_powered = false;
    }
    /// `updateLocked`, every tick. `machine_empty` is `None` without a sink.
    /// True when the saved lock state changed.
    pub fn update_locked(
        &mut self,
        powered: bool,
        machine_empty: impl FnOnce() -> Option<bool>,
    ) -> bool {
        let before = (self.locked, self.was_powered);
        self.locked = match self.lock_mode {
            LockMode::Never => false,
            // `isLockedInPulseMode`: unlocks on the falling edge.
            LockMode::UntilRedstonePulseReceived => {
                if powered {
                    self.was_powered = true;
                    self.locked
                } else if self.was_powered {
                    self.was_powered = false;
                    false
                } else {
                    self.locked
                }
            }
            LockMode::UntilConnectedMachineIsEmpty => machine_empty() == Some(false),
            LockMode::UntilAllOutputsAreReceived => self.locked,
            LockMode::UntilHighRedstoneSignal => !powered,
            LockMode::UntilLowRedstoneSignal => powered,
        };
        before != (self.locked, self.was_powered)
    }
    /// `updateLockedAfterAccept`, after a real insert into the sink was accepted.
    pub fn accepted(&mut self, machine_empty: impl FnOnce() -> Option<bool>) -> bool {
        let before = self.locked;
        match self.lock_mode {
            LockMode::UntilConnectedMachineIsEmpty => {
                self.locked = machine_empty() == Some(false);
            }
            LockMode::UntilRedstonePulseReceived | LockMode::UntilAllOutputsAreReceived => {
                self.locked = true;
            }
            _ => {}
        }
        before != self.locked
    }
    /// `receivedExternalIteration`.
    pub fn received(&mut self) -> bool {
        let unlock = self.lock_mode == LockMode::UntilAllOutputsAreReceived && self.locked;
        if unlock {
            self.locked = false;
        }
        unlock
    }
    /// Same patterns and settings, ignoring tasks and lock state, which change
    /// as tasks run. Patterns compare decoded: their saved bytes are not stable.
    pub fn same_settings(&self, other: &Self) -> bool {
        self.redstone == other.redstone
            && self.lock_mode == other.lock_mode
            && self.upgrades.len() == other.upgrades.len()
            && self
                .upgrades
                .iter()
                .zip(&other.upgrades)
                .all(|(a, b)| a.same_item(b))
            && self.priority == other.priority
            && self.hidden_from_manager == other.hidden_from_manager
            && self.pattern_slots == other.pattern_slots
            && self.patterns.len() == other.patterns.len()
            && self
                .patterns
                .iter()
                .zip(&other.patterns)
                .all(|(a, b)| a.same(b))
    }
    pub fn install(&mut self, pattern: MappedCard) -> bool {
        if self.patterns.len() >= MAX_PATTERNS {
            return false;
        }
        let Some(slot) = (0..MAX_PATTERNS as u8).find(|slot| !self.pattern_slots.contains(slot))
        else {
            return false;
        };
        let index = self.pattern_slots.partition_point(|&other| other < slot);
        self.pattern_slots.insert(index, slot);
        self.patterns.insert(index, pattern);
        true
    }
    /// Running tasks keep their own copy of each layout, so a pattern can
    /// always be taken out.
    pub fn eject(&mut self, index: usize) -> Option<MappedCard> {
        if index >= self.patterns.len() {
            return None;
        }
        self.pattern_slots.remove(index);
        Some(self.patterns.remove(index))
    }

    pub(crate) fn replace_patterns(&mut self, slots: [Option<MappedCard>; MAX_PATTERNS]) {
        let mut found = Vec::new();
        let mut indexes = Vec::new();
        for (slot, pattern) in slots.into_iter().enumerate() {
            let Some(pattern) = pattern else {
                continue;
            };
            found.push(pattern);
            indexes.push(slot as u8);
        }
        self.patterns = found;
        self.pattern_slots = indexes;
    }

    pub fn add_task(&mut self, mut task: Task<Resource>) -> bool {
        if self.tasks.len() >= MAX_TASKS {
            return false;
        }
        task.measured_chain = task.patterns.iter().any(|p| !p.layout.external)
            && crate::fluid_processing::uses_fluid(&task);
        self.tasks.push(task);
        true
    }
    pub fn tasks_for(&self, resource: &Resource) -> usize {
        self.tasks
            .iter()
            .filter(|task| &task.resource == resource)
            .count()
    }
    /// Cancels the newest task for a resource; it returns its internal storage.
    pub fn cancel_newest(&mut self, resource: &Resource) -> bool {
        let Some(task) = self
            .tasks
            .iter_mut()
            .rev()
            .find(|task| !task.cancelled && &task.resource == resource)
        else {
            return false;
        };
        task.cancel();
        true
    }
    /// Source configuration changes priority only when the card includes it.
    /// Use after the full saved configuration decoder has validated the image.
    pub(crate) fn explicit_configuration_priority(root: &Compound) -> Option<i32> {
        let Value::Compound(saved) = root.get(KEY)? else {
            return None;
        };
        let Value::Int(priority) = saved.get("pri")? else {
            return None;
        };
        Some(*priority)
    }

    pub fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let redstone = match saved.get("needsSignal") {
            None => Redstone::Ignore,
            Some(Value::Byte(enabled)) => Redstone::from_id(*enabled)?,
            _ => return None,
        };
        let (patterns, tasks) = match (saved.get("version"), saved.get("patterns")) {
            // Version 1 queued plain repeat counts; those requests are not tasks.
            (Some(Value::Int(1)), _) => {
                let Some(Value::List(jobs)) = saved.get("jobs") else {
                    return None;
                };
                let mut patterns = Vec::with_capacity(jobs.len());
                for job in jobs {
                    let Value::Compound(fields) = job else {
                        return None;
                    };
                    let Some(Value::Compound(pattern)) = fields.get("pattern") else {
                        return None;
                    };
                    patterns.push(MappedCard::from_legacy(Installed::Crafting(
                        RecipePattern::decode(pattern)?,
                    ))?);
                }
                (patterns, Vec::new())
            }
            (Some(Value::Int(VERSION)), Some(Value::List(entries))) => {
                let mut patterns = Vec::with_capacity(entries.len());
                for entry in entries {
                    let Value::Compound(pattern) = entry else {
                        return None;
                    };
                    patterns.push(MappedCard::decode(pattern)?);
                }
                let Some(Value::List(saved_tasks)) = saved.get("tasks") else {
                    return None;
                };
                if saved_tasks.len() > MAX_TASKS {
                    return None;
                }
                let tasks = saved_tasks
                    .iter()
                    .map(decode_task)
                    .collect::<Option<Vec<_>>>()?;
                (patterns, tasks)
            }
            _ => return None,
        };
        let lock_mode = match saved.get("lm") {
            None => LockMode::Never,
            Some(Value::Int(id)) => LockMode::from_id(*id),
            _ => return None,
        };
        let legacy_count = match saved.get("speedUpgrades") {
            None => None,
            Some(Value::Byte(count)) => u8::try_from(*count)
                .ok()
                .filter(|count| *count <= MAX_SPEED_UPGRADES)
                .map(Some)?,
            _ => return None,
        };
        let upgrades = match saved.get("upgrades") {
            None => (0..legacy_count.unwrap_or(0))
                .map(|_| Stack::of(SPEED_UPGRADE))
                .collect::<Option<Vec<_>>>()?,
            Some(Value::List(items)) if items.len() <= usize::from(MAX_SPEED_UPGRADES) => {
                let upgrades = items
                    .iter()
                    .map(crate::upgrade::decode_installed)
                    .collect::<Option<Vec<_>>>()?;
                if upgrades.iter().any(|item| item.id != SPEED_UPGRADE)
                    || legacy_count.is_some_and(|count| usize::from(count) != upgrades.len())
                {
                    return None;
                }
                upgrades
            }
            _ => return None,
        };
        let mut state = Self {
            patterns: Vec::new(),
            pattern_slots: Vec::new(),
            priority: match saved.get("pri") {
                None => 0,
                Some(Value::Int(priority)) => *priority,
                _ => return None,
            },
            hidden_from_manager: !saved_configuration::read_visible(saved),
            tasks,
            redstone,
            lock_mode,
            locked: saved_state::read_locked(saved)?,
            was_powered: saved_state::read_was_powered(saved)?,
            upgrades,
        };
        if patterns.len() > MAX_PATTERNS || !patterns.into_iter().all(|p| state.install(p)) {
            return None;
        }
        if let Some(value) = saved.get("patternSlots") {
            let Value::ByteArray(slots) = value else {
                return None;
            };
            let slots: Vec<_> = slots.iter().copied().map(i8::cast_unsigned).collect();
            if slots.len() != state.patterns.len()
                || slots.iter().any(|&slot| usize::from(slot) >= MAX_PATTERNS)
                || slots.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return None;
            }
            state.pattern_slots = slots;
        }
        Some(state)
    }
    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.patterns.len() > MAX_PATTERNS
            || self.tasks.len() > MAX_TASKS
            || self.upgrades.len() > usize::from(MAX_SPEED_UPGRADES)
            || self
                .upgrades
                .iter()
                .any(|item| item.id != SPEED_UPGRADE || item.count != 1)
        {
            return None;
        }
        let patterns = self
            .patterns
            .iter()
            .map(|pattern| pattern.fields().map(Value::Compound))
            .collect::<Option<Vec<_>>>()?;
        let tasks = self
            .tasks
            .iter()
            .map(encode_task)
            .collect::<Option<Vec<_>>>()?;
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("version".into(), Value::Int(VERSION)),
                ("needsSignal".into(), Value::Byte(self.redstone.id())),
                ("pri".into(), Value::Int(self.priority)),
                ("patterns".into(), Value::List(patterns)),
                (
                    "patternSlots".into(),
                    Value::ByteArray(ByteArray::new(
                        self.pattern_slots
                            .iter()
                            .copied()
                            .map(u8::cast_signed)
                            .collect(),
                    )),
                ),
                (
                    saved_configuration::VISIBLE_KEY.into(),
                    Value::Byte(i8::from(!self.hidden_from_manager)),
                ),
                ("tasks".into(), Value::List(tasks)),
                ("lm".into(), Value::Int(self.lock_mode.id() as i32)),
                (
                    saved_state::LOCKED_KEY.into(),
                    Value::Byte(i8::from(self.locked)),
                ),
                (
                    saved_state::WAS_POWERED_KEY.into(),
                    Value::Byte(i8::from(self.was_powered)),
                ),
                (
                    "speedUpgrades".into(),
                    Value::Byte(i8::try_from(self.speed_upgrades()).ok()?),
                ),
                (
                    "upgrades".into(),
                    Value::List(
                        self.upgrades
                            .iter()
                            .map(crate::upgrade::encode_installed)
                            .collect(),
                    ),
                ),
            ])),
        );
        Some(())
    }
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

/// A fresh `TaskId`, unique across the server's tasks and saved as a Long.
pub fn new_task_id() -> u64 {
    static NEXT: LazyLock<AtomicU64> =
        LazyLock::new(|| AtomicU64::new(now_millis().wrapping_mul(1_000_003)));
    NEXT.fetch_add(1, Ordering::Relaxed) & i64::MAX.unsigned_abs()
}

// Sink IDs are opaque coordinate bits, not nonnegative amounts. NBT longs
// are signed; retain the whole bit pattern so a western machine can advance.
fn encode_sink_id(value: u64) -> Value {
    Value::Long(i64::from_ne_bytes(value.to_ne_bytes()))
}

fn decode_sink_id(value: &Value) -> Option<u64> {
    match value {
        Value::Long(value) => Some(u64::from_ne_bytes(value.to_ne_bytes())),
        _ => None,
    }
}

fn long(value: u64) -> Option<Value> {
    i64::try_from(value).ok().map(Value::Long)
}
fn get_long(fields: &Compound, key: &str) -> Option<u64> {
    match fields.get(key)? {
        Value::Long(value) => u64::try_from(*value).ok(),
        _ => None,
    }
}
fn get_flag(fields: &Compound, key: &str) -> Option<bool> {
    match fields.get(key)? {
        Value::Byte(flag) => Some(*flag != 0),
        _ => None,
    }
}
fn compound(value: &Value) -> Option<&Compound> {
    match value {
        Value::Compound(fields) => Some(fields),
        _ => None,
    }
}
fn entries<'a>(fields: &'a Compound, key: &str) -> Option<&'a [Value]> {
    match fields.get(key)? {
        Value::List(values) if values.len() <= MAX_ENTRIES => Some(values),
        _ => None,
    }
}

fn encode_list(list: &List<Resource>) -> Option<Value> {
    list.entries()
        .iter()
        .map(|(item, amount)| {
            Some(Value::Compound(Compound::from([
                ("item".into(), item.encode()),
                ("amount".into(), long(*amount)?),
            ])))
        })
        .collect::<Option<Vec<_>>>()
        .map(Value::List)
}
fn decode_list(fields: &Compound, key: &str) -> Option<List<Resource>> {
    entries(fields, key)?
        .iter()
        .map(|entry| {
            let entry = compound(entry)?;
            // Spent ingredient choices stay at zero, as in the source map.
            let amount = get_long(entry, "amount")?;
            Some((Resource::decode(entry.get("item")?)?, amount))
        })
        .collect::<Option<Vec<_>>>()
        .map(|pairs| pairs.into_iter().collect())
}

fn encode_layout(layout: &Layout<Resource>) -> Option<Value> {
    let ingredients = layout
        .ingredients
        .iter()
        .map(|ingredient| {
            Some(Value::Compound(Compound::from([
                ("amount".into(), long(ingredient.amount)?),
                (
                    "inputs".into(),
                    Value::List(ingredient.inputs.iter().map(Resource::encode).collect()),
                ),
            ])))
        })
        .collect::<Option<Vec<_>>>()?;
    let outputs: List<Resource> = layout.outputs.iter().cloned().collect();
    let byproducts: List<Resource> = layout.byproducts.iter().cloned().collect();
    Some(Value::Compound(Compound::from([
        ("ingredients".into(), Value::List(ingredients)),
        ("outputs".into(), encode_list(&outputs)?),
        ("byproducts".into(), encode_list(&byproducts)?),
        ("external".into(), Value::Byte(i8::from(layout.external))),
    ])))
}
fn decode_layout(fields: &Compound) -> Option<Layout<Resource>> {
    let ingredients = entries(fields, "ingredients")?
        .iter()
        .map(|entry| {
            let entry = compound(entry)?;
            let inputs = entries(entry, "inputs")?
                .iter()
                .map(Resource::decode)
                .collect::<Option<Vec<_>>>()?;
            Some(Ingredient {
                amount: get_long(entry, "amount").filter(|amount| *amount > 0)?,
                inputs: (!inputs.is_empty()).then_some(inputs)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let outputs = decode_list(fields, "outputs")?.entries().to_vec();
    if ingredients.is_empty() || outputs.is_empty() {
        return None;
    }
    Some(Layout {
        ingredients,
        outputs,
        byproducts: decode_list(fields, "byproducts")?.entries().to_vec(),
        external: get_flag(fields, "external")?,
    })
}

fn mapping_id(value: &Value) -> Option<MappingId> {
    let Value::IntArray(id) = value else {
        return None;
    };
    id.as_ref().try_into().ok()
}

fn encode_task(task: &Task<Resource>) -> Option<Value> {
    let patterns = task
        .patterns
        .iter()
        .map(|pattern| {
            let ingredients = pattern
                .ingredients
                .iter()
                .map(|(index, used)| {
                    Some(Value::Compound(Compound::from([
                        ("index".into(), Value::Int(i32::try_from(*index).ok()?)),
                        ("resources".into(), encode_list(used)?),
                    ])))
                })
                .collect::<Option<Vec<_>>>()?;
            let mut progress = match &pattern.progress {
                Progress::Internal {
                    original,
                    remaining,
                } => Compound::from([
                    ("original".into(), long(*original)?),
                    ("remaining".into(), long(*remaining)?),
                ]),
                Progress::External(state) => Compound::from([
                    ("expected".into(), encode_list(&state.expected_outputs)?),
                    ("original".into(), long(state.original_iterations)?),
                    ("toSend".into(), long(state.iterations_to_send)?),
                    ("received".into(), long(state.iterations_received)?),
                    (
                        "interceptedAnything".into(),
                        Value::Byte(i8::from(state.intercepted_anything)),
                    ),
                    (
                        "interceptedIteration".into(),
                        Value::Byte(i8::from(state.intercepted_iteration)),
                    ),
                    (
                        "lastSinkResult".into(),
                        Value::Byte(state.last_sink_result.map_or(-1, sink_result_id)),
                    ),
                    (
                        "pendingSinks".into(),
                        Value::List(
                            state
                                .pending_sinks
                                .iter()
                                .copied()
                                .map(encode_sink_id)
                                .collect(),
                        ),
                    ),
                    (
                        "sinkIndex".into(),
                        Value::Int(i32::try_from(state.sink_index).ok()?),
                    ),
                    ("simulated".into(), encode_list(&state.simulated_inputs)?),
                ]),
            };
            if let Progress::External(state) = &pattern.progress
                && let Some(details) = &state.last_sink_details
            {
                progress.insert(
                    "lastSinkDetails".into(),
                    Value::Compound(Compound::from([
                        ("name".into(), Value::String(details.name.clone())),
                        ("stack".into(), details.stack.encode()),
                    ])),
                );
            }
            let mut saved = Compound::from([
                ("layout".into(), encode_layout(&pattern.layout)?),
                ("root".into(), Value::Byte(i8::from(pattern.root))),
                ("ingredients".into(), Value::List(ingredients)),
                ("progress".into(), Value::Compound(progress)),
            ]);
            if let Some(id) = pattern.mapping {
                saved.insert(
                    "patternId".into(),
                    Value::IntArray(fastnbt::IntArray::new(id.to_vec())),
                );
            }
            Some(Value::Compound(saved))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut fields = Compound::from([
        ("resource".into(), task.resource.encode()),
        ("amount".into(), long(task.amount)?),
        ("patterns".into(), Value::List(patterns)),
        ("initial".into(), encode_list(&task.initial_requirements)?),
        ("internal".into(), encode_list(&task.internal)?),
        ("state".into(), Value::Byte(task_state_id(task.state))),
        ("cancelled".into(), Value::Byte(i8::from(task.cancelled))),
        ("id".into(), long(task.id)?),
        ("started".into(), long(task.started)?),
        ("completedWeight".into(), long(task.completed_weight)?),
    ]);
    if task.measured_chain {
        fields.insert("measuredChain".into(), Value::Byte(1));
    }
    if task.guarded_items {
        fields.insert("guardedItems".into(), Value::Byte(1));
    }
    if task.guarded_counted_items {
        if !task.guarded_items {
            return None;
        }
        fields.insert("guardedCountedItems".into(), Value::Byte(1));
    }
    Some(Value::Compound(fields))
}

fn decode_task(value: &Value) -> Option<Task<Resource>> {
    let fields = compound(value)?;
    let patterns = entries(fields, "patterns")?
        .iter()
        .map(|entry| {
            let entry = compound(entry)?;
            let layout = decode_layout(compound(entry.get("layout")?)?)?;
            let mut ingredients = std::collections::BTreeMap::new();
            for used in entries(entry, "ingredients")? {
                let used = compound(used)?;
                let Value::Int(index) = used.get("index")? else {
                    return None;
                };
                let index = usize::try_from(*index)
                    .ok()
                    .filter(|index| *index < layout.ingredients.len())?;
                ingredients.insert(index, decode_list(used, "resources")?);
            }
            let progress = compound(entry.get("progress")?)?;
            let saved_simulated = progress.contains_key("simulated");
            let progress = if layout.external {
                let Value::Byte(last) = progress.get("lastSinkResult")? else {
                    return None;
                };
                let Value::Int(sink_index) = progress.get("sinkIndex")? else {
                    return None;
                };
                Progress::External(External {
                    expected_outputs: decode_list(progress, "expected")?,
                    original_iterations: get_long(progress, "original")?,
                    iterations_to_send: get_long(progress, "toSend")?,
                    iterations_received: get_long(progress, "received")?,
                    intercepted_anything: get_flag(progress, "interceptedAnything")?,
                    intercepted_iteration: get_flag(progress, "interceptedIteration")?,
                    last_sink_result: match *last {
                        -1 => None,
                        id => Some(sink_result(id)?),
                    },
                    last_sink_details: match progress.get("lastSinkDetails") {
                        None => None,
                        Some(details) => {
                            let details = compound(details)?;
                            let Value::String(name) = details.get("name")? else {
                                return None;
                            };
                            Some(SinkDetails {
                                name: name.clone(),
                                stack: Resource::decode(details.get("stack")?)?,
                            })
                        }
                    },
                    pending_sinks: entries(progress, "pendingSinks")?
                        .iter()
                        .map(decode_sink_id)
                        .collect::<Option<std::collections::VecDeque<_>>>()?,
                    sink_index: usize::try_from(*sink_index).ok()?,
                    simulated_inputs: if progress.contains_key("simulated") {
                        decode_list(progress, "simulated")?
                    } else {
                        List::default()
                    },
                })
            } else {
                Progress::Internal {
                    original: get_long(progress, "original")?,
                    remaining: get_long(progress, "remaining")?,
                }
            };
            let mut pattern = TaskPattern {
                mapping: match entry.get("patternId") {
                    Some(id) => Some(mapping_id(id)?),
                    None => None,
                },
                layout,
                root: get_flag(entry, "root")?,
                ingredients,
                progress,
            };
            // Saved before the monitor: the next iteration's inputs stand in.
            if !saved_simulated {
                let simulated = pattern.iteration_inputs(false).unwrap_or_default();
                if let Progress::External(state) = &mut pattern.progress {
                    state.simulated_inputs = simulated;
                }
            }
            Some(pattern)
        })
        .collect::<Option<Vec<_>>>()?;
    let Value::Byte(state) = fields.get("state")? else {
        return None;
    };
    let guarded_items = fields.get("guardedItems").is_some() && get_flag(fields, "guardedItems")?;
    let guarded_counted_items = match fields.get("guardedCountedItems") {
        None | Some(Value::Byte(0)) => false,
        Some(Value::Byte(1)) if guarded_items => true,
        _ => return None,
    };
    Some(Task {
        resource: Resource::decode(fields.get("resource")?)?,
        amount: get_long(fields, "amount")?,
        patterns,
        initial_requirements: decode_list(fields, "initial")?,
        internal: decode_list(fields, "internal")?,
        state: task_state(*state)?,
        cancelled: get_flag(fields, "cancelled")?,
        measured_chain: fields.get("measuredChain").is_some() && get_flag(fields, "measuredChain")?,
        guarded_items,
        guarded_counted_items,
        id: get_long(fields, "id").unwrap_or_else(new_task_id),
        started: get_long(fields, "started").unwrap_or_else(now_millis),
        completed_weight: get_long(fields, "completedWeight").unwrap_or(0),
    })
}

const TASK_STATES: [TaskState; 5] = [
    TaskState::Ready,
    TaskState::ExtractingInitialResources,
    TaskState::Running,
    TaskState::ReturningInternalStorage,
    TaskState::Completed,
];
fn task_state_id(state: TaskState) -> i8 {
    TASK_STATES
        .iter()
        .position(|saved| *saved == state)
        .and_then(|index| i8::try_from(index).ok())
        .unwrap_or(0)
}
fn task_state(id: i8) -> Option<TaskState> {
    TASK_STATES.get(usize::try_from(id).ok()?).copied()
}
const SINK_RESULTS: [SinkResult; 4] = [
    SinkResult::Accepted,
    SinkResult::Rejected,
    SinkResult::Skipped,
    SinkResult::Locked,
];
fn sink_result_id(result: SinkResult) -> i8 {
    SINK_RESULTS
        .iter()
        .position(|saved| *saved == result)
        .and_then(|index| i8::try_from(index).ok())
        .unwrap_or(0)
}
fn sink_result(id: i8) -> Option<SinkResult> {
    SINK_RESULTS.get(usize::try_from(id).ok()?).copied()
}

pub fn load(world: World<'_>, site: Pos) -> Option<Autocrafter> {
    from_nbt(&world.entity_snapshot(site)?.nbt)
}
pub fn update<T>(
    world: World<'_>,
    site: Pos,
    mutate: impl FnOnce(&mut Autocrafter) -> Option<T>,
) -> Option<T> {
    let (snapshot, bytes, out) = prepare_update(world, site, mutate)?;
    world.compare_entity(site, &snapshot, &bytes).then_some(out)
}

pub fn prepare_update<T>(
    world: World<'_>,
    site: Pos,
    mutate: impl FnOnce(&mut Autocrafter) -> Option<T>,
) -> Option<(EntitySnapshot, Vec<u8>, T)> {
    let snapshot = world.entity_snapshot(site)?;
    let mut root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut autocrafter = Autocrafter::decode(&root)?;
    let out = mutate(&mut autocrafter)?;
    autocrafter.encode(&mut root)?;
    let bytes = fastnbt::to_bytes(&root).ok()?;
    Some((snapshot, bytes, out))
}
