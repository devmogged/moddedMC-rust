//! Context-free, bounded localization for native mods.

use std::{
    collections::HashMap,
    path::Path,
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Sink, Str};
use pumpkin_data::{
    data_component::DataComponent,
    data_component_impl::{
        EnchantmentsImpl, ItemNameImpl, LoreImpl, StoredEnchantmentsImpl, TooltipDisplayImpl,
    },
    item_stack::ItemStack,
};
use pumpkin_util::{
    translation::{Locale, TRANSLATIONS},
    version::JavaMinecraftVersion,
};
use serde_json::{Value, json};

const MAX_DEPTH: usize = 32;
const MAX_NODES: usize = 1024;
const MAX_WORK_BYTES: usize = 1024 * 1024;

type Languages = HashMap<Box<str>, Box<str>>;
type VanillaLanguages = HashMap<String, String>;
static MOD_LANGUAGES: LazyLock<RwLock<Languages>> = LazyLock::new(|| RwLock::new(HashMap::new()));

pub static TABLE: abi::TextLocalizationV1 = abi::TextLocalizationV1 {
    size: size_of::<abi::TextLocalizationV1>(),
    resolve,
};

pub static STACK_TABLE: abi::StackTextV1 = abi::StackTextV1 {
    size: size_of::<abi::StackTextV1>(),
    resolve: resolve_stack,
};

/// Read each accepted mod's shipped English files once, in stable namespace
/// order. As with `shipped_asset`, earlier accepted roots win conflicts.
pub fn add_languages(root: &Path) {
    let mut paths: Vec<_> = std::fs::read_dir(root.join("assets"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("lang/en_us.json"))
        .collect();
    paths.sort_unstable();
    let mut languages = MOD_LANGUAGES
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    for path in paths {
        if let Some(bytes) = crate::content_pack::read_shipped_file(&path) {
            merge_language(&mut languages, &bytes);
        }
    }
    languages.shrink_to_fit();
}

/// Read shipped English language files directly from a `.mmc` archive in stable namespace order.
pub fn add_languages_from_archive(archive: &crate::mmc_archive::MmcArchive) {
    let mut entries: Vec<&str> = archive
        .asset_paths()
        .iter()
        .map(Box::as_ref)
        .filter(|path| {
            path.strip_prefix("assets/")
                .and_then(|rest| rest.split_once('/'))
                .is_some_and(|(_, tail)| tail == "lang/en_us.json")
        })
        .collect();
    if entries.is_empty() {
        return;
    }
    entries.sort_unstable();
    let mut languages = MOD_LANGUAGES
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    for path in entries {
        if let Some(bytes) = archive.read_entry_capped(path, crate::content_pack::MAX_ASSET) {
            merge_language(&mut languages, &bytes);
        }
    }
    languages.shrink_to_fit();
}

fn merge_language(languages: &mut Languages, bytes: &[u8]) {
    if let Ok(Value::Object(entries)) = serde_json::from_slice(bytes) {
        for (key, value) in entries {
            if let Value::String(text) = value {
                languages
                    .entry(key.into_boxed_str())
                    .or_insert_with(|| text.into_boxed_str());
            }
        }
    }
}

unsafe extern "C" fn resolve(json: Str, out: Sink) -> bool {
    if json.len > abi::MAX_COMPONENT_JSON || json.ptr.is_null() {
        return false;
    }
    // SAFETY: the native caller lends these bytes for this synchronous call.
    let input = unsafe { json.bytes() };
    let text = {
        let mods = MOD_LANGUAGES.read().unwrap_or_else(PoisonError::into_inner);
        let vanilla = TRANSLATIONS.lock().unwrap_or_else(PoisonError::into_inner);
        resolve_json(input, &mods, &vanilla[Locale::EnUs as usize])
    };
    let Some(text) = text else {
        return false;
    };
    // SAFETY: the caller's sink is live and copies the borrowed output before returning.
    unsafe { (out.put)(out.ctx, 0, Str::from(text.as_str())) };
    true
}

unsafe extern "C" fn resolve_stack(raw: Str, details: bool, out: Sink) -> bool {
    let Some(stack) = crate::stacks::read_stack(raw) else {
        return false;
    };
    let Some(text) = stack_text(&stack, details) else {
        return false;
    };
    // SAFETY: the caller lends this sink for the call. No registry lock is held.
    unsafe { (out.put)(out.ctx, 0, Str::from(text.as_str())) };
    true
}

fn stack_text(stack: &ItemStack, details: bool) -> Option<String> {
    let display = stack.get_data_component::<TooltipDisplayImpl>();
    if details && display.is_some_and(|d| d.hide_tooltip) {
        return Some(String::new());
    }
    let name = if let Some(custom) = stack.get_custom_name() {
        custom.to_json_value_for_version(&JavaMinecraftVersion::V_26_3)
    } else if let Some(entry) = pumpkin_data::content::item(stack.item.id)
        && !stack
            .patch
            .iter()
            .any(|(id, _)| *id == DataComponent::ItemName)
    {
        // The carrier's vanilla name is not the registered item's hover name.
        Value::from(entry.display_name)
    } else {
        let item = stack.get_data_component::<ItemNameImpl>()?;
        json!({"translate": item.name})
    };
    let mut lines = vec![name];
    if details {
        let visible = |id| display.is_none_or(|d| !d.hidden_components.contains(&id));
        let stored = stack
            .get_data_component::<StoredEnchantmentsImpl>()
            .map(|e| &e.enchantment);
        let applied = stack
            .get_data_component::<EnchantmentsImpl>()
            .map(|e| &e.enchantment);
        for (component, enchantments) in [
            (DataComponent::StoredEnchantments, stored),
            (DataComponent::Enchantments, applied),
        ] {
            if let Some(enchantments) = enchantments.filter(|_| visible(component)) {
                for &(enchantment, level) in enchantments.iter() {
                    let mut line = json!({"translate": enchantment.description});
                    if level != 1 || enchantment.max_level != 1 {
                        line["extra"] =
                            json!([" ", {"translate": format!("enchantment.level.{level}")}]);
                    }
                    lines.push(line);
                }
            }
        }
        if visible(DataComponent::Lore)
            && let Some(lore) = stack.get_data_component::<LoreImpl>()
        {
            lines.extend(
                lore.lines
                    .iter()
                    .map(|line| line.to_json_value_for_version(&JavaMinecraftVersion::V_26_3)),
            );
        }
    }
    let mods = MOD_LANGUAGES.read().unwrap_or_else(PoisonError::into_inner);
    let vanilla = TRANSLATIONS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut resolver = Resolver::new(&mods, &vanilla[Locale::EnUs as usize]);
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index != 0 {
            resolver.append(&mut out, "\n")?;
        }
        resolver.component(line, 0, &mut out)?;
    }
    Some(out)
}

