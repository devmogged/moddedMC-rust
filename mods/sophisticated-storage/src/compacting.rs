use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    crafting::{self, Crafting},
};

use crate::{
    API,
    blocks::Storage,
    double_chests::Container,
    filters,
    inventory::{Compound, Inventory, decode_stack, stack_limit},
    limited, pages, shulkers, stack_upgrades,
};

pub(crate) const BASIC: &str = "sophisticatedstorage:compacting_upgrade";
pub(crate) const ADVANCED: &str = "sophisticatedstorage:advanced_compacting_upgrade";
pub(crate) const WORK_IN_GUI: &str = "should_work_in_gui";
pub(crate) const COMPACT_NON_UNCRAFTABLE: &str = "compact_non_uncraftable";
const MAX_FOLLOW_UP_COMPACTING_RECIPES: usize = 30;
static DEFAULTS: LazyLock<Compound> = LazyLock::new(Compound::new);
static PENDING: LazyLock<Mutex<HashMap<usize, HashSet<Retry>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_PENDING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shape {
    width: u8,
    height: u8,
    filled: u16,
}

impl Shape {
    const fn full(size: u8) -> Self {
        Self {
            width: size,
            height: size,
            filled: (1 << (size * size)) - 1,
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let mut rows = text.split('/');
        let first = rows.next()?;
        let width = u8::try_from(first.len()).ok()?;
        if !(1..=3).contains(&width) {
            return None;
        }
        let mut height = 0;
        let mut filled = 0u16;
        for row in std::iter::once(first).chain(rows) {
            if height == 3 || row.len() != usize::from(width) {
                return None;
            }
            for (column, cell) in row.bytes().enumerate() {
                match cell {
                    b'1' => filled |= 1 << (usize::from(height * width) + column),
                    b'0' => {}
                    _ => return None,
                }
            }
            height += 1;
        }
        (filled.count_ones() > 1).then_some(Self {
            width,
            height,
            filled,
        })
    }

    fn fits(self, maximum: u8) -> bool {
        self.width <= maximum && self.height <= maximum
    }

    pub(super) const fn dimensions(self) -> (u8, u8) {
        (self.width, self.height)
    }

    pub(super) const fn ingredient_count(self) -> u32 {
        self.filled.count_ones()
    }

    pub(super) fn grid(self, item: &[u8]) -> Vec<Vec<u8>> {
        (0..self.width * self.height)
            .map(|slot| {
                if self.filled & (1 << slot) == 0 {
                    Vec::new()
                } else {
                    item.to_vec()
                }
            })
            .collect()
    }
}

struct ShapeConfig {
    additional: Vec<Shape>,
    overrides: HashMap<String, Vec<Shape>>,
}

impl Default for ShapeConfig {
    fn default() -> Self {
        let (_, _, shapes, overrides) = crate::release_settings::COMPACTING_UPGRADE;
        Self::from_lists(shapes, overrides).unwrap_or_else(|| {
            moddedmc_api::warn(
                "Storage: invalid release compacting shapes; using only standard recipes",
            );
            Self {
                additional: Vec::new(),
                overrides: HashMap::new(),
            }
        })
    }
}

impl ShapeConfig {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let object = json.as_object()?;
        let read = |key: &str, defaults: &'static [&'static str]| match object.get(key) {
            Some(rows) => rows
                .as_array()?
                .iter()
                .map(serde_json::Value::as_str)
                .collect::<Option<Vec<_>>>(),
            None => Some(defaults.to_vec()),
        };
        let (_, _, shapes, overrides) = crate::release_settings::COMPACTING_UPGRADE;
        Self::from_lists(
            &read("additionalCompactingShapes", shapes)?,
            &read("additionalCompactingShapeOverrides", overrides)?,
        )
    }

    fn from_lists(shapes: &[&str], overrides: &[&str]) -> Option<Self> {
        let mut result = Self {
            additional: shapes
                .iter()
                .map(|s| Shape::parse(s))
                .collect::<Option<_>>()?,
            overrides: HashMap::new(),
        };
        for entry in overrides {
            let (id, shape) = entry.split_once('=')?;
            let (namespace, path) = id.split_once(':')?;
            let allowed =
                |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c);
            if namespace.is_empty()
                || path.is_empty()
                || !namespace.bytes().all(allowed)
                || !path.bytes().all(|c| allowed(c) || c == b'/')
            {
                return None;
            }
            result
                .overrides
                .entry(id.to_owned())
                .or_default()
                .push(Shape::parse(shape)?);
        }
        Some(result)
    }

    fn shapes<'a>(&'a self, id: &str, maximum: u8) -> impl Iterator<Item = Shape> + 'a {
        self.overrides
            .get(id)
            .into_iter()
            .flatten()
            .chain(&self.additional)
            .copied()
            .filter(move |shape| shape.fits(maximum))
    }
}

