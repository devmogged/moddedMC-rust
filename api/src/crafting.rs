//! Crafting with the world's vanilla and datapack recipes.

use std::mem::offset_of;

use std::sync::OnceLock;

use crate::{
    InterfacePrefix, InterfaceUnavailable, Player, RegistrationError, Registry, abi,
    content::World, guard,
};

pub use abi::{MAX_CRAFTING_CHOICES, MAX_CRAFTING_SIDE};

#[derive(Clone, Copy)]
pub struct Crafting(InterfacePrefix<abi::CraftingV1>);

/// Input slot roles at a smithing table.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmithingRole {
    Template = 0,
    Base = 1,
    Addition = 2,
}

#[derive(Default)]
pub struct RecipeMatch {
    /// Product as saved stack NBT.
    pub result: Vec<u8>,
    /// Absent when the engine has no id for the built-in recipe.
    pub id: Option<String>,
    pub serializer: String,
}

/// Recipe types covered by the live fixed-input catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecipeKind {
    Crafting,
    Smelting,
    Blasting,
    Smoking,
    Smithing,
}

#[derive(Debug)]
pub struct RecipeDefinition {
    pub id: String,
    pub kind: RecipeKind,
    /// The width and height of a shaped recipe, if applicable.
    pub shape: Option<(u8, u8)>,
    /// Row-major cells for shaped recipes. An absent cell must be empty.
    /// A definition without any cells is a special recipe.
    pub ingredients: Vec<Option<Vec<String>>>,
}

#[derive(Debug)]
pub struct RecipeCatalogEntry {
    pub recipe: RecipeDefinition,
    /// The fixed crafting output item, when exposed by the host.
    pub output: Option<String>,
}

/// The origin of a fixed crafting row in the native provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeCraftingCatalogSource {
    Compiled,
    Dynamic,
}

/// Ordered, membership-checked operands when their exact native source is known.
#[derive(Debug, PartialEq, Eq)]
pub struct OrderedCraftingCatalogSource {
    pub origin: NativeCraftingCatalogSource,
    /// None means order unavailable for that cell, an empty vector means an empty cell.
    pub ordered_ingredients: Vec<Option<Vec<String>>>,
}

#[derive(Debug)]
pub struct SourcedRecipeCatalogEntry {
    pub entry: RecipeCatalogEntry,
    /// Absent when the host does not supply this optional catalog extension.
    pub source: Option<OrderedCraftingCatalogSource>,
}

/// Ingredient alternatives and effective remainder for an original grid cell.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct PlacementCell {
    pub alternatives: Vec<String>,
    /// Saved stack NBT, or None when crafting consumes the ingredient without a remainder.
    pub remainder: Option<Vec<u8>>,
}

/// The selected recipe and its original row-major grid cells (including empty cells).
pub struct PlacementMatch {
    pub recipe: RecipeMatch,
    pub cells: Vec<PlacementCell>,
}

/// A positioned match plus the original source identity of a compiled vanilla recipe.
pub struct SourcedPlacementMatch {
    pub placement: PlacementMatch,
    /// None for datapack recipes, older hosts, or unavailable/ambiguous vanilla provenance.
    /// Existing synthetic selection IDs are still in `placement.recipe.id`.
    pub vanilla_source_id: Option<String>,
}

struct PlacementReadback {
    result: SourcedPlacementMatch,
    source_seen: bool,
}

/// A discovered recipe's canonical ingredient order, before consumer-specific
/// positioning in a crafting grid. Shapeless recipes use a packed row-major layout.
pub struct DiscoveredRecipe {
    pub recipe: RecipeMatch,
    pub width: u8,
    pub height: u8,
    pub shaped: bool,
    /// Exact supplied stack bytes; empty vectors represent empty cells.
    pub cells: Vec<Vec<u8>>,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CookingKind {
    Smelting = 0,
    Smoking = 1,
    Blasting = 2,
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct CookingRecipe {
    pub result: Vec<u8>,
    pub id: String,
    pub ticks: u32,
    pub experience: f32,
}

/// Round the actual cooking take's fractional experience and retain any unpaid fraction.
pub fn take_cooking_experience(stored: &mut f32) -> u32 {
    use std::hash::{BuildHasher, RandomState};
    let draw = RandomState::new().hash_one(0u8) >> 11;
    let unit = draw as f64 / (1u64 << 53) as f64;
    let mut paid = stored.floor() as u32;
    if unit < f64::from(stored.fract()) {
        paid = paid.saturating_add(1);
    }
    *stored = (*stored - paid as f32).max(0.0);
    paid
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnvilResult {
    pub result: Vec<u8>,
    pub levels: i32,
    pub base_count: u8,
    pub addition_count: u8,
}

unsafe extern "C" fn anvil_callback<F: FnOnce(AnvilResult) -> bool>(
    ctx: *mut std::ffi::c_void,
    result: abi::Str,
    levels: i32,
    base_count: u8,
    addition_count: u8,
) -> bool {
    guard("anvil transaction", false, || {
        if result.len == 0 || levels <= 0 || base_count == 0 {
            return false;
        }
        // SAFETY: callback and result bytes are borrowed for the synchronous call.
        let callback = unsafe { &mut *ctx.cast::<Option<F>>() }.take();
        callback.is_some_and(|callback| {
            callback(AnvilResult {
                result: unsafe { result.bytes() }.to_vec(),
                levels,
                base_count,
                addition_count,
            })
        })
    })
}

unsafe extern "C" fn cooking_match(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: caller supplies its local recipe and the sink's borrowed bytes.
    let (recipe, value) = unsafe { (&mut *ctx.cast::<CookingRecipe>(), value.bytes()) };
    match key {
        0 => recipe.result = value.to_vec(),
        1 => recipe.id = std::str::from_utf8(value).unwrap_or_default().to_owned(),
        2 => recipe.ticks = value.try_into().map(u32::from_le_bytes).unwrap_or(0),
        3 => recipe.experience = value.try_into().map(f32::from_le_bytes).unwrap_or(f32::NAN),
        _ => {}
    }
}

/// Matches in the same stable engine order as normal crafting, without
/// deduplicating conflicting recipes that happen to share an output.
pub struct RecipeChoices {
    pub matches: Vec<RecipeMatch>,
    /// Additional matching definitions exist beyond the requested bound.
    pub truncated: bool,
}

/// A matched recipe for a finisher: the input slots in order (empty for an empty slot)
/// and the plain recipe result, all as saved stacks.
pub struct Finish<'a> {
    pub recipe: &'a str,
    pub grid: Vec<&'a [u8]>,
    pub result: &'a [u8],
}

/// The finished result and any per-slot remainders that replace the default ones.
pub struct Finished {
    pub result: Vec<u8>,
    pub remainders: Vec<(usize, Vec<u8>)>,
}

/// Input selection for an already matched recipe; payment and mutation stay with its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinisherKind {
    CarryUpgrade,
    Recolor,
    /// Required storage part in addition to exactly one declared storage source.
    Storage(&'static str),
    /// Enchantment and exact level; zero is a real released argument.
    Book(&'static str, i64),
}

#[derive(Clone, Copy, Debug)]
pub struct ReleasedFinisher {
    pub recipe: &'static str,
    pub sources: &'static [&'static str],
    pub output: &'static str,
    pub kind: FinisherKind,
}

/// Match an original exact item or a live item tag. A generated static item is
/// never expanded through a synthetic replacement tag.
pub fn matches_item_selector(
    selector: &str,
    item: &str,
    in_tag: impl FnOnce(&str, &str) -> bool,
) -> bool {
    selector
        .strip_prefix('#')
        .map_or_else(|| selector == item, |tag| in_tag(tag, item))
}

impl ReleasedFinisher {
    pub const fn new(
        recipe: &'static str,
        sources: &'static [&'static str],
        output: &'static str,
        kind: FinisherKind,
    ) -> Self {
        Self {
            recipe,
            sources,
            output,
            kind,
        }
    }

    /// Match only the actual released primary item or live tag; never infer from the output ID.
    pub fn accepts(self, item: &str, mut in_tag: impl FnMut(&str, &str) -> bool) -> bool {
        self.sources
            .iter()
            .any(|source| matches_item_selector(source, item, &mut in_tag))
    }
}

/// One lookup per matched craft, not a scan of every colored variant.
pub struct ReleasedFinishers {
    rows: &'static [ReleasedFinisher],
    index: OnceLock<std::collections::HashMap<&'static str, &'static ReleasedFinisher>>,
}

impl ReleasedFinishers {
    pub const fn new(rows: &'static [ReleasedFinisher]) -> Self {
        Self {
            rows,
            index: OnceLock::new(),
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = &str> + '_ {
        self.rows.iter().map(|row| row.recipe)
    }

    pub fn get(&self, recipe: &str) -> Option<&'static ReleasedFinisher> {
        self.index
            .get_or_init(|| self.rows.iter().map(|row| (row.recipe, row)).collect())
            .get(recipe)
            .copied()
    }
}

/// Returns None to reject the match.
pub type OnFinish = fn(&Finish<'_>) -> Option<Finished>;
static ON_FINISH: OnceLock<OnFinish> = OnceLock::new();

pub struct NativeRecipe<'a> {
    pub serializer: &'a str,
    pub recipe: &'a str,
    pub width: u8,
    pub height: u8,
    /// Row-major saved stacks, with empty slices for empty slots.
    pub grid: Vec<&'a [u8]>,
}

/// Match and assemble without changing the inputs or other game state.
pub type OnMatch = fn(&NativeRecipe<'_>) -> Option<Finished>;
// One dispatcher per registration mode lets a mod provide ordinary recipes
// and fallbacks without sharing remainder or precedence rules.
const REGULAR: usize = 0;
const EXACT_REMAINDERS: usize = 1;
const FALLBACK: usize = 2;
const PAID_PREVIEW: usize = 3;
static ON_MATCH: [OnceLock<OnMatch>; 4] = [const { OnceLock::new() }; 4];

fn register_matchers<const MODE: usize>(
    registry: &mut Registry<'_>,
    serializers: &[(&str, Option<&str>)],
    on_match: OnMatch,
    register: unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::CraftingMatchFn) -> i32,
) -> Result<(), RegistrationError> {
    ON_MATCH[MODE]
        .set(on_match)
        .map_err(|_| RegistrationError::DuplicateId)?;
    for &(serializer, required_item) in serializers {
        // SAFETY: the caller read the size-checked field and the inputs are borrowed.
        RegistrationError::from_code(unsafe {
            register(
                registry.reg,
                serializer.into(),
                required_item.unwrap_or_default().into(),
                dispatch_match::<MODE>,
            )
        })?;
    }
    Ok(())
}

unsafe extern "C" fn dispatch_match<const MODE: usize>(
    serializer: abi::Str,
    recipe: abi::Str,
    width: u8,
    height: u8,
    grid: *const abi::Str,
    out: abi::Sink,
) -> bool {
    guard("native crafting match", false, || {
        let Some(on_match) = ON_MATCH[MODE].get() else {
            return false;
        };
        if !(1..=abi::MAX_CRAFTING_SIDE).contains(&width)
            || !(1..=abi::MAX_CRAFTING_SIDE).contains(&height)
            || grid.is_null()
        {
            return false;
        }
        // SAFETY: the host borrows two IDs and width * height stack views for this call.
        let input = unsafe {
            NativeRecipe {
                serializer: serializer.str(),
                recipe: recipe.str(),
                width,
                height,
                grid: std::slice::from_raw_parts(grid, usize::from(width) * usize::from(height))
                    .iter()
                    .map(|slot| slot.bytes())
                    .collect(),
            }
        };
        let Some(finished) = on_match(&input) else {
            return false;
        };
        emit_finished(&finished, input.grid.len(), out)
    })
}

/// Read a pair of nonempty physical ingredients in original grid order.
pub fn exact_pair<'a>(grid: &[&'a [u8]]) -> Option<[(usize, &'a [u8]); 2]> {
    let mut filled = grid
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, raw)| !raw.is_empty());
    let pair = [filled.next()?, filled.next()?];
    filled.next().is_none().then_some(pair)
}

