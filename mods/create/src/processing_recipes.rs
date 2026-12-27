pub(crate) mod basin_guide;
pub(crate) mod milling_guide;

fn guide_recipe_id(resource: &str) -> Option<String> {
    let (namespace, path) = resource.split_once(":recipe/")?;
    Some(format!("{namespace}:{}", path.strip_suffix(".json")?))
}

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock, Weak},
};

use fastnbt::Value;
use moddedmc_api::{Pos, content::World, multi_entity_cas::Participant, tags::Tags};
use moddedmc_processing_ingredients::{Candidates, RecipeInput, SizedFluidInput};
use serde::Deserialize;
use serde_json::Value as Json;

use crate::{
    RESOURCES, STACKS, TAGS,
    basin::Basin,
    basin_heat::Heat,
    belt_inventory::{TransportedItemStack, count, next_int, with_count},
    deployer,
    fluids::pipe_connection::FluidStack,
    kinetics::Kinetics,
    press,
    release_machine_recipes::{
        RawRecipe, ResultStack, append_ingredient as read_ingredient,
        canonical_item_id as canonical_id,
    },
};

#[path = "addon_emptying.rs"]
mod addon_emptying;
#[path = "crafter_recipes.rs"]
mod crafter_recipes;
#[path = "sequenced_assembly.rs"]
mod sequenced_assembly;
pub(crate) use crafter_recipes::MAX_GRID_SIDE as MAX_CRAFTER_SIDE;
use crafter_recipes::{AutomaticCraft, MechanicalRecipe};
use sequenced_assembly::{Advance, Assembly, Step};

static RECIPE_SETTINGS: OnceLock<RecipeSettings> = OnceLock::new();

// Create 6.0.10 CRecipes: Catnip ranged integer, default 9, minimum 1.
const DEFAULT_MAX_FIREWORK_INGREDIENTS: i32 = 9;

#[derive(Default, Deserialize)]
#[serde(default)]
struct ServerSettings {
    recipes: RecipeSettings,
}

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RecipeSettings {
    allow_brewing_in_mixer: bool,
    allow_regular_crafting_in_crafter: bool,
    allow_shaped_square_in_press: bool,
    allow_shapeless_in_mixer: bool,
    allow_stonecutting_on_saw: bool,
    max_firework_ingredients_in_crafter: i32,
    bulk_cutting: bool,
    bulk_pressing: bool,
}

impl Default for RecipeSettings {
    fn default() -> Self {
        Self {
            allow_brewing_in_mixer: crate::release_settings::ALLOW_BREWING_IN_MIXER,
            allow_regular_crafting_in_crafter:
                crate::release_settings::ALLOW_REGULAR_CRAFTING_IN_CRAFTER,
            allow_shaped_square_in_press: crate::release_settings::ALLOW_SHAPED_SQUARE_IN_PRESS,
            allow_shapeless_in_mixer: crate::release_settings::ALLOW_SHAPELESS_IN_MIXER,
            allow_stonecutting_on_saw: crate::release_settings::ALLOW_STONECUTTING_ON_SAW,
            bulk_cutting: crate::release_settings::BULK_CUTTING,
            bulk_pressing: crate::release_settings::BULK_PRESSING,
            max_firework_ingredients_in_crafter: DEFAULT_MAX_FIREWORK_INGREDIENTS,
        }
    }
}

pub(crate) fn read_server_settings() {
    RECIPE_SETTINGS.get_or_init(|| {
        match toml::from_str::<ServerSettings>(crate::server_settings::source()) {
            Ok(config) => config.recipes,
            Err(error) => {
                moddedmc_api::warn(&format!("Create: cannot parse recipe settings: {error}"));
                RecipeSettings::default()
            }
        }
    });
}

pub(crate) fn allow_brewing_in_mixer() -> bool {
    RECIPE_SETTINGS.get().map_or(
        crate::release_settings::ALLOW_BREWING_IN_MIXER,
        |settings| settings.allow_brewing_in_mixer,
    )
}

pub(crate) fn allow_regular_crafting_in_crafter() -> bool {
    RECIPE_SETTINGS.get().map_or(
        crate::release_settings::ALLOW_REGULAR_CRAFTING_IN_CRAFTER,
        |settings| settings.allow_regular_crafting_in_crafter,
    )
}

pub(crate) fn max_firework_ingredients_in_crafter() -> usize {
    let configured = RECIPE_SETTINGS
        .get()
        .map_or(DEFAULT_MAX_FIREWORK_INGREDIENTS, |s| {
            s.max_firework_ingredients_in_crafter
        });
    if configured >= 1 {
        configured as usize
    } else {
        DEFAULT_MAX_FIREWORK_INGREDIENTS as usize
    }
}

pub(crate) fn bulk_cutting() -> bool {
    RECIPE_SETTINGS
        .get()
        .map_or(crate::release_settings::BULK_CUTTING, |s| s.bulk_cutting)
}

pub(crate) fn bulk_pressing() -> bool {
    RECIPE_SETTINGS
        .get()
        .map_or(crate::release_settings::BULK_PRESSING, |s| s.bulk_pressing)
}

pub(crate) fn add_product(
    products: &mut Vec<Value>,
    output: &Value,
    max: i32,
    slots: usize,
) -> Option<()> {
    add_product_count(products, output, count(output), max, slots)
}

fn add_product_count(
    products: &mut Vec<Value>,
    output: &Value,
    mut remaining: i32,
    max: i32,
    slots: usize,
) -> Option<()> {
    let template = with_count(output, 1);
    for existing in products.iter_mut() {
        if with_count(existing, 1) == template {
            let old = count(existing);
            let taken = (max - old).max(0).min(remaining);
            *existing = with_count(existing, old + taken);
            remaining -= taken;
        }
    }
    while remaining > 0 {
        if products.len() >= slots {
            return None;
        }
        let taken = max.min(remaining);
        products.push(with_count(output, taken));
        remaining -= taken;
    }
    Some(())
}

fn assembly_products(advance: &Advance<'_>, inputs: i32, slots: usize) -> Option<Vec<Value>> {
    let mut products = Vec::new();
    for _ in 0..inputs.clamp(0, 99) {
        let Some(output) = advance.finish_output() else {
            continue;
        };
        let max = fastnbt::to_bytes(&with_count(&output, 1))
            .ok()
            .and_then(|bytes| STACKS.get()?.info(&bytes))?
            .max_count
            .max(1) as i32;
        add_product(&mut products, &output, max, slots)?;
    }
    Some(products)
}

fn automatic_craft_route(recipe: &AutomaticCraft) -> Option<BasinProcess> {
    let defaults;
    let settings = if let Some(settings) = RECIPE_SETTINGS.get() {
        settings
    } else {
        defaults = RecipeSettings::default();
        &defaults
    };
    if settings.allow_shaped_square_in_press && recipe.square_compression? {
        Some(BasinProcess::Compacting)
    } else if settings.allow_shapeless_in_mixer
        && !recipe.shaped
        && recipe.cells.iter().flatten().count() > 1
    {
        Some(BasinProcess::Mixing)
    } else {
        None
    }
}

