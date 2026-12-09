use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use fastnbt::Value;
use moddedmc_api::{Pos, content::World, tags::Tags};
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
};

#[path = "addon_emptying.rs"]
mod addon_emptying;
#[path = "crafter_recipes.rs"]
mod crafter_recipes;
#[path = "sequenced_assembly.rs"]
mod sequenced_assembly;
pub(crate) use crafter_recipes::MAX_GRID_SIDE as MAX_CRAFTER_SIDE;
use crafter_recipes::MechanicalRecipe;
use sequenced_assembly::{Advance, Assembly, Step};

pub enum FillingResult<'a> {
    Item(Value),
    Assembly(Advance<'a>),
}

impl FillingResult<'_> {
    pub fn finish(self) -> Value {
        match self {
            Self::Item(item) => item,
            Self::Assembly(step) => step.finish(),
        }
    }
}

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

pub fn process_transported(
    world: World<'_>,
    kinetics: &mut Kinetics,
    pos: Pos,
    item: &TransportedItemStack,
) -> ProcessingResult {
    let above = crate::offset(pos, [0, 2, 0]);
    if let Some(spout) = kinetics.spouts.get_mut(&above) {
        return spout.process(world, above, item);
    }
    if kinetics.get(above).is_some_and(|be| be.deployer.is_some()) {
        return deployer::process(world, kinetics, above, item);
    }
    if !kinetics.get(above).is_some_and(|be| be.press.is_some())
        && let Some(result) = crate::addon_transport::process(world, kinetics, above, item)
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
    by_item: HashMap<(Process, String), Vec<Recipe>>,
    basin: Vec<BasinRecipe>,
    filling: Vec<FillingRecipe>,
    emptying: Vec<addon_emptying::EmptyingRecipe>,
    assemblies: Vec<Assembly>,
    applications: HashMap<String, Vec<ItemApplication>>,
    deploying: Vec<DeployingRecipe>,
    mechanical: Vec<MechanicalRecipe>,
}

#[derive(Deserialize)]
struct RawRecipe {
    #[serde(rename = "type")]
    recipe_type: String,
    #[serde(default)]
    ingredients: Vec<Json>,
    ingredient: Option<Json>,
    #[serde(default)]
    results: Vec<ResultStack>,
    result: Option<ResultStack>,
    #[serde(default, rename = "processing_time")]
    duration: i32,
    #[serde(alias = "heatRequirement")]
    heat_requirement: Option<String>,
    #[serde(default)]
    keep_held_item: bool,
    #[serde(default)]
    wear_held_item: bool,
}

#[derive(Clone, Deserialize)]
#[serde(from = "RawResultStack")]
struct ResultStack {
    id: String,
    count: i32,
    components: Option<Json>,
    chance: f32,
    amount: Option<u32>,
}