/// One actual authorized native crafting take. This is never called by matching,
/// recipe lookup, or by another mod's machine/virtual crafting grid.
pub struct PaidCrafting<'a> {
    pub recipe: &'a str,
    pub player: [u8; 16],
    pub width: u8,
    pub height: u8,
    pub grid: Vec<&'a [u8]>,
    pub archive: Option<&'a [u8]>,
}

pub struct PaidCraftingResult {
    pub finished: Finished,
    pub archive: Vec<u8>,
}

pub type OnPaidCrafting = fn(&PaidCrafting<'_>) -> Option<PaidCraftingResult>;
static ON_PAID_CRAFTING: OnceLock<OnPaidCrafting> = OnceLock::new();
static ON_MATCHED_PAID_CRAFTING: OnceLock<OnPaidCrafting> = OnceLock::new();

pub enum MatchedPaidPreview {
    Ordinary,
    Rejected,
    Paid(Finished),
}

pub type OnMatchedPaidPreview = fn(&Finish<'_>) -> MatchedPaidPreview;
static ON_MATCHED_PAID_PREVIEW: OnceLock<OnMatchedPaidPreview> = OnceLock::new();

unsafe extern "C" fn preview_matched_paid_crafting(
    recipe: abi::Str,
    grid: *const abi::Str,
    count: usize,
    result: abi::Str,
    out: abi::Sink,
) -> i32 {
    guard(
        "matched paid craft preview",
        abi::MATCHED_CRAFT_REJECTED,
        || {
            let Some(preview) = ON_MATCHED_PAID_PREVIEW.get() else {
                return abi::MATCHED_CRAFT_REJECTED;
            };
            if !(1..=usize::from(abi::MAX_CRAFTING_SIDE).pow(2)).contains(&count) || grid.is_null()
            {
                return abi::MATCHED_CRAFT_REJECTED;
            }
            // SAFETY: the host lends the exact matched recipe, bounded grid and ordinary result.
            let finish = unsafe {
                Finish {
                    recipe: recipe.str(),
                    grid: std::slice::from_raw_parts(grid, count)
                        .iter()
                        .map(|slot| slot.bytes())
                        .collect(),
                    result: result.bytes(),
                }
            };
            match preview(&finish) {
                MatchedPaidPreview::Ordinary => abi::MATCHED_CRAFT_ORDINARY,
                MatchedPaidPreview::Paid(finished) if emit_finished(&finished, count, out) => {
                    abi::MATCHED_CRAFT_PAID
                }
                _ => abi::MATCHED_CRAFT_REJECTED,
            }
        },
    )
}

pub struct MatchedPaidCraftingRoute<'a> {
    pub recipe: &'a str,
    pub anchor: &'a str,
    pub result: &'a str,
    pub archive: crate::saved_data::Key,
}

unsafe extern "C" fn plan_paid_crafting<const MATCHED: bool>(
    raw: *const abi::PaidCraftingRequest,
    out: abi::Sink,
) -> bool {
    guard("paid native craft plan", false, || {
        // SAFETY: the registered host borrows this record and its bounded spans until return.
        let Some(request) = (unsafe { raw.as_ref() }) else {
            return false;
        };
        let width = request.width;
        let height = request.height;
        if !(1..=abi::MAX_CRAFTING_SIDE).contains(&width)
            || !(1..=abi::MAX_CRAFTING_SIDE).contains(&height)
            || request.grid.is_null()
            || request.archive.len > abi::MAX_SAVED_DATA_BYTES
            || request.recipe.len == 0
        {
            return false;
        }
        let len = usize::from(width) * usize::from(height);
        // SAFETY: the host passes one initialized span for each actual native grid slot.
        let native = unsafe { std::slice::from_raw_parts(request.grid, len) };
        if native
            .iter()
            .any(|slot| slot.len > abi::MAX_STACK_BYTES || slot.len != 0 && slot.ptr.is_null())
        {
            return false;
        }
        // SAFETY: initialized recipe ID, grid and archive are owned by the calling host.
        let input = unsafe {
            PaidCrafting {
                recipe: request.recipe.str(),
                player: request.player,
                width,
                height,
                grid: native.iter().map(|slot| slot.bytes()).collect(),
                archive: (request.archive.len != 0).then(|| request.archive.bytes()),
            }
        };
        let planner = if MATCHED {
            &ON_MATCHED_PAID_CRAFTING
        } else {
            &ON_PAID_CRAFTING
        };
        let Some(result) = planner.get().and_then(|plan| plan(&input)) else {
            return false;
        };
        if !(1..=abi::MAX_SAVED_DATA_BYTES).contains(&result.archive.len())
            || !emit_finished(
                &result.finished,
                len,
                abi::Sink {
                    ctx: out.ctx,
                    put: out.put,
                },
            )
        {
            return false;
        }
        // SAFETY: the sink copies the one complete owner archive during this call.
        unsafe {
            (out.put)(
                out.ctx,
                abi::PAID_CRAFTING_ARCHIVE_KEY,
                abi::Str::new(&result.archive),
            )
        };
        true
    })
}

fn emit_finished(finished: &Finished, slots: usize, out: abi::Sink) -> bool {
    fn valid_stack(stack: &[u8]) -> bool {
        (1..=abi::MAX_STACK_BYTES).contains(&stack.len())
    }
    if !valid_stack(&finished.result) || finished.remainders.len() > slots {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    if !finished
        .remainders
        .iter()
        .all(|(slot, stack)| *slot < slots && seen.insert(*slot) && valid_stack(stack))
    {
        return false;
    }

    // SAFETY: the host copies each value before the sink returns.
    unsafe {
        (out.put)(out.ctx, 0, abi::Str::new(&finished.result));
        for (slot, stack) in &finished.remainders {
            (out.put)(out.ctx, *slot as u64 + 1, abi::Str::new(stack));
        }
    }
    true
}

#[cfg(test)]
#[test]
fn crafting_result_sdk_refuses_invalid_remainders_before_emission() {
    unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, _: abi::Str) {
        // SAFETY: the test lends this typed vector for the callback.
        unsafe { &mut *ctx.cast::<Vec<u64>>() }.push(key);
    }

    let mut keys = Vec::<u64>::new();
    let sink = |keys: &mut Vec<u64>| abi::Sink {
        ctx: std::ptr::from_mut(keys).cast(),
        put: collect,
    };
    let duplicate = Finished {
        result: vec![1],
        remainders: vec![(0, vec![2]), (0, vec![3])],
    };
    assert!(!emit_finished(&duplicate, 2, sink(&mut keys)));
    let outside = Finished {
        result: vec![1],
        remainders: vec![(2, vec![2])],
    };
    assert!(!emit_finished(&outside, 2, sink(&mut keys)));
    assert!(keys.is_empty());

    let valid = Finished {
        result: vec![1],
        remainders: vec![(1, vec![2]), (0, vec![3])],
    };
    assert!(emit_finished(&valid, 2, sink(&mut keys)));
    assert_eq!(keys, [0, 2, 1]);
}

fn register_finishers(
    registry: &mut Registry<'_>,
    recipes: &[&str],
    on_finish: OnFinish,
    register: unsafe extern "C" fn(abi::Reg, abi::Str, abi::CraftingFinishFn) -> i32,
) -> Result<(), RegistrationError> {
    ON_FINISH
        .set(on_finish)
        .map_err(|_| RegistrationError::DuplicateId)?;
    for recipe in recipes {
        // SAFETY: registration handles and the recipe ID are borrowed synchronously.
        RegistrationError::from_code(unsafe {
            register(
                registry.reg,
                abi::Str::new(recipe.as_bytes()),
                dispatch_finish,
            )
        })?;
    }
    Ok(())
}

unsafe extern "C" fn dispatch_finish(
    recipe: abi::Str,
    grid: *const abi::Str,
    count: usize,
    result: abi::Str,
    out: abi::Sink,
) -> bool {
    guard("finish_recipe", false, || {
        let Some(on_finish) = ON_FINISH.get() else {
            return false;
        };
        if count != 0 && grid.is_null() {
            return false;
        }
        // SAFETY: the host borrows the recipe, grid and result for this call.
        let finish = unsafe {
            Finish {
                recipe: recipe.str(),
                grid: if count == 0 {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(grid, count)
                        .iter()
                        .map(|slot| slot.bytes())
                        .collect()
                },
                result: result.bytes(),
            }
        };
        let Some(finished) = on_finish(&finish) else {
            return false;
        };
        emit_finished(&finished, count, out)
    })
}

pub fn require() -> Result<Crafting, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:crafting v1; appended fields are
    // read only after `upto` checks the host's copy reaches them.
    unsafe { InterfacePrefix::require(abi::CRAFTING, 1, abi::CRAFTING_V1_BASE_SIZE) }.map(Crafting)
}

