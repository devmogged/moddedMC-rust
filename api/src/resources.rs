//! The server's merged datapack files, for mods that load their own data such as recipe types.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use crate::{InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi};

pub use abi::{
    MAX_RESOURCE_BYTES, MAX_RESOURCE_PACK_ID_BYTES, MAX_RESOURCE_SNBT_BYTES,
    MAX_RESOURCE_STACK_BYTES, MAX_RESOURCE_STACK_ENTRIES,
};

/// One file in an ordered datapack resource stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceEntry {
    pub pack_id: String,
    pub bytes: Vec<u8>,
}

/// A named preparation input and a pure, package-local recipe filter.
pub trait PackRecipeFilter {
    const SOURCE: &'static str;

    /// Return one bounded input; None preserves the last intact filter.
    fn snapshot() -> Option<Vec<u8>>;

    /// Return only declared recipe IDs excluded by the prepared input.
    fn excluded(source: &[u8]) -> Option<Vec<String>>;
}

#[derive(Clone, Copy)]
pub struct PackRecipeReload(&'static abi::PackRecipeReloadV1);

pub fn require_pack_recipe_reload() -> Result<PackRecipeReload, InterfaceUnavailable> {
    // SAFETY: request the complete registered table.
    unsafe { crate::require_interface(abi::PACK_RECIPE_RELOAD, 1) }.map(PackRecipeReload)
}

impl PackRecipeReload {
    /// Limit reload exclusions to this package's declared IDs. The host gives
    /// every participant with the same source key exactly one input snapshot.
    pub fn register<T: PackRecipeFilter>(
        self,
        registry: &mut Registry<'_>,
        ids: &[String],
    ) -> Result<(), RegistrationError> {
        let names = ids
            .iter()
            .map(|id| abi::Str::from(id.as_str()))
            .collect::<Vec<_>>();
        // SAFETY: all identifiers are lent for registration; the static callbacks stay loaded.
        RegistrationError::from_code(unsafe {
            (self.0.register)(
                registry.reg,
                abi::Str::from(T::SOURCE),
                names.as_ptr(),
                names.len(),
                snapshot_recipe_configuration::<T>,
                exclude_pack_recipes::<T>,
            )
        })
    }
}

unsafe extern "C" fn snapshot_recipe_configuration<T: PackRecipeFilter>(sink: abi::Sink) -> bool {
    let Some(bytes) = T::snapshot().filter(|data| data.len() <= abi::MAX_PACK_RECIPE_RELOAD_BYTES)
    else {
        return false;
    };
    // SAFETY: the host copies the borrowed snapshot before returning.
    unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&bytes)) };
    true
}

unsafe extern "C" fn exclude_pack_recipes<T: PackRecipeFilter>(
    input: abi::Str,
    sink: abi::Sink,
) -> bool {
    if input.len > abi::MAX_PACK_RECIPE_RELOAD_BYTES || (input.len != 0 && input.ptr.is_null()) {
        return false;
    }
    // SAFETY: the host lends its prepared bytes until this call returns.
    let Some(ids) = T::excluded(unsafe { input.bytes() })
        .filter(|ids| ids.len() <= abi::MAX_PACK_RECIPE_RELOAD_IDS)
    else {
        return false;
    };
    for id in &ids {
        // SAFETY: the host copies each borrowed identifier before returning.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::from(id.as_str())) };
    }
    true
}

#[derive(Clone, Copy)]
pub struct Resources(InterfacePrefix<abi::ResourcesV1>);

/// A machine's parsed recipe book, valid for a single published datapack generation.
pub struct RecipeCache<T>(Mutex<Option<(u64, Arc<T>)>>);

impl<T> Default for RecipeCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> RecipeCache<T> {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Keep the user's last intact book internally, but never return it for a
    /// different generation or publish a book read across a reload.
    pub fn current(
        &self,
        resources: Resources,
        load: impl FnOnce(Resources) -> Option<T>,
    ) -> Option<(u64, Arc<T>)> {
        self.resolve(|| resources.generation(), || load(resources))
    }