#[derive(Deserialize)]
struct RawResultStack {
    #[serde(flatten)]
    identity: ResultIdentity,
    #[serde(default = "certain")]
    chance: f32,
    amount: Option<u32>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ResultIdentity {
    Flat(ResultItem),
    Wrapped { item: ResultItem },
}

#[derive(Deserialize)]
struct ResultItem {
    id: String,
    #[serde(default = "one")]
    count: i32,
    #[serde(default)]
    components: Option<Json>,
}

impl From<RawResultStack> for ResultStack {
    fn from(raw: RawResultStack) -> Self {
        let item = match raw.identity {
            ResultIdentity::Flat(item) | ResultIdentity::Wrapped { item } => item,
        };
        Self {
            id: item.id,
            count: item.count,
            components: item.components,
            chance: raw.chance,
            amount: raw.amount,
        }
    }
}

const fn certain() -> f32 {
    1.0
}

const fn one() -> i32 {
    1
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

struct BasinRecipe {
    id: String,
    process: BasinProcess,
    minimum_heat: Heat,
    items: Vec<HashSet<String>>,
    fluids: Vec<BasinFluidIngredient>,
    fluid_results: Vec<FluidStack>,
    recipe: Recipe,
}

struct BasinFluidIngredient {
    ids: HashSet<String>,
    amount: u32,
    components: Option<Value>,
}

impl BasinRecipe {
    fn consume(&self, basin: &mut Basin) -> bool {
        self.items
            .iter()
            .all(|items| basin.consume(|item| items.contains(item)))
            && self.fluids.iter().all(|ingredient| {
                basin.consume_fluid(
                    |fluid| {
                        ingredient.ids.contains(&fluid.id)
                            && ingredient
                                .components
                                .as_ref()
                                .is_none_or(|exact| fluid.components.as_ref() == Some(exact))
                    },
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
    items: HashSet<String>,
    fluids: HashSet<String>,
    amount: u32,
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
            Self::Assembly(step, _) => vec![step.finish()],
            Self::Recipe(recipe, _) | Self::Polishing(recipe) => recipe.roll_results(1),
            Self::Application(application) => vec![Value::Compound(HashMap::from([
                ("id".to_owned(), Value::String(application.result.clone())),
                ("count".to_owned(), Value::Int(1)),
            ]))],
        }
    }
}

static BOOK: Mutex<Option<(u64, Arc<RecipeBook>)>> = Mutex::new(None);

pub fn current() -> Option<Arc<RecipeBook>> {
    current_with_generation().map(|(_, book)| book)
}

pub(crate) fn current_with_generation() -> Option<(u64, Arc<RecipeBook>)> {
    let resources = *RESOURCES.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cached = BOOK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((previous, recipes)) = cached.as_ref()
        && *previous == generation
    {
        return Some((generation, Arc::clone(recipes)));
    }
    let recipes = Arc::new(load(resources)?);
    *cached = Some((generation, Arc::clone(&recipes)));
    Some((generation, recipes))
}

fn load(resources: moddedmc_api::resources::Resources) -> Option<RecipeBook> {
    let mut book = RecipeBook::default();
    let mut conversions = Vec::new();
    let mut tags = HashMap::<String, Vec<String>>::new();
    let tag_api = *TAGS.get()?;
    let mut values = |tag: &str| {
        tags.entry(tag.to_owned())
            .or_insert_with(|| tag_api.values("item", tag).unwrap_or_default())
            .clone()
    };
    for path in resources.list("recipe")? {
        if path.ends_with("_manual_only.json") {
            continue;
        }
        let Some(bytes) = resources.read(&path) else {
            continue;
        };
        conversions.extend(crate::addon_recipe_conversion::recipes(&path, &bytes));
        let Ok(raw) = serde_json::from_slice::<RawRecipe>(&bytes) else {
            continue;
        };
        match raw.recipe_type.as_str() {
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
            _ => book.add(raw, &mut values),
        }
    }
    let builtin_deploying = book.deploying.len();
    for bytes in conversions {
        let Ok(raw) = serde_json::from_slice::<RawRecipe>(&bytes) else {
            continue;
        };
        match raw.recipe_type.as_str() {
            "create:deploying" => book.add_deploying(raw, &mut values),
            "create:cutting" => book.add(raw, &mut values),
            _ => (),
        }
    }
    book.deploying.rotate_left(builtin_deploying);
    book.basin
        .sort_by_key(|recipe| std::cmp::Reverse(recipe.items.len()));
    Some(book)
}

impl RecipeBook {
    pub(crate) fn mechanical_craft(&self, grid: &[Vec<Option<&str>>]) -> Option<&Value> {
        self.mechanical
            .iter()
            .find_map(|recipe| recipe.matching_result(grid))
    }

    fn add(&mut self, raw: RawRecipe, mut tag_values: impl FnMut(&str) -> Vec<String>) {
        let Some(kind) = Process::from_type(&raw.recipe_type) else {
            return;
        };
        let ingredient = match raw.ingredients.as_slice() {
            [one] => one,
            [] if let Some(one) = &raw.ingredient => one,
            _ => return,
        };
        let mut items = HashSet::new();
        read_ingredient(ingredient, &mut tag_values, &mut items);
        let results = if let Some(result) = raw.result {
            vec![result]
        } else {
            raw.results
        };
        if items.is_empty() || results.is_empty() {
            return;
        }
        let chances = results.iter().map(|result| result.chance).collect();
        let outputs: Option<Vec<_>> = results.into_iter().map(ResultStack::into_nbt).collect();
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
        for item in items {
            self.by_item
                .entry((kind, item))
                .or_default()
                .push(recipe.clone());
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
        let minimum_heat = match raw.heat_requirement.as_deref() {
            None | Some("none") => Heat::None,
            Some("heated") => Heat::Heated,
            Some("superheated") => Heat::Superheated,
            Some("cooled") => Heat::Cooled,
            Some("frozen") => Heat::Frozen,
            _ => return,
        };
        if !(1..=11).contains(&raw.ingredients.len()) || raw.results.is_empty() {
            return;
        }
        let mut items = Vec::new();
        let mut fluids = Vec::new();
        for ingredient in &raw.ingredients {
            let kind = ingredient.get("type").and_then(Json::as_str);
            let tag = ingredient.get("tag").and_then(Json::as_str);
            if matches!(
                kind,
                Some("neoforge:single" | "neoforge:tag" | "fluid_stack" | "fluid_tag")
            ) {
                let Some((ids, amount)) = read_fluid_ingredient(ingredient, tag_api) else {
                    return;
                };
                let Some(components) = fluid_components(ingredient.get("components")) else {
                    return;
                };
                fluids.push(BasinFluidIngredient {
                    ids,
                    amount,
                    components,
                });
                continue;
            }
            let mut accepted = HashSet::new();
            if kind == Some("neoforge:block_tag")
                && let Some(tag) = tag
            {
                accepted.extend(tag_api.values("block", tag).unwrap_or_default());
            } else {
                read_ingredient(ingredient, tags, &mut accepted);
            }
            if accepted.is_empty() {
                return;
            }
            items.push(accepted);
        }
        if items.len() > 9 || fluids.len() > 2 {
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
                let Some(item) = result.into_nbt() else {
                    return;
                };
                outputs.push(item);
            }
        }
        self.basin.push(BasinRecipe {
            id,
            process,
            minimum_heat,
            items,
            fluids,
            fluid_results,
            recipe: Recipe {
                outputs,
                chances,
                duration: raw.duration,
            },
        });
    }

    pub(crate) fn matching_basin(
        &self,
        process: BasinProcess,
        basin: &Basin,
        heat: Heat,
    ) -> Option<&str> {
        self.basin.iter().find_map(|recipe| {
            (recipe.process == process && Self::can_process_basin(recipe, basin, heat))
                .then_some(recipe.id.as_str())
        })
    }

    fn can_process_basin(recipe: &BasinRecipe, basin: &Basin, heat: Heat) -> bool {
        if !heat.allows(recipe.minimum_heat) {
            return false;
        }
        let mut staged = basin.clone();
        recipe.consume(&mut staged) && recipe.store_results(&mut staged, &recipe.recipe.outputs)
    }

    pub fn basin_duration(&self, id: &str) -> Option<i32> {
        self.basin
            .iter()
            .find(|recipe| recipe.id == id)
            .map(|recipe| recipe.recipe.duration)
    }

    pub(crate) fn can_continue_basin(&self, id: &str, basin: &Basin, heat: Heat) -> bool {
        self.basin
            .iter()
            .find(|recipe| recipe.id == id)
            .is_some_and(|recipe| Self::can_process_basin(recipe, basin, heat))
    }

    pub(crate) fn apply_basin(&self, id: &str, basin: &Basin, heat: Heat) -> Option<Basin> {
        let recipe = self
            .basin
            .iter()
            .find(|recipe| recipe.id == id && heat.allows(recipe.minimum_heat))?;
        let mut staged = basin.clone();
        (recipe.consume(&mut staged)
            && recipe.store_results(&mut staged, &recipe.recipe.roll_results(1)))
        .then_some(staged)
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
        let Some((fluids, amount)) = read_fluid_ingredient(fluid, tag_api) else {
            return;
        };
        let Some(output) = result.clone().into_nbt() else {
            return;
        };
        let mut items = HashSet::new();
        read_ingredient(item, tags, &mut items);
        if !items.is_empty() && is_registered_output(&output) {
            self.filling.push(FillingRecipe {
                items,
                fluids,
                amount,
                output,
            });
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

    pub fn deploy(&self, item: &Value, held_item: &str) -> Option<Deployment<'_>> {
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
                && held.contains(held_item)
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
            .any(|assembly| matches!(assembly.next(item), Some((Step::Fill { .. }, _))))
            || item_id(item)
                .is_some_and(|id| self.filling.iter().any(|recipe| recipe.items.contains(id)))
    }

    pub fn fill(&self, item: &Value, fluid: &FluidStack) -> Option<(u32, FillingResult<'_>)> {
        for assembly in &self.assemblies {
            if let Some((Step::Fill { fluids, amount }, advance)) = assembly.next(item)
                && fluids.contains(&fluid.id)
            {
                return Some((*amount, FillingResult::Assembly(advance)));
            }
        }
        let id = item_id(item)?;
        self.filling.iter().find_map(|recipe| {
            (recipe.items.contains(id) && recipe.fluids.contains(&fluid.id))
                .then(|| (recipe.amount, FillingResult::Item(recipe.output.clone())))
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

    pub fn press(&self, item: &Value) -> Option<Vec<Value>> {
        if let Some(step) = self.assembly_press(item) {
            return Some(vec![step.finish()]);
        }
        // Each press consumes one input, so chance outputs are rolled once per press.
        self.find(Process::Pressing, item)
            .map(|recipe| recipe.roll_results(1))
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
                Some(fastnbt::to_bytes(&advance.finish()).ok()?)
            } else {
                None
            };
            Some((metadata, output))
        })
    }

    fn external_candidates<'a>(
        &'a self,
        item: &'a Value,
        kind: &'a str,
        generation: u64,
    ) -> impl Iterator<Item = (String, Advance<'a>)> + 'a {
        self.assemblies.iter().filter_map(move |assembly| {
            let (Step::ExternalRecipe { kind: processor, recipe }, advance) = assembly.next(item)? else {
                return None;
            };
            (processor == kind).then(|| (advance.external_candidate(recipe, generation), advance))
        })
    }

    pub(crate) fn external_recipe_candidates<'a>(
        &'a self,
        item: &'a Value,
        kind: &'a str,
        generation: u64,
    ) -> impl Iterator<Item = String> + 'a {
        self.external_candidates(item, kind, generation).map(|(candidate, _)| candidate)
    }

    pub(crate) fn external_recipe_result(
        &self,
        item: &Value,
        kind: &str,
        generation: u64,
        candidate: &str,
    ) -> Option<Vec<u8>> {
        let (_, advance) = self.external_candidates(item, kind, generation)
            .find(|(current, _)| current == candidate)?;
        fastnbt::to_bytes(&advance.finish()).ok()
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
        let mut products = Vec::new();
        for _ in 0..count(item).clamp(0, 99) {
            let output = advance.finish();
            let max = fastnbt::to_bytes(&with_count(&output, 1))
                .ok()
                .and_then(|bytes| STACKS.get()?.info(&bytes))?
                .max_count
                .max(1) as i32;
            let mut remaining = count(&output);
            for existing in &mut products {
                if with_count(existing, 1) == with_count(&output, 1) {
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
                let taken = remaining.min(max);
                products.push(with_count(&output, taken));
                remaining -= taken;
            }
        }
        Some(products)
    }

    pub(crate) fn saw_recipes(
        &self,
        item: &Value,
        filter: &crate::filtering::Filter,
    ) -> Vec<&Recipe> {
        let Some(item) = item_id(item) else {
            return Vec::new();
        };
        [Process::Cutting, Process::Stonecutting]
            .into_iter()
            .filter_map(|kind| self.by_item.get(&(kind, item.to_owned())))
            .flatten()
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
        let key = (process, item_id(item)?.to_owned());
        self.by_item
            .get(&key)?
            .iter()
            .find(|recipe| recipe.outputs.iter().all(is_registered_output))
    }
}

fn is_registered_output(output: &Value) -> bool {
    fastnbt::to_bytes(output)
        .ok()
        .and_then(|bytes| STACKS.get()?.info(&bytes))
        .is_some_and(|info| info.count > 0)
}

fn read_fluid_ingredient(ingredient: &Json, tags: Tags) -> Option<(HashSet<String>, u32)> {
    parse_fluid_ingredient(ingredient, |tag| tags.values("fluid", tag))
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

fn parse_fluid_ingredient(
    ingredient: &Json,
    tags: impl FnOnce(&str) -> Option<Vec<String>>,
) -> Option<(HashSet<String>, u32)> {
    let kind = ingredient.get("type")?.as_str()?;
    let ids: HashSet<_> = match kind {
        "neoforge:single" | "fluid_stack" => {
            HashSet::from([canonical_id(ingredient.get("fluid")?.as_str()?)])
        }
        "neoforge:tag" | "fluid_tag" => tags(ingredient.get("tag")?.as_str()?)?
            .into_iter()
            .collect(),
        _ => return None,
    };
    let amount = u32::try_from(ingredient.get("amount")?.as_u64()?).ok()?;
    (!ids.is_empty() && amount > 0).then_some((ids, amount))
}

impl ResultStack {
    fn into_nbt(self) -> Option<Value> {
        if self.components.is_some() {
            return None;
        }
        self.into_nbt_with_components()
    }

    fn into_nbt_with_components(self) -> Option<Value> {
        if !(1..=99).contains(&self.count) || self.amount.is_some() {
            return None;
        }
        let mut stack = HashMap::from([
            ("id".into(), Value::String(canonical_id(&self.id))),
            ("count".into(), Value::Int(self.count)),
        ]);
        if let Some(components) = self.components {
            if !components.is_object() {
                return None;
            }
            stack.insert("components".into(), json_to_nbt(&components)?);
        }
        Some(Value::Compound(stack))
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

    pub fn outputs(&self) -> Vec<Value> {
        self.outputs.clone()
    }

    pub fn first_output(&self) -> Option<&str> {
        item_id(self.outputs.first()?)
    }

    /// RecipeApplier rolls each input independently and stacks the products.
    pub fn roll_results(&self, inputs: i32) -> Vec<Value> {
        let mut products: Vec<Value> = Vec::new();
        for _ in 0..inputs {
            for (output, &chance) in self.outputs.iter().zip(&self.chances) {
                if chance < 1.0 && (next_int(1 << 24) as f32) / (1 << 24) as f32 >= chance {
                    continue;
                }
                let max = fastnbt::to_bytes(output)
                    .ok()
                    .and_then(|bytes| STACKS.get()?.info(&bytes))
                    .map_or(64, |info| info.max_count.max(1) as i32);
                let mut remaining = count(output);
                for existing in &mut products {
                    if with_count(existing, 1) == with_count(output, 1) {
                        let old = count(existing);
                        let taken = (max - old).max(0).min(remaining);
                        *existing = with_count(existing, old + taken);
                        remaining -= taken;
                    }
                }
                while remaining > 0 {
                    let taken = max.min(remaining);
                    products.push(with_count(output, taken));
                    remaining -= taken;
                }
            }
        }
        products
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

pub(crate) fn json_to_nbt(value: &Json) -> Option<Value> {
    match value {
        Json::Null => None,
        Json::Bool(value) => Some(Value::Byte(i8::from(*value))),
        Json::Number(value) => {
            if let Some(integer) = value.as_i64() {
                Some(i32::try_from(integer).map_or(Value::Long(integer), Value::Int))
            } else if value.is_f64() {
                value.as_f64().map(Value::Double)
            } else {
                None
            }
        }
        Json::String(value) => Some(Value::String(value.clone())),
        Json::Array(values) => Some(Value::List(
            values.iter().map(json_to_nbt).collect::<Option<_>>()?,
        )),
        Json::Object(values) => Some(Value::Compound(
            values
                .iter()
                .map(|(key, val)| Some((key.clone(), json_to_nbt(val)?)))
                .collect::<Option<_>>()?,
        )),
    }
}

fn canonical_id(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

fn read_ingredient(
    value: &Json,
    tag_values: &mut impl FnMut(&str) -> Vec<String>,
    items: &mut HashSet<String>,
) {
    match value {
        Json::String(id) => {
            if let Some(tag) = id.strip_prefix('#') {
                items.extend(tag_values(tag));
            } else {
                items.insert(canonical_id(id));
            }
        }
        Json::Array(values) => {
            for value in values {
                read_ingredient(value, tag_values, items);
            }
        }
        Json::Object(value) => {
            if let Some(id) = value.get("item").and_then(Json::as_str) {
                items.insert(canonical_id(id));
            } else if let Some(tag) = value.get("tag").and_then(Json::as_str) {
                items.extend(tag_values(tag));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmr_released_mixing_recipe_decodes_wrapped_result_and_fluid_stack() {
        let raw: RawRecipe = serde_json::from_str(include_str!(
            "../../create-more-recipes/resources/data/cmr/recipe/mixing/packed_ice.json"
        ))
        .unwrap();
        assert_eq!(raw.heat_requirement.as_deref(), Some("frozen"));
        let press: RawRecipe = serde_json::from_str(include_str!(
            "../../create-more-recipes/resources/data/cmr/recipe/mixing/smithing_press.json"
        ))
        .unwrap();
        assert_eq!(press.heat_requirement.as_deref(), Some("frozen"));
        assert_eq!(
            parse_fluid_ingredient(&raw.ingredients[1], |_| None),
            Some((HashSet::from(["minecraft:water".into()]), 1000))
        );
        assert_eq!(
            item_id(&raw.results[0].clone().into_nbt().unwrap()),
            Some("minecraft:packed_ice")
        );
        let tagged = serde_json::json!({"type":"fluid_tag","tag":"c:water","amount":500});
        assert_eq!(
            parse_fluid_ingredient(&tagged, |tag| {
                assert_eq!(tag, "c:water");
                Some(vec!["minecraft:water".into()])
            }),
            Some((HashSet::from(["minecraft:water".into()]), 500))
        );
    }

    #[test]
    fn indexing_recipe_reads_merged_tag_members_and_keeps_recipe_priority() {
        let mut book = RecipeBook::default();
        for result in ["create:iron_sheet", "minecraft:paper"] {
            let raw: RawRecipe = serde_json::from_value(serde_json::json!({
                "type": "create:pressing",
                "ingredients": [[{"tag":"c:ingots/iron"}, "minecraft:sugar_cane"]],
                "results": [{"id":result}],
            }))
            .expect("recipe data");
            book.add(raw, |tag| {
                assert_eq!(tag, "c:ingots/iron");
                vec!["minecraft:iron_ingot".into()]
            });
        }
        for item in ["minecraft:iron_ingot", "minecraft:sugar_cane"] {
            let recipes = &book.by_item[&(Process::Pressing, item.into())];
            assert_eq!(item_id(&recipes[0].outputs[0]), Some("create:iron_sheet"));
            assert_eq!(item_id(&recipes[1].outputs[0]), Some("minecraft:paper"));
        }
    }
}
