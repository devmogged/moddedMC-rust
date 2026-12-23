//! `moddedmc:resources` v1: the merged datapack files.

mod recipe_reload;
mod settings_templates;

pub use recipe_reload::{Rule as RecipeReloadRule, TABLE as RECIPE_RELOAD};

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use moddedmc_api::abi::{
    self, MAX_RESOURCE_BYTES, MAX_RESOURCE_PACK_ID_BYTES, MAX_RESOURCE_SNBT_BYTES,
    MAX_RESOURCE_STACK_BYTES, MAX_RESOURCE_STACK_ENTRIES, Sink, Str,
};
use pumpkin_command::{snbt::SnbtParser, string_reader::StringReader};
use pumpkin_core::data::datapack::{DatapackArchive, LoadedDatapack};
use pumpkin_data::recipes::{
    CookingRecipe, CookingRecipeType, RECIPES_COOKING, RECIPES_STONECUTTING, RecipeCategoryTypes,
    RecipeIngredientTypes, RecipeResultStruct, StonecutterRecipe,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};

use crate::native::SERVER;

/// How deep `list` walks below the directory; vanilla has no limit, real packs stay far below it.
const MAX_DEPTH: usize = 16;
/// Ids one `list` call returns, so a huge pack can't stall the tick indefinitely.
const MAX_LISTED: usize = 1 << 16;

/// Vanilla `ResourceLocation.isAllowedInResourceLocation` for paths.
pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'/'))
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

pub fn valid_namespace(namespace: &str) -> bool {
    // "." and ".." would join as path components and leave the data directory.
    !matches!(namespace, "" | "." | "..")
        && namespace
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.'))
}

/// Do not give a sink a partial/stale result when a completed resource
/// generation changes during a single list or read call.
fn read_completed_generation<T>(
    generation: impl Fn() -> u64,
    resolve: impl FnOnce(u64) -> Option<T>,
) -> Option<T> {
    let started = generation();
    if started == 0 {
        return None;
    }
    let result = resolve(started)?;
    (generation() == started).then_some(result)
}

fn read_current_resource<T>(resolve: impl FnOnce(&[LoadedDatapack]) -> Option<T>) -> Option<T> {
    let manager = &SERVER.get()?.datapack_manager;
    read_completed_generation(
        || manager.generation(),
        |generation| resolve(&manager.get_loaded_packs_at(generation)?),
    )
}

