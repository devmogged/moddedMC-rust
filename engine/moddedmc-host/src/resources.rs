//! `moddedmc:resources` v1: the merged datapack files.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use moddedmc_api::abi::{
    self, MAX_RESOURCE_BYTES, MAX_RESOURCE_PACK_ID_BYTES, MAX_RESOURCE_STACK_BYTES,
    MAX_RESOURCE_STACK_ENTRIES, Sink, Str,
};
use pumpkin_core::data::datapack::LoadedDatapack;
use pumpkin_data::recipes::{
    CookingRecipe, CookingRecipeType, RECIPES_COOKING, RECIPES_STONECUTTING, RecipeCategoryTypes,
    RecipeIngredientTypes, RecipeResultStruct, StonecutterRecipe,
};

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

/// Datapacks in priority order, highest last. `None` before they first load.
fn packs() -> Option<Vec<LoadedDatapack>> {
    let manager = &SERVER.get()?.datapack_manager;
    (manager.generation() != 0).then(|| manager.get_loaded_packs())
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
    let (true, Some(packs)) = (valid_path(directory), packs()) else {
        return false;
    };
    let mut ids = BTreeSet::new();
    if directory == "recipe" {
        ids.extend(vanilla_recipes().keys().cloned());
    }
    for pack in &packs {
        list_in_root(&pack.root_path, directory, &mut ids);
    }
    for id in &ids {
        // SAFETY: the id is live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(id.as_bytes())) };
    }
    true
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

fn resolve(packs: &[LoadedDatapack], id: &str) -> Option<PathBuf> {
    let (namespace, path) = id.split_once(':')?;
    if !valid_namespace(namespace) || !valid_path(path) {
        return None;
    }
    packs.iter().rev().find_map(|pack| {
        let file = pack.root_path.join("data").join(namespace).join(path);
        file.is_file().then_some(file)
    })
}

unsafe extern "C" fn read(id: Str, out: Sink) -> bool {
    // SAFETY: the id is borrowed for this call.
    let id = unsafe { id.str() };
    let Some(packs) = packs() else {
        return false;
    };
    let Some(file) = resolve(&packs, id) else {
        let Some(recipe) = vanilla_recipes().get(id) else {
            return false;
        };
        let json = recipe.source();
        // SAFETY: the bytes are live until the synchronous sink returns.
        unsafe { (out.put)(out.ctx, 0, Str::new(json.as_bytes())) };
        return true;
    };
    let Ok(handle) = fs::File::open(file) else {
        return false;
    };
    let mut bytes = Vec::new();
    let limit = u64::try_from(MAX_RESOURCE_BYTES).unwrap_or(u64::MAX);
    if handle.take(limit + 1).read_to_end(&mut bytes).is_err() || bytes.len() > MAX_RESOURCE_BYTES {
        return false;
    }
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
    for pack in packs {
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
};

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
}

static PACK_FILTERS: std::sync::Mutex<BTreeMap<&'static str, PackFilters>> =
    std::sync::Mutex::new(BTreeMap::new());

pub fn commit_pack_filters(mod_id: &'static str, items: Vec<String>, resources: Vec<String>) {
    if !items.is_empty() || !resources.is_empty() {
        PACK_FILTERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                mod_id,
                PackFilters {
                    items: items.into_iter().collect(),
                    resources: resources.into_iter().collect(),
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
    let Some(filters) = ids else {
        return Ok(source.to_owned());
    };
    crate::pack_item_filter::materialize(source, &filters.items, &filters.resources)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, from_str};

    use super::vanilla_recipes;

    fn generated(id: &str) -> Option<Value> {
        let recipe = vanilla_recipes().get(id)?;
        from_str(&recipe.source()).ok()
    }

    /// Both expected files are copied from the 26.3 server jar.
    #[test]
    fn cooking_matches_vanilla_files() -> serde_json::Result<()> {
        let smoking: Value = from_str(
            r#"{"type":"minecraft:smoking","category":"food","cookingtime":200,"experience":0.35,
            "ingredient":"minecraft:potato","result":{"id":"minecraft:baked_potato"}}"#,
        )?;
        let charcoal: Value = from_str(
            r##"{"type":"minecraft:smelting","cookingtime":200,"experience":0.15,
            "ingredient":"#minecraft:logs_that_burn","result":{"id":"minecraft:charcoal"}}"##,
        )?;
        assert_eq!(
            generated("minecraft:recipe/baked_potato_from_smoking.json"),
            Some(smoking)
        );
        assert_eq!(generated("minecraft:recipe/charcoal.json"), Some(charcoal));
        Ok(())
    }

    #[test]
    fn stonecutting_matches_vanilla_file() -> serde_json::Result<()> {
        let slab: Value = from_str(
            r#"{"type":"minecraft:stonecutting","ingredient":"minecraft:stone",
            "result":{"count":2,"id":"minecraft:stone_slab"}}"#,
        )?;
        assert_eq!(
            generated("minecraft:recipe/stone_slab_from_stone_stonecutting.json"),
            Some(slab)
        );
        Ok(())
    }

    #[test]
    fn ids_cannot_leave_the_data_directory() {
        assert!(super::valid_namespace("create.extra"));
        for namespace in ["", ".", ".."] {
            assert!(!super::valid_namespace(namespace), "{namespace:?}");
        }
    }

    #[test]
    fn ordered_stack_preserves_layers_and_rejects_oversize() -> std::io::Result<()> {
        use super::*;
        let root =
            std::env::temp_dir().join(format!("moddedmc-resource-stack-{}", std::process::id()));
        let mut packs = Vec::new();
        for name in ["low", "high"] {
            let pack = root.join(name);
            let directory = pack.join("data/test/maps");
            fs::create_dir_all(&directory)?;
            fs::write(directory.join("sample.json"), name.as_bytes())?;
            packs.push(LoadedDatapack {
                id: format!("file/{name}"),
                name: name.to_owned(),
                description: String::new(),
                pack_format: 97,
                root_path: pack,
                recipe_count: 0,
                function_count: 0,
                known_packs: Vec::new(),
            });
        }
        let id = "test:maps/sample.json";
        let expected = vec![
            ("file/low".to_owned(), b"low".to_vec()),
            ("file/high".to_owned(), b"high".to_vec()),
        ];
        let stack = collect_stack(&packs, id);
        packs.reverse();
        let reversed = collect_stack(&packs, id);
        let missing = collect_stack(&packs, "test:maps/missing.json");
        let invalid = collect_stack(&packs, "test:../sample.json");
        let vanilla = collect_stack(&packs, "minecraft:recipe/charcoal.json");
        let too_many = collect_stack(&vec![packs[0].clone(); MAX_RESOURCE_STACK_ENTRIES + 1], id);
        let mut long_identity = packs[0].clone();
        long_identity.id = "x".repeat(MAX_RESOURCE_PACK_ID_BYTES + 1);
        let invalid_identity = collect_stack(&[long_identity], id);
        fs::write(
            root.join("high/data/test/maps/sample.json"),
            vec![0; MAX_RESOURCE_BYTES],
        )?;
        let too_large = collect_stack(&vec![packs[0].clone(); 4], id);
        fs::write(
            root.join("low/data/test/maps/sample.json"),
            vec![0; MAX_RESOURCE_BYTES + 1],
        )?;
        let oversized = collect_stack(&packs, id);
        fs::remove_dir_all(&root)?;
        assert_eq!(stack, Some(expected.clone()));
        assert_eq!(reversed, Some(expected.into_iter().rev().collect()));
        assert_eq!(missing, None);
        assert_eq!(invalid, None);
        assert!(vanilla.is_some_and(|entries| entries.len() == 1 && entries[0].0 == "vanilla"));
        assert_eq!(oversized, None);
        assert_eq!(too_many, None);
        assert_eq!(invalid_identity, None);
        assert_eq!(too_large, None);
        Ok(())
    }
}
