//! Snapshot recipe exclusions once per datapack generation without mutating earlier views.

use std::{
    collections::BTreeSet,
    ffi::c_void,
    sync::{Arc, Mutex, PoisonError},
};

use moddedmc_api::abi::{self, Sink, Str};
use pumpkin_core::data::datapack::{DatapackArchive, DatapackLoadMemo};

use super::{PackFilters, valid_namespace, valid_path};
use crate::mmc_archive::MmcArchive;

const MAX_ID_BYTES: usize = 256;

#[derive(Clone)]
pub struct Rule {
    source_id: String,
    recipes: BTreeSet<String>,
    read: abi::RecipeReloadSource,
    exclude: abi::RecipeReloadExclusions,
}

pub static TABLE: abi::PackRecipeReloadV1 = abi::PackRecipeReloadV1 {
    size: size_of::<abi::PackRecipeReloadV1>(),
    register,
};

fn parse_id(id: Str) -> Option<String> {
    if !(1..=MAX_ID_BYTES).contains(&id.len) || id.ptr.is_null() {
        return None;
    }
    // SAFETY: registration and sink callbacks borrow this bounded identifier.
    let value = unsafe { id.str() };
    let (ns, path) = value.split_once(':')?;
    (valid_namespace(ns) && valid_path(path)).then(|| value.to_owned())
}

unsafe extern "C" fn register(
    reg: abi::Reg,
    source: Str,
    recipes: *const Str,
    count: usize,
    read: abi::RecipeReloadSource,
    exclude: abi::RecipeReloadExclusions,
) -> i32 {
    if !(1..=abi::MAX_PACK_RECIPE_RELOAD_IDS).contains(&count) || recipes.is_null() {
        return abi::code::INVALID_DEFINITION;
    }
    let Some(source_id) = parse_id(source) else {
        return abi::code::INVALID_DEFINITION;
    };
    // SAFETY: registration lends exactly count descriptors for this call.
    let recipes = unsafe { std::slice::from_raw_parts(recipes, count) }
        .iter()
        .copied()
        .map(parse_id)
        .collect::<Option<BTreeSet<_>>>();
    let Some(recipes) = recipes.filter(|recipes| recipes.len() == count) else {
        return abi::code::INVALID_DEFINITION;
    };
    // SAFETY: reg is the live staging handle used for startup registration.
    let staging = unsafe { crate::native::staging(reg) };
    if staging.reload_pack_recipes.is_some() {
        return abi::code::INVALID_DEFINITION;
    }
    staging.reload_pack_recipes = Some(Rule {
        source_id,
        recipes,
        read,
        exclude,
    });
    abi::code::OK
}

#[derive(Default)]
struct Input {
    value: Option<Arc<[u8]>>,
    invalid: bool,
}

unsafe extern "C" fn put_bytes(ctx: *mut c_void, key: u64, input: Str) {
    // SAFETY: the host lends its Input record only during the synchronous source call.
    let Some(target) = (unsafe { ctx.cast::<Input>().as_mut() }) else {
        return;
    };
    if key != 0
        || input.len > abi::MAX_PACK_RECIPE_RELOAD_BYTES
        || (input.len != 0 && input.ptr.is_null())
        || target.value.is_some()
    {
        target.invalid = true;
        return;
    }
    // SAFETY: the bounded slice is lent for this callback.
    target.value = Some(Arc::from(unsafe { input.bytes() }));
}

struct Selection<'a> {
    allowed: &'a BTreeSet<String>,
    exclusions: BTreeSet<String>,
    invalid: bool,
}