enum VanillaRecipe {
    Cooking(&'static CookingRecipeType),
    Stonecutting(&'static StonecutterRecipe),
}

impl VanillaRecipe {
    fn source(&self) -> String {
        match self {
            Self::Cooking(recipe) => cooking_json(recipe),
            Self::Stonecutting(recipe) => {
                let ingredient = ingredient_json(&recipe.ingredient);
                let result = result_json(&recipe.result);
                let group = group_json(recipe.group);
                format!(
                    r#"{{"type":"minecraft:stonecutting"{group},"ingredient":{ingredient},"result":{result}}}"#
                )
            }
        }
    }
}

/// Compiled vanilla recipes are the lowest-priority entries in the resource view.
fn vanilla_recipes() -> &'static BTreeMap<String, VanillaRecipe> {
    static RECIPES: OnceLock<BTreeMap<String, VanillaRecipe>> = OnceLock::new();
    RECIPES.get_or_init(|| {
        RECIPES_COOKING
            .iter()
            .map(|recipe| (cooking(recipe).1.recipe_id, VanillaRecipe::Cooking(recipe)))
            .chain(
                RECIPES_STONECUTTING
                    .iter()
                    .map(|recipe| (recipe.recipe_id, VanillaRecipe::Stonecutting(recipe))),
            )
            .filter_map(|(id, recipe)| {
                let (namespace, path) = id.split_once(':')?;
                Some((format!("{namespace}:recipe/{path}.json"), recipe))
            })
            .collect()
    })
}

const fn cooking(recipe: &CookingRecipeType) -> (&'static str, &CookingRecipe) {
    match recipe {
        CookingRecipeType::Smelting(inner) => ("minecraft:smelting", inner),
        CookingRecipeType::Blasting(inner) => ("minecraft:blasting", inner),
        CookingRecipeType::Smoking(inner) => ("minecraft:smoking", inner),
        CookingRecipeType::CampfireCooking(inner) => ("minecraft:campfire_cooking", inner),
    }
}

/// The recipe as the JSON file vanilla ships in `data/minecraft/recipe`.
fn cooking_json(recipe: &CookingRecipeType) -> String {
    let (kind, recipe) = cooking(recipe);
    // Vanilla leaves out `misc`, the CookingBookCategory default.
    let category = match recipe.category {
        RecipeCategoryTypes::Food => ",\"category\":\"food\"",
        RecipeCategoryTypes::Blocks => ",\"category\":\"blocks\"",
        _ => "",
    };
    let ingredient = ingredient_json(&recipe.ingredient);
    let group = group_json(recipe.group);
    let result = result_json(&recipe.result);
    format!(
        r#"{{"type":"{kind}"{category},"cookingtime":{},"experience":{}{group},"ingredient":{ingredient},"result":{result}}}"#,
        recipe.cookingtime, recipe.experience
    )
}

fn ingredient_json(ingredient: &RecipeIngredientTypes) -> String {
    match ingredient {
        RecipeIngredientTypes::Simple(id) | RecipeIngredientTypes::Tagged(id) => {
            format!(r#""{id}""#)
        }
        RecipeIngredientTypes::OneOf(ids) => {
            let ids: Vec<_> = ids.iter().map(|id| format!(r#""{id}""#)).collect();
            format!("[{}]", ids.join(","))
        }
    }
}

fn group_json(group: Option<&str>) -> String {
    group.map_or_else(String::new, |group| {
        format!(
            r#","group":{group}"#,
            group = serde_json::Value::from(group)
        )
    })
}

fn result_json(result: &RecipeResultStruct) -> String {
    let count = match result.count {
        1 => String::new(),
        count => format!(r#","count":{count}"#),
    };
    format!(r#"{{"id":"{}"{count}}}"#, result.id)
}

fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_LISTED {
            return;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let id = format!("{prefix}/{name}");
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if depth < MAX_DEPTH && valid_path(&name) {
                walk(&entry.path(), &id, depth + 1, out);
            }
        } else if kind.is_file() && valid_path(&name) {
            out.insert(id);
        }
    }
}

unsafe extern "C" fn list(directory: Str, out: Sink) -> bool {
    // SAFETY: the directory is borrowed for this call.
    let directory = unsafe { directory.str() };
    if !valid_path(directory) {
        return false;
    }
    let Some(mut ids) = read_current_resource(|packs| {
        let mut ids = BTreeSet::new();
        if directory == "recipe" {
            ids.extend(vanilla_recipes().keys().cloned());
        }
        for pack in packs {
            if let Some(archive) = &pack.archive {
                list_in_paths(&archive.paths(), directory, &mut ids);
            } else {
                list_in_root(&pack.root_path, directory, &mut ids);
            }
        }
        Some(ids)
    }) else {
        return false;
    };
    if directory == settings_templates::DIRECTORY {
        settings_templates::extend_ids(&mut ids);
    }
    for id in &ids {
        // SAFETY: the id is live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(id.as_bytes())) };
    }
    true
}

pub fn list_in_paths<S: AsRef<str>>(paths: &[S], directory: &str, ids: &mut BTreeSet<String>) {
    for path in paths {
        if ids.len() >= MAX_LISTED {
            return;
        }
        let Some(after_data) = path.as_ref().strip_prefix("data/") else {
            continue;
        };
        let Some((namespace, rest)) = after_data.split_once('/') else {
            continue;
        };
        if !valid_namespace(namespace) {
            continue;
        }
        let Some(tail) = rest
            .strip_prefix(directory)
            .and_then(|s| s.strip_prefix('/'))
        else {
            continue;
        };
        if !valid_path(tail) || tail.matches('/').count() > MAX_DEPTH {
            continue;
        }
        ids.insert(format!("{namespace}:{directory}/{tail}"));
    }
}

pub fn list_in_root(root: &Path, directory: &str, ids: &mut BTreeSet<String>) {
    let Ok(namespaces) = fs::read_dir(root.join("data")) else {
        return;
    };
    for namespace in namespaces.flatten() {
        let Ok(name) = namespace.file_name().into_string() else {
            continue;
        };
        if valid_namespace(&name) {
            let root = namespace.path().join(directory);
            walk(&root, &format!("{name}:{directory}"), 0, ids);
        }
    }
}

/// An absent override permits a vanilla fallback. A selected override
/// that is unreadable or oversized must not resurrect the vanilla recipe.
fn read_pack_resource(packs: &[LoadedDatapack], id: &str) -> Result<Option<Vec<u8>>, ()> {
    let (namespace, path) = id.split_once(':').ok_or(())?;
    if !valid_namespace(namespace) || !valid_path(path) {
        return Err(());
    }
    let rel = format!("data/{namespace}/{path}");
    for pack in packs.iter().rev() {
        if let Some(archive) = &pack.archive {
            if let Some(bytes) = archive.read(&rel) {
                return if bytes.len() <= MAX_RESOURCE_BYTES {
                    Ok(Some(bytes))
                } else {
                    Err(())
                };
            }
            continue;
        }
        let file = pack.root_path.join("data").join(namespace).join(path);
        match fs::metadata(&file) {
            Ok(meta) if !meta.is_file() => continue,
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(()),
        }
        let handle = fs::File::open(file).map_err(|_| ())?;
        let mut bytes = Vec::new();
        let limit = u64::try_from(MAX_RESOURCE_BYTES).unwrap_or(u64::MAX);
        handle
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ())?;
        return if bytes.len() <= MAX_RESOURCE_BYTES {
            Ok(Some(bytes))
        } else {
            Err(())
        };
    }
    Ok(None)
}

fn fallback_if_absent(
    selected: Result<Option<Vec<u8>>, ()>,
    fallback: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    selected.ok()?.or_else(fallback)
}

unsafe extern "C" fn read(id: Str, out: Sink) -> bool {
    // SAFETY: the id is borrowed for this call.
    let id = unsafe { id.str() };
    let Some(bytes) = settings_templates::read(id).or_else(|| {
        read_current_resource(|packs| {
            fallback_if_absent(read_pack_resource(packs, id), || {
                vanilla_recipes()
                    .get(id)
                    .map(|recipe| recipe.source().into_bytes())
            })
        })
    }) else {
        return false;
    };
    // SAFETY: the bytes are live until the synchronous sink returns.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

/// Collect before publishing any entries so a failed or oversized lower
/// layer cannot silently turn a complete resource stack into a partial one.
fn collect_stack(packs: &[LoadedDatapack], id: &str) -> Option<Vec<(String, Vec<u8>)>> {
    let (namespace, path) = id.split_once(':')?;
    if !valid_namespace(namespace) || !valid_path(path) {
        return None;
    }
    let mut entries = Vec::new();
    let mut total = 0;
    let mut append = |pack_id: &str, bytes: Vec<u8>| {
        if pack_id.is_empty()
            || pack_id.len() > MAX_RESOURCE_PACK_ID_BYTES
            || bytes.len() > MAX_RESOURCE_BYTES
            || entries.len() >= MAX_RESOURCE_STACK_ENTRIES
        {
            return None;
        }
        total += pack_id.len() + bytes.len();
        if total > MAX_RESOURCE_STACK_BYTES {
            return None;
        }
        entries.push((pack_id.to_owned(), bytes));
        Some(())
    };
    if let Some(recipe) = vanilla_recipes().get(id) {
        append("vanilla", recipe.source().into_bytes())?;
    }
    let rel = format!("data/{namespace}/{path}");
    for pack in packs {
        if let Some(archive) = &pack.archive {
            let Some(bytes) = archive.read(&rel) else {
                continue;
            };
            append(&pack.id, bytes)?;
            continue;
        }
        let file = pack.root_path.join("data").join(namespace).join(path);
        match fs::metadata(&file) {
            Ok(meta) if !meta.is_file() => continue,
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        }
        let mut bytes = Vec::new();
        fs::File::open(file)
            .ok()?
            .take((MAX_RESOURCE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        append(&pack.id, bytes)?;
    }
    (!entries.is_empty()).then_some(entries)
}

unsafe extern "C" fn read_stack(id: Str, generation: u64, out: Sink) -> bool {
    // SAFETY: the id is borrowed for this call.
    let id = unsafe { id.str() };
    let Some(server) = SERVER.get() else {
        return false;
    };
    let manager = &server.datapack_manager;
    let Some(packs) = manager.get_loaded_packs_at(generation) else {
        return false;
    };
    let Some(entries) = collect_stack(&packs, id) else {
        return false;
    };
    if manager.generation() != generation {
        return false;
    }
    for (i, (pack_id, bytes)) in entries.iter().enumerate() {
        let key = 2 * i as u64;
        // SAFETY: both slices are live for the synchronous sink calls.
        unsafe {
            (out.put)(out.ctx, key, Str::new(pack_id.as_bytes()));
            (out.put)(out.ctx, key + 1, Str::new(bytes));
        }
    }
    true
}

unsafe extern "C" fn generation() -> u64 {
    SERVER
        .get()
        .map_or(0, |server| server.datapack_manager.generation())
}

pub static RESOURCES: abi::ResourcesV1 = abi::ResourcesV1 {
    size: size_of::<abi::ResourcesV1>(),
    list,
    read,
    generation,
    disable_structure_set,
    read_stack,
    disable_pack_item,
    disable_pack_resource,
    packaged_mod_present,
    parse_snbt_compound: decode_snbt,
    publish_settings_template: settings_templates::publish,
    settings_template_generation: settings_templates::generation,
};

fn parse_compound_snbt(bytes: &[u8]) -> Option<NbtCompound> {
    if bytes.len() > MAX_RESOURCE_SNBT_BYTES {
        return None;
    }
    let source = std::str::from_utf8(bytes).ok()?.trim();
    if !source.starts_with('{') {
        return None;
    }
    // Bound recursive parser input without treating punctuation in a quoted
    // name or data string as syntax. The native parser validates the grammar.
    let mut depth = 0u8;
    let mut quote = None;
    let mut escaped = false;
    for byte in source.bytes() {
        if let Some(quoted) = quote {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == quoted {
                quote = None;
            }
        } else if matches!(byte, b'"' | b'\'') {
            quote = Some(byte);
        } else if matches!(byte, b'{' | b'[' | b'(') {
            depth += 1;
            if depth > 32 {
                return None;
            }
        } else if matches!(byte, b'}' | b']' | b')') {
            depth = depth.checked_sub(1)?;
        }
    }
    if depth != 0 || quote.is_some() {
        return None;
    }
    let mut reader = StringReader::new(source);
    let NbtTag::Compound(compound) = SnbtParser::parse_for_commands(&mut reader).ok()? else {
        return None;
    };
    reader.skip_whitespace();
    reader.remaining_part().is_empty().then_some(compound)
}

unsafe extern "C" fn decode_snbt(source: Str, out: Sink) -> bool {
    if source.len == 0 || source.len > MAX_RESOURCE_SNBT_BYTES {
        return false;
    }
    // SAFETY: the SDK borrows the data buffer for the synchronous call.
    let Some(compound) = parse_compound_snbt(unsafe { source.bytes() }) else {
        return false;
    };
    let data = Nbt::from(compound).write_canonical();
    // SAFETY: the encoded document is live for the synchronous sink call.
    unsafe { (out.put)(out.ctx, 0, Str::new(&data)) };
    true
}

unsafe extern "C" fn packaged_mod_present(id: Str) -> bool {
    // SAFETY: the SDK borrows the mod ID for this synchronous query.
    let id = unsafe { id.str() };
    crate::native::PACKAGED_MODS
        .get()
        .is_some_and(|mods| mods.contains(id))
}

unsafe extern "C" fn disable_structure_set(reg: abi::Reg, id: Str) -> i32 {
    // SAFETY: the caller borrows the identifier for this registration call.
    let id = unsafe { id.str() };
    if !id
        .split_once(':')
        .is_some_and(|(ns, path)| valid_namespace(ns) && valid_path(path))
    {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: registration passes the current live staging handle.
    unsafe { crate::native::staging(reg) }
        .disabled_structure_sets
        .push(id.to_owned());
    abi::code::OK
}

unsafe extern "C" fn disable_pack_item(reg: abi::Reg, id: Str) -> i32 {
    // SAFETY: registration and the string are live for the call.
    let id = unsafe { id.str() };
    if !id
        .split_once(':')
        .is_some_and(|(ns, path)| valid_namespace(ns) && valid_path(path))
    {
        return abi::code::INVALID_DEFINITION;
    }
    // SAFETY: reg is the live registration supplied to this host callback.
    unsafe { crate::native::staging(reg) }
        .disabled_pack_items
        .push(id.to_owned());
    abi::code::OK
}

unsafe extern "C" fn disable_pack_resource(reg: abi::Reg, id: Str) -> i32 {
    // SAFETY: the identifier and staging handle are borrowed for registration.
    let (staging, id) = unsafe { (crate::native::staging(reg), id.str()) };
    let Some((namespace, path)) = id.split_once(':') else {
        return abi::code::INVALID_DEFINITION;
    };
    if !valid_namespace(namespace) || !valid_path(path) || !path.contains('/') {
        return abi::code::INVALID_DEFINITION;
    }
    staging
        .disabled_pack_resources
        .push(format!("data/{namespace}/{path}"));
    abi::code::OK
}

#[derive(Clone)]
struct PackFilters {
    items: BTreeSet<String>,
    resources: BTreeSet<String>,
    reload: Option<RecipeReloadRule>,
}

static PACK_FILTERS: std::sync::Mutex<BTreeMap<&'static str, PackFilters>> =
    std::sync::Mutex::new(BTreeMap::new());

pub fn commit_pack_filters(
    mod_id: &'static str,
    items: Vec<String>,
    resources: Vec<String>,
    reload: Option<RecipeReloadRule>,
) {
    if !items.is_empty() || !resources.is_empty() || reload.is_some() {
        PACK_FILTERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                mod_id,
                PackFilters {
                    items: items.into_iter().collect(),
                    resources: resources.into_iter().collect(),
                    reload,
                },
            );
    }
}

pub fn filtered_pack(mod_id: &str, source: &Path) -> Result<PathBuf, String> {
    let ids = PACK_FILTERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(mod_id)
        .cloned();
    let Some(mut filters) = ids else {
        return Ok(source.to_owned());
    };
    if let Some(rule) = filters.reload.as_ref() {
        filters.resources.extend(rule.startup_files());
    }
    crate::pack_item_filter::materialize(source, &filters.items, &filters.resources)
        .map_err(|error| error.to_string())
}

pub fn filtered_archive(
    mod_id: &str,
    archive: Arc<crate::mmc_archive::MmcArchive>,
) -> Result<Arc<dyn DatapackArchive>, String> {
    let ids = PACK_FILTERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(mod_id)
        .cloned();
    let Some(mut filters) = ids else {
        return Ok(archive);
    };
    if let Some(rule) = filters.reload.take() {
        return recipe_reload::ReloadingRecipeArchive::wrap(archive, filters, rule);
    }
    crate::pack_item_filter::filter_archive(archive, &filters.items, &filters.resources)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod completed_resource_tests {
    use super::{fallback_if_absent, parse_compound_snbt, read_completed_generation};
    use pumpkin_nbt::tag::NbtTag;
    use std::cell::Cell;

    #[test]
    fn snbt_compounds_are_data_only_and_preserve_typed_values() {
        let parsed = parse_compound_snbt(br"{named:'{[()]}',sample:{count:1b,data:[I;2,7]}}");
        assert!(matches!(
            parsed.as_ref().and_then(|root| root.get("named")),
            Some(NbtTag::String(text)) if text.as_ref() == "{[()]}"
        ));
        let sample = parsed.as_ref().and_then(|root| match root.get("sample") {
            Some(NbtTag::Compound(sample)) => Some(sample),
            _ => None,
        });
        assert_eq!(
            sample.and_then(|sample| sample.get("count")),
            Some(&NbtTag::Byte(1))
        );
        assert_eq!(
            sample.and_then(|sample| sample.get("data")),
            Some(&NbtTag::IntArray(vec![2, 7])),
        );
        assert!(parse_compound_snbt(b"{x:1} ignored").is_none());
        assert!(parse_compound_snbt(b"[1, 2]").is_none());
        assert!(parse_compound_snbt(&[b' ', 255]).is_none());
        let deep = format!("{}0{}", "{x:".repeat(65), "}".repeat(65));
        assert!(parse_compound_snbt(deep.as_bytes()).is_none());
        let oversized = vec![b' '; super::MAX_RESOURCE_SNBT_BYTES + 1];
        assert!(parse_compound_snbt(&oversized).is_none());
    }

    #[test]
    fn a_rejected_override_never_falls_back_to_a_builtin_recipe() {
        let calls = Cell::new(0);
        let vanilla = || {
            calls.set(calls.get() + 1);
            Some(vec![2])
        };
        assert_eq!(
            fallback_if_absent(Ok(Some(vec![1])), vanilla),
            Some(vec![1])
        );
        assert_eq!(fallback_if_absent(Err(()), vanilla), None);
        assert_eq!(calls.get(), 0);
        assert_eq!(fallback_if_absent(Ok(None), vanilla), Some(vec![2]));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn lists_and_bytes_are_not_admitted_after_their_generation_changes() {
        let generation = Cell::new(0);
        let read_count = Cell::new(0);
        let resolve_ids = |generation_at_start| {
            read_count.set(read_count.get() + 1);
            assert_eq!(generation_at_start, 2);
            Some(["mod:recipe/test.json"])
        };
        assert_eq!(
            read_completed_generation(|| generation.get(), resolve_ids),
            None
        );
        assert_eq!(read_count.get(), 0);
        generation.set(2);
        assert_eq!(
            read_completed_generation(|| generation.get(), resolve_ids),
            Some(["mod:recipe/test.json"]),
        );
        assert_eq!(read_count.get(), 1);

        // A completed reload and an unavailable publishing epoch both
        // discard a payload gathered from the previous pack order.
        for end in [0, 3] {
            generation.set(2);
            assert_eq!(
                read_completed_generation(
                    || generation.get(),
                    |generation_at_start| {
                        assert_eq!(generation_at_start, 2);
                        generation.set(end);
                        Some([1u8, 2, 3])
                    }
                ),
                None,
            );
        }
        generation.set(3);
        assert_eq!(
            read_completed_generation(|| generation.get(), |_| Some([4u8, 5])),
            Some([4, 5]),
        );
    }
}