unsafe extern "C" fn matched(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: ctx is the caller's local RecipeMatch and value is live until this sink returns.
    let (recipe, value) = unsafe { (&mut *ctx.cast::<RecipeMatch>(), value.bytes()) };
    match key {
        0 => recipe.result.extend_from_slice(value),
        1 => recipe.id = std::str::from_utf8(value).ok().map(str::to_owned),
        2 => {
            if let Ok(serializer) = std::str::from_utf8(value) {
                recipe.serializer.push_str(serializer);
            }
        }
        _ => {}
    }
}

unsafe extern "C" fn matched_placement(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the caller owns this record for the duration of the synchronous call.
    let readback = unsafe { &mut *ctx.cast::<PlacementReadback>() };
    if key == abi::CRAFTING_PLACEMENT_VANILLA_SOURCE_KEY {
        // SAFETY: bytes are borrowed only for this synchronous sink call.
        let bytes = unsafe { value.bytes() };
        readback.result.vanilla_source_id = if !readback.source_seen
            && (1..=256).contains(&bytes.len())
        {
            std::str::from_utf8(bytes)
                .ok()
                .filter(|id| {
                    id.strip_prefix("minecraft:").is_some_and(|path| {
                        !path.is_empty()
                            && path.bytes().all(|b| {
                                b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b)
                            })
                    })
                })
                .map(str::to_owned)
        } else {
            None
        };
        readback.source_seen = true;
        return;
    }
    let placement = &mut readback.result.placement;
    if key < 3 {
        // SAFETY: the recipe field and host buffer are live until the sink returns.
        unsafe { matched((&raw mut placement.recipe).cast(), key, value) };
        return;
    }
    let Ok(index) = usize::try_from((key - 3) / 2) else {
        return;
    };
    let Some(cell) = placement.cells.get_mut(index) else {
        return;
    };
    // SAFETY: the host borrows the bytes to the sink until it returns.
    let bytes = unsafe { value.bytes() };
    if (key - 3).is_multiple_of(2) {
        if let Ok(id) = std::str::from_utf8(bytes) {
            cell.alternatives.push(id.to_owned());
        }
    } else {
        cell.remainder = Some(bytes.to_vec());
    }
}

#[test]
fn positioned_source_is_optional_and_refuses_duplicate_rows() {
    let mut readback = PlacementReadback {
        result: SourcedPlacementMatch {
            placement: PlacementMatch {
                recipe: RecipeMatch::default(),
                cells: vec![PlacementCell::default()],
            },
            vanilla_source_id: None,
        },
        source_seen: false,
    };
    let context = (&raw mut readback).cast();
    let vanilla = abi::CRAFTING_PLACEMENT_VANILLA_SOURCE_KEY;
    // SAFETY: local test record and static values remain live for every sink call.
    unsafe {
        matched_placement(
            context,
            1,
            abi::Str::from("moddedmc:generated_crafting/v2/example"),
        );
        matched_placement(context, 3, abi::Str::from("minecraft:red_dye"));
    }
    assert!(readback.result.vanilla_source_id.is_none());
    // SAFETY: same local record and static value.
    unsafe {
        matched_placement(
            context,
            vanilla,
            abi::Str::from("minecraft:orange_dye_from_red_yellow"),
        )
    };
    assert_eq!(
        readback.result.vanilla_source_id.as_deref(),
        Some("minecraft:orange_dye_from_red_yellow")
    );
    // SAFETY: same local record and static value.
    unsafe { matched_placement(context, vanilla, abi::Str::from("minecraft:orange_dye")) };
    assert!(readback.result.vanilla_source_id.is_none());
    assert_eq!(
        readback.result.placement.recipe.id.as_deref(),
        Some("moddedmc:generated_crafting/v2/example")
    );
    assert_eq!(
        readback.result.placement.cells[0].alternatives,
        ["minecraft:red_dye"]
    );
}

unsafe extern "C" fn discovered(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the SDK lends the record and the host lends the bytes synchronously.
    let result = unsafe { &mut *ctx.cast::<DiscoveredRecipe>() };
    if key < 3 {
        // SAFETY: recipe and value remain live through this nested sink call.
        unsafe { matched((&raw mut result.recipe).cast(), key, value) };
        return;
    }
    let bytes = unsafe { value.bytes() };
    if key == 3 {
        if let [width, height, shaped] = bytes
            && (1..=3).contains(width)
            && (1..=3).contains(height)
            && *shaped <= 1
        {
            result.width = *width;
            result.height = *height;
            result.shaped = *shaped == 1;
            result
                .cells
                .resize(usize::from(*width) * usize::from(*height), Vec::new());
        }
    } else if let Ok(index) = usize::try_from(key - 4)
        && let Some(cell) = result.cells.get_mut(index)
    {
        cell.extend_from_slice(bytes);
    }
}

struct IndexedStonecutting {
    results: Vec<Vec<u8>>,
    limit: u16,
    invalid: bool,
}

impl IndexedStonecutting {
    fn finish(self, reported: u16) -> Option<Vec<Vec<u8>>> {
        (!self.invalid && usize::from(reported) == self.results.len()).then_some(self.results)
    }
}