static SHAPES: OnceLock<ShapeConfig> = OnceLock::new();

/// Compression uses the same released additional-shape policy and order.
pub(super) fn compression_shapes(id: &str) -> impl Iterator<Item = Shape> + '_ {
    SHAPES.get_or_init(ShapeConfig::default).shapes(id, 3)
}

pub(crate) fn configure() {
    SHAPES.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("compacting.json")) {
            Ok(bytes) => ShapeConfig::parse(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid compacting shapes; using release defaults");
                ShapeConfig::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => ShapeConfig::default(),
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read compacting.json; using release shapes");
                ShapeConfig::default()
            }
        },
    );
}

#[derive(Eq, Hash, PartialEq)]
pub(crate) struct Retry {
    position: Pos,
    incarnation: u64,
    slot: u32,
    input: Vec<u8>,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    crafting::require()?.require_match_placement()
}

pub(crate) fn label(id: &str) -> Option<&'static str> {
    match id {
        BASIC => Some("Compacting Upgrade"),
        ADVANCED => Some("Advanced Compacting Upgrade"),
        _ => None,
    }
}

fn upgrades(inventory: &Inventory, gui: bool) -> impl Iterator<Item = (bool, usize, &Compound)> {
    stack_upgrades::installed(inventory.entity_data())
        .iter()
        .filter_map(move |upgrade| {
            let Value::Compound(stack) = upgrade else {
                return None;
            };
            let id = filters::item_id(stack)?;
            label(id)?;
            let settings = filters::settings(stack).unwrap_or(&DEFAULTS);
            if settings.get("enabled") == Some(&Value::Byte(0))
                || gui && !filters::flag(settings, WORK_IN_GUI)
            {
                return None;
            }
            Some((
                id == ADVANCED,
                filters::item_slots(filters::slot_count(id)?, settings),
                settings,
            ))
        })
}

pub(crate) fn active(inventory: &Inventory) -> bool {
    upgrades(inventory, false).next().is_some()
}

pub(crate) fn on_insert(
    world: World<'_>,
    storage: &Storage,
    inventory: &mut Inventory,
    inserted: &[u8],
    gui: bool,
) -> bool {
    let upgrades: Vec<_> = upgrades(inventory, gui)
        .map(|(advanced, slots, settings)| (advanced, slots, settings.clone()))
        .collect();
    if upgrades.is_empty() {
        return false;
    }
    let Some(template) = decode_stack(inserted).map(one) else {
        return false;
    };
    let Some(crafting) = crafting::require().ok() else {
        return false;
    };
    let base_limit = stack_upgrades::base_limit(storage, inventory.entity_data());
    let mut changed = false;
    for (advanced, slots, settings) in upgrades {
        let mut current = template.clone();
        for _ in 0..MAX_FOLLOW_UP_COMPACTING_RECIPES {
            let Some(id) = filters::item_id(&current) else {
                break;
            };
            if !filters::FilterKind::Items
                .resolve(&settings)
                .matches_filter(slots, &settings, inventory, &current, id)
            {
                break;
            }
            let Some(recipe) = definition(crafting, world, &current, advanced, &settings) else {
                break;
            };
            let Some(result) = decode_stack(&recipe.product).map(one) else {
                break;
            };
            if !apply(storage, inventory, &current, &recipe, base_limit) {
                break;
            }
            current = result;
            changed = true;
        }
    }
    changed
}

/// One ordinary carried basic compactor's finite, remainder-free recipe chain.
/// The caller separately proves one enabled Advanced Void wrapper in Always mode.
/// Existing placed, canonical, linked and other Void-mode processing never use
/// this narrower output route.
pub(crate) struct LocalAlwaysPlan {
    slots: usize,
    settings: Compound,
    chain: Vec<(Compound, Definition)>,
}

