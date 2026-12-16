//! Slot types from `data/<ns>/curios/{slots,entities}`, merged like `CuriosSlotResources`.

use std::collections::{BTreeMap, BTreeSet};

use moddedmc_api::{resources::Resources, tags::Tags};
use serde::Deserialize;
use serde_json::Value;

const PLAYER: &str = "minecraft:player";
const DEFAULT_ORDER: i32 = 1000;
const TAG_VALIDATOR: &str = "curios:tag";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DropRule {
    #[default]
    Default,
    AlwaysDrop,
    AlwaysKeep,
    Destroy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotType {
    pub id: String,
    pub order: i32,
    pub size: u32,
    pub use_native_gui: bool,
    pub add_cosmetic: bool,
    pub render_toggle: bool,
    pub drop_rule: DropRule,
    pub validators: BTreeSet<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct SlotEntry {
    #[serde(default)]
    replace: bool,
    id: Option<String>,
    order: Option<i32>,
    size: Option<i32>,
    operation: Option<String>,
    use_native_gui: Option<bool>,
    add_cosmetic: Option<bool>,
    render_toggle: Option<bool>,
    drop_rule: Option<String>,
    validators: Option<Vec<String>>,
    entities: Option<Vec<String>>,
}

impl SlotEntry {
    // CuriosSlotResources.fromConfig reads semicolon-separated key=value pairs.
    pub(crate) fn from_config(line: &str) -> Option<(String, Self)> {
        let mut fields = BTreeMap::new();
        for pair in line.split(';').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=')?;
            fields.insert(key, value);
        }
        let id = fields.remove("id").filter(|id| !id.is_empty())?;
        let operation = fields.remove("operation").map(str::to_ascii_lowercase);
        if !matches!(operation.as_deref(), None | Some("set" | "add" | "remove")) {
            return None;
        }
        let rule = fields.remove("drop_rule");
        if rule.is_some_and(|name| drop_rule(name).is_none()) {
            return None;
        }
        let entry = Self {
            replace: true,
            order: fields.remove("order").map(str::parse).transpose().ok()?,
            size: fields.remove("size").map(str::parse).transpose().ok()?,
            operation,
            use_native_gui: fields
                .remove("use_native_gui")
                .map(|value| value.eq_ignore_ascii_case("true")),
            add_cosmetic: fields
                .remove("add_cosmetic")
                .map(|value| value.eq_ignore_ascii_case("true")),
            render_toggle: fields
                .remove("toggle_render")
                .map(|value| value.eq_ignore_ascii_case("true")),
            drop_rule: rule.map(str::to_owned),
            ..Self::default()
        };
        if !fields.is_empty() {
            moddedmc_api::warn("Curios: skipping unsupported slot options in curios.json");
        }
        Some((id.to_owned(), entry))
    }
}

#[derive(Deserialize)]
struct EntitiesEntry {
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    entities: Vec<String>,
    #[serde(default)]
    slots: Vec<Value>,
}

#[derive(Default)]
struct Builder {
    order: Option<i32>,
    size: Option<i32>,
    size_mod: i32,
    use_native_gui: Option<bool>,
    add_cosmetic: bool,
    render_toggle: Option<bool>,
    drop_rule: Option<DropRule>,
    validators: Option<BTreeSet<String>>,
}

impl Builder {
    // SlotType.Builder.apply
    fn apply(&mut self, entry: &SlotEntry) {
        let replace = entry.replace;
        if let Some(order) = entry.order {
            self.order = Some(match self.order {
                Some(current) if !replace => current.min(order),
                _ => order,
            });
        }
        let size = entry.size.unwrap_or(1);
        match entry
            .operation
            .as_deref()
            .unwrap_or("set")
            .to_ascii_lowercase()
            .as_str()
        {
            "remove" => {
                self.size_mod = if replace {
                    size.wrapping_neg()
                } else {
                    self.size_mod.wrapping_sub(size)
                }
            }
            "add" => {
                self.size_mod = if replace {
                    size
                } else {
                    self.size_mod.wrapping_add(size)
                }
            }
            _ => {
                self.size = Some(match self.size {
                    Some(current) if !replace => current.max(size),
                    _ => size,
                });
                if replace {
                    self.size_mod = 0;
                }
            }
        }
        if let Some(visible) = entry.use_native_gui {
            self.use_native_gui = Some(visible && (replace || self.use_native_gui.unwrap_or(true)));
        }
        if let Some(cosmetic) = entry.add_cosmetic {
            self.add_cosmetic = cosmetic || (!replace && self.add_cosmetic);
        }
        if let Some(toggle) = entry.render_toggle {
            self.render_toggle = Some(toggle && (replace || self.render_toggle.unwrap_or(true)));
        }
        if let Some(rule) = entry.drop_rule.as_deref().and_then(drop_rule) {
            self.drop_rule = Some(rule);
        }
        let validators = self.validators.get_or_insert_with(BTreeSet::new);
        match &entry.validators {
            Some(list) => {
                if replace {
                    validators.clear();
                }
                validators.extend(list.iter().cloned());
            }
            None if !replace => {
                validators.insert(TAG_VALIDATOR.to_owned());
            }
            None => {}
        }
    }

    fn build(self, id: String) -> SlotType {
        let size = self.size.unwrap_or(1).wrapping_add(self.size_mod).max(0);
        SlotType {
            id,
            order: self.order.unwrap_or(DEFAULT_ORDER),
            size: u32::try_from(size).unwrap_or(0),
            use_native_gui: self.use_native_gui.unwrap_or(true),
            add_cosmetic: self.add_cosmetic,
            render_toggle: self.render_toggle.unwrap_or(true),
            drop_rule: self.drop_rule.unwrap_or_default(),
            validators: self
                .validators
                .unwrap_or_else(|| BTreeSet::from([TAG_VALIDATOR.to_owned()])),
        }
    }
}

pub(super) fn drop_rule(name: &str) -> Option<DropRule> {
    Some(match name.to_ascii_lowercase().as_str() {
        "default" => DropRule::Default,
        "always_drop" => DropRule::AlwaysDrop,
        "always_keep" => DropRule::AlwaysKeep,
        "destroy" => DropRule::Destroy,
        _ => return None,
    })
}

/// Datapack files as `(namespace, path below curios/, json)`, Curios' own namespace first.
pub type Files = Vec<(String, String, Vec<u8>)>;

pub fn read_files(resources: Resources) -> Option<Files> {
    let mut files: Vec<_> = resources
        .list("curios")?
        .into_iter()
        .filter_map(|id| {
            let (namespace, path) = id.split_once(':')?;
            let path = path.strip_prefix("curios/")?.strip_suffix(".json")?;
            let bytes = resources.read(&id)?;
            Some((namespace.to_owned(), path.to_owned(), bytes))
        })
        .collect();
    files.sort_by(|a, b| (a.0 != "curios", &a.0, &a.1).cmp(&(b.0 != "curios", &b.0, &b.1)));
    Some(files)
}

/// The player's slot types in screen order (order, then id).
pub fn player_slots(
    files: &Files,
    config: &crate::config::Config,
    includes_player: impl Fn(&str) -> bool,
) -> Vec<SlotType> {
    let mut builders: BTreeMap<String, Builder> = BTreeMap::new();
    let mut player: Option<BTreeSet<String>> = None;
    for (_, path, bytes) in files {
        let Some(id) = path.strip_prefix("slots/") else {
            continue;
        };
        let Ok(entry) = serde_json::from_slice::<SlotEntry>(bytes) else {
            continue;
        };
        if entry
            .entities
            .as_ref()
            .is_some_and(|entities| entities.iter().any(|e| includes_player(e)))
        {
            player
                .get_or_insert_with(BTreeSet::new)
                .insert(id.to_owned());
        }
        builders.entry(id.to_owned()).or_default().apply(&entry);
    }
    // Config entries override slot resources and assign the result to player_like
    // before the entity resources get a chance to replace those assignments.
    for (id, entry) in config.entries() {
        builders.entry(id.clone()).or_default().apply(&entry);
        player.get_or_insert_with(BTreeSet::new).insert(id);
    }
    for (_, path, bytes) in files {
        if !path.starts_with("entities/") {
            continue;
        }
        let Ok(entry) = serde_json::from_slice::<EntitiesEntry>(bytes) else {
            continue;
        };
        if !entry.entities.iter().any(|e| includes_player(e)) {
            continue;
        }
        let assigned = if entry.replace {
            // computeIfPresent: replacing an unassigned entity leaves it unassigned.
            match player.as_mut() {
                Some(slots) => {
                    slots.clear();
                    slots
                }
                None => continue,
            }
        } else {
            player.get_or_insert_with(BTreeSet::new)
        };
        for slot in &entry.slots {
            let (create, slot) = match slot {
                Value::String(id) => (
                    true,
                    SlotEntry {
                        id: Some(id.clone()),
                        replace: true,
                        ..SlotEntry::default()
                    },
                ),
                Value::Object(map) => {
                    let create = map.get("create").and_then(Value::as_bool).unwrap_or(true);
                    let Some(Ok(slot)) = map.get("slot").cloned().map(serde_json::from_value)
                    else {
                        continue;
                    };
                    (create, slot)
                }
                _ => continue,
            };
            let Some(key) = slot.id.clone().filter(|id| !id.is_empty()) else {
                continue;
            };
            if create && !builders.contains_key(&key) {
                builders.entry(key.clone()).or_default().apply(&slot);
            }
            if builders.contains_key(&key) {
                assigned.insert(key);
            }
        }
    }
    let assigned = player.unwrap_or_default();
    let mut slots: Vec<_> = builders
        .into_iter()
        .filter(|(id, _)| assigned.contains(id))
        .map(|(id, builder)| builder.build(id))
        .collect();
    slots.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
    slots
}

/// Entity selectors are ids or `#tags`; a bare path means `minecraft:`.
pub fn selects_player(tags: Tags, selector: &str) -> bool {
    match selector.strip_prefix('#') {
        Some(tag) => tags.contains("entity_type", tag, PLAYER),
        None => selector == PLAYER || (!selector.contains(':') && selector == "player"),
    }
}

/// The `curios:tag` predicate: the slot's own item tag, or `curios:curio` for any slot.
pub fn accepts(tags: Tags, slot: &SlotType, item: &str) -> bool {
    slot.validators
        .iter()
        .any(|validator| match validator.as_str() {
            "curios:all" => true,
            TAG_VALIDATOR => {
                tags.contains("item", &format!("curios:{}", slot.id), item)
                    || tags.contains("item", "curios:curio", item)
            }
            _ => false,
        })
}