    /// Like current(), plus live publications to the settings-template directory.
    /// Old hosts continue to offer their ordinary merged datapack catalogue.
    pub fn current_settings_templates(
        &self,
        resources: Resources,
        load: impl FnOnce(Resources) -> Option<T>,
    ) -> Option<(u64, Arc<T>)> {
        self.resolve(
            || resources.settings_template_generation(),
            || load(resources),
        )
    }

    fn resolve(
        &self,
        generation: impl Fn() -> u64,
        load: impl FnOnce() -> Option<T>,
    ) -> Option<(u64, Arc<T>)> {
        let mut cache = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let start = generation();
        if start == 0 {
            return None;
        }
        if let Some((previous, book)) = cache.as_ref()
            && *previous == start
        {
            return Some((start, Arc::clone(book)));
        }
        let book = load()?;
        if generation() != start {
            return None;
        }
        let book = Arc::new(book);
        *cache = Some((start, Arc::clone(&book)));
        Some((start, book))
    }
}

pub fn require() -> Result<Resources, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:resources v1.
    unsafe {
        InterfacePrefix::require(
            abi::RESOURCES,
            1,
            std::mem::offset_of!(abi::ResourcesV1, disable_structure_set),
        )
    }
    .map(Resources)
}

unsafe extern "C" fn id(ctx: *mut std::ffi::c_void, _key: u64, value: abi::Str) {
    // SAFETY: ctx is the Vec the caller passed with this sink, and value is live until we return.
    let ids = unsafe { &mut *ctx.cast::<Vec<String>>() };
    // SAFETY: the host keeps value live until this sink returns.
    if let Ok(id) = std::str::from_utf8(unsafe { value.bytes() }) {
        ids.push(id.to_owned());
    }
}

#[derive(Default)]
struct StackSink {
    entries: Vec<ResourceEntry>,
    next: u64,
    valid: bool,
}

unsafe extern "C" fn stack_entry(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the caller passes a live StackSink and the host borrows bytes for this call.
    let sink = unsafe { &mut *ctx.cast::<StackSink>() };
    if !sink.valid || key != sink.next {
        sink.valid = false;
        return;
    }
    // SAFETY: the host keeps the bytes live until the sink returns.
    let bytes = unsafe { value.bytes() };
    if key.is_multiple_of(2) {
        let Ok(pack_id) = std::str::from_utf8(bytes) else {
            sink.valid = false;
            return;
        };
        sink.entries.push(ResourceEntry {
            pack_id: pack_id.to_owned(),
            bytes: Vec::new(),
        });
    } else if let Some(entry) = sink.entries.last_mut() {
        entry.bytes.extend_from_slice(bytes);
    } else {
        sink.valid = false;
        return;
    }
    sink.next += 1;
}

impl Resources {
    /// Read selected files from the merged recipe directory in host order.
    /// A rejected path isn't read, and an unavailable resource isn't yielded.
    pub fn recipe_files(
        self,
        include: impl Fn(&str) -> bool,
    ) -> Option<impl Iterator<Item = (String, Vec<u8>)>> {
        Some(selected_recipe_files(
            self.list("recipe")?,
            include,
            move |id| self.read(id),
        ))
    }

    /// Build a native item-machine book from the merged recipe directory.
    /// The caller still owns recipe type and debit rules. Supply this through
    /// `RecipeCache::current` to publish only a complete generation.
    pub fn item_recipe_book<T: Default>(
        self,
        add: impl FnMut(
            &mut T,
            String,
            &[u8],
            &mut dyn FnMut(&str) -> Vec<String>,
            &dyn Fn(&[u8]) -> bool,
        ),
    ) -> Option<T> {
        self.item_recipe_book_filtered(|_| true, add)
    }