fn resolve_json(input: &[u8], mods: &Languages, vanilla: &VanillaLanguages) -> Option<String> {
    if input.len() > abi::MAX_COMPONENT_JSON {
        return None;
    }
    let value: Value = serde_json::from_slice(input).ok()?;
    let mut resolver = Resolver::new(mods, vanilla);
    let mut out = String::new();
    resolver.component(&value, 0, &mut out)?;
    Some(out)
}

struct Resolver<'a> {
    mods: &'a Languages,
    vanilla: &'a VanillaLanguages,
    nodes: usize,
    work: usize,
}

impl<'a> Resolver<'a> {
    const fn new(mods: &'a Languages, vanilla: &'a VanillaLanguages) -> Self {
        Self {
            mods,
            vanilla,
            nodes: MAX_NODES,
            work: MAX_WORK_BYTES,
        }
    }

    fn append(&mut self, out: &mut String, text: &str) -> Option<()> {
        if text.len() > abi::MAX_LOCALIZED_TEXT.saturating_sub(out.len()) {
            return None;
        }
        self.work = self.work.checked_sub(text.len())?;
        out.push_str(text);
        Some(())
    }

    fn component(&mut self, value: &Value, depth: usize, out: &mut String) -> Option<()> {
        if depth >= MAX_DEPTH {
            return None;
        }
        self.nodes = self.nodes.checked_sub(1)?;
        match value {
            Value::String(text) => self.append(out, text),
            Value::Bool(_) | Value::Number(_) => self.append(out, &value.to_string()),
            Value::Array(children) if !children.is_empty() => {
                for child in children {
                    self.component(child, depth + 1, out)?;
                }
                Some(())
            }
            Value::Object(fields) => {
                // These variants require a world, player or client context.
                if ["selector", "score", "nbt", "keybind", "object"]
                    .iter()
                    .any(|key| fields.contains_key(*key))
                {
                    return None;
                }
                match (fields.get("text"), fields.get("translate")) {
                    (Some(text), None) => {
                        if fields.contains_key("with")
                            || fields.contains_key("fallback")
                            || !component_type(fields.get("type"), "text")
                        {
                            return None;
                        }
                        self.append(out, text.as_str()?)?;
                    }
                    (None, Some(key)) => {
                        if !component_type(fields.get("type"), "translatable") {
                            return None;
                        }
                        let key = key.as_str()?;
                        let fallback = fields.get("fallback").map_or(Some(key), Value::as_str)?;
                        let mut args = Vec::new();
                        if let Some(with) = fields.get("with") {
                            for arg in with.as_array()? {
                                let mut text = String::new();
                                self.component(arg, depth + 1, &mut text)?;
                                args.push(text);
                            }
                        }
                        let template = self
                            .mods
                            .get(key)
                            .map(Box::as_ref)
                            .or_else(|| {
                                // Pumpkin stores the vanilla language table under
                                // lowercased namespaced keys (including camelCase keys).
                                self.vanilla
                                    .get(&format!("minecraft:{key}").to_lowercase())
                                    .map(String::as_str)
                            })
                            .unwrap_or(fallback);
                        self.template(out, template, &args)?;
                    }
                    _ => return None,
                }
                if let Some(extra) = fields.get("extra") {
                    for child in extra.as_array()? {
                        self.component(child, depth + 1, out)?;
                    }
                }
                Some(())
            }
            _ => None,
        }
    }