pub(crate) fn local_always_plan(
    world: World<'_>,
    inventory: &Inventory,
    inserted: &[u8],
) -> Option<LocalAlwaysPlan> {
    let mut wrappers = upgrades(inventory, false);
    let (advanced, slots, settings) = wrappers.next()?;
    if advanced
        || wrappers.next().is_some()
        || !matches!(settings.get("enabled"), None | Some(Value::Byte(1)))
        || settings.get("is_allow_list") != Some(&Value::Byte(1))
        || !matches!(settings.get("filter_items"), Some(Value::Compound(_)))
    {
        return None;
    }
    let settings = settings.clone();
    let crafting = crafting::require().ok()?;
    let mut current = decode_stack(inserted).map(one)?;
    let mut chain = Vec::new();
    for _ in 0..MAX_FOLLOW_UP_COMPACTING_RECIPES {
        let Some(recipe) = definition(crafting, world, &current, false, &settings) else {
            return (!chain.is_empty()).then_some(LocalAlwaysPlan {
                slots,
                settings,
                chain,
            });
        };
        // A generated remainder can have its own recursive callback. This
        // narrower route only owns chains with a single output at every step.
        if !recipe.remaining.is_empty() {
            return None;
        }
        let next = decode_stack(&recipe.product).map(one)?;
        chain.push((current, recipe));
        current = next;
    }
    None
}

pub(crate) fn apply_local_always_plan(
    storage: &Storage,
    inventory: &mut Inventory,
    plan: &LocalAlwaysPlan,
) {
    let base_limit = stack_upgrades::base_limit(storage, inventory.entity_data());
    for (input, recipe) in &plan.chain {
        let Some(id) = filters::item_id(input) else {
            break;
        };
        if !filters::FilterKind::Items
            .resolve(&plan.settings)
            .matches_filter(plan.slots, &plan.settings, inventory, input, id)
        {
            break;
        }
        let (changed, product_retained) = apply_routed(
            storage,
            inventory,
            input,
            recipe,
            base_limit,
            |trial, bytes, limit| {
                let (slot, remaining) = crate::voiding::offer(trial, storage, bytes, limit)?;
                (remaining == 0).then_some(slot.is_some())
            },
        );
        // A matching Always filter can pay the generated item without storing
        // it. No actual new product slot exists to queue another compaction.
        if !changed || !product_retained {
            break;
        }
    }
}

/// A full input that could not fit its output can try again after that output is extracted.
pub(crate) fn retries(
    world: World<'_>,
    container: &Container,
    inventory: &Inventory,
    removed: impl IntoIterator<Item = String>,
) -> Vec<Retry> {
    let upgrades: Vec<_> = upgrades(inventory, false).collect();
    if upgrades.is_empty() {
        return Vec::new();
    }
    let removed: HashSet<_> = removed.into_iter().collect();
    if removed.is_empty() {
        return Vec::new();
    }
    let (Some(api), Ok(crafting)) = (API.get(), crafting::require()) else {
        return Vec::new();
    };
    let storage = container.storage;
    let base_limit = stack_upgrades::base_limit(storage, inventory.entity_data());
    let mut blocked = HashMap::new();
    for slot in inventory.occupied() {
        let Some((count, bytes)) = inventory.preview(slot as usize) else {
            continue;
        };
        let (Some(info), Some(input)) = (api.stacks.info(&bytes), decode_stack(&bytes).map(one))
        else {
            continue;
        };
        if count < stack_limit(base_limit, &bytes, info.max_count) {
            continue;
        }
        let Some(id) = filters::item_id(&input) else {
            continue;
        };
        for &(advanced, slots, settings) in &upgrades {
            if !filters::FilterKind::Items
                .resolve(settings)
                .matches_filter(slots, settings, inventory, &input, id)
            {
                continue;
            }
            let Some(recipe) = definition(crafting, world, &input, advanced, settings) else {
                continue;
            };
            let Some(output) = decode_stack(&recipe.product) else {
                continue;
            };
            let Some(id) = filters::item_id(&output).filter(|id| removed.contains(*id)) else {
                continue;
            };
            if !apply(storage, &mut inventory.clone(), &input, &recipe, base_limit) {
                blocked.insert(
                    id.to_owned(),
                    Retry {
                        position: container.position,
                        incarnation: container.snapshot.incarnation,
                        slot,
                        input: bytes.clone(),
                    },
                );
            }
        }
    }
    blocked.into_values().collect()
}

pub(crate) fn extracted_id(old: &[u8], new: Option<&[u8]>) -> Option<String> {
    let old = decode_stack(old)?;
    if let Some(new) = new.and_then(decode_stack) {
        let old_count = old.get("count");
        let new_count = new.get("count");
        if matches!((old_count, new_count), (Some(Value::Int(old)), Some(Value::Int(new))) if new >= old)
            && old
                .iter()
                .all(|(key, value)| key == "count" || new.get(key) == Some(value))
            && old.len() == new.len()
        {
            return None;
        }
    }
    filters::item_id(&old).map(str::to_owned)
}