    /// Build a book with an explicit pre-read resource policy.
    pub fn item_recipe_book_filtered<T: Default>(
        self,
        include: impl Fn(&str) -> bool,
        mut add: impl FnMut(
            &mut T,
            String,
            &[u8],
            &mut dyn FnMut(&str) -> Vec<String>,
            &dyn Fn(&[u8]) -> bool,
        ),
    ) -> Option<T> {
        let tags = crate::tags::require().ok()?;
        let stacks = crate::stacks::require().ok()?;
        let mut book = T::default();
        let mut values = item_recipe_tags(tags);
        let valid = |stack: &[u8]| stacks.info(stack).is_some_and(|info| info.max_count > 0);
        for (id, bytes) in self.recipe_files(include)? {
            add(&mut book, id, &bytes, &mut values, &valid);
        }
        Some(book)
    }

    pub fn require_pack_resource_filter(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                disable_pack_resource
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:resources.disable_pack_resource",
                version: 1,
            })
    }

    /// Exclude a file in this mod's packaged datapack using `namespace:directory/path.json`.
    pub fn disable_pack_resource(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                disable_pack_resource
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the append-only field is present and both arguments are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).disable_pack_resource).read())(reg.reg, abi::Str::from(id))
        })
    }

    pub fn require_packaged_mod_presence(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ResourcesV1, packaged_mod_present))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::RESOURCES,
                version: 1,
            })
    }

    /// Check the manifests discovered at startup, independent of registration order.
    pub fn packaged_mod_present(self, id: &str) -> Option<bool> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ResourcesV1, packaged_mod_present))?;
        // SAFETY: the size check covers the callback and the ID is borrowed synchronously.
        Some(unsafe { ((&raw const (*table).packaged_mod_present).read())(abi::Str::from(id)) })
    }

    pub fn require_pack_item_filter(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ResourcesV1, disable_pack_item))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::RESOURCES,
                version: 1,
            })
    }

    /// Register a startup exclusion in this mod's own packaged datapack only.
    pub fn disable_pack_item(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ResourcesV1, disable_pack_item))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: table size checked, registration and id are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((*table).disable_pack_item)(reg.reg, abi::Str::new(id.as_bytes()))
        })
    }

    /// Vanilla `ResourceManager.listResources`: the sorted `namespace:directory/...` ids of every
    /// file under `data/<namespace>/<directory>/`. `None` before datapacks load.
    pub fn list(self, directory: &str) -> Option<Vec<String>> {
        let mut ids = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut ids).cast(),
            put: id,
        };
        // SAFETY: the directory is borrowed for the call and the sink fills the local Vec.
        unsafe { ((*self.0.ptr).list)(abi::Str::new(directory.as_bytes()), sink) }.then_some(ids)
    }

    /// The highest-priority pack's bytes for a `list` id.
    pub fn read(self, id: &str) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the id is borrowed for the call and the sink fills the local Vec.
        unsafe { ((*self.0.ptr).read)(abi::Str::new(id.as_bytes()), sink) }.then_some(data)
    }

    /// 0 before datapacks load, then a new value after every load, `/reload` included.
    pub fn generation(self) -> u64 {
        // SAFETY: the table is live for the program.
        unsafe { ((*self.0.ptr).generation)() }
    }

    /// Decode a complete SNBT compound from an already-read datapack file.
    /// Older hosts, oversized source and malformed or partial documents return None.
    pub fn parse_snbt_compound(self, source: &[u8]) -> Option<Vec<u8>> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ResourcesV1, parse_snbt_compound))?;
        if source.len() > MAX_RESOURCE_SNBT_BYTES {
            return None;
        }
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the append-only field is present and both buffers are borrowed synchronously.
        unsafe { ((*table).parse_snbt_compound)(abi::Str::new(source), sink) }.then_some(data)
    }

    /// All contributing files, lowest priority first, for a generation
    /// obtained from `generation()`. Returns None for missing/invalid IDs,
    /// stale generations, unsupported hosts or exceeded bounds. Cache parsed
    /// data only while the generation is unchanged; files are read from disk.
    pub fn read_stack(self, id: &str, generation: u64) -> Option<Vec<ResourceEntry>> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ResourcesV1, read_stack))?;
        let mut data = StackSink {
            valid: true,
            ..Default::default()
        };
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: stack_entry,
        };
        // SAFETY: the table includes the field; id and sink are live for this call.
        let ok = unsafe { ((*table).read_stack)(abi::Str::new(id.as_bytes()), generation, sink) };
        (ok && data.valid && data.next.is_multiple_of(2) && !data.entries.is_empty())
            .then_some(data.entries)
    }

    pub fn supports_settings_template_export(self) -> bool {
        self.0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                publish_settings_template
            ))
            .is_some()
    }

    /// Publish current inventory settings (not inventory contents) in the
    /// online player's save datapack. No filesystem location is accepted.
    pub fn publish_settings_template(
        self,
        world: crate::content::World<'_>,
        player: &crate::Player<'_>,
        name: &str,
        source: &[u8],
    ) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::ResourcesV1,
            publish_settings_template
        )) else {
            return false;
        };
        // SAFETY: handles and both byte buffers are borrowed synchronously.
        unsafe {
            ((*table).publish_settings_template)(
                world.raw(),
                player.raw,
                abi::Str::new(name.as_bytes()),
                abi::Str::new(source),
            )
        }
    }

    fn settings_template_generation(self) -> u64 {
        let Some(table) = self.0.upto(std::mem::offset_of!(
            abi::ResourcesV1,
            settings_template_generation
        )) else {
            return self.generation();
        };
        // SAFETY: the field is present in the advertised optional suffix.
        unsafe { ((*table).settings_template_generation)() }
    }

    pub fn require_structure_switch(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                disable_structure_set
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::RESOURCES,
                version: 1,
            })
    }

    /// Register a startup exclusion; the structure itself remains in the registry.
    pub fn disable_structure_set(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                disable_structure_set
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: table size checked, registration and id are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((*table).disable_structure_set)(reg.reg, abi::Str::new(id.as_bytes()))
        })
    }
}