unsafe extern "C" fn put_exclusion(ctx: *mut c_void, key: u64, value: Str) {
    // SAFETY: the host lends a Selection only during the synchronous filter call.
    let Some(selection) = (unsafe { ctx.cast::<Selection<'_>>().as_mut() }) else {
        return;
    };
    if selection.invalid {
        return;
    }
    let Some(id) = parse_id(value) else {
        selection.invalid = true;
        return;
    };
    if key != 0 || !selection.allowed.contains(&id) || !selection.exclusions.insert(id) {
        selection.invalid = true;
    }
}

impl Rule {
    fn input(&self) -> Option<Arc<[u8]>> {
        let mut input = Input::default();
        // SAFETY: the callback was registered by a live packaged library, and the sink is borrowed.
        let success = unsafe {
            (self.read)(Sink {
                ctx: (&raw mut input).cast(),
                put: put_bytes,
            })
        };
        (success && !input.invalid).then_some(input.value).flatten()
    }

    fn evaluate(&self, input: &[u8]) -> Option<BTreeSet<String>> {
        let mut result = Selection {
            allowed: &self.recipes,
            exclusions: BTreeSet::new(),
            invalid: false,
        };
        // SAFETY: the immutable input and bounded output sink outlive the callback.
        let success = unsafe {
            (self.exclude)(
                Str::new(input),
                Sink {
                    ctx: (&raw mut result).cast(),
                    put: put_exclusion,
                },
            )
        };
        (success && !result.invalid).then_some(result.exclusions)
    }

    pub(super) fn files(&self, excluded: Option<&BTreeSet<String>>) -> BTreeSet<String> {
        excluded
            .unwrap_or(&self.recipes)
            .iter()
            .filter_map(|id| id.split_once(':'))
            .flat_map(|(ns, id)| {
                [
                    format!("data/{ns}/recipe/{id}.json"),
                    format!("data/{ns}/recipes/{id}.json"),
                ]
            })
            .collect()
    }

    /// Extracted legacy packs still receive these rules once at startup.
    pub(super) fn startup_files(&self) -> BTreeSet<String> {
        let excluded = self.input().and_then(|input| self.evaluate(&input));
        self.files(excluded.as_ref())
    }
}

struct Filtered {
    exclusions: BTreeSet<String>,
    view: Arc<dyn DatapackArchive>,
}

pub(super) struct ReloadingRecipeArchive {
    base: Arc<MmcArchive>,
    rule: Rule,
    statics: PackFilters,
    current: Mutex<Filtered>,
}

impl ReloadingRecipeArchive {
    pub(super) fn wrap(
        base: Arc<MmcArchive>,
        statics: PackFilters,
        rule: Rule,
    ) -> Result<Arc<dyn DatapackArchive>, String> {
        // Before any valid input, close only the declared recipes. A malformed reload must not
        // restore recipes by exposing the raw source or hide unrelated package content.
        let mut exclusions = rule.files(None);
        exclusions.extend(statics.resources.iter().cloned());
        let view =
            crate::pack_item_filter::filter_archive(Arc::clone(&base), &statics.items, &exclusions)
                .map_err(|e| e.to_string())?;
        Ok(Arc::new(Self {
            base,
            rule,
            statics,
            current: Mutex::new(Filtered { exclusions, view }),
        }))
    }

    fn current(&self) -> Arc<dyn DatapackArchive> {
        Arc::clone(
            &self
                .current
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .view,
        )
    }
}

impl DatapackArchive for ReloadingRecipeArchive {
    fn paths(&self) -> Vec<String> {
        self.current().paths()
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.current().read(path)
    }

    fn read_all(&self) -> Vec<(String, Vec<u8>)> {
        self.current().read_all()
    }

    fn snapshot_for_load(&self, memo: &mut DatapackLoadMemo) -> Option<Arc<dyn DatapackArchive>> {
        let disabled = memo
            .capture_bytes(&self.rule.source_id, || self.rule.input())
            .and_then(|input| self.rule.evaluate(&input));
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(disabled) = disabled {
            let mut exclusions = self.rule.files(Some(&disabled));
            exclusions.extend(self.statics.resources.iter().cloned());
            if current.exclusions != exclusions {
                match crate::pack_item_filter::filter_archive(
                    Arc::clone(&self.base),
                    &self.statics.items,
                    &exclusions,
                ) {
                    Ok(view) => *current = Filtered { exclusions, view },
                    Err(error) => tracing::warn!(
                        recipe_config_source = %self.rule.source_id,
                        %error,
                        "Retaining the last valid packaged recipe filter"
                    ),
                }
            }
        }
        Some(Arc::clone(&current.view))
    }
}