/// Collects results delivered in index order.
unsafe extern "C" fn indexed(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the SDK lends this exact collector for the duration of the call.
    let sink = unsafe { &mut *ctx.cast::<IndexedStonecutting>() };
    if sink.invalid {
        return;
    }
    if key != sink.results.len() as u64
        || key >= u64::from(sink.limit)
        || value.len == 0
        || value.len > abi::MAX_STACK_BYTES
        || value.ptr.is_null()
    {
        sink.invalid = true;
        return;
    }
    // SAFETY: the host owns the bounded byte slice for this callback.
    sink.results.push(unsafe { value.bytes() }.to_vec());
}

#[cfg(test)]
#[test]
fn stonecutting_collector_rejects_partial_or_over_limit_output() {
    let mut out = IndexedStonecutting {
        results: Vec::new(),
        limit: 1,
        invalid: false,
    };
    let ctx = std::ptr::from_mut(&mut out).cast();
    // SAFETY: both callback calls borrow the exact local collector and live stack bytes.
    unsafe {
        indexed(ctx, 0, abi::Str::new(&[1]));
        indexed(ctx, 1, abi::Str::new(&[2]));
    }
    assert!(out.finish(1).is_none());

    let mut out = IndexedStonecutting {
        results: Vec::new(),
        limit: u16::MAX,
        invalid: false,
    };
    let ctx = std::ptr::from_mut(&mut out).cast();
    // SAFETY: both callback calls borrow the exact local collector and live stack bytes.
    unsafe {
        indexed(ctx, 0, abi::Str::new(&[1]));
        indexed(ctx, 1, abi::Str::new(&[2]));
    }
    assert!(out.finish(0).is_none());
}

unsafe extern "C" fn matched_choice(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    let Ok(index) = usize::try_from(key / 3) else {
        return;
    };
    if index >= usize::from(MAX_CRAFTING_CHOICES) {
        return;
    }
    // SAFETY: the caller lends its vector for the entire synchronous callback.
    let matches = unsafe { &mut *ctx.cast::<Vec<RecipeMatch>>() };
    if index > matches.len() {
        // A skipped match index is malformed. Do not reserve arbitrary storage.
        return;
    }
    if index == matches.len() {
        matches.push(RecipeMatch::default());
    }
    // SAFETY: the host owns this buffer only until the callback returns.
    let value = unsafe { value.bytes() };
    let choice = &mut matches[index];
    match key % 3 {
        0 => choice.result.extend_from_slice(value),
        1 => choice.id = std::str::from_utf8(value).ok().map(str::to_owned),
        2 => {
            if let Ok(serializer) = std::str::from_utf8(value) {
                choice.serializer.push_str(serializer);
            }
        }
        _ => unreachable!(),
    }
}

unsafe extern "C" fn collect_definition(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the caller lends a local Vec and the host lends the buffer during the call.
    let (recipes, value) = unsafe { (&mut *ctx.cast::<Vec<RecipeCatalogEntry>>(), value.bytes()) };
    if key == 0 {
        let [kind, width, height, cells, id @ ..] = value else {
            return;
        };
        let kind = match kind {
            0 => RecipeKind::Crafting,
            1 => RecipeKind::Smelting,
            2 => RecipeKind::Blasting,
            3 => RecipeKind::Smoking,
            4 => RecipeKind::Smithing,
            _ => return,
        };
        let Ok(id) = std::str::from_utf8(id) else {
            return;
        };
        recipes.push(RecipeCatalogEntry {
            recipe: RecipeDefinition {
                id: id.to_owned(),
                kind,
                shape: (*width != 0 && *height != 0).then_some((*width, *height)),
                ingredients: vec![Some(Vec::new()); usize::from(*cells)],
            },
            output: None,
        });
    } else if key == abi::RECIPE_CATALOG_OUTPUT_KEY {
        if let (Some(recipe), Ok(id)) = (recipes.last_mut(), std::str::from_utf8(value)) {
            recipe.output = Some(id.to_owned());
        }
    } else if let Some(cell) = recipes
        .last_mut()
        .and_then(|entry| entry.recipe.ingredients.get_mut((key - 1) as usize))
    {
        if value.is_empty() {
            *cell = None;
        } else if let (Some(alternatives), Ok(id)) = (cell, std::str::from_utf8(value)) {
            alternatives.push(id.to_owned());
        }
    }
}

use abi::{
    RECIPE_CATALOG_ORDER_MAX_BYTES, RECIPE_CATALOG_ORDER_MAX_ID_BYTES,
    RECIPE_CATALOG_ORDER_MAX_MEMBERS,
};

#[derive(Default)]
struct SourcedCatalogCollector {
    entries: Vec<RecipeCatalogEntry>,
    sources: Vec<Option<Vec<u8>>>,
    invalid: bool,
}

unsafe extern "C" fn collect_sourced_definition(
    ctx: *mut std::ffi::c_void,
    key: u64,
    value: abi::Str,
) {
    // SAFETY: this collector and the borrowed value live for the synchronous sink call.
    let out = unsafe { &mut *ctx.cast::<SourcedCatalogCollector>() };
    if key == abi::RECIPE_CATALOG_ORDERED_SOURCE_KEY {
        // SAFETY: value remains borrowed only until this synchronous call returns.
        let bytes = unsafe { value.bytes() };
        if let Some(source) = out.sources.last_mut()
            && source.is_none()
            && bytes.len() <= RECIPE_CATALOG_ORDER_MAX_BYTES
        {
            *source = Some(bytes.to_vec());
        } else {
            out.invalid = true;
        }
        return;
    }
    let before = out.entries.len();
    // SAFETY: retain the exact existing catalog decoder for all legacy fields.
    unsafe { collect_definition((&raw mut out.entries).cast(), key, value) };
    if key == 0 {
        if out.entries.len() == before + 1 {
            out.sources.push(None);
        } else {
            out.invalid = true;
        }
    }
}

fn catalog_order_u16(bytes: &mut &[u8]) -> Option<u16> {
    let (head, rest) = bytes.split_at_checked(2)?;
    *bytes = rest;
    Some(u16::from_le_bytes(head.try_into().ok()?))
}

fn decode_ordered_catalog_source(
    entry: &RecipeCatalogEntry,
    bytes: &[u8],
) -> Option<OrderedCraftingCatalogSource> {
    let [1, origin, cells, rest @ ..] = bytes else {
        return None;
    };
    let mut rest = rest;
    let origin = match origin {
        0 => NativeCraftingCatalogSource::Compiled,
        1 => NativeCraftingCatalogSource::Dynamic,
        _ => return None,
    };
    if entry.recipe.kind != RecipeKind::Crafting
        || entry.output.is_none()
        || usize::from(*cells) != entry.recipe.ingredients.len()
        || !(1..=9).contains(cells)
    {
        return None;
    }
    let mut ordered_ingredients = Vec::with_capacity(usize::from(*cells));
    for cell in &entry.recipe.ingredients {
        let count = catalog_order_u16(&mut rest)?;
        if count == u16::MAX {
            cell.as_ref()?;
            ordered_ingredients.push(None);
            continue;
        }
        let count = usize::from(count);
        if cell.is_none() {
            if count != 0 {
                return None;
            }
            ordered_ingredients.push(Some(Vec::new()));
            continue;
        }
        if !(1..=RECIPE_CATALOG_ORDER_MAX_MEMBERS).contains(&count) || cell.as_ref()?.len() != count
        {
            return None;
        }
        let mut ordered = Vec::with_capacity(count);
        for _ in 0..count {
            let len = usize::from(catalog_order_u16(&mut rest)?);
            if !(1..=RECIPE_CATALOG_ORDER_MAX_ID_BYTES).contains(&len) {
                return None;
            }
            let (id, tail) = rest.split_at_checked(len)?;
            rest = tail;
            ordered.push(std::str::from_utf8(id).ok()?.to_owned());
        }
        let mut members = ordered.clone();
        members.sort_unstable();
        if members.windows(2).any(|pair| pair[0] == pair[1]) || Some(&members) != cell.as_ref() {
            return None;
        }
        ordered_ingredients.push(Some(ordered));
    }
    rest.is_empty().then_some(OrderedCraftingCatalogSource {
        origin,
        ordered_ingredients,
    })
}

impl SourcedCatalogCollector {
    fn finish(self) -> Option<Vec<SourcedRecipeCatalogEntry>> {
        if self.invalid || self.entries.len() != self.sources.len() {
            return None;
        }
        self.entries
            .into_iter()
            .zip(self.sources)
            .map(|(entry, source)| {
                let source = match source {
                    Some(bytes) => Some(decode_ordered_catalog_source(&entry, &bytes)?),
                    None => None,
                };
                Some(SourcedRecipeCatalogEntry { entry, source })
            })
            .collect()
    }
}

