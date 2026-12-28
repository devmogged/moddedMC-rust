//! CMR 1.2.1-fix1 block-spouting recipe and timer behavior.
use std::{collections::HashSet, sync::Arc};

use super::{processing_ingredient::ItemInput, processing_output::ProcessingOutput};
use moddedmc_api::{content::Content, resources::Resources, stacks::ItemStacks, tags::Tags};
use serde_json::Value;

pub const CAPACITY_MB: u32 = 1000;
pub const PROCESSING_TICKS: i32 = 100;
const RECIPE_DIRECTORY: &str = "recipe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FluidIngredient {
    Fluid(String),
    Tag(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PlacedResult {
    block: String,
    item: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub chance: f32,
    pub stack: Arc<[u8]>,
    placement: Option<PlacedResult>,
}

impl Output {
    fn roll(&self, random: &mut Random) -> Option<&Self> {
        (random.next_float() < self.chance).then_some(self)
    }
}

/// Only the first configured output may replace the work cell. Identify
/// the actual BlockItem and its default block, not any block sharing its
/// registry spelling. Keep the existing block-state property-copy path and
/// the resulting cell's asItem identity for back-to-back recipes.
fn first_placement(
    is_block_item: bool,
    item: &str,
    item_block_state: impl FnOnce(&str) -> Option<u32>,
    describe_state: impl FnOnce(u32) -> Option<String>,
    default_state: impl FnOnce(&str) -> Option<u32>,
    block_item: impl FnOnce(u32) -> Option<String>,
) -> Option<Option<PlacedResult>> {
    if !is_block_item {
        return Some(None);
    }
    let state = item_block_state(item)?;
    let selector = describe_state(state)?;
    let block = selector.split('[').next()?;
    // The existing work-cell resolver must see the same mapped default.
    if block.is_empty() || default_state(block) != Some(state) {
        return None;
    }
    Some(Some(PlacedResult {
        block: block.to_owned(),
        item: block_item(state)?,
    }))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub id: String,
    input: Arc<HashSet<String>>,
    pub fluid: FluidIngredient,
    pub fluid_mb: u32,
    pub results: Vec<Output>,
}

impl Recipe {
    fn parse(
        id: &str,
        bytes: &[u8],
        content: Content,
        tags: Tags,
        stacks: ItemStacks,
    ) -> Option<Self> {
        let json: Value = serde_json::from_slice(bytes).ok()?;
        if json.get("type")?.as_str()? != "cmr:block_spouting" {
            return None;
        }
        let (raw_input, fluid, fluid_mb) = parse_ingredients(json.get("ingredients")?)?;
        // The release's testBlock constructs the block item's default stack.
        // Resolve its effective components once, not on every automatic tick.
        let input = ItemInput::parse(
            item_source(raw_input)?,
            &|tag| tags.values("item", tag),
            stacks,
        )?
        .matching_defaults(stacks)?
        .into();
        let raw_results = json.get("results")?.as_array()?;
        if raw_results.is_empty() {
            return None;
        }
        let mut results = Vec::with_capacity(raw_results.len());
        for (index, raw) in raw_results.iter().enumerate() {
            let output = ProcessingOutput::parse(raw)?;
            let stack = output.encode(stacks)?;
            let placement = if index == 0 {
                first_placement(
                    stacks.info(&stack)?.block,
                    &output.id,
                    |id| {
                        moddedmc_api::container_loot::require()
                            .ok()?
                            .item_block_state(id)
                    },
                    |state| content.describe_state(state),
                    |block| content.state(block),
                    |state| content.block_item(state),
                )?
            } else {
                None
            };
            results.push(Output {
                placement,
                chance: output.chance,
                stack: stack.into(),
            });
        }
        Some(Self {
            id: id.to_owned(),
            input,
            fluid,
            fluid_mb,
            results,
        })
    }

    fn matches(
        &self,
        block_item: &str,
        fluid: &Fluid,
        contains_tag: &impl Fn(&str, &str, &str) -> bool,
    ) -> bool {
        let item_matches = self.input.contains(block_item);
        let fluid_matches = match &self.fluid {
            FluidIngredient::Fluid(id) => id == &fluid.id,
            FluidIngredient::Tag(tag) => contains_tag("fluid", tag, &fluid.id),
        };
        item_matches && fluid_matches && fluid.amount_mb >= self.fluid_mb
    }
}

// The released recipe takes one item and one sized fluid. Do not treat
// a codec we cannot evaluate as an unconditional item or a free catalyst.
fn parse_ingredients(raw: &Value) -> Option<(&Value, FluidIngredient, u32)> {
    let [left, right] = raw.as_array()?.as_slice() else {
        return None;
    };
    match (parse_fluid(left), parse_fluid(right)) {
        (Some((fluid, amount)), None) => Some((right, fluid, amount)),
        (None, Some((fluid, amount))) => Some((left, fluid, amount)),
        _ => None,
    }
}

fn parse_fluid(raw: &Value) -> Option<(FluidIngredient, u32)> {
    if raw.as_object()?.len() != 3 {
        return None;
    }
    let amount = u32::try_from(raw.get("amount")?.as_u64()?).ok()?;
    if !(1..=CAPACITY_MB).contains(&amount) {
        return None;
    }
    let fluid = match raw.get("type")?.as_str()? {
        "neoforge:single" | "fluid_stack" if raw.get("fluid").is_some() => {
            FluidIngredient::Fluid(fluid_resource(raw.get("fluid")?.as_str()?)?)
        }
        "neoforge:tag" | "fluid_tag" | "fluid_stack" => {
            FluidIngredient::Tag(tag_resource(raw.get("tag")?.as_str()?)?)
        }
        _ => return None,
    };
    Some((fluid, amount))
}

pub(super) fn concrete_fluid_id(id: &str) -> Option<(&str, &str)> {
    let identity = super::custom_fan::resource_id_parts(id)?;
    (!matches!(identity, ("minecraft", "air" | "empty"))).then_some(identity)
}

fn fluid_resource(id: &str) -> Option<String> {
    let (namespace, path) = concrete_fluid_id(id)?;
    Some(format!("{namespace}:{path}"))
}

fn tag_resource(id: &str) -> Option<String> {
    if matches!(id, "air" | "minecraft:air" | "minecraft:empty") {
        return None;
    }
    if let Some(key) = id.strip_prefix('#') {
        // The existing tag resolver strips a leading #, and the old spout
        // retained it only for explicitly namespaced keys. Do not normalize
        // a formerly unmatchable bare # spelling into a new selector.
        super::custom_fan::resource_id_parts(key)?;
        return key.contains(':').then(|| id.to_owned());
    }
    let (namespace, path) = super::custom_fan::resource_id_parts(id)?;
    Some(format!("{namespace}:{path}"))
}

fn item_source(raw: &Value) -> Option<&Value> {
    // Older native fixtures allowed {"items":[...]}. It stands for the
    // list of literal IDs, not a NeoForge type or a component holder set.
    if raw.as_object().is_some_and(|fields| fields.len() == 1)
        && let Some(items) = raw.get("items")
    {
        let items = items.as_array()?;
        if items.is_empty()
            || !items.iter().all(|item| {
                item.as_str()
                    .is_some_and(|id| !id.is_empty() && !id.starts_with('#'))
            })
        {
            return None;
        }
        return raw.get("items");
    }
    Some(raw)
}

#[derive(Clone, Debug, Default)]
pub struct RecipeBook {
    pub generation: u64,
    pub recipes: Vec<Recipe>,
}

impl RecipeBook {
    /// None means datapacks have not loaded yet. Invalid recipe files are skipped like
    /// Minecraft's recipe manager, while sorted resource order remains the match order.
    pub fn load(
        resources: Resources,
        content: Content,
        tags: Tags,
        stacks: ItemStacks,
    ) -> Option<Self> {
        let generation = resources.generation();
        if generation == 0 {
            return None;
        }
        let ids = resources.list(RECIPE_DIRECTORY)?;
        let recipes = ids
            .into_iter()
            .filter_map(|id| {
                let bytes = resources.read(&id)?;
                Recipe::parse(&id, &bytes, content, tags, stacks)
            })
            .collect();
        Some(Self {
            generation,
            recipes,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fluid {
    pub id: String,
    pub amount_mb: u32,
}

impl Fluid {
    pub fn empty() -> Self {
        Self {
            id: String::new(),
            amount_mb: 0,
        }
    }

    fn consume(&mut self, amount: u32) {
        self.amount_mb = self.amount_mb.saturating_sub(amount);
        if self.amount_mb == 0 {
            self.id.clear();
        }
    }
}

/// Small deterministic RNG seeded from world time and position. Recipe chance rolls are
/// gameplay randomness, not security-sensitive; each spout/tick receives an independent seed.
#[derive(Clone, Copy, Debug)]
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub fn next_float(&mut self) -> f32 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value.max(1);
        ((value >> 40) as u32) as f32 / (1u32 << 24) as f32
    }
}

/// Save only the field the original machine writes itself. The recipe pointer is not serialized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SpoutSave {
    #[serde(rename = "ProcessingTicks", default)]
    pub processing_ticks: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BlockSpout {
    pub processing_ticks: i32,
    pub active_recipe: Option<Recipe>,
    pub send_splash: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Completed {
    /// None transforms the target to air; a block output uses its default state.
    pub block: Option<String>,
    pub drops: Vec<Arc<[u8]>>,
    /// Liquid actually consumed. Java can finish even if the tank was drained after matching.
    pub fluid_consumed_mb: u32,
}

#[derive(Default, Clone, Debug, PartialEq)]
pub struct Tick {
    pub completed: Option<Completed>,
    pub splash: bool,
    pub started: bool,
}

impl Default for BlockSpout {
    fn default() -> Self {
        Self {
            processing_ticks: -1,
            active_recipe: None,
            send_splash: false,
        }
    }
}

impl BlockSpout {
    pub fn load(saved: SpoutSave) -> Self {
        Self {
            processing_ticks: saved.processing_ticks,
            active_recipe: None,
            send_splash: false,
        }
    }

    /// Java sends the splash flag only in client update packets and then immediately clears it;
    /// disk NBT never contains the flag.
    pub fn take_client_splash(&mut self) -> bool {
        std::mem::take(&mut self.send_splash)
    }

    /// One synchronous server tick. block_below is the block item two positions below the spout.
    /// The recipe pointer is not saved, and is not revalidated mid-cycle.
    pub fn tick(
        &mut self,
        block_below: &mut String,
        fluid: &mut Fluid,
        recipes: &[Recipe],
        contains_tag: impl Fn(&str, &str, &str) -> bool,
        random: &mut Random,
    ) -> Tick {
        let mut effect = Tick::default();
        if self.processing_ticks >= 0 {
            self.processing_ticks -= 1;
        }
        if self.processing_ticks > 7 && self.processing_ticks < 93 {
            self.send_splash = true;
            effect.splash = true;
        }
        if self.processing_ticks == 7
            && let Some(recipe) = self.active_recipe.take()
        {
            // Java checks whether the first configured result is a BlockItem. It rolls that
            // result for the block transform, then rolls the remaining/all results separately.
            let first_is_block = recipe
                .results
                .first()
                .is_some_and(|output| output.placement.is_some());
            let first = recipe
                .results
                .first()
                .and_then(|output| output.roll(random));
            let placement = first.and_then(|output| output.placement.as_ref());
            let drops = recipe
                .results
                .iter()
                .skip(usize::from(first_is_block))
                .filter_map(|output| output.roll(random))
                .map(|output| Arc::clone(&output.stack))
                .collect();
            let drained = fluid.amount_mb.min(recipe.fluid_mb);
            fluid.consume(recipe.fluid_mb);
            *block_below = placement.map_or_else(|| "minecraft:air".into(), |p| p.item.clone());
            effect.completed = Some(Completed {
                block: placement.map(|p| p.block.clone()),
                drops,
                fluid_consumed_mb: drained,
            });
        }

        if self.active_recipe.is_none()
            && let Some(recipe) = recipes
                .iter()
                .find(|recipe| recipe.matches(block_below, fluid, &contains_tag))
        {
            self.active_recipe = Some(recipe.clone());
            self.processing_ticks = PROCESSING_TICKS;
            effect.started = true;
        }
        effect
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn first_output_uses_typed_item_to_default_block_mapping() {
        // A standalone item may share the textual ID of an itemless block.
        // No block-name probe can turn that non-BlockItem into a placement.
        assert_eq!(
            first_placement(
                false,
                "fixture:shared",
                |_| panic!("non-block item mapping"),
                |_| panic!("non-block state description"),
                |_| panic!("name-based placement"),
                |_| panic!("non-block asItem"),
            ),
            Some(None)
        );

        let placed = first_placement(
            true,
            "fixture:placed_item",
            |id| (id == "fixture:placed_item").then_some(42),
            |state| (state == 42).then(|| "fixture:mapped_block[facing=north]".to_owned()),
            |id| (id == "fixture:mapped_block").then_some(42),
            |state| (state == 42).then(|| "fixture:actual_block_item".to_owned()),
        );
        assert_eq!(
            placed,
            Some(Some(PlacedResult {
                block: "fixture:mapped_block".into(),
                item: "fixture:actual_block_item".into(),
            }))
        );
        // Missing or inconsistent mapping cannot become a guessed placement
        // or an admitted non-block byproduct recipe.
        for (mapped, described, resolved, resulting_item) in [
            (None, None, None, None),
            (Some(42), None, None, None),
            (
                Some(42),
                Some("fixture:mapped_block"),
                Some(43),
                Some("fixture:actual_block_item"),
            ),
            (Some(42), Some("fixture:mapped_block"), Some(42), None),
        ] {
            assert!(
                first_placement(
                    true,
                    "fixture:placed_item",
                    |_| mapped,
                    |_| described.map(str::to_owned),
                    |_| resolved,
                    |_| resulting_item.map(str::to_owned),
                )
                .is_none()
            );
        }
    }

    fn test_recipe(id: &str, input: &str, outputs: Vec<Output>) -> Recipe {
        Recipe {
            id: id.into(),
            input: Arc::new(HashSet::from([input.to_owned()])),
            fluid: FluidIngredient::Fluid("minecraft:water".into()),
            fluid_mb: 100,
            results: outputs,
        }
    }

    #[test]
    fn mapped_block_result_preserves_rolls_byproducts_and_block_item_chaining() {
        let first_stack: Arc<[u8]> = Arc::from(&b"first block result"[..]);
        let byproduct: Arc<[u8]> = Arc::from(&b"marked byproduct stack"[..]);
        let recipe = test_recipe(
            "fixture:current",
            "fixture:input",
            vec![
                Output {
                    chance: 1.,
                    stack: first_stack,
                    placement: Some(PlacedResult {
                        block: "fixture:mapped_block".into(),
                        item: "fixture:actual_block_item".into(),
                    }),
                },
                Output {
                    chance: 1.,
                    stack: byproduct.clone(),
                    placement: None,
                },
            ],
        );
        let next = test_recipe(
            "fixture:next",
            "fixture:actual_block_item",
            recipe.results.clone(),
        );
        let mut spout = BlockSpout {
            processing_ticks: 8,
            active_recipe: Some(recipe),
            ..BlockSpout::default()
        };
        let mut below = "fixture:input".to_owned();
        let mut fluid = Fluid {
            id: "minecraft:water".into(),
            amount_mb: 200,
        };
        let mut random = Random::new(41);
        let mut expected = Random::new(41);
        for _ in 0..2 {
            expected.next_float();
        }
        let effect = spout.tick(
            &mut below,
            &mut fluid,
            &[next],
            |_, _, _| false,
            &mut random,
        );
        let complete = effect.completed.unwrap();
        assert_eq!(complete.block.as_deref(), Some("fixture:mapped_block"));
        assert_eq!(complete.drops, vec![byproduct]);
        assert_eq!(complete.fluid_consumed_mb, 100);
        assert_eq!(fluid.amount_mb, 100);
        assert_eq!(below, "fixture:actual_block_item");
        assert!(effect.started);
        assert_eq!(
            spout.active_recipe.as_ref().map(|r| r.id.as_str()),
            Some("fixture:next")
        );
        assert_eq!(random.next_float(), expected.next_float());
    }

    #[test]
    fn non_block_first_output_and_missed_block_roll_keep_original_drop_order() {
        let first_stack: Arc<[u8]> = Arc::from(&b"first actual stack"[..]);
        let second: Arc<[u8]> = Arc::from(&b"second actual stack"[..]);
        for (placement, chance, drops, draws) in [
            (None, 1., vec![first_stack.clone(), second.clone()], 3),
            (
                Some(PlacedResult {
                    block: "fixture:mapped_block".into(),
                    item: "fixture:actual_block_item".into(),
                }),
                0.,
                vec![second.clone()],
                2,
            ),
        ] {
            let recipe = test_recipe(
                "fixture:current",
                "fixture:input",
                vec![
                    Output {
                        chance,
                        stack: first_stack.clone(),
                        placement,
                    },
                    Output {
                        chance: 1.,
                        stack: second.clone(),
                        placement: None,
                    },
                ],
            );
            let mut spout = BlockSpout {
                processing_ticks: 8,
                active_recipe: Some(recipe),
                ..BlockSpout::default()
            };
            let mut below = "fixture:input".to_owned();
            let mut fluid = Fluid {
                id: "minecraft:water".into(),
                amount_mb: 200,
            };
            let mut random = Random::new(41);
            let mut expected = Random::new(41);
            for _ in 0..draws {
                expected.next_float();
            }
            let effect = spout.tick(&mut below, &mut fluid, &[], |_, _, _| false, &mut random);
            let complete = effect.completed.unwrap();
            assert!(complete.block.is_none());
            assert_eq!(complete.drops, drops);
            assert_eq!(complete.fluid_consumed_mb, 100);
            assert_eq!(fluid.amount_mb, 100);
            assert_eq!(below, "minecraft:air");
            assert!(!effect.started);
            assert_eq!(random.next_float(), expected.next_float());
        }
    }

    #[test]
    fn sized_fluid_and_typed_item_roles_are_order_independent() {
        let item = json!({"type":"neoforge:intersection","children":[
            {"item":"cobblestone"},
            {"type":"neoforge:components","items":["cobblestone"],"components":{"minecraft:max_stack_size":64}}
        ]});
        for kind in ["neoforge:single", "fluid_stack"] {
            let water = json!({"type":kind,"fluid":"water","amount":250});
            for row in [json!([item, water]), json!([water, item])] {
                let (input, fluid, amount) = parse_ingredients(&row).unwrap();
                assert_eq!(input, &item);
                assert_eq!(fluid, FluidIngredient::Fluid("minecraft:water".into()));
                assert_eq!(amount, 250);
            }
        }
        for kind in ["neoforge:tag", "fluid_stack", "fluid_tag"] {
            let row = json!([{"type":kind,"tag":"c:water","amount":1000}, "#c:stones"]);
            let (input, fluid, amount) = parse_ingredients(&row).unwrap();
            assert_eq!(input, &json!("#c:stones"));
            assert_eq!(fluid, FluidIngredient::Tag("c:water".into()));
            assert_eq!(amount, 1000);
        }
    }

    #[test]
    fn rejects_missing_duplicate_and_malformed_sized_fluids() {
        let item = json!({"item":"stone"});
        let fluid = json!({"type":"fluid_stack","fluid":"water","amount":500});
        for invalid in [
            json!([item, fluid, fluid]),
            json!([item, item, fluid]),
            json!([fluid, fluid]),
            json!([item, item]),
            json!([item,{"type":"neoforge:tag","fluid":"water","amount":1}]),
            json!([item,{"type":"neoforge:single","tag":"c:water","amount":1}]),
            json!([item,{"type":"fluid_stack","fluid":"water","amount":1001}]),
            json!([item,{"type":"fluid_stack","fluid":"water","amount":0}]),
            json!([item,{"type":"fluid_stack","fluid":"water","amount":1,"tag":"c:water"}]),
            json!([item,{"type":"fluid_stack","fluid":"water","amount":1,"components":{}}]),
        ] {
            assert!(parse_ingredients(&invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn malformed_fluid_ids_never_admit_a_spout_recipe() {
        let item = json!({"item":"stone"});
        for id in [
            "bad:fluid:extra",
            "minecraft:bad fluid",
            ":water",
            "demo:",
            "#demo:ink",
            "empty",
            "minecraft:empty",
            "air",
        ] {
            for kind in ["neoforge:single", "fluid_stack"] {
                let row = json!([item, {"type":kind,"fluid":id,"amount":500}]);
                assert!(parse_ingredients(&row).is_none(), "{row}");
            }
        }
        for id in [
            "bad:tag:extra",
            "demo:bad tag",
            "minecraft:#water",
            "#water",
        ] {
            for kind in ["neoforge:tag", "fluid_stack", "fluid_tag"] {
                let row = json!([item, {"type":kind,"tag":id,"amount":500}]);
                assert!(parse_ingredients(&row).is_none(), "{row}");
            }
        }

        // Preserve the existing mB domain and both actual legacy selector
        // envelopes, including the namespaced # tag the host already reads.
        for kind in ["neoforge:single", "fluid_stack"] {
            for (id, expected) in [("water", "minecraft:water"), ("demo:ink", "demo:ink")] {
                let row = json!([item, {"type":kind,"fluid":id,"amount":1000}]);
                let (_, actual, amount) = parse_ingredients(&row).unwrap();
                assert_eq!(actual, FluidIngredient::Fluid(expected.into()));
                assert_eq!(amount, 1000);
            }
        }
        for kind in ["neoforge:tag", "fluid_stack", "fluid_tag"] {
            for (id, expected) in [
                ("water", "minecraft:water"),
                ("demo:liquids", "demo:liquids"),
                ("#demo:liquids", "#demo:liquids"),
            ] {
                let row = json!([item, {"type":kind,"tag":id,"amount":1}]);
                let (_, actual, amount) = parse_ingredients(&row).unwrap();
                assert_eq!(actual, FluidIngredient::Tag(expected.into()));
                assert_eq!(amount, 1);
            }
        }
    }

    #[test]
    fn legacy_holder_shorthand_cannot_launder_unknown_typed_inputs() {
        let legacy = json!({"items":["stone","andesite"]});
        assert_eq!(item_source(&legacy), legacy.get("items"));
        for raw in [
            json!({"item":"stone"}),
            json!({"type":"neoforge:components","items":["stone"],"components":{}}),
            json!({"type":"example:guard","items":["stone"]}),
        ] {
            assert_eq!(item_source(&raw), Some(&raw));
        }
        for raw in [
            json!({"items":[]}),
            json!({"items":"stone"}),
            json!({"items":["#c:stones"]}),
            json!({"items":[{"item":"stone"}]}),
        ] {
            assert!(item_source(&raw).is_none(), "{raw}");
        }
    }
}
