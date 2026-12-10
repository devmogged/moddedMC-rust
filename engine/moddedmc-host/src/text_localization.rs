//! Context-free, bounded localization for native mods.

use std::{
    collections::HashMap,
    path::Path,
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Sink, Str};
use pumpkin_util::translation::{Locale, TRANSLATIONS};
use serde_json::Value;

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
        if let Some(bytes) = crate::content_pack::read_shipped_asset(&path) {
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

fn resolve_json(input: &[u8], mods: &Languages, vanilla: &VanillaLanguages) -> Option<String> {
    if input.len() > abi::MAX_COMPONENT_JSON {
        return None;
    }
    let value: Value = serde_json::from_slice(input).ok()?;
    let mut resolver = Resolver {
        mods,
        vanilla,
        nodes: MAX_NODES,
        work: MAX_WORK_BYTES,
    };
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

impl Resolver<'_> {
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

    fn localized(input: &str, mods: &Languages) -> Option<String> {
        let vanilla = TRANSLATIONS.lock().unwrap_or_else(PoisonError::into_inner);
        resolve_json(input.as_bytes(), mods, &vanilla[Locale::EnUs as usize])
    }

    #[test]
    fn vanilla_components_and_fallbacks() {
        let mods = Languages::new();
        assert_eq!(
            localized(r#"[{"translate":"item.minecraft.diamond"},{"text":" / ","extra":[{"translate":"block.minecraft.oak_log"}]}]"#, &mods).as_deref(),
            Some("Diamond / Oak Log")
        );
        assert_eq!(
            localized(r#"{"translate":"Missing.Key","fallback":"Hello %s","with":[{"text":"world","bold":true}]}"#, &mods).as_deref(),
            Some("Hello world")
        );
        assert_eq!(
            localized(r#"{"translate":"Missing.Key"}"#, &mods).as_deref(),
            Some("Missing.Key")
        );
        assert_eq!(
            localized(r#"{"type":"translatable","translate":"advancement.advancementNotFound","with":["example"]}"#, &mods).as_deref(),
            Some("Unknown advancement: example")
        );
        assert_eq!(localized(r#""""#, &mods).as_deref(), Some(""));
    }

    #[test]
    fn mod_assets_and_positional_arguments() {
        let mut mods = Languages::new();
        merge_language(&mut mods, br#"{"test.format":"%2$s / %1$s / %s / %2$s / %%","test.bad":"%q %s","test.nonstring":42}"#);
        merge_language(
            &mut mods,
            br#"{"test.format":"should not replace earlier asset"}"#,
        );
        assert_eq!(
            localized(r#"{"translate":"test.format","with":[{"translate":"item.minecraft.diamond"},"二"],"extra":["!"]}"#, &mods).as_deref(),
            Some("二 / Diamond / Diamond / 二 / %!")
        );
        assert_eq!(
            localized(r#"{"translate":"test.bad","with":["arg"]}"#, &mods).as_deref(),
            Some("%q %s")
        );
        assert_eq!(
            localized(r#"{"translate":"test.nonstring"}"#, &mods).as_deref(),
            Some("test.nonstring")
        );
    }

    #[test]
    fn rejects_context_and_resource_exhaustion() {
        let mut mods = Languages::new();
        mods.insert(
            "test.expansion".into(),
            "%1$s".repeat(4096).into_boxed_str(),
        );
        for input in [
            "{",
            "null",
            "[]",
            r#"{"text":"hello","translate":"other"}"#,
            r#"{"type":"selector","text":"hello"}"#,
            r#"{"text":"hello","extra":42}"#,
            r#"{"selector":"@a"}"#,
            r#"{"score":{"name":"@p","objective":"foo"}}"#,
            r#"{"text":"ok","extra":[{"nbt":"foo","entity":"@p"}]}"#,
            r#"{"translate":"missing","with":[{"selector":"@a"}]}"#,
        ] {
            assert_eq!(localized(input, &mods), None, "{input}");
        }
        assert_eq!(
            localized(&format!("{}\"x\"{}", "[".repeat(32), "]".repeat(32)), &mods),
            None
        );
        assert_eq!(
            localized(
                &format!("\"{}\"", "x".repeat(abi::MAX_COMPONENT_JSON)),
                &mods
            ),
            None
        );
        assert_eq!(
            localized(
                r#"{"translate":"test.expansion","with":["012345678901234567"]}"#,
                &mods
            ),
            None
        );
        assert_eq!(resolve_json(&[0xff], &mods, &VanillaLanguages::new()), None);
        assert_eq!(
            localized(
                r#"{"text":"Safe","click_event":{"action":"run_command","command":"/op @s"}}"#,
                &mods
            )
            .as_deref(),
            Some("Safe")
        );
    }

    #[test]
    fn named_table_emits_once_and_rejects_without_output() {
        unsafe extern "C" fn put(ctx: *mut std::ffi::c_void, key: u64, text: Str) {
            // SAFETY: the test passes a live Vec and the host lends bytes during put.
            unsafe { (&mut *ctx.cast::<Vec<(u64, Vec<u8>)>>()).push((key, text.bytes().to_vec())) };
        }
        // SAFETY: the static name and version identify the published table.
        let raw = unsafe { crate::interfaces::get_interface(Str::from(abi::TEXT_LOCALIZATION), 1) };
        assert_eq!(raw, std::ptr::from_ref(&TABLE).cast());
        let mut values: Vec<(u64, Vec<u8>)> = Vec::new();
        for (input, expected) in [
            (r#"{"translate":"item.minecraft.diamond"}"#, true),
            ("{}", false),
            (r#""""#, true),
        ] {
            // SAFETY: all buffers and the sink are live for each synchronous call.
            let ok = unsafe {
                (TABLE.resolve)(
                    Str::from(input),
                    Sink {
                        ctx: (&raw mut values).cast(),
                        put,
                    },
                )
            };
            assert_eq!(ok, expected);
        }
        assert_eq!(values, vec![(0, b"Diamond".to_vec()), (0, Vec::new())]);
    }
}