fn collect_choices(
    limit: u16,
    needs_menu: bool,
    call: impl FnOnce(abi::Sink) -> u16,
) -> Option<RecipeChoices> {
    let mut matches = Vec::<RecipeMatch>::new();
    let sink = abi::Sink {
        ctx: (&raw mut matches).cast(),
        put: matched_choice,
    };
    let raw = call(sink);
    if needs_menu && raw & 0x4000 == 0 {
        return None;
    }
    let count = usize::from(raw & 0x3fff);
    if count != matches.len()
        || count > usize::from(limit)
        || matches
            .iter()
            .any(|recipe| recipe.result.is_empty() || recipe.serializer.is_empty())
    {
        return None;
    }
    Some(RecipeChoices {
        matches,
        truncated: raw & 0x8000 != 0,
    })
}

impl Crafting {
    pub fn menu_context(self, player: Player<'_>) -> Option<u64> {
        let table = self.0.upto(offset_of!(abi::CraftingV1, menu_context))?;
        // SAFETY: the appended field is present and the player is borrowed for the call.
        let token = unsafe { ((&raw const (*table).menu_context).read())(player.raw) };
        (token != 0).then_some(token)
    }

    /// Query the native anvil without consuming inputs or experience.
    pub fn anvil_result(
        self,
        player: Player<'_>,
        base: &[u8],
        addition: &[u8],
        name: Option<&str>,
    ) -> Option<AnvilResult> {
        let mut result = None;
        self.anvil_call(player, base, addition, name, false, |value| {
            result = Some(value);
            true
        })
        .then_some(result)
        .flatten()
    }

    #[allow(clippy::too_many_arguments)]
    fn anvil_call<F: FnOnce(AnvilResult) -> bool>(
        self,
        player: Player<'_>,
        base: &[u8],
        addition: &[u8],
        name: Option<&str>,
        pay: bool,
        callback: F,
    ) -> bool {
        let Some(table) = self.0.upto(offset_of!(abi::CraftingV1, anvil)) else {
            return false;
        };
        let mut callback = Some(callback);
        // SAFETY: the table prefix covers anvil and all inputs/callback are borrowed.
        unsafe {
            ((&raw const (*table).anvil).read())(
                player.raw,
                abi::Str::new(base),
                abi::Str::new(addition),
                name.is_some(),
                abi::Str::from(name.unwrap_or_default()),
                pay,
                (&raw mut callback).cast(),
                anvil_callback::<F>,
            )
        }
    }