    fn template(&mut self, out: &mut String, template: &str, args: &[String]) -> Option<()> {
        if template.len() > abi::MAX_LOCALIZED_TEXT {
            return None;
        }
        let start = out.len();
        let mut remaining = template;
        let mut next = 0usize;
        while let Some(percent) = remaining.find('%') {
            self.append(out, &remaining[..percent])?;
            remaining = &remaining[percent + 1..];
            let Some((placeholder, tail)) = parse_placeholder(remaining) else {
                // Java displays the untranslated template literally if its
                // format is invalid, rather than a partly formatted string.
                out.truncate(start);
                return self.append(out, template);
            };
            remaining = tail;
            match placeholder {
                Placeholder::Percent => self.append(out, "%")?,
                Placeholder::Next => {
                    if let Some(arg) = args.get(next) {
                        self.append(out, arg)?;
                    }
                    next += 1;
                }
                Placeholder::Index(index) => {
                    if let Some(arg) = args.get(index) {
                        self.append(out, arg)?;
                    }
                }
            }
        }
        self.append(out, remaining)
    }
}

fn component_type(value: Option<&Value>, expected: &str) -> bool {
    value.is_none_or(|value| {
        value
            .as_str()
            .is_some_and(|kind| kind.strip_prefix("minecraft:").unwrap_or(kind) == expected)
    })
}

enum Placeholder {
    Percent,
    Next,
    Index(usize),
}

fn parse_placeholder(rest: &str) -> Option<(Placeholder, &str)> {
    if let Some(tail) = rest.strip_prefix('%') {
        return Some((Placeholder::Percent, tail));
    }
    if let Some(tail) = rest.strip_prefix('s') {
        return Some((Placeholder::Next, tail));
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let index = rest[..digits].parse::<usize>().ok()?.checked_sub(1)?;
    let tail = rest[digits..].strip_prefix("$s")?;
    Some((Placeholder::Index(index), tail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::{Enchantment, item::Item};
    use pumpkin_util::text::TextComponent;

    #[test]
    fn stack_search_resolves_names_and_excludes_hidden_details() {
        let mut stack = ItemStack::new(1, &Item::DIAMOND_PICKAXE);
        assert_eq!(
            stack_text(&stack, false).as_deref(),
            Some("Diamond Pickaxe")
        );
        stack.set_custom_name("Mine".into());
        stack.add_enchantment(&Enchantment::EFFICIENCY, 3);
        stack.set_data_component(LoreImpl {
            lines: vec![TextComponent::text("Basement")],
        });
        assert_eq!(stack_text(&stack, false).as_deref(), Some("Mine"));
        assert_eq!(
            stack_text(&stack, true).as_deref(),
            Some("Mine\nEfficiency III\nBasement")
        );
        stack.set_data_component(TooltipDisplayImpl {
            split_lines: false,
            hide_tooltip: false,
            hidden_components: vec![DataComponent::Lore].into(),
        });
        assert_eq!(
            stack_text(&stack, true).as_deref(),
            Some("Mine\nEfficiency III")
        );
    }
}