fn selected_recipe_files(
    paths: Vec<String>,
    include: impl Fn(&str) -> bool,
    mut read: impl FnMut(&str) -> Option<Vec<u8>>,
) -> impl Iterator<Item = (String, Vec<u8>)> {
    paths.into_iter().filter_map(move |id| {
        if !include(&id) {
            return None;
        }
        let bytes = read(&id)?;
        Some((id, bytes))
    })
}

/// One per-load cache for resolved item tags; never survives a book reload.
pub fn item_recipe_tags(tags: crate::tags::Tags) -> impl FnMut(&str) -> Vec<String> {
    cached_recipe_tags(move |tag| tags.values("item", tag).unwrap_or_default())
}

fn cached_recipe_tags(
    mut values: impl FnMut(&str) -> Vec<String>,
) -> impl FnMut(&str) -> Vec<String> {
    let mut cache = HashMap::new();
    move |tag| {
        cache
            .entry(tag.to_owned())
            .or_insert_with(|| values(tag))
            .clone()
    }
}

#[cfg(test)]
mod recipe_walk_tests {
    use super::{cached_recipe_tags, selected_recipe_files};

    #[test]
    fn filter_precedes_read_and_keeps_original_precedence() {
        let paths = ["z", "manual", "missing", "a"].map(str::to_owned).to_vec();
        let mut reads = Vec::new();
        let files: Vec<_> = selected_recipe_files(
            paths,
            |id| id != "manual",
            |id| {
                reads.push(id.to_owned());
                (id != "missing").then(|| id.as_bytes().to_vec())
            },
        )
        .collect();
        assert_eq!(reads, ["z", "missing", "a"]);
        assert_eq!(
            files,
            [("z".into(), b"z".to_vec()), ("a".into(), b"a".to_vec())]
        );
    }