    pub fn require_anvil(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, anvil))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.anvil",
                version: 1,
            })
    }

    pub fn cooking_recipe(
        self,
        world: World<'_>,
        kind: CookingKind,
        input: &[u8],
    ) -> Option<CookingRecipe> {
        let table = self.0.upto(offset_of!(abi::CraftingV1, cooking_recipe))?;
        let mut recipe = CookingRecipe {
            experience: f32::NAN,
            ..Default::default()
        };
        let sink = abi::Sink {
            ctx: (&raw mut recipe).cast(),
            put: cooking_match,
        };
        // SAFETY: checked appended field; input and sink are borrowed synchronously.
        let found = unsafe {
            ((&raw const (*table).cooking_recipe).read())(
                world.raw(),
                kind as u8,
                abi::Str::new(input),
                sink,
            )
        };
        (found
            && !recipe.result.is_empty()
            && !recipe.id.is_empty()
            && recipe.ticks > 0
            && recipe.experience.is_finite()
            && recipe.experience >= 0.0)
            .then_some(recipe)
    }

    pub fn require_cooking_experience_by_id(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, cooking_experience_by_id))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.cooking_experience_by_id",
                version: 1,
            })
    }

    /// Look up current experience by registry ID, without re-matching an input.
    pub fn cooking_experience_by_id(self, world: World<'_>, id: &str) -> Option<f32> {
        let table = self
            .0
            .upto(offset_of!(abi::CraftingV1, cooking_experience_by_id))?;
        let mut amount = f32::NAN;
        // SAFETY: checked appended field; the world, ID and output are synchronous borrows.
        let found = unsafe {
            ((&raw const (*table).cooking_experience_by_id).read())(
                world.raw(),
                abi::Str::from(id),
                &raw mut amount,
            )
        };
        (found && amount.is_finite() && amount >= 0.0).then_some(amount)
    }

    pub fn cooking_fuel(self, kind: CookingKind, input: &[u8]) -> Option<(u32, Vec<u8>)> {
        let table = self.0.upto(offset_of!(abi::CraftingV1, cooking_fuel))?;
        let mut remainder = Vec::new();
        // SAFETY: checked appended field; input and sink are borrowed synchronously.
        let ticks = unsafe {
            ((&raw const (*table).cooking_fuel).read())(
                kind as u8,
                abi::Str::new(input),
                crate::content::sink(&mut remainder),
            )
        };
        (ticks > 0).then_some((ticks, remainder))
    }

    pub fn require_cooking(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, cooking_fuel))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.cooking",
                version: 1,
            })
    }
    /// Finish these datapack crafting recipes of this mod after they match, like a Java
    /// recipe overriding `assemble` and `getRemainingItems`. On hosts supporting
    /// smithing finishers, dynamic smithing transforms also use this callback with
    /// template, base and addition in order; they cannot return remainders.
    pub fn finish_recipes(
        self,
        registry: &mut Registry<'_>,
        recipes: &[&str],
        on_finish: OnFinish,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(offset_of!(abi::CraftingV1, finish_recipe))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the size check covers this field.
        let register = unsafe { (&raw const (*table).finish_recipe).read() };
        register_finishers(registry, recipes, on_finish, register)
    }

    pub fn require_packaged_finishers(self) -> Result<(), InterfaceUnavailable> {
        self.packaged_finishers().map(|_| ())
    }

    fn packaged_finishers(self) -> Result<*const abi::CraftingV1, InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, finish_packaged_recipe))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.finish_packaged_recipe",
                version: 1,
            })
    }

    /// Finish exact non-vanilla recipe IDs present in this mod's embedded datapack.
    pub fn finish_packaged_recipes(
        self,
        registry: &mut Registry<'_>,
        recipes: &[&str],
        on_finish: OnFinish,
    ) -> Result<(), RegistrationError> {
        let table = self
            .packaged_finishers()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the size check covers this field.
        let register = unsafe { (&raw const (*table).finish_packaged_recipe).read() };
        register_finishers(registry, recipes, on_finish, register)
    }

    fn native_serializers(self) -> Result<*const abi::CraftingV1, InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, register_native_serializer))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.register_native_serializer",
                version: 1,
            })
    }

    /// Register the serializers named by a datapack recipe's type. A required item
    /// lets the host skip the callback when that item is absent from the grid.
    pub fn register_native_serializers(
        self,
        registry: &mut Registry<'_>,
        serializers: &[(&str, Option<&str>)],
        on_match: OnMatch,
    ) -> Result<(), RegistrationError> {
        let table = self
            .native_serializers()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is covered by the table size check.
        let register = unsafe { (&raw const (*table).register_native_serializer).read() };
        register_matchers::<REGULAR>(registry, serializers, on_match, register)
    }

    fn native_exact_remainders(self) -> Result<*const abi::CraftingV1, InterfaceUnavailable> {
        self.0
            .upto(offset_of!(
                abi::CraftingV1,
                register_native_serializer_exact
            ))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.register_native_serializer_exact",
                version: 1,
            })
    }

    pub fn require_native_exact_remainders(self) -> Result<(), InterfaceUnavailable> {
        self.native_exact_remainders().map(|_| ())
    }

    /// Register native recipes whose callback supplies every nonempty remainder.
    /// Omitted cells are consumed without returning an item.
    pub fn register_native_serializers_exact(
        self,
        registry: &mut Registry<'_>,
        serializers: &[(&str, Option<&str>)],
        on_match: OnMatch,
    ) -> Result<(), RegistrationError> {
        let table = self
            .native_exact_remainders()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is covered by the table size check.
        let register = unsafe { (&raw const (*table).register_native_serializer_exact).read() };
        register_matchers::<EXACT_REMAINDERS>(registry, serializers, on_match, register)
    }

    fn fallback_serializer(self) -> Result<*const abi::CraftingV1, InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, register_fallback_serializer))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.register_fallback_serializer",
                version: 1,
            })
    }

    /// Require fallback serializers and fixed crafting outputs in the recipe catalog.
    pub fn require_fallback_serializer(self) -> Result<(), InterfaceUnavailable> {
        self.fallback_serializer().map(|_| ())
    }

    /// Register a serializer whose result is available only if no regular recipe matches.
    pub fn register_fallback_serializer(
        self,
        registry: &mut Registry<'_>,
        serializer: &str,
        on_match: OnMatch,
    ) -> Result<(), RegistrationError> {
        self.register_fallback_serializers(registry, &[(serializer, None)], on_match)
    }

    /// Register several fallback serializers with one dispatcher. Dispatch on
    /// `NativeRecipe::serializer` (and, if needed, `recipe`). An optional
    /// required item skips matching when that item is absent from the grid.
    /// Each result is available only when no regular recipe matches.
    pub fn register_fallback_serializers(
        self,
        registry: &mut Registry<'_>,
        serializers: &[(&str, Option<&str>)],
        on_match: OnMatch,
    ) -> Result<(), RegistrationError> {
        let table = self
            .fallback_serializer()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        // SAFETY: the field is covered by the table size check.
        let register = unsafe { (&raw const (*table).register_fallback_serializer).read() };
        register_matchers::<FALLBACK>(registry, serializers, on_match, register)
    }

    /// Only add paid matches when the host understands the native result take.
    pub fn require_paid_recipe(self) -> Result<(), InterfaceUnavailable> {
        self.paid_recipe_table().map(|_| ())
    }

    fn paid_recipe_table(self) -> Result<*const abi::CraftingV1, InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, register_paid_recipe))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.register_paid_recipe",
                version: 1,
            })
    }

    /// Register a package-owned physical anchor item for a paid native recipe.
    /// The callback is pure. Only the native menu payer may publish its result
    /// and the named package-owned archive together with the real ingredient debits.
    pub fn register_paid_recipes(
        self,
        registry: &mut Registry<'_>,
        routes: &[(&str, &str, crate::saved_data::Key)],
        preview: OnMatch,
        plan: OnPaidCrafting,
    ) -> Result<(), RegistrationError> {
        let table = self
            .paid_recipe_table()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        ON_MATCH[PAID_PREVIEW]
            .set(preview)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_PAID_CRAFTING
            .set(plan)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table field was size-checked and registrations borrow these IDs.
        let register = unsafe { (&raw const (*table).register_paid_recipe).read() };
        for &(recipe, anchor, archive) in routes {
            RegistrationError::from_code(unsafe {
                register(
                    registry.reg,
                    recipe.into(),
                    anchor.into(),
                    archive.0,
                    dispatch_match::<PAID_PREVIEW>,
                    plan_paid_crafting::<false>,
                )
            })?;
        }
        Ok(())
    }

    /// Negotiate paid overrides for ordinary native player crafting matches.
    pub fn require_matched_paid_recipe(self) -> Result<(), InterfaceUnavailable> {
        self.matched_paid_recipe_table().map(|_| ())
    }

    fn matched_paid_recipe_table(self) -> Result<*const abi::CraftingV1, InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, register_matched_paid_recipe))
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.register_matched_paid_recipe",
                version: 1,
            })
    }

    /// Opt into a paid result after an exact ordinary packaged recipe matches.
    ///
    /// Neither the provisional result nor an automated grid can publish the
    /// archive. Ordinary unlinked inputs can keep the existing native finisher.
    pub fn register_matched_paid_recipes(
        self,
        registry: &mut Registry<'_>,
        routes: &[MatchedPaidCraftingRoute<'_>],
        preview: OnMatchedPaidPreview,
        plan: OnPaidCrafting,
    ) -> Result<(), RegistrationError> {
        let table = self
            .matched_paid_recipe_table()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        ON_MATCHED_PAID_PREVIEW
            .set(preview)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_MATCHED_PAID_CRAFTING
            .set(plan)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: prefix negotiation covers the field and each route is lent until return.
        let register = unsafe { (&raw const (*table).register_matched_paid_recipe).read() };
        for route in routes {
            RegistrationError::from_code(unsafe {
                register(
                    registry.reg,
                    route.recipe.into(),
                    route.anchor.into(),
                    route.result.into(),
                    route.archive.0,
                    preview_matched_paid_crafting,
                    plan_paid_crafting::<true>,
                )
            })?;
        }
        Ok(())
    }

    /// Enable right-clicking the visible result to rotate among genuinely
    /// matching recipes without closing the stock client's 2x2/3x3 menu.
    /// This is a server-side opt-in; normal left/shift clicks still craft.
    pub fn enable_result_cycle(self) -> bool {
        // SAFETY: the size check covers the field.
        self.0
            .upto(offset_of!(abi::CraftingV1, enable_result_cycle))
            .is_some_and(|table| unsafe { ((&raw const (*table).enable_result_cycle).read())() })
    }

    /// A host can advertise the original matcher but not yet implement
    /// menu-local choice transactions. Mods needing real Polymorph selection
    /// should fail closed at startup when this appended table tail is absent.
    #[must_use]
    pub fn supports_player_selection(self) -> bool {
        self.0
            .upto(offset_of!(abi::CraftingV1, select_recipe))
            .is_some()
    }

    /// Match a rectangular grid in row order. Empty byte slices represent empty slots.
    pub fn match_recipe(
        self,
        world: World<'_>,
        width: u8,
        height: u8,
        grid: &[Vec<u8>],
    ) -> Option<RecipeMatch> {
        if !(1..=MAX_CRAFTING_SIDE).contains(&width)
            || !(1..=MAX_CRAFTING_SIDE).contains(&height)
            || grid.len() != usize::from(width) * usize::from(height)
        {
            return None;
        }
        let grid: Vec<_> = grid.iter().map(|stack| abi::Str::new(stack)).collect();
        let mut recipe = RecipeMatch {
            result: Vec::new(),
            id: None,
            serializer: String::new(),
        };
        let sink = abi::Sink {
            ctx: (&raw mut recipe).cast(),
            put: matched,
        };
        // SAFETY: the world and complete grid are borrowed and the sink is synchronous.
        let found = unsafe {
            ((&raw const (*self.0.ptr).match_recipe).read())(
                world.raw(),
                width,
                height,
                grid.as_ptr(),
                sink,
            )
        };
        (found && !recipe.result.is_empty() && !recipe.serializer.is_empty()).then_some(recipe)
    }

    /// Check that the host supports positioned crafting matches.
    pub fn require_match_placement(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, match_placement))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.match_placement",
                version: 1,
            })
    }

    /// Match a positioned row-major grid without consuming items. Alternatives
    /// follow the chosen recipe's ingredient assignment; empty cells remain empty.
    /// Returns None for an unsupported host, invalid grid, or no match.
    pub fn match_placement(
        self,
        world: World<'_>,
        width: u8,
        height: u8,
        grid: &[Vec<u8>],
    ) -> Option<PlacementMatch> {
        self.match_sourced_placement(world, width, height, grid)
            .map(|matched| matched.placement)
    }

    /// Like `match_placement`, with optional source identity for the actual
    /// matched vanilla definition. Policies keyed to the vanilla catalog
    /// should refuse when this source is unavailable, not infer it by output.
    pub fn match_sourced_placement(
        self,
        world: World<'_>,
        width: u8,
        height: u8,
        grid: &[Vec<u8>],
    ) -> Option<SourcedPlacementMatch> {
        self.placement(world, width, height, grid, None)
    }

    /// Check support for selecting an exact enumerated recipe by identity.
    pub fn require_selected_placement(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, match_selected_placement))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.match_selected_placement",
                version: 1,
            })
    }

    /// Require discovery by output and candidate ingredient stacks.
    pub fn require_discover_recipe(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, discover_recipe))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.discover_recipe",
                version: 1,
            })
    }

    /// Search the live recipe catalog without supplying a positioned grid.
    /// The optional exclusion tag is a recipe-serializer tag; the optional
    /// suffix is compared to the recipe ID path. Candidate counts are ignored.
    /// Returns None on older hosts, invalid inputs or no eligible recipe.
    pub fn discover_recipe(
        self,
        world: World<'_>,
        output_item: &str,
        candidates: &[Vec<u8>],
        excluded_serializer_tag: &str,
        excluded_id_suffix: &str,
    ) -> Option<DiscoveredRecipe> {
        if output_item.is_empty()
            || !(1..=9).contains(&candidates.len())
            || candidates
                .iter()
                .any(|s| s.is_empty() || s.len() > abi::MAX_STACK_BYTES)
        {
            return None;
        }
        let table = self.0.upto(offset_of!(abi::CraftingV1, discover_recipe))?;
        let views: Vec<_> = candidates
            .iter()
            .map(|stack| abi::Str::new(stack))
            .collect();
        let mut result = DiscoveredRecipe {
            recipe: RecipeMatch::default(),
            width: 0,
            height: 0,
            shaped: false,
            cells: Vec::new(),
        };
        let sink = abi::Sink {
            ctx: (&raw mut result).cast(),
            put: discovered,
        };
        // SAFETY: the table is size-checked and all views and the sink are synchronous.
        let found = unsafe {
            ((&raw const (*table).discover_recipe).read())(
                world.raw(),
                abi::Str::from(output_item),
                candidates.len() as u8,
                views.as_ptr(),
                abi::Str::from(excluded_serializer_tag),
                abi::Str::from(excluded_id_suffix),
                sink,
            )
        };
        (found
            && result.recipe.id.as_ref().is_some_and(|id| !id.is_empty())
            && !result.recipe.result.is_empty()
            && !result.recipe.serializer.is_empty()
            && !result.cells.is_empty()
            && result.cells.iter().any(|cell| !cell.is_empty())
            && result
                .cells
                .iter()
                .all(|cell| cell.is_empty() || candidates.contains(cell)))
        .then_some(result)
    }

    /// Resolve a previously enumerated recipe against the current grid.
    /// Missing IDs, stale results, and ambiguous definitions fail closed.
    pub fn match_selected_placement(
        self,
        world: World<'_>,
        width: u8,
        height: u8,
        grid: &[Vec<u8>],
        selected: &RecipeMatch,
    ) -> Option<PlacementMatch> {
        self.placement(world, width, height, grid, Some(selected))
            .map(|matched| matched.placement)
    }

    fn placement(
        self,
        world: World<'_>,
        width: u8,
        height: u8,
        grid: &[Vec<u8>],
        selected: Option<&RecipeMatch>,
    ) -> Option<SourcedPlacementMatch> {
        if !(1..=MAX_CRAFTING_SIDE).contains(&width)
            || !(1..=MAX_CRAFTING_SIDE).contains(&height)
            || grid.len() != usize::from(width) * usize::from(height)
        {
            return None;
        }
        let mut readback = PlacementReadback {
            result: SourcedPlacementMatch {
                placement: PlacementMatch {
                    recipe: RecipeMatch::default(),
                    cells: vec![PlacementCell::default(); grid.len()],
                },
                vanilla_source_id: None,
            },
            source_seen: false,
        };
        let views: Vec<_> = grid.iter().map(|stack| abi::Str::new(stack)).collect();
        let sink = abi::Sink {
            ctx: (&raw mut readback).cast(),
            put: matched_placement,
        };
        let found = if let Some(selected) = selected {
            let table = self
                .0
                .upto(offset_of!(abi::CraftingV1, match_selected_placement))?;
            let id = selected.id.as_deref()?;
            if id.is_empty() || selected.serializer.is_empty() || selected.result.is_empty() {
                return None;
            }
            // SAFETY: size-checked table and all borrowed buffers live through the call.
            unsafe {
                ((&raw const (*table).match_selected_placement).read())(
                    world.raw(),
                    width,
                    height,
                    views.as_ptr(),
                    abi::Str::from(id),
                    abi::Str::from(selected.serializer.as_str()),
                    abi::Str::new(&selected.result),
                    sink,
                )
            }
        } else {
            let table = self.0.upto(offset_of!(abi::CraftingV1, match_placement))?;
            // SAFETY: size-checked table and all borrowed buffers live through the call.
            unsafe {
                ((&raw const (*table).match_placement).read())(
                    world.raw(),
                    width,
                    height,
                    views.as_ptr(),
                    sink,
                )
            }
        };
        let placement = &readback.result.placement;
        (found
            && !placement.recipe.result.is_empty()
            && !placement.recipe.serializer.is_empty()
            && selected.is_none_or(|selected| {
                placement.recipe.id == selected.id
                    && placement.recipe.serializer == selected.serializer
                    && placement.recipe.result == selected.result
            })
            && grid.iter().zip(&placement.cells).all(|(stack, cell)| {
                if stack.is_empty() {
                    cell.alternatives.is_empty() && cell.remainder.is_none()
                } else {
                    !cell.alternatives.is_empty()
                }
            }))
        .then_some(readback.result)
    }

    /// Enumerate real built-in and datapack recipe conflicts without changing
    /// the recipe selected by an ordinary crafting menu. Consumers must still
    /// use a selected-recipe transaction to make output and ingredient removal
    /// agree; merely displaying a choice does not authorize crafting it.
    /// Returns `None` if the host predates this appended capability.
    pub fn enumerate_recipes(
        self,
        world: World<'_>,
        width: u8,
        height: u8,
        grid: &[Vec<u8>],
        limit: u16,
    ) -> Option<RecipeChoices> {
        if !(1..=MAX_CRAFTING_SIDE).contains(&width)
            || !(1..=MAX_CRAFTING_SIDE).contains(&height)
            || grid.len() != usize::from(width) * usize::from(height)
            || !(1..=MAX_CRAFTING_CHOICES).contains(&limit)
        {
            return None;
        }
        let table = self
            .0
            .upto(offset_of!(abi::CraftingV1, enumerate_recipes))?;
        let grid: Vec<_> = grid.iter().map(|stack| abi::Str::new(stack)).collect();
        collect_choices(limit, false, |sink| {
            // SAFETY: the table's size was checked and all borrowed buffers
            // live until the host returns from this synchronous enumeration.
            unsafe {
                ((&raw const (*table).enumerate_recipes).read())(
                    world.raw(),
                    width,
                    height,
                    grid.as_ptr(),
                    limit,
                    sink,
                )
            }
        })
    }

    /// Enumerate the recipes currently matching the player's open crafting
    /// table or 2x2 inventory grid, without replacing or closing the screen.
    /// Returns `None` for an older host or a different active menu.
    pub fn current_choices(self, player: Player<'_>, limit: u16) -> Option<RecipeChoices> {
        if !(1..=MAX_CRAFTING_CHOICES).contains(&limit) {
            return None;
        }
        let table = self.0.upto(offset_of!(abi::CraftingV1, current_choices))?;
        collect_choices(limit, true, |sink| {
            // SAFETY: player and sink are valid during the command callback.
            unsafe { ((&raw const (*table).current_choices).read())(player.raw, limit, sink) }
        })
    }

    /// Pin a recipe index to the exact current crafting grid. A later
    /// ingredient change invalidates the choice. Only this player's result
    /// slot is updated; the engine's normal take/quick-move path consumes the
    /// matching ingredients and remainders.
    pub fn select_recipe(self, player: Player<'_>, index: u16) -> bool {
        if index >= MAX_CRAFTING_CHOICES {
            return false;
        }
        let Some(table) = self.0.upto(offset_of!(abi::CraftingV1, select_recipe)) else {
            return false;
        };
        // SAFETY: player is borrowed for the current callback, and the
        // implementation owns the current crafting-screen lock.
        unsafe { ((&raw const (*table).select_recipe).read())(player.raw, index) }
    }

    /// Require menu identity, machine selection and exact recipe-ID transfer
    /// before exposing a complete recipe chooser.
    pub fn require_menu_selection(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, select_recipe_id))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.select_recipe_id",
                version: 1,
            })
    }

    /// Select a transferred recipe by ID in the corresponding open crafting, Crafter, smithing or cooking menu.
    pub fn select_recipe_id(self, player: Player<'_>, menu: u8, recipe: &str) -> bool {
        let Some(table) = self.0.upto(offset_of!(abi::CraftingV1, select_recipe_id)) else {
            return false;
        };
        // SAFETY: the player and recipe are borrowed for the synchronous host call.
        unsafe { ((&raw const (*table).select_recipe_id).read())(player.raw, menu, recipe.into()) }
    }

    /// The actual placed Crafter opened in the stock-client Crafter menu.
    pub fn require_recipe_catalog(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, recipe_catalog))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CRAFTING,
                version: 1,
            })
    }

    /// Collect one coherent snapshot of the active fixed-input recipe catalog.
    pub fn recipe_catalog(self) -> Option<Vec<RecipeDefinition>> {
        self.recipe_catalog_with_outputs()
            .map(|entries| entries.into_iter().map(|entry| entry.recipe).collect())
    }

    /// Collect the catalog and any fixed crafting outputs recognized by the host.
    pub fn recipe_catalog_with_outputs(self) -> Option<Vec<RecipeCatalogEntry>> {
        let table = self.0.upto(offset_of!(abi::CraftingV1, recipe_catalog))?;
        let mut recipes = Vec::<RecipeCatalogEntry>::new();
        let out = abi::Sink {
            ctx: (&raw mut recipes).cast(),
            put: collect_definition,
        };
        // SAFETY: the field exists and the sink borrows this local vector synchronously.
        unsafe { ((&raw const (*table).recipe_catalog).read())(out) }.then_some(recipes)
    }

    /// Collect the same fixed catalog with optional native origin and exact ordered operands.
    /// The existing callback table is unchanged. Hosts without the extension return the
    /// previous catalog and no source metadata; malformed extensions are never trusted.
    pub fn recipe_catalog_with_ordered_sources(self) -> Option<Vec<SourcedRecipeCatalogEntry>> {
        let table = self.0.upto(offset_of!(abi::CraftingV1, recipe_catalog))?;
        let mut rows = SourcedCatalogCollector::default();
        let out = abi::Sink {
            ctx: (&raw mut rows).cast(),
            put: collect_sourced_definition,
        };
        // SAFETY: the existing field and local collector remain live for the synchronous call.
        if unsafe { ((&raw const (*table).recipe_catalog).read())(out) } {
            rows.finish()
        } else {
            None
        }
    }

    /// Does not treat an ordinary player crafting grid as an automated machine.
    pub fn current_machine_choices(self, player: Player<'_>, limit: u16) -> Option<RecipeChoices> {
        if !(1..=MAX_CRAFTING_CHOICES).contains(&limit) {
            return None;
        }
        let table = self
            .0
            .upto(offset_of!(abi::CraftingV1, current_machine_choices))?;
        collect_choices(limit, true, |sink| {
            // SAFETY: player and sink are live during the synchronous command callback.
            unsafe {
                ((&raw const (*table).current_machine_choices).read())(player.raw, limit, sink)
            }
        })
    }

    /// Pin a matching recipe to the machine itself, not the viewer's menu.
    pub fn select_machine_recipe(self, player: Player<'_>, index: u16) -> bool {
        if index >= MAX_CRAFTING_CHOICES {
            return false;
        }
        let Some(table) = self
            .0
            .upto(offset_of!(abi::CraftingV1, select_machine_recipe))
        else {
            return false;
        };
        // SAFETY: host must validate the player's live menu and machine identity.
        unsafe { ((&raw const (*table).select_machine_recipe).read())(player.raw, index) }
    }

    /// The stonecutter's results for an input stack, in the engine's recipe order.
    /// `None` when the host predates this capability.
    pub fn stonecutting_results(
        self,
        world: World<'_>,
        input: &[u8],
        limit: u16,
    ) -> Option<Vec<Vec<u8>>> {
        let table = self
            .0
            .upto(offset_of!(abi::CraftingV1, stonecutting_results))?;
        let mut collector = IndexedStonecutting {
            results: Vec::new(),
            limit,
            invalid: false,
        };
        let sink = abi::Sink {
            ctx: (&raw mut collector).cast(),
            put: indexed,
        };
        // SAFETY: the size check covers the field; the world, input and sink live for the call.
        let reported = unsafe {
            ((&raw const (*table).stonecutting_results).read())(
                world.raw(),
                abi::Str::new(input),
                limit,
                sink,
            )
        };
        collector.finish(reported)
    }

    /// The smithing table's result for a template, base and addition, as saved NBT.
    /// `None` when no recipe applies or the host predates this capability.
    pub fn smithing_result(
        self,
        world: World<'_>,
        template: &[u8],
        base: &[u8],
        addition: &[u8],
    ) -> Option<Vec<u8>> {
        let table = self.0.upto(offset_of!(abi::CraftingV1, smithing_result))?;
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the size check covers the field; the stacks and sink live for the call.
        unsafe {
            ((&raw const (*table).smithing_result).read())(
                world.raw(),
                abi::Str::new(template),
                abi::Str::new(base),
                abi::Str::new(addition),
                sink,
            )
        }
        .then_some(data)
    }

    /// Whether any live smithing recipe accepts this saved stack in the given role.
    /// Returns false for invalid or empty stacks and hosts without this capability.
    pub fn smithing_ingredient(self, world: World<'_>, role: SmithingRole, stack: &[u8]) -> bool {
        let Some(table) = self
            .0
            .upto(offset_of!(abi::CraftingV1, smithing_ingredient))
        else {
            return false;
        };
        // SAFETY: the size check covers the field; the world and stack live for the call.
        unsafe {
            ((&raw const (*table).smithing_ingredient).read())(
                world.raw(),
                role as u8,
                abi::Str::new(stack),
            )
        }
    }

    /// Require live smithing role admission for context-only menu filters.
    pub fn require_smithing_menu_ingredient(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(offset_of!(abi::CraftingV1, smithing_menu_ingredient))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:crafting.smithing_menu_ingredient",
                version: 1,
            })
    }

    /// Apply the server's current smithing role predicate without a world handle.
    pub fn smithing_menu_ingredient(self, role: SmithingRole, stack: &[u8]) -> bool {
        let Some(table) = self
            .0
            .upto(offset_of!(abi::CraftingV1, smithing_menu_ingredient))
        else {
            return false;
        };
        // SAFETY: the size check covers the field and the stack lives for the call.
        unsafe {
            ((&raw const (*table).smithing_menu_ingredient).read())(
                role as u8,
                abi::Str::new(stack),
            )
        }
    }

    /// The stack returned to the grid when this ingredient is consumed, as saved NBT.
    pub fn remainder(self, stack: &[u8]) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the stack is borrowed and the sink fills the local Vec synchronously.
        unsafe { ((&raw const (*self.0.ptr).remainder).read())(abi::Str::new(stack), sink) }
            .then_some(data)
    }
}