pub(crate) fn schedule(world: World<'_>, retries: Vec<Retry>) {
    if !retries.is_empty()
        && let Ok(mut pending) = PENDING.lock()
    {
        pending.entry(world.id()).or_default().extend(retries);
        HAS_PENDING.store(true, Ordering::Release);
    }
}

pub(crate) fn tick(world: World<'_>) {
    if !HAS_PENDING.load(Ordering::Acquire) {
        return;
    }
    let pending = PENDING.lock().ok().and_then(|mut queue| {
        let removed = queue.remove(&world.id());
        HAS_PENDING.store(
            queue.values().any(|entries| !entries.is_empty()),
            Ordering::Release,
        );
        removed
    });
    for retry in pending.into_iter().flatten() {
        let Some(container) = Container::load(world, retry.position) else {
            continue;
        };
        if container.snapshot.incarnation != retry.incarnation {
            continue;
        }
        let Some(mut inventory) = container.inventory() else {
            continue;
        };
        let Some((_, current)) = inventory.preview(retry.slot as usize) else {
            continue;
        };
        if !decode_stack(&current)
            .zip(decode_stack(&retry.input))
            .is_some_and(|(current, expected)| one(current) == one(expected))
        {
            continue;
        }
        if on_insert(world, container.storage, &mut inventory, &current, false)
            && container.commit(world, inventory)
        {
            container.update_comparators(world);
            if container.storage.is_limited() {
                crate::limited_visual::changed(world, container.position);
            }
            pages::schedule_refresh(world, container.position);
        }
    }
}

struct Definition {
    count: u32,
    product: Vec<u8>,
    remaining: Vec<Vec<u8>>,
}

/// The ghost slot accepts only items the current compactor can actually process.
pub(crate) fn sample_has_recipe(
    world: World<'_>,
    sample: &Compound,
    advanced: bool,
    settings: &Compound,
) -> bool {
    crafting::require()
        .ok()
        .and_then(|crafting| definition(crafting, world, sample, advanced, settings))
        .is_some()
}

fn definition(
    crafting: Crafting,
    world: World<'_>,
    input: &Compound,
    advanced: bool,
    settings: &Compound,
) -> Option<Definition> {
    let bytes = fastnbt::to_bytes(input).ok()?;
    let standard: &[Shape] = if advanced {
        &[Shape::full(3), Shape::full(2)]
    } else {
        &[Shape::full(2)]
    };
    let maximum = if advanced { 3 } else { 2 };
    let config = SHAPES.get_or_init(ShapeConfig::default);
    let id = filters::item_id(input)?;
    let allow_irreversible = filters::flag(settings, COMPACT_NON_UNCRAFTABLE);
    let mut candidates = standard
        .iter()
        .copied()
        .map(|shape| (shape, !allow_irreversible))
        .chain(config.shapes(id, maximum).map(|shape| (shape, true)));
    candidates.find_map(|(shape, require_reverse)| {
        let input_count = shape.filled.count_ones();
        let grid = shape.grid(&bytes);
        let recipe = crafting.match_placement(world, shape.width, shape.height, &grid)?;
        let product = decode_stack(&recipe.recipe.result).map(one)?;
        if product == *input || has_loop(crafting, world, input, product.clone()) {
            return None;
        }
        if require_reverse {
            let serialized = fastnbt::to_bytes(&product).ok()?;
            let reverse = crafting.match_recipe(world, 1, 1, &[serialized])?;
            let reverse = decode_stack(&reverse.result)?;
            if reverse.get("count") != Some(&Value::Int(input_count as i32))
                || one(reverse) != *input
            {
                return None;
            }
        }
        Some(Definition {
            count: input_count,
            product: recipe.recipe.result,
            remaining: recipe
                .cells
                .into_iter()
                .filter_map(|cell| cell.remainder)
                .collect(),
        })
    })
}

fn has_loop(crafting: Crafting, world: World<'_>, input: &Compound, product: Compound) -> bool {
    let mut queue = VecDeque::from([product]);
    let mut seen = Vec::new();
    while let Some(current) = queue.pop_front() {
        if seen.len() >= MAX_FOLLOW_UP_COMPACTING_RECIPES {
            return true;
        }
        let Ok(bytes) = fastnbt::to_bytes(&current) else {
            return true;
        };
        for size in [2u8, 3] {
            let grid = vec![bytes.clone(); usize::from(size).pow(2)];
            let Some(next) = crafting
                .match_recipe(world, size, size, &grid)
                .and_then(|candidate| decode_stack(&candidate.result))
                .map(one)
            else {
                continue;
            };
            if next == *input {
                return true;
            }
            if seen.contains(&next) {
                return false;
            }
            queue.push_back(next);
        }
        seen.push(current);
    }
    false
}