fn stage_automatic_craft(
    world: World<'_>,
    recipe: &AutomaticCraft,
    basin: &Basin,
    filter_result: bool,
) -> Option<Basin> {
    let mut staged = basin.clone();
    let grid = recipe
        .cells
        .iter()
        .map(|cell| {
            let Some(accepted) = cell else {
                return Some(Vec::new());
            };
            let stack = staged.take_ingredient(|item| accepted.contains(item))?;
            fastnbt::to_bytes(&stack.nbt()).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    let matched =
        crate::crafter::match_automation_recipe(world, recipe.width, recipe.height, &grid)?;
    let result = matched.placement;
    if !recipe.matches_source(
        matched.vanilla_source_id.as_deref(),
        result.recipe.id.as_deref(),
    ) || result.recipe.serializer != recipe.serializer
    {
        return None;
    }
    if filter_result
        && basin.recipe_filter.stack.is_some()
        && !fastnbt::from_bytes(&result.recipe.result)
            .is_ok_and(|item| basin.recipe_filter.matches(&item))
    {
        return None;
    }
    for stack in std::iter::once(result.recipe.result)
        .chain(result.cells.into_iter().filter_map(|cell| cell.remainder))
    {
        if !fastnbt::from_bytes(&stack).is_ok_and(|item| staged.put_result(&item)) {
            return None;
        }
    }
    Some(staged)
}

pub enum FillingResult<'a> {
    Item(Value),
    Assembly(Advance<'a>),
}

impl FillingResult<'_> {
    pub fn finish(self) -> Option<Value> {
        match self {
            Self::Item(item) => Some(item),
            Self::Assembly(step) => step.finish_output(),
        }
    }
}

#[derive(Clone)]
pub enum ProcessingResult {
    Pass,
    Hold,
    ReplaceHeld(Value),
    Convert {
        consumed: i32,
        outputs: Vec<Value>,
        lock_belt_outputs: bool,
        hold_remainder: bool,
    },
}

pub fn has_processor(world: World<'_>, kinetics: &Kinetics, pos: Pos) -> bool {
    let above = crate::offset(pos, [0, 2, 0]);
    kinetics.spouts.contains_key(&above)
        || kinetics
            .get(above)
            .is_some_and(|be| be.press.is_some() || be.deployer.is_some())
        || crate::addon_transport::present(world, above)
}

pub(crate) fn process_with_settlement(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    item: &TransportedItemStack,
    settle: impl FnOnce(Participant<'_>, &ProcessingResult) -> bool,
) -> ProcessingResult {
    let above = crate::offset(pos, [0, 2, 0]);
    if let Some(spout) = kinetics.spouts.get_mut(&above) {
        return spout.process(world, above, item);
    }
    if kinetics.get(above).is_some_and(|be| be.deployer.is_some()) {
        return deployer::process(world, kinetics, above, item);
    }
    if !kinetics.get(above).is_some_and(|be| be.press.is_some())
        && let Some(result) = crate::addon_transport::process(world, kinetics, above, item, settle)
    {
        return result;
    }
    press::process_item(kinetics, pos, item)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Process {
    Pressing,
    Polishing,
    Splashing,
    Haunting,
    Smoking,
    Smelting,
    Blasting,
    Milling,
    Crushing,
    Cutting,
    Stonecutting,
}

impl Process {
    const fn from_type(id: &str) -> Option<Self> {
        match id.as_bytes() {
            b"create:pressing" => Some(Self::Pressing),
            b"create:sandpaper_polishing" => Some(Self::Polishing),
            b"create:splashing" => Some(Self::Splashing),
            b"create:haunting" => Some(Self::Haunting),
            b"minecraft:smoking" => Some(Self::Smoking),
            b"minecraft:smelting" => Some(Self::Smelting),
            b"minecraft:blasting" => Some(Self::Blasting),
            b"create:milling" => Some(Self::Milling),
            b"create:crushing" => Some(Self::Crushing),
            b"create:cutting" => Some(Self::Cutting),
            b"minecraft:stonecutting" => Some(Self::Stonecutting),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct RecipeBook {
    milling_guide: Vec<milling_guide::MillingRow>,
    by_item: HashMap<Process, Candidates<Recipe>>,
    basin: Vec<RoutedBasinRecipe>,
    basin_inputs: [BasinInputs; 2],
    filling: Candidates<FillingRecipe>,
    emptying: Vec<addon_emptying::EmptyingRecipe>,
    assemblies: Vec<Assembly>,
    applications: HashMap<String, Vec<ItemApplication>>,
    deploying: Vec<DeployingRecipe>,
    mechanical: Vec<MechanicalRecipe>,
}

struct RoutedBasinRecipe {
    process: BasinProcess,
    recipe: BoundBasinRow,
}

#[derive(Default)]
struct BasinInputs {
    by_first_item: HashMap<String, Vec<usize>>,
    fluids_only: Vec<usize>,
}

impl BasinInputs {
    fn index_group<'a>(
        &mut self,
        rank: usize,
        group: Option<impl IntoIterator<Item = &'a String>>,
    ) {
        let Some(group) = group else {
            self.fluids_only.push(rank);
            return;
        };
        for item in group {
            self.by_first_item
                .entry(item.clone())
                .or_default()
                .push(rank);
        }
    }
}

/// The admitted serializer and row in the immutable recipe book. The two
/// machines must not resolve a retained textual ID against a later generation.
#[derive(Clone)]
pub(crate) struct BoundBasinRecipe {
    generation: Weak<RecipeBook>,
    recipe: BoundBasinRow,
}

#[derive(Clone)]
enum BoundBasinRow {
    Explicit(Arc<BasinRecipe>),
    Ordinary(Arc<AutomaticCraft>),
}

impl std::fmt::Debug for BoundBasinRecipe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoundBasinRecipe")
            .field("id", &self.id())
            .field(
                "ordinary",
                &matches!(self.recipe, BoundBasinRow::Ordinary(_)),
            )
            .finish()
    }
}

impl BoundBasinRow {
    fn id(&self) -> &str {
        match self {
            Self::Explicit(recipe) => &recipe.id,
            Self::Ordinary(recipe) => &recipe.id,
        }
    }

    fn item_count(&self) -> usize {
        match self {
            Self::Explicit(recipe) => recipe.items.len(),
            Self::Ordinary(recipe) => recipe.cells.iter().flatten().count(),
        }
    }

    fn index_first_group(&self, index: &mut BasinInputs, rank: usize) {
        match self {
            Self::Explicit(recipe) => {
                index.index_group(rank, recipe.items.first().map(RecipeInput::candidate_ids));
            }
            Self::Ordinary(recipe) => {
                index.index_group(rank, recipe.cells.iter().flatten().next());
            }
        }
    }
}

impl BoundBasinRecipe {
    fn same_generation(&self, current: &Arc<RecipeBook>) -> bool {
        // Keep the generation address unique without retaining the old catalog.
        std::ptr::eq(self.generation.as_ptr(), Arc::as_ptr(current))
    }

    pub(crate) fn id(&self) -> &str {
        self.recipe.id()
    }

    pub(crate) fn duration(&self) -> i32 {
        match &self.recipe {
            BoundBasinRow::Explicit(recipe) => recipe.recipe.duration,
            BoundBasinRow::Ordinary(_) => 0,
        }
    }

    pub(crate) fn apply(
        &self,
        current: &Arc<RecipeBook>,
        world: World<'_>,
        basin: &Basin,
        heat: Heat,
    ) -> Option<Basin> {
        match &self.recipe {
            BoundBasinRow::Explicit(recipe) => {
                if !heat.allows(recipe.minimum_heat) {
                    return None;
                }
                let mut staged = basin.clone();
                (recipe.consume(&mut staged)
                    && recipe.store_results(&mut staged, &recipe.recipe.roll_results(1)))
                .then_some(staged)
            }
            // Ordinary recipes depend on the live host matcher. After a reload
            // it can no longer prove the old recipe's exact outcome; don't debit it.
            BoundBasinRow::Ordinary(recipe) if self.same_generation(current) => {
                stage_automatic_craft(world, recipe, basin, false)
            }
            BoundBasinRow::Ordinary(_) => None,
        }
    }

    pub(crate) fn can_continue(
        &self,
        current: &Arc<RecipeBook>,
        world: World<'_>,
        basin: &Basin,
        heat: Heat,
    ) -> bool {
        // Complete the stroke already admitted, then let the new generation
        // make the next decision; never run a stale recipe in a loop.
        if !self.same_generation(current) {
            return false;
        }
        match &self.recipe {
            BoundBasinRow::Explicit(recipe) => RecipeBook::can_process_basin(recipe, basin, heat),
            BoundBasinRow::Ordinary(recipe) => {
                stage_automatic_craft(world, recipe, basin, true).is_some()
            }
        }
    }
}

#[derive(Clone)]
pub struct Recipe {
    outputs: Vec<Value>,
    chances: Vec<f32>,
    pub duration: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BasinProcess {
    Mixing,
    Compacting,
}

impl BasinProcess {
    const fn index(self) -> usize {
        match self {
            Self::Mixing => 0,
            Self::Compacting => 1,
        }
    }
}

struct BasinRecipe {
    id: String,
    minimum_heat: Heat,
    items: Vec<RecipeInput>,
    fluids: Vec<SizedFluidInput>,
    fluid_results: Vec<FluidStack>,
    recipe: Recipe,
}

impl BasinRecipe {
    fn matches_filter(&self, filter: &crate::filtering::Filter) -> bool {
        if filter.stack.is_none() {
            return true;
        }
        self.recipe.outputs.first().map_or_else(
            || {
                self.fluid_results
                    .first()
                    .is_some_and(|fluid| filter.matches_fluid(fluid))
            },
            |item| filter.matches(item),
        )
    }

    fn consume(&self, basin: &mut Basin) -> bool {
        self.items.iter().all(|input| {
            // The released greedy extraction tests the real stack, not just its item ID.
            basin.consume(|stack| {
                input.matches_stack(&stack.id, || fastnbt::to_bytes(&stack.nbt()).ok())
            })
        }) && self.fluids.iter().all(|ingredient| {
            basin.consume_fluid(
                |fluid| ingredient.matches_kind(&fluid.id, fluid.components.as_ref()),
                ingredient.amount,
            )
        })
    }

    fn store_results(&self, basin: &mut Basin, items: &[Value]) -> bool {
        items.iter().all(|item| basin.put_result(item))
            && self
                .fluid_results
                .iter()
                .all(|fluid| basin.put_fluid_result(fluid))
    }
}

pub struct ItemApplication {
    blocks: HashSet<String>,
    pub result: String,
    pub keep_held_item: bool,
}

impl ItemApplication {
    pub fn matches(&self, block_item: &str) -> bool {
        self.blocks.contains(block_item)
    }
}

struct FillingRecipe {
    fluid: SizedFluidInput,
    output: Value,
}

struct DeployingRecipe {
    inputs: HashSet<String>,
    held: HashSet<String>,
    recipe: Recipe,
    tool: DeployerTool,
}

#[derive(Clone, Copy)]
pub enum DeployerTool {
    Keep,
    Consume,
    Wear,
}

pub enum Deployment<'a> {
    Assembly(Advance<'a>, bool),
    Recipe(&'a Recipe, DeployerTool),
    Application(&'a ItemApplication),
    Polishing(&'a Recipe),
}

impl Deployment<'_> {
    pub fn tool(&self) -> DeployerTool {
        match self {
            Self::Recipe(_, tool) => *tool,
            Self::Assembly(_, true) => DeployerTool::Keep,
            Self::Application(application) if application.keep_held_item => DeployerTool::Keep,
            _ => DeployerTool::Consume,
        }
    }

    pub fn finish(self) -> Vec<Value> {
        match self {
            Self::Assembly(step, _) => step.finish_output().into_iter().collect(),
            Self::Recipe(recipe, _) | Self::Polishing(recipe) => recipe.roll_results(1),
            Self::Application(application) => vec![Value::Compound(HashMap::from([
                ("id".to_owned(), Value::String(application.result.clone())),
                ("count".to_owned(), Value::Int(1)),
            ]))],
        }
    }
}

pub fn current() -> Option<Arc<RecipeBook>> {
    crate::release_machine_recipes::current(*RESOURCES.get()?)
}

pub(crate) fn load(
    resources: moddedmc_api::resources::Resources,
    include: impl Fn(&str) -> bool,
) -> Option<RecipeBook> {
    let mut book = RecipeBook::default();
    let mut conversions = Vec::new();
    let mut crushing_tags = Vec::new();
    let mut explicit_ids = HashSet::new();
    let mut unresolved_order = HashMap::new();
    let tag_api = *TAGS.get()?;
    let mut values = moddedmc_api::resources::item_recipe_tags(tag_api);
    let mut order =
        moddedmc_processing_ingredients::pack_item_tag_order(resources, tag_api, *STACKS.get()?);
    for (path, bytes) in resources.recipe_files(include)? {
        if let Some(id) = guide_recipe_id(&path) {
            // Explicit resource definitions remain the sole authority for
            // their recipe ID, including non-vanilla namespaces.
            explicit_ids.insert(id);
        }
        conversions.extend(crate::addon_recipe_conversion::recipes(&path, &bytes));
        let Ok(raw) = serde_json::from_slice::<RawRecipe>(&bytes) else {
            continue;
        };
        // Only Create's serializers are ours here. Vanilla crafting and other adapters keep
        // their published owner; tag-sensitive conditions are read at this reload, not startup.
        if raw.recipe_type.starts_with("create:") && !raw.conditions.enabled() {
            continue;
        }
        match raw.recipe_type.as_str() {
            "minecraft:crafting_shaped" | "minecraft:crafting_shapeless" => {
                if let Some(recipe) = AutomaticCraft::parse(&path, &bytes, &mut values, &mut order)
                    && !tag_api.contains(
                        "recipe_serializer",
                        "create:automation_ignore",
                        &recipe.serializer,
                    )
                {
                    if let Some(route) = automatic_craft_route(&recipe) {
                        book.basin.push(RoutedBasinRecipe {
                            process: route,
                            recipe: BoundBasinRow::Ordinary(Arc::new(recipe)),
                        });
                    } else if recipe.square_compression.is_none() {
                        unresolved_order.insert(recipe.id.clone(), recipe);
                    }
                }
            }
            "create:mixing" => {
                book.add_basin(path, BasinProcess::Mixing, raw, &mut values, tag_api)
            }
            "create:compacting" => {
                book.add_basin(path, BasinProcess::Compacting, raw, &mut values, tag_api)
            }
            "create:filling" => book.add_filling(raw, &mut values, tag_api),
            "create:emptying" => {
                if let Some(recipe) = addon_emptying::EmptyingRecipe::parse(raw, &mut values)
                    && recipe.has_registered_output()
                {
                    book.emptying.push(recipe);
                }
            }
            "create:item_application" => book.add_application(raw, &mut values),
            "create:deploying" => book.add_deploying(raw, &mut values),
            "create:mechanical_crafting" => {
                book.mechanical
                    .extend(MechanicalRecipe::parse(&bytes, &mut values));
            }
            "create:sequenced_assembly" => {
                book.assemblies
                    .extend(Assembly::parse(&path, &bytes, &mut values, tag_api));
            }
            // BUJA combines releases from different loaders. An exact crushing
            // recipe must stay reachable when a recycling tag also covers it.
            "create:crushing" if raw.is_tag_input() => crushing_tags.push(raw),
            _ => book.add(Some(&path), raw, &mut values),
        }
    }
    for entry in crate::crafter::automation_catalog().into_iter().flatten() {
        let dynamic = entry.source.as_ref().is_some_and(|source| {
            source.origin == moddedmc_api::crafting::NativeCraftingCatalogSource::Dynamic
        });
        let Some(recipe) = AutomaticCraft::native_catalog(entry) else {
            continue;
        };
        if dynamic {
            // Only resolve an existing admitted raw ordinary resource with
            // unknown order; do not broaden native dynamic recipe admission.
            if !unresolved_order
                .get(&recipe.id)
                .is_some_and(|raw| raw.accepts_native_order(&recipe))
            {
                continue;
            }
        } else if explicit_ids.contains(&recipe.id) {
            continue;
        }
        if !tag_api.contains(
            "recipe_serializer",
            "create:automation_ignore",
            &recipe.serializer,
        ) && let Some(route) = automatic_craft_route(&recipe)
        {
            unresolved_order.remove(&recipe.id);
            book.basin.push(RoutedBasinRecipe {
                process: route,
                recipe: BoundBasinRow::Ordinary(Arc::new(recipe)),
            });
        }
    }
    for raw in crushing_tags {
        book.add(None, raw, &mut values);
    }
    let builtin_deploying = book.deploying.len();
    for bytes in conversions {
        let Ok(raw) = serde_json::from_slice::<RawRecipe>(&bytes) else {
            continue;
        };
        match raw.recipe_type.as_str() {
            "create:deploying" => book.add_deploying(raw, &mut values),
            "create:cutting" => book.add(None, raw, &mut values),
            _ => (),
        }
    }
    book.deploying.rotate_left(builtin_deploying);
    book.index_basin();
    Some(book)
}

impl RecipeBook {
    pub(crate) fn mechanical_craft(&self, grid: &[Vec<Option<&Value>>]) -> Option<&Value> {
        self.mechanical
            .iter()
            .find_map(|recipe| recipe.matching_result(grid))
    }

    fn add(
        &mut self,
        path: Option<&str>,
        raw: RawRecipe,
        mut tag_values: impl FnMut(&str) -> Vec<String>,
    ) {
        let Some(kind) = Process::from_type(&raw.recipe_type) else {
            return;
        };
        let Some(ingredient) = raw.single_input() else {
            return;
        };
        let input = if kind == Process::Stonecutting {
            // Vanilla stonecutting is not a NeoForge processing codec.
            let mut items = HashSet::new();
            read_ingredient(ingredient, &mut tag_values, &mut items);
            moddedmc_processing_ingredients::RecipeInput::plain(items)
        } else {
            let Some(input) =
                crate::release_machine_recipes::recipe_input(ingredient, &mut tag_values)
            else {
                return;
            };
            input
        };
        let results = if let Some(result) = raw.result {
            vec![result]
        } else {
            raw.results
        };
        if results.is_empty() {
            return;
        }
        let chances = results.iter().map(|result| result.chance).collect();
        let outputs: Option<Vec<_>> = results
            .into_iter()
            .map(|result| {
                if kind == Process::Stonecutting {
                    result.into_nbt()
                } else {
                    result.into_processing_nbt()
                }
            })
            .collect();
        let Some(outputs) = outputs else {
            return;
        };
        // SawBlockEntity.start uses 50 ticks for stonecutting.
        let duration = if kind == Process::Stonecutting {
            50
        } else {
            raw.duration
        };
        let recipe = Recipe {
            outputs,
            chances,
            duration,
        };
        if kind == Process::Milling
            && let Some(row) =
                path.and_then(|path| milling_guide::MillingRow::from_recipe(path, &input, &recipe))
        {
            self.milling_guide.push(row);
        }
        self.by_item.entry(kind).or_default().insert(input, recipe);
    }

    fn index_basin(&mut self) {
        // The released Basin chooses the most specific recipe by item
        // ingredient count across processing and ordinary crafting alike.
        // Keep book order for ties and index once per datapack generation.
        self.basin
            .sort_by_key(|entry| std::cmp::Reverse(entry.recipe.item_count()));
        for (rank, entry) in self.basin.iter().enumerate() {
            let index = &mut self.basin_inputs[entry.process.index()];
            entry.recipe.index_first_group(index, rank);
        }
    }

    fn add_basin(
        &mut self,
        id: String,
        process: BasinProcess,
        raw: RawRecipe,
        tags: &mut impl FnMut(&str) -> Vec<String>,
        tag_api: Tags,
    ) {
        // BasinRecipe counts ingredients, not slots. Repeated inputs can share a stack.
        const MAX_ITEMS: usize = 64;
        const MAX_FLUIDS: usize = 2;
        let minimum_heat = match raw.heat_requirement.as_deref() {
            None | Some("none") => Heat::None,
            Some("heated") => Heat::Heated,
            Some("superheated") => Heat::Superheated,
            Some("cooled") => Heat::Cooled,
            Some("frozen") => Heat::Frozen,
            _ => return,
        };
        if raw.ingredients.is_empty()
            || raw.ingredients.len() > MAX_ITEMS + MAX_FLUIDS
            || raw.results.is_empty()
        {
            return;
        }
        let mut items = Vec::new();
        let mut fluids = Vec::new();
        for ingredient in &raw.ingredients {
            let kind = ingredient.get("type").and_then(Json::as_str);
            let tag = ingredient.get("tag").and_then(Json::as_str);
            if SizedFluidInput::is_fluid(ingredient) {
                let Some(fluid) = read_fluid_ingredient(ingredient, tag_api) else {
                    return;
                };
                fluids.push(fluid);
                continue;
            }
            let accepted = if kind == Some("neoforge:block_tag")
                && let Some(tag) = tag
            {
                RecipeInput::plain(tag_api.values("block", tag).unwrap_or_default())
            } else {
                let Some(input) = crate::release_machine_recipes::recipe_input(ingredient, tags)
                else {
                    return;
                };
                input
            };
            if accepted.is_empty() {
                return;
            }
            items.push(accepted);
        }
        if items.len() > MAX_ITEMS || fluids.len() > MAX_FLUIDS {
            return;
        }
        let mut outputs = Vec::new();
        let mut chances = Vec::new();
        let mut fluid_results = Vec::new();
        for result in raw.results {
            if let Some(amount) = result.amount {
                if amount == 0 {
                    return;
                }
                let Some(components) = fluid_components(result.components.as_ref()) else {
                    return;
                };
                fluid_results.push(FluidStack {
                    id: canonical_id(&result.id),
                    amount,
                    components,
                });
            } else {
                chances.push(result.chance);
                let Some(item) = result.into_processing_nbt() else {
                    return;
                };
                outputs.push(item);
            }
        }
        self.basin.push(RoutedBasinRecipe {
            process,
            recipe: BoundBasinRow::Explicit(Arc::new(BasinRecipe {
                id,
                minimum_heat,
                items,
                fluids,
                fluid_results,
                recipe: Recipe {
                    outputs,
                    chances,
                    duration: raw.duration,
                },
            })),
        });
    }

    pub(crate) fn matching_basin(
        self: &Arc<Self>,
        world: World<'_>,
        process: BasinProcess,
        basin: &Basin,
        heat: Heat,
    ) -> Option<BoundBasinRecipe> {
        let index = &self.basin_inputs[process.index()];
        let mut candidates: Vec<_> = index.fluids_only.clone();
        candidates.extend(
            basin
                .stacks()
                .filter_map(|stack| index.by_first_item.get(&stack.id))
                .flatten()
                .copied(),
        );
        candidates.sort_unstable();
        candidates.dedup();
        candidates.into_iter().find_map(|rank| {
            let recipe = &self.basin[rank].recipe;
            let fits = match recipe {
                BoundBasinRow::Explicit(row) => Self::can_process_basin(row, basin, heat),
                BoundBasinRow::Ordinary(row) => {
                    stage_automatic_craft(world, row, basin, true).is_some()
                }
            };
            fits.then(|| self.bind_basin(recipe))
        })
    }

    fn bind_basin(self: &Arc<Self>, recipe: &BoundBasinRow) -> BoundBasinRecipe {
        BoundBasinRecipe {
            generation: Arc::downgrade(self),
            recipe: recipe.clone(),
        }
    }

    pub(crate) fn restore_basin(
        self: &Arc<Self>,
        process: BasinProcess,
        id: &str,
    ) -> Option<BoundBasinRecipe> {
        let entry = self
            .basin
            .iter()
            .find(|entry| entry.process == process && entry.recipe.id() == id)?;
        Some(self.bind_basin(&entry.recipe))
    }

    fn can_process_basin(recipe: &BasinRecipe, basin: &Basin, heat: Heat) -> bool {
        if !heat.allows(recipe.minimum_heat) || !recipe.matches_filter(&basin.recipe_filter) {
            return false;
        }
        // Large dye palettes share very few input groups. Reject impossible
        // matches before cloning the basin, including its saved tank data.
        if let Some(accepted) = recipe.items.first()
            && !basin
                .stacks()
                .any(|stack| accepted.candidate_ids().binary_search(&stack.id).is_ok())
        {
            return false;
        }
        let mut staged = basin.clone();
        recipe.consume(&mut staged) && recipe.store_results(&mut staged, &recipe.recipe.outputs)
    }

    fn add_filling(
        &mut self,
        raw: RawRecipe,
        tags: &mut impl FnMut(&str) -> Vec<String>,
        tag_api: Tags,
    ) {
        let [item, fluid] = raw.ingredients.as_slice() else {
            return;
        };
        let [result] = raw.results.as_slice() else {
            return;
        };
        let Some(fluid) = read_fluid_ingredient(fluid, tag_api) else {
            return;
        };
        let Some(output) = result.clone().into_deterministic_fluid_item_nbt() else {
            return;
        };
        let Some(input) = crate::release_machine_recipes::recipe_input(item, tags) else {
            return;
        };
        if !input.is_empty() && is_registered_fluid_item_output(&output) {
            self.filling.insert(input, FillingRecipe { fluid, output });
        }
    }

    fn add_application(&mut self, raw: RawRecipe, tags: &mut impl FnMut(&str) -> Vec<String>) {
        let ([block, held], [result]) = (raw.ingredients.as_slice(), raw.results.as_slice()) else {
            return;
        };
        if result.count != 1
            || result.chance != 1.0
            || result.components.is_some()
            || result.amount.is_some()
        {
            return;
        }
        let mut blocks = HashSet::new();
        read_ingredient(block, tags, &mut blocks);
        let result = canonical_id(&result.id);
        if blocks.is_empty()
            || crate::CONTENT
                .get()
                .and_then(|content| content.state(&result))
                .is_none()
        {
            return;
        }
        let mut held_items = HashSet::new();
        read_ingredient(held, tags, &mut held_items);
        for held in held_items {
            self.applications
                .entry(held)
                .or_default()
                .push(ItemApplication {
                    blocks: blocks.clone(),
                    result: result.clone(),
                    keep_held_item: raw.keep_held_item,
                });
        }
    }

    pub fn applications(&self, held: &str) -> &[ItemApplication] {
        if held.contains(':') {
            self.applications.get(held)
        } else {
            self.applications.get(&canonical_id(held))
        }
        .map_or(&[], Vec::as_slice)
    }

    fn add_deploying(&mut self, raw: RawRecipe, tags: &mut impl FnMut(&str) -> Vec<String>) {
        let [input, held] = raw.ingredients.as_slice() else {
            return;
        };
        let mut inputs = HashSet::new();
        let mut held_items = HashSet::new();
        read_ingredient(input, tags, &mut inputs);
        read_ingredient(held, tags, &mut held_items);
        let chances = raw.results.iter().map(|result| result.chance).collect();
        let Some(outputs) = raw
            .results
            .into_iter()
            .map(|result| result.into_nbt().filter(is_registered_output))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        if !inputs.is_empty() && !held_items.is_empty() && !outputs.is_empty() {
            self.deploying.push(DeployingRecipe {
                inputs,
                held: held_items,
                recipe: Recipe {
                    outputs,
                    chances,
                    duration: raw.duration,
                },
                tool: if raw.wear_held_item {
                    DeployerTool::Wear
                } else if raw.keep_held_item {
                    DeployerTool::Keep
                } else {
                    DeployerTool::Consume
                },
            });
        }
    }

    pub fn deploy(&self, item: &Value, physical_tool: &Value) -> Option<Deployment<'_>> {
        let held_item = item_id(physical_tool)?;
        if crate::sandpaper::is_sandpaper(held_item)
            && let Some(recipe) = self.find(Process::Polishing, item)
        {
            return Some(Deployment::Polishing(recipe));
        }
        for assembly in &self.assemblies {
            if let Some((
                Step::Deploying {
                    held,
                    keep_held_item,
                },
                advance,
            )) = assembly.next(item)
                && held.matches_stack(held_item, || fastnbt::to_bytes(physical_tool).ok())
            {
                return Some(Deployment::Assembly(advance, *keep_held_item));
            }
        }
        let id = item_id(item)?;
        if let Some(recipe) = self
            .deploying
            .iter()
            .find(|recipe| recipe.inputs.contains(id) && recipe.held.contains(held_item))
        {
            return Some(Deployment::Recipe(&recipe.recipe, recipe.tool));
        }
        self.applications(held_item)
            .iter()
            .find(|recipe| recipe.matches(id))
            .map(Deployment::Application)
    }

    pub fn can_fill(&self, item: &Value) -> bool {
        self.assemblies
            .iter()
            .any(|assembly| matches!(assembly.next(item), Some((Step::Fill(_), _))))
            || item_id(item).is_some_and(|id| {
                self.filling
                    .matching(id, || fastnbt::to_bytes(item).ok().map(Into::into))
                    .next()
                    .is_some()
            })
    }

    pub fn fill(&self, item: &Value, fluid: &FluidStack) -> Option<(u32, FillingResult<'_>)> {
        for assembly in &self.assemblies {
            if let Some((Step::Fill(rule), advance)) = assembly.next(item)
                && rule.matches_kind(&fluid.id, fluid.components.as_ref())
            {
                return Some((rule.amount, FillingResult::Assembly(advance)));
            }
        }
        let id = item_id(item)?;
        self.filling
            .matching(id, || fastnbt::to_bytes(item).ok().map(Into::into))
            .find_map(|recipe| {
                recipe
                    .fluid
                    .matches_kind(&fluid.id, fluid.components.as_ref())
                    .then(|| {
                        (
                            recipe.fluid.amount,
                            FillingResult::Item(recipe.output.clone()),
                        )
                    })
            })
    }

    fn assembly_press(&self, item: &Value) -> Option<Advance<'_>> {
        self.assemblies
            .iter()
            .find_map(|assembly| match assembly.next(item) {
                Some((Step::Press, step)) => Some(step),
                _ => None,
            })
    }

    pub fn can_press(&self, item: &Value) -> bool {
        self.assembly_press(item).is_some() || self.find(Process::Pressing, item).is_some()
    }

    pub fn press(&self, item: &Value, inputs: i32) -> Option<Vec<Value>> {
        if !(1..=99).contains(&inputs) {
            return None;
        }
        if let Some(step) = self.assembly_press(item) {
            if inputs == 1 {
                return Some(step.finish_output().into_iter().collect());
            }
            return assembly_products(&step, inputs, usize::MAX);
        }
        self.find(Process::Pressing, item)
            .map(|recipe| recipe.roll_results(inputs))
    }

    pub(crate) fn external_assembly(
        &self,
        item: &Value,
        kind: &str,
        finish: bool,
    ) -> Option<(String, Option<Vec<u8>>)> {
        self.assemblies.iter().find_map(|assembly| {
            let (
                Step::External {
                    kind: processor,
                    parameters,
                },
                advance,
            ) = assembly.next(item)?
            else {
                return None;
            };
            if processor != kind {
                return None;
            }
            let metadata = advance.metadata(parameters);
            let output = if finish {
                match advance.finish_output() {
                    Some(stack) => Some(fastnbt::to_bytes(&stack).ok()?),
                    None if crate::addon_assembly::accepts_empty_completion(kind) => None,
                    None => return None,
                }
            } else {
                None
            };
            Some((metadata, output))
        })
    }

    pub(crate) fn assembly_cut(
        &self,
        item: &Value,
        filter: &crate::filtering::Filter,
    ) -> Option<(i32, Advance<'_>)> {
        self.assemblies
            .iter()
            .find_map(|assembly| match assembly.next(item) {
                Some((
                    Step::Cut {
                        duration,
                        filter_output,
                    },
                    advance,
                )) => Some((*duration, advance, filter_output)),
                _ => None,
            })
            .filter(|(_, _, output)| filter.matches(output))
            .map(|(duration, advance, _)| (duration, advance))
    }

    /// Saw assembly transitions take precedence over ordinary cutting.
    /// Roll each input independently, preserving exact intermediate metadata.
    pub(crate) fn cut_assembly(
        &self,
        item: &Value,
        filter: &crate::filtering::Filter,
        slots: usize,
    ) -> Option<Vec<Value>> {
        let (_, advance) = self.assembly_cut(item, filter)?;
        assembly_products(&advance, count(item), slots)
    }

    pub(crate) fn saw_recipes(
        &self,
        item: &Value,
        filter: &crate::filtering::Filter,
    ) -> Vec<&Recipe> {
        let Some(id) = item_id(item) else {
            return Vec::new();
        };
        let include_stonecutting = RECIPE_SETTINGS.get().map_or(
            crate::release_settings::ALLOW_STONECUTTING_ON_SAW,
            |settings| settings.allow_stonecutting_on_saw,
        );
        std::iter::once(Process::Cutting)
            .chain(include_stonecutting.then_some(Process::Stonecutting))
            .filter_map(|kind| self.by_item.get(&kind))
            .flat_map(|book| book.matching(id, || fastnbt::to_bytes(item).ok().map(Into::into)))
            .filter(|recipe| {
                recipe
                    .outputs
                    .first()
                    .is_some_and(|output| filter.matches(output))
                    && recipe.outputs.iter().all(is_registered_output)
            })
            .collect()
    }

    pub fn find(&self, process: Process, item: &Value) -> Option<&Recipe> {
        self.by_item
            .get(&process)?
            .matching(item_id(item)?, || {
                fastnbt::to_bytes(item).ok().map(Into::into)
            })
            .find(|recipe| recipe.outputs.iter().all(is_registered_output))
    }
}

fn is_registered_output(output: &Value) -> bool {
    fastnbt::to_bytes(output)
        .ok()
        .and_then(|bytes| STACKS.get()?.info(&bytes))
        .is_some_and(|info| info.count > 0)
}

/// Keep the old plain fluid result admission, but require the current native
/// codec to preserve every declared item component before accepting a patch.
pub(super) fn fluid_item_output_matches_host(
    output: &Value,
    info: impl FnOnce(&[u8]) -> Option<(u32, u32)>,
    canonical: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> bool {
    let Ok(bytes) = fastnbt::to_bytes(output) else {
        return false;
    };
    let Some((native_count, max_count)) = info(&bytes) else {
        return false;
    };
    if native_count == 0 {
        return false;
    }
    if !matches!(output, Value::Compound(fields) if fields.contains_key("components")) {
        return true;
    }
    use crate::manual_machine_pickup::{same_saved_stack, stack_shape};
    stack_shape(output)
        && u32::try_from(count(output)).ok() == Some(native_count)
        && native_count <= max_count
        && canonical(&bytes).is_some_and(|native| same_saved_stack(output, &native))
}

fn is_registered_fluid_item_output(output: &Value) -> bool {
    let Some(stacks) = STACKS.get() else {
        return false;
    };
    fluid_item_output_matches_host(
        output,
        |bytes| stacks.info(bytes).map(|info| (info.count, info.max_count)),
        |bytes| stacks.damage(bytes, 0),
    )
}

fn read_fluid_ingredient(ingredient: &Json, tags: Tags) -> Option<SizedFluidInput> {
    SizedFluidInput::parse(ingredient, |tag| tags.values("fluid", tag))
}

fn fluid_components(components: Option<&Json>) -> Option<Option<Value>> {
    let Some(components) = components else {
        return Some(None);
    };
    let Value::Compound(fields) = fastnbt::to_value(components).ok()? else {
        return None;
    };
    Some((!fields.is_empty()).then_some(Value::Compound(fields)))
}

impl ResultStack {
    fn into_nbt(self) -> Option<Value> {
        if self.components.is_some() {
            return None;
        }
        self.into_nbt_with_components()
    }

    /// Filling and emptying share the released full item result codec. Admit
    /// component-bearing outputs in the deterministic branch only; the old plain
    /// path and its existing behavior are unchanged. The caller still validates
    /// the actual registered result stack.
    fn into_deterministic_fluid_item_nbt(self) -> Option<Value> {
        if self.components.is_some() && self.chance != 1.0 {
            return None;
        }
        self.into_nbt_with_components()
    }

    /// A component-bearing machine output must be a real stack on the current host.
    fn into_processing_nbt(self) -> Option<Value> {
        let patched = self.components.is_some();
        let stack = self.into_nbt_with_components()?;
        (!patched || is_registered_output(&stack)).then_some(stack)
    }
}

impl Recipe {
    pub(crate) fn from_fan_results(bytes: &[u8]) -> Option<Self> {
        let results: Vec<ResultStack> = serde_json::from_slice(bytes).ok()?;
        if !(1..=12).contains(&results.len())
            || results
                .iter()
                .any(|result| !(0.0..=1.0).contains(&result.chance))
        {
            return None;
        }
        let chances = results.iter().map(|result| result.chance).collect();
        let outputs: Vec<_> = results
            .into_iter()
            .map(ResultStack::into_nbt_with_components)
            .collect::<Option<_>>()?;
        outputs.iter().all(is_registered_output).then_some(Self {
            outputs,
            chances,
            duration: 0,
        })
    }

    /// The bounded ordinary hand-polishing caller never rolls uncertain or
    /// multiple products, and only transfers one complete saved result.
    pub(crate) fn guaranteed_single_output(&self) -> Option<&Value> {
        let [output] = self.outputs.as_slice() else {
            return None;
        };
        (self.chances.as_slice() == [1.0] && count(output) == 1).then_some(output)
    }

    pub fn outputs(&self) -> Vec<Value> {
        self.outputs.clone()
    }

    pub fn first_output(&self) -> Option<&str> {
        item_id(self.outputs.first()?)
    }

    /// RecipeApplier rolls each input independently and stacks the products.
    pub fn roll_results(&self, inputs: i32) -> Vec<Value> {
        self.roll_bounded(inputs, usize::MAX)
            .expect("unbounded output")
    }

    pub(crate) fn roll_bounded(&self, inputs: i32, slots: usize) -> Option<Vec<Value>> {
        self.roll_with(inputs, slots, || {
            (next_int(1 << 24) as f32) / (1 << 24) as f32
        })
    }

    fn roll_with(
        &self,
        inputs: i32,
        slots: usize,
        mut draw: impl FnMut() -> f32,
    ) -> Option<Vec<Value>> {
        let mut products: Vec<Value> = Vec::new();
        for _ in 0..inputs {
            for (output, &chance) in self.outputs.iter().zip(&self.chances) {
                let units = crate::release_machine_recipes::roll_processing_count(
                    count(output),
                    chance,
                    &mut draw,
                );
                if units == 0 {
                    continue;
                }
                let max = fastnbt::to_bytes(output)
                    .ok()
                    .and_then(|bytes| STACKS.get()?.info(&bytes))
                    .map_or(64, |info| info.max_count.max(1) as i32);
                add_product_count(&mut products, output, units, max, slots)?;
            }
        }
        Some(products)
    }
}

pub fn item_id(item: &Value) -> Option<&str> {
    let Value::Compound(values) = item else {
        return None;
    };
    match values.get("id") {
        Some(Value::String(id)) => Some(id),
        _ => None,
    }
}

pub(crate) use moddedmc_processing_results::json_to_nbt;

#[cfg(test)]
mod ingredient_tests {
    use super::*;

    #[test]
    fn ordinary_single_output_requires_one_guaranteed_paid_unit() {
        let output = fastnbt::nbt!({
            "id": "create:polished_rose_quartz",
            "count": 1_i32,
            "components": {"minecraft:custom_data": {"PaperMark": 17_i32}}
        });
        let mut recipe = Recipe {
            outputs: vec![output.clone()],
            chances: vec![1.0],
            duration: 0,
        };
        assert_eq!(recipe.guaranteed_single_output(), Some(&output));
        recipe.chances[0] = 0.5;
        assert!(recipe.guaranteed_single_output().is_none());
        recipe.chances[0] = 1.0;
        recipe.outputs[0] = with_count(&output, 2);
        assert!(recipe.guaranteed_single_output().is_none());
        recipe.outputs[0] = output.clone();
        recipe.outputs.push(output);
        recipe.chances.push(1.0);
        assert!(recipe.guaranteed_single_output().is_none());
    }

    #[test]
    fn processing_rolls_each_unit_per_input_before_stacking_and_capacity() {
        let original = fastnbt::nbt!({"id":"minecraft:quartz","count":4i32,
            "components":{"minecraft:custom_data":{"Marker":17i32}}});
        let recipe = Recipe {
            outputs: vec![original.clone()],
            chances: vec![0.5],
            duration: 0,
        };
        // Equality keeps a unit. Two separate inputs make two independent sets of trials.
        let mut rolls = [0.1, 0.8, 0.5, 0.9, 0.2, 0.7, 0.9, 0.6].into_iter();
        assert_eq!(
            recipe.roll_with(2, 1, || rolls.next().unwrap()),
            Some(vec![with_count(&original, 3)])
        );
        assert_eq!(rolls.next(), None);
        assert_eq!(recipe.roll_with(1, 0, || 0.9), Some(vec![]));
        assert_eq!(recipe.roll_with(1, 0, || 0.1), None);
        let certain = Recipe {
            chances: vec![1.0],
            ..recipe
        };
        assert_eq!(
            certain.roll_with(1, 1, || panic!("certain output drew RNG")),
            Some(vec![original])
        );
    }

    #[test]
    fn basin_filter_uses_only_the_primary_result_when_items_and_fluids_mix() {
        let stack = |id: &str| {
            Value::Compound(std::collections::HashMap::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ]))
        };
        let recipe = BasinRecipe {
            id: "test:mixed".into(),
            minimum_heat: Heat::None,
            items: Vec::new(),
            fluids: Vec::new(),
            fluid_results: vec![FluidStack {
                id: "minecraft:water".into(),
                amount: 125,
                components: None,
            }],
            recipe: Recipe {
                outputs: vec![
                    stack("minecraft:honey_block"),
                    stack("minecraft:glass_bottle"),
                ],
                chances: vec![1.0, 1.0],
                duration: 20,
            },
        };
        let mut filter = crate::filtering::Filter::default();
        assert!(recipe.matches_filter(&filter));
        filter.stack = Some(stack("minecraft:honey_block"));
        assert!(recipe.matches_filter(&filter));
        filter.stack = Some(stack("minecraft:glass_bottle"));
        assert!(!recipe.matches_filter(&filter));
        filter.stack = Some(stack("minecraft:water_bucket"));
        assert!(!recipe.matches_filter(&filter));
    }

    #[test]
    fn bound_basin_keeps_one_row_across_generation_and_refuses_wrong_restore_route() {
        let book = |process, duration| {
            Arc::new(RecipeBook {
                basin: vec![RoutedBasinRecipe {
                    process,
                    recipe: BoundBasinRow::Explicit(Arc::new(BasinRecipe {
                        id: "test:stable_id".into(),
                        minimum_heat: Heat::None,
                        items: Vec::new(),
                        fluids: Vec::new(),
                        fluid_results: Vec::new(),
                        recipe: Recipe {
                            outputs: Vec::new(),
                            chances: Vec::new(),
                            duration,
                        },
                    })),
                }],
                ..RecipeBook::default()
            })
        };
        let original = book(BasinProcess::Compacting, 37);
        let active = original
            .restore_basin(BasinProcess::Compacting, "test:stable_id")
            .unwrap();
        assert!(active.same_generation(&original));
        let replacement = book(BasinProcess::Mixing, 91);
        drop(original);
        assert!(active.generation.upgrade().is_none());
        assert_eq!(active.duration(), 37);
        assert!(!active.same_generation(&replacement));
        assert!(
            replacement
                .restore_basin(BasinProcess::Compacting, "test:stable_id")
                .is_none()
        );
        assert_eq!(
            replacement
                .restore_basin(BasinProcess::Mixing, "test:stable_id")
                .unwrap()
                .duration(),
            91
        );
    }

    #[test]
    fn deterministic_fluid_results_preserve_the_actual_recipe_item_patch() {
        let samples = [
            (
                include_bytes!("../../../tests/fixtures/create-typed-fluid-products/data/typed_products/recipe/filling_marked.json").as_slice(),
                "minecraft:amethyst_shard",
                931_i32,
            ),
            (
                include_bytes!("../../../tests/fixtures/create-typed-fluid-products/data/typed_products/recipe/emptying_exact.json").as_slice(),
                "minecraft:emerald",
                932_i32,
            ),
            (
                include_bytes!("../../../tests/fixtures/create-typed-fluid-products/data/typed_products/recipe/emptying_selected.json").as_slice(),
                "minecraft:prismarine_shard",
                933_i32,
            ),
        ];
        for (body, id, mark) in samples {
            let raw: RawRecipe = serde_json::from_slice(body).unwrap();
            let result = raw
                .results
                .iter()
                .find(|result| result.amount.is_none())
                .unwrap();
            assert_eq!(result.chance, 1.0);
            assert!(result.clone().into_nbt().is_none());
            let expected = fastnbt::nbt!({"id":id, "count":1_i32,
                "components":{"minecraft:custom_data":{"FluidProduct":mark}}});
            assert_eq!(
                result.clone().into_deterministic_fluid_item_nbt(),
                Some(expected)
            );
            let mut uncertain = result.clone();
            uncertain.chance = 0.5;
            assert!(uncertain.into_deterministic_fluid_item_nbt().is_none());
            let mut malformed = result.clone();
            malformed.count = 0;
            assert!(malformed.into_deterministic_fluid_item_nbt().is_none());
        }
        let plain: ResultStack = serde_json::from_value(serde_json::json!({
            "id": "minecraft:grass_block",
            "count": 1
        }))
        .unwrap();
        assert_eq!(
            plain.clone().into_deterministic_fluid_item_nbt(),
            plain.into_nbt()
        );
    }

    #[test]
    fn filling_item_admission_requires_the_complete_native_patch() {
        let raw: RawRecipe = serde_json::from_slice(include_bytes!(
            "../../../tests/fixtures/create-typed-fluid-products/data/typed_products/recipe/filling_marked.json"
        ))
        .unwrap();
        let output = raw.results[0]
            .clone()
            .into_deterministic_fluid_item_nbt()
            .unwrap();
        let native = fastnbt::to_bytes(&output).unwrap();
        let info = |_: &[u8]| Some((1, 64));
        let same_native = |_: &[u8]| Some(native.clone());
        let not_called = |_: &[u8]| -> Option<Vec<u8>> {
            panic!("native roundtrip must not run");
        };
        assert!(fluid_item_output_matches_host(&output, info, same_native));
        assert!(!fluid_item_output_matches_host(
            &output,
            |_| Some((2, 64)),
            not_called
        ));
        let oversized = with_count(&output, 2);
        assert!(!fluid_item_output_matches_host(
            &oversized,
            |_| Some((2, 1)),
            not_called
        ));
        assert!(!fluid_item_output_matches_host(
            &output,
            |_| None,
            not_called
        ));
        // A recognized transient native component is not written to a saved
        // stack. Model that actual lossy roundtrip without needing a live Host.
        let transient: ResultStack = serde_json::from_value(serde_json::json!({
            "id": "minecraft:amethyst_shard",
            "count": 1,
            "components": {"minecraft:creative_slot_lock": {}}
        }))
        .unwrap();
        let transient = transient.into_deterministic_fluid_item_nbt().unwrap();
        let normalized = fastnbt::nbt!({"id":"minecraft:amethyst_shard", "count":1_i32,
            "components": {}});
        let normalized = fastnbt::to_bytes(&normalized).unwrap();
        assert!(!fluid_item_output_matches_host(&transient, info, |_| {
            Some(normalized)
        }));
        let malformed = fastnbt::nbt!({"id":"minecraft:amethyst_shard", "count":1_i32,
            "components":"not a compound"});
        assert!(!fluid_item_output_matches_host(
            &malformed, info, not_called
        ));
        let plain = fastnbt::nbt!({"id":"minecraft:amethyst_shard", "count":1_i32});
        assert!(fluid_item_output_matches_host(&plain, info, not_called));
        assert!(!fluid_item_output_matches_host(
            &plain,
            |_| Some((0, 64)),
            not_called
        ));
    }

    #[test]
    fn spout_potion_components_require_the_full_potion_value_and_bottle_kind() {
        let raw: RawRecipe = serde_json::from_slice(include_bytes!(
            "../resources/data/create/recipe/filling/glowstone.json"
        ))
        .unwrap();
        let ingredient = &raw.ingredients[1];
        let expected = fluid_components(ingredient.get("components"))
            .unwrap()
            .unwrap();
        let rule = SizedFluidInput::parse(ingredient, |_| panic!("literal fluid")).unwrap();
        assert_eq!(rule.amount, 25);
        assert!(rule.matches_kind("create:potion", Some(&expected)));
        let Value::Compound(mut fields) = expected.clone() else {
            panic!("expected component map");
        };
        fields.insert("test:extra".into(), Value::Int(1));
        let actual = Value::Compound(fields.clone());
        assert!(rule.matches_kind("create:potion", Some(&actual)));
        let mut strict = ingredient.clone();
        strict["strict"] = true.into();
        let strict = SizedFluidInput::parse(&strict, |_| None).unwrap();
        assert!(!strict.matches_kind("create:potion", Some(&actual)));
        for kind in ["splash", "lingering"] {
            fields.insert(
                "create:potion_fluid_bottle_type".into(),
                Value::String(kind.into()),
            );
            let actual = Value::Compound(fields.clone());
            assert!(!rule.matches_kind("create:potion", Some(&actual)));
        }
        fields.insert(
            "create:potion_fluid_bottle_type".into(),
            Value::String("regular".into()),
        );
        let Some(Value::Compound(contents)) = fields.get_mut("minecraft:potion_contents") else {
            panic!("expected potion contents");
        };
        contents.insert("custom_color".into(), Value::Int(137));
        let actual = Value::Compound(fields);
        assert!(!rule.matches_kind("create:potion", Some(&actual)));
    }

    #[test]
    fn reload_override_reaches_the_native_legacy_codec() {
        let raw: RawRecipe = serde_json::from_slice(include_bytes!(
            "../../../tests/fixtures/machine-recipe-reload/data/create/recipe/mixing/andesite_alloy.json"
        ))
        .unwrap();
        assert_eq!(raw.recipe_type, "create:mixing");
        let [bare, tag] = raw.ingredients.as_slice() else {
            panic!("expected both released override choices");
        };
        let mut bare_items = HashSet::new();
        read_ingredient(
            bare,
            &mut |_| panic!("bare input is not a tag"),
            &mut bare_items,
        );
        assert_eq!(bare_items, HashSet::from(["minecraft:andesite".into()]));
        let mut tagged_items = HashSet::new();
        read_ingredient(
            tag,
            &mut |key| {
                assert_eq!(key, "c:nuggets/iron");
                vec!["minecraft:iron_nugget".into()]
            },
            &mut tagged_items,
        );
        assert_eq!(
            tagged_items,
            HashSet::from(["minecraft:iron_nugget".into()])
        );
        let [output] = raw.results.as_slice() else {
            panic!("expected one result");
        };
        let output = output.clone().into_nbt().unwrap();
        assert_eq!(item_id(&output), Some("minecraft:quartz"));
    }

    #[test]
    fn recipe_envelope_keeps_singular_fallback_and_explicit_tag_priority() {
        let separate = serde_json::json!({
            "type": "create:cutting",
            "ingredient": "#demo:inputs",
            "heatRequirement": "heated"
        });
        let raw: RawRecipe = serde_json::from_value(separate).unwrap();
        assert_eq!(raw.single_input().unwrap(), "#demo:inputs");
        assert!(raw.is_tag_input());
        assert_eq!(raw.heat_requirement.as_deref(), Some("heated"));

        let multiple = serde_json::json!({
            "type": "create:cutting",
            "ingredient": "#demo:ignored",
            "ingredients": [{"item": "demo:first"}, {"item": "demo:second"}]
        });
        let raw: RawRecipe = serde_json::from_value(multiple).unwrap();
        assert!(raw.single_input().is_none());
    }

    #[test]
    fn result_codec_preserves_wrapped_identity_defaults_and_fluid_amount() {
        let wrapped = serde_json::json!({
            "item": {"id": "create:andesite_alloy", "components": {"demo:test": 17}},
            "amount": 200
        });
        let result: ResultStack = serde_json::from_value(wrapped).unwrap();
        assert_eq!(result.id, "create:andesite_alloy");
        assert_eq!(result.count, 1);
        assert_eq!(result.chance, 1.0);
        assert_eq!(result.amount, Some(200));
        assert_eq!(result.components.unwrap()["demo:test"], 17);
        let malformed = serde_json::json!({"id": "create:andesite_alloy", "count": 1.5});
        assert!(serde_json::from_value::<ResultStack>(malformed).is_err());
    }

    #[test]
    fn legacy_union_preserves_ids_tags_and_valid_alternatives() {
        let mut items = HashSet::new();
        let mut calls = Vec::new();
        let mut tags = |tag: &str| {
            calls.push(tag.to_owned());
            vec!["demo:tagged".to_owned()]
        };
        let input = serde_json::json!([
            ["stone", "#demo:miners"],
            false,
            {"item": "demo:explicit", "tag": "demo:ignored"},
            {"item": false, "tag": "demo:fallback"},
            {"tag": 42}
        ]);
        read_ingredient(&input, &mut tags, &mut items);
        assert_eq!(calls, ["demo:miners", "demo:fallback"]);
        assert_eq!(
            items,
            HashSet::from([
                "minecraft:stone".to_owned(),
                "demo:tagged".to_owned(),
                "demo:explicit".to_owned(),
            ])
        );
    }
}

#[cfg(test)]
mod generated_native_result_binding_tests {
    use super::*;

    fn previous(result: ResultStack) -> Option<Value> {
        if !(1..=99).contains(&result.count) || result.amount.is_some() {
            return None;
        }
        let stack = crate::release_machine_recipes::result_template(
            &result.id,
            result.components.as_ref(),
        )?;
        moddedmc_processing_results::counted_stack(stack, result.count).map(Value::Compound)
    }

    #[test]
    fn generated_item_result_preserves_wrapped_and_flat_native_admission() {
        for (raw, accepted) in [
            (r#"{"id":"demo:item"}"#, true),
            (r#"{"id":"demo:item","count":99,"chance":-1.0}"#, true),
            (
                r#"{"item":{"id":"demo:item","count":2,"components":{"minecraft:custom_data":{"Marker":7}}},"chance":0.0}"#,
                true,
            ),
            (
                r#"{"id":"demo:item","components":null,"amount":null,"unknown":3}"#,
                true,
            ),
            (r#"{"id":"demo:item","count":100}"#, false),
            (r#"{"id":"demo:item","count":0}"#, false),
            (r#"{"id":"demo:item","count":1.5}"#, false),
            (r#"{"id":"demo:item","amount":100}"#, false),
            (r#"{"id":"demo:item","components":[]}"#, false),
            (r#"{"id":"minecraft:air"}"#, false),
        ] {
            let parsed = serde_json::from_str::<ResultStack>(raw).ok();
            let expected = parsed.clone().and_then(previous);
            let actual = parsed.and_then(ResultStack::into_nbt_with_components);
            assert_eq!(actual, expected, "{raw}");
            assert_eq!(actual.is_some(), accepted, "{raw}");
        }
    }
}