#[cfg(test)]
mod ordered_catalog_tests {
    use super::*;

    fn row() -> RecipeCatalogEntry {
        RecipeCatalogEntry {
            recipe: RecipeDefinition {
                id: "example:ordered".to_owned(),
                kind: RecipeKind::Crafting,
                shape: Some((2, 2)),
                ingredients: vec![
                    Some(vec![
                        "minecraft:charcoal".to_owned(),
                        "minecraft:coal".to_owned(),
                    ]),
                    Some(vec![
                        "minecraft:charcoal".to_owned(),
                        "minecraft:coal".to_owned(),
                    ]),
                    None,
                    Some(vec!["minecraft:coal".to_owned()]),
                ],
            },
            output: Some("minecraft:calcite".to_owned()),
        }
    }

    fn field() -> Vec<u8> {
        let mut bytes = vec![1, 1, 4];
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        for id in ["minecraft:coal", "minecraft:charcoal"] {
            bytes.extend_from_slice(&(u16::try_from(id.len()).unwrap()).to_le_bytes());
            bytes.extend_from_slice(id.as_bytes());
        }
        bytes.extend_from_slice(&u16::MAX.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&14_u16.to_le_bytes());
        bytes.extend_from_slice(b"minecraft:coal");
        bytes
    }

    #[test]
    fn preserves_exact_order_unknown_and_empty_cells() {
        let proof = decode_ordered_catalog_source(&row(), &field()).unwrap();
        assert_eq!(proof.origin, NativeCraftingCatalogSource::Dynamic);
        assert_eq!(
            proof.ordered_ingredients,
            vec![
                Some(vec![
                    "minecraft:coal".to_owned(),
                    "minecraft:charcoal".to_owned()
                ]),
                None,
                Some(Vec::new()),
                Some(vec!["minecraft:coal".to_owned()]),
            ],
        );
        let mut invalid = field();
        invalid[0] = 2;
        assert!(decode_ordered_catalog_source(&row(), &invalid).is_none());
        let mut invalid = field();
        invalid.push(0);
        assert!(decode_ordered_catalog_source(&row(), &invalid).is_none());
        let mut changed = row();
        changed.recipe.ingredients[0] = Some(vec!["minecraft:coal".to_owned()]);
        assert!(decode_ordered_catalog_source(&changed, &field()).is_none());
        let mut wrong = row();
        wrong.recipe.kind = RecipeKind::Smelting;
        assert!(decode_ordered_catalog_source(&wrong, &field()).is_none());
    }