    #[test]
    fn empty_and_populated_tag_values_are_cached_only_for_one_book() {
        use std::cell::Cell;

        let calls = Cell::new(0);
        let resolve = |tag: &str| {
            calls.set(calls.get() + 1);
            if tag == "empty" {
                Vec::new()
            } else {
                vec![tag.into()]
            }
        };
        let mut first = cached_recipe_tags(resolve);
        assert!(first("empty").is_empty());
        assert!(first("empty").is_empty());
        first("ore").clear();
        assert_eq!(first("ore"), ["ore"]);
        let mut second = cached_recipe_tags(resolve);
        assert_eq!(second("ore"), ["ore"]);
        assert_eq!(calls.get(), 3);
    }
}

#[cfg(test)]
mod recipe_cache_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_reload_during_read_cannot_publish_a_partial_book() {
        let cache = RecipeCache::new();
        let generation = Cell::new(0);
        let not_ready = cache.resolve(|| generation.get(), || Some("not-ready"));
        assert!(not_ready.is_none());

        generation.set(1);
        let (_, first) = cache
            .resolve(|| generation.get(), || Some("first"))
            .unwrap();
        let (_, same) = cache
            .resolve(|| generation.get(), || panic!("already cached"))
            .unwrap();
        assert!(Arc::ptr_eq(&first, &same));

        generation.set(2);
        let raced = cache.resolve(
            || generation.get(),
            || {
                generation.set(3);
                Some("incomplete")
            },
        );
        assert!(raced.is_none());
        let (number, next) = cache
            .resolve(|| generation.get(), || Some("complete"))
            .unwrap();
        assert_eq!(number, 3);
        assert_eq!(*next, "complete");
        assert_eq!(*first, "first");
    }

    #[test]
    fn boolean_presence_is_cached_only_for_its_resource_generation() {
        let cache = RecipeCache::new();
        let generation = Cell::new(1);
        let (epoch, absent) = cache.resolve(|| generation.get(), || Some(false)).unwrap();
        assert_eq!(epoch, 1);
        assert!(!*absent);
        let (_, still_absent) = cache
            .resolve(
                || generation.get(),
                || panic!("negative lookup already cached"),
            )
            .unwrap();
        assert!(!*still_absent);

        generation.set(2);
        let (epoch, present) = cache.resolve(|| generation.get(), || Some(true)).unwrap();
        assert_eq!(epoch, 2);
        assert!(*present);

        generation.set(3);
        assert!(
            cache
                .resolve(
                    || generation.get(),
                    || {
                        generation.set(4);
                        Some(true)
                    },
                )
                .is_none()
        );
        let (epoch, absent) = cache.resolve(|| generation.get(), || Some(false)).unwrap();
        assert_eq!(epoch, 4);
        assert!(!*absent);
    }
}

/// Use a legacy singular input only when the plural declaration is empty.
pub fn single_recipe_input<'a, T>(plural: &'a [T], legacy: Option<&'a T>) -> Option<&'a T> {
    match plural {
        [one] => Some(one),
        [] => legacy,
        _ => None,
    }
}

/// Accept exactly the caller's reviewed nonempty result range.
pub fn bounded_recipe_results<T>(results: &[T], maximum: usize) -> Option<&[T]> {
    (1..=maximum).contains(&results.len()).then_some(results)
}

#[cfg(test)]
mod recipe_envelope_tests {
    use super::{bounded_recipe_results, single_recipe_input};

    #[test]
    fn plural_precedence_and_legacy_fallback_are_explicit() {
        assert_eq!(single_recipe_input(&[1], Some(&2)), Some(&1));
        assert_eq!(single_recipe_input(&[], Some(&2)), Some(&2));
        assert_eq!(single_recipe_input::<i32>(&[], None), None);
        assert_eq!(single_recipe_input(&[1, 2], Some(&3)), None);
    }

    #[test]
    fn charging_and_energising_have_distinct_nonempty_limits() {
        assert_eq!(bounded_recipe_results::<u8>(&[], 16), None);
        assert!(bounded_recipe_results(&[0; 4], 4).is_some());
        assert!(bounded_recipe_results(&[0; 5], 4).is_none());
        assert!(bounded_recipe_results(&[0; 16], 16).is_some());
        assert!(bounded_recipe_results(&[0; 17], 16).is_none());
    }
}