fn one(mut stack: Compound) -> Compound {
    stack.insert("count".into(), Value::Int(1));
    stack
}

fn apply(
    storage: &Storage,
    inventory: &mut Inventory,
    input: &Compound,
    definition: &Definition,
    base_limit: u32,
) -> bool {
    apply_routed(
        storage,
        inventory,
        input,
        definition,
        base_limit,
        |trial, bytes, limit| trial.insert(bytes, limit).map(|_| true),
    )
    .0
}

/// All outputs are admitted on a private trial with the same exact input
/// debit. A routed output may be deliberately consumed instead of retained.
fn apply_routed(
    storage: &Storage,
    inventory: &mut Inventory,
    input: &Compound,
    definition: &Definition,
    base_limit: u32,
    insert_output: impl Fn(&mut Inventory, &[u8], u32) -> Option<bool>,
) -> (bool, bool) {
    let Some(api) = API.get() else {
        return (false, false);
    };
    let outputs = std::iter::once(&definition.product)
        .chain(&definition.remaining)
        .map(|stack| {
            shulkers::accepts(storage, stack).then_some(())?;
            let info = api.stacks.info(stack)?;
            let limit = stack_limit(base_limit, stack, info.max_count).min(i32::MAX as u32);
            (info.count > 0 && info.count <= limit).then_some((stack, info.count, limit))
        })
        .collect::<Option<Vec<_>>>();
    let Some(outputs) = outputs else {
        return (false, false);
    };
    let Some(maximum) = outputs.iter().map(|&(_, count, limit)| limit / count).min() else {
        return (false, false);
    };
    let mut crafts = inventory.count_matching(input) / u64::from(definition.count);
    let mut changed = false;
    let mut product_retained = false;
    while crafts != 0 {
        let mut batch = crafts.min(u64::from(maximum)) as u32;
        while batch != 0 {
            let mut trial = inventory.clone();
            let mut retained = false;
            if trial.debit_matching(input, u64::from(batch) * u64::from(definition.count))
                && outputs
                    .iter()
                    .enumerate()
                    .all(|(index, &(stack, count, limit))| {
                        let Some(stored) = limited::remainder(stack, (count * batch) as i32)
                            .and_then(|bytes| insert_output(&mut trial, &bytes, limit))
                        else {
                            return false;
                        };
                        if index == 0 {
                            retained = stored;
                        }
                        true
                    })
            {
                *inventory = trial;
                changed = true;
                product_retained |= retained;
                break;
            }
            batch /= 2;
        }
        if batch == 0 {
            break;
        }
        crafts -= u64::from(batch);
    }
    (changed, product_retained)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_hollow_square_is_additional_and_honors_the_tier_bound() {
        let (_, _, shapes, overrides) = crate::release_settings::COMPACTING_UPGRADE;
        let config = ShapeConfig::from_lists(shapes, overrides).unwrap();
        let shape = Shape {
            width: 3,
            height: 3,
            filled: 0b111_101_111,
        };
        assert_eq!(config.additional, [shape]);
        assert!(config.overrides.is_empty());
        assert!(config.shapes("demo:item", 2).next().is_none());
        assert_eq!(config.shapes("demo:item", 3).collect::<Vec<_>>(), [shape]);
        assert_eq!(ShapeConfig::parse(b"{}").unwrap().additional, [shape]);
    }

    #[test]
    fn explicit_empty_lists_clear_defaults_and_partial_overrides_keep_other_fields() {
        let blank = ShapeConfig::parse(br#"{"additionalCompactingShapes":[]}"#).unwrap();
        assert!(blank.additional.is_empty());
        let custom =
            ShapeConfig::parse(br#"{"additionalCompactingShapeOverrides":["demo:item=11"]}"#)
                .unwrap();
        assert_eq!(custom.shapes("demo:item", 3).count(), 2);
        assert_eq!(custom.shapes("demo:other", 3).count(), 1);
        assert!(ShapeConfig::parse(br#"{"additionalCompactingShapes":["111/10"]}"#).is_none());
        assert!(
            ShapeConfig::parse(br#"{"additionalCompactingShapeOverrides":["demo:item=01"]}"#)
                .is_none()
        );
    }
}