    #[test]
    fn old_sink_ignores_extension_and_new_sink_rejects_duplicate_field() {
        let mut legacy = vec![row()];
        let mut sourced = SourcedCatalogCollector {
            entries: vec![row()],
            sources: vec![None],
            invalid: false,
        };
        let bytes = field();
        // SAFETY: these exact collectors and bytes live through both synchronous callbacks.
        unsafe {
            collect_definition(
                (&raw mut legacy).cast(),
                abi::RECIPE_CATALOG_ORDERED_SOURCE_KEY,
                abi::Str::new(&bytes),
            );
            collect_sourced_definition(
                (&raw mut sourced).cast(),
                abi::RECIPE_CATALOG_ORDERED_SOURCE_KEY,
                abi::Str::new(&bytes),
            );
            collect_sourced_definition(
                (&raw mut sourced).cast(),
                abi::RECIPE_CATALOG_ORDERED_SOURCE_KEY,
                abi::Str::new(&bytes),
            );
        }
        assert_eq!(legacy[0].recipe.ingredients, row().recipe.ingredients);
        assert!(sourced.finish().is_none());
        let unextended = SourcedCatalogCollector {
            entries: vec![row()],
            sources: vec![None],
            invalid: false,
        };
        assert!(unextended.finish().unwrap()[0].source.is_none());
    }
}
