//! CMR 1.2.1-fix1 block-spouting recipe and timer behavior.
use moddedmc_api::{content::Content, resources::Resources};
use serde_json::Value;

pub const CAPACITY_MB: u32 = 1000;
pub const PROCESSING_TICKS: i32 = 100;
const RECIPE_DIRECTORY: &str = "recipe";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemIngredient {
    Item(String),
    Tag(String),
    Items(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FluidIngredient {
    Fluid(String),
    Tag(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub id: String,
    pub count: u32,
    pub chance: f32,
    pub components: Option<Value>,
    pub is_block: bool,
}

impl Output {
    fn roll(&self, random: &mut Random) -> Option<OutputStack> {
        (random.next_float() < self.chance).then(|| OutputStack {
            id: self.id.clone(),
            count: self.count,
            components: self.components.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OutputStack {
    pub id: String,
    pub count: u32,
    pub components: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub id: String,
    pub input: ItemIngredient,
    pub fluid: FluidIngredient,
    pub fluid_mb: u32,
    pub results: Vec<Output>,
}

impl Recipe {
    pub fn parse(id: &str, bytes: &[u8], is_block: impl Fn(&str) -> bool) -> Option<Self> {
        let json: Value = serde_json::from_slice(bytes).ok()?;
        if json.get("type")?.as_str()? != "cmr:block_spouting" {
            return None;
        }
        let ingredients = json.get("ingredients")?.as_array()?;
        let mut input = None;
        let mut fluid = None;
        let mut fluid_mb = 0;
        for ingredient in ingredients {
            if ingredient.get("type").and_then(Value::as_str) == Some("fluid_stack") {
                let amount = ingredient.get("amount")?.as_u64()?;
                if amount == 0 || amount > u32::MAX as u64 {
                    return None;
                }
                fluid_mb = amount as u32;
                fluid = if let Some(id) = ingredient.get("fluid").and_then(Value::as_str) {
                    Some(FluidIngredient::Fluid(id.to_owned()))
                } else {
                    ingredient
                        .get("tag")
                        .and_then(Value::as_str)
                        .map(|tag| FluidIngredient::Tag(tag.to_owned()))
                };
            } else if input.is_none() {
                input = parse_item_ingredient(ingredient);
            }
        }
        let input = input?;
        let fluid = fluid?;
        let raw_results = json.get("results")?.as_array()?;
        if raw_results.is_empty() {
            return None;
        }
        let mut results = Vec::with_capacity(raw_results.len());
        for raw in raw_results {
            let item = raw.get("item")?;
            let item = if let Some(id) = item.as_str() {
                (id, 1, None)
            } else {
                let id = item.get("id")?.as_str()?;
                let count = item.get("count").and_then(Value::as_u64).unwrap_or(1);
                if count == 0 || count > i32::MAX as u64 {
                    return None;
                }
                (id, count as u32, item.get("components").cloned())
            };
            let chance = raw.get("chance").and_then(Value::as_f64).unwrap_or(1.0) as f32;
            if !chance.is_finite() || !(0.0..=1.0).contains(&chance) {
                return None;
            }
            results.push(Output {
                id: item.0.to_owned(),
                count: item.1,
                chance,
                components: item.2,
                is_block: is_block(item.0),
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
        let item_matches = match &self.input {
            ItemIngredient::Item(id) => id == block_item,
            ItemIngredient::Tag(tag) => contains_tag("item", tag, block_item),
            ItemIngredient::Items(items) => items.iter().any(|id| id == block_item),
        };
        let fluid_matches = match &self.fluid {
            FluidIngredient::Fluid(id) => id == &fluid.id,
            FluidIngredient::Tag(tag) => contains_tag("fluid", tag, &fluid.id),
        };
        item_matches && fluid_matches && fluid.amount_mb >= self.fluid_mb
    }
}

fn parse_item_ingredient(value: &Value) -> Option<ItemIngredient> {
    if let Some(id) = value.get("item").and_then(Value::as_str) {
        return Some(ItemIngredient::Item(id.to_owned()));
    }
    if let Some(tag) = value.get("tag").and_then(Value::as_str) {
        return Some(ItemIngredient::Tag(tag.to_owned()));
    }
    let items = value
        .get("items")?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    (!items.is_empty()).then_some(ItemIngredient::Items(items))
}

#[derive(Clone, Debug, Default)]
pub struct RecipeBook {
    pub generation: u64,
    pub recipes: Vec<Recipe>,
}

impl RecipeBook {
    /// None means datapacks have not loaded yet. Invalid recipe files are skipped like
    /// Minecraft's recipe manager, while sorted resource order remains the match order.
    pub fn load(resources: Resources, content: Content) -> Option<Self> {
        let generation = resources.generation();
        if generation == 0 {
            return None;
        }
        let ids = resources.list(RECIPE_DIRECTORY)?;
        let recipes = ids
            .into_iter()
            .filter_map(|id| {
                let bytes = resources.read(&id)?;
                Recipe::parse(&id, &bytes, |item| content.state(item).is_some())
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

    pub fn fill(&mut self, id: &str, amount: u32, from_bottom: bool) -> u32 {
        if from_bottom || (!self.id.is_empty() && self.amount_mb > 0 && self.id != id) {
            return 0;
        }
        let accepted = amount.min(CAPACITY_MB.saturating_sub(self.amount_mb));
        if accepted > 0 {
            self.id = id.to_owned();
            self.amount_mb += accepted;
        }
        accepted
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
    pub drops: Vec<OutputStack>,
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

    pub fn save(&self) -> SpoutSave {
        SpoutSave {
            processing_ticks: self.processing_ticks,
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
            let first_is_block = recipe.results.first().is_some_and(|output| output.is_block);
            let first = recipe
                .results
                .first()
                .and_then(|output| output.roll(random));
            let block = if first_is_block {
                first.map(|output| output.id)
            } else {
                None
            };
            let drops = recipe
                .results
                .iter()
                .skip(usize::from(first_is_block))
                .filter_map(|output| output.roll(random))
                .collect();
            let drained = fluid.amount_mb.min(recipe.fluid_mb);
            fluid.consume(recipe.fluid_mb);
            *block_below = block.clone().unwrap_or_else(|| "minecraft:air".into());
            effect.completed = Some(Completed {
                block,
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
    use fastnbt::Value as Nbt;
    use std::collections::HashMap;

    const GRASS_JSON: &str =
        include_str!("../../../tests/fixtures/ws4-create-more-recipes/grass_block.json");

    fn grass_recipe() -> Recipe {
        Recipe::parse(
            "cmr:recipe/block_spouting/grass_block",
            GRASS_JSON.as_bytes(),
            |id| id == "minecraft:grass_block",
        )
        .expect("valid release recipe")
    }

    #[test]
    fn bundled_recipe_uses_the_release_item_fluid_and_block_output() {
        let recipe = grass_recipe();
        assert_eq!(recipe.input, ItemIngredient::Item("minecraft:dirt".into()));
        assert_eq!(
            recipe.fluid,
            FluidIngredient::Fluid("minecraft:water".into())
        );
        assert_eq!(recipe.fluid_mb, 500);
        assert_eq!(recipe.results[0].id, "minecraft:grass_block");
        assert!(recipe.results[0].is_block);
        assert_eq!(recipe.results[0].chance, 1.0);
    }

    #[test]
    fn item_and_fluid_tags_are_supported() {
        let json = br#"{
            "type":"cmr:block_spouting",
            "ingredients":[
                {"tag":"minecraft:dirt"},
                {"type":"fluid_stack","tag":"minecraft:water","amount":250}
            ],
            "results":[{"item":{"id":"minecraft:grass_block"}}]
        }"#;
        let recipe = Recipe::parse("cmr:test", json, |_| true).unwrap();
        let fluid = Fluid {
            id: "minecraft:water".into(),
            amount_mb: 250,
        };
        assert!(
            recipe.matches("minecraft:coarse_dirt", &fluid, &|registry, tag, id| {
                registry == "item" && tag == "minecraft:dirt" && id == "minecraft:coarse_dirt"
                    || registry == "fluid" && tag == "minecraft:water" && id == "minecraft:water"
            })
        );
    }

    #[test]
    fn fluid_tank_has_one_litre_capacity_and_rejects_bottom_fill_or_mixing() {
        let mut fluid = Fluid::empty();
        assert_eq!(fluid.fill("minecraft:water", 499, false), 499);
        assert_eq!(fluid.fill("minecraft:lava", 100, false), 0);
        assert_eq!(fluid.fill("minecraft:water", 1000, true), 0);
        assert_eq!(fluid.fill("minecraft:water", 1000, false), 501);
        assert_eq!(fluid.amount_mb, CAPACITY_MB);
    }

    #[test]
    fn completes_at_tick_seven_and_consumes_the_required_amount() {
        let recipe = grass_recipe();
        let mut spout = BlockSpout::default();
        let mut block = "minecraft:dirt".to_owned();
        let mut fluid = Fluid {
            id: "minecraft:water".into(),
            amount_mb: 500,
        };
        let mut random = Random::new(1);
        assert!(
            spout
                .tick(
                    &mut block,
                    &mut fluid,
                    std::slice::from_ref(&recipe),
                    |_, _, _| false,
                    &mut random
                )
                .started
        );
        for remaining in (8..=99).rev() {
            assert!(
                spout
                    .tick(
                        &mut block,
                        &mut fluid,
                        std::slice::from_ref(&recipe),
                        |_, _, _| false,
                        &mut random
                    )
                    .completed
                    .is_none()
            );
            assert_eq!(spout.processing_ticks, remaining);
        }
        let effect = spout.tick(
            &mut block,
            &mut fluid,
            &[recipe],
            |_, _, _| false,
            &mut random,
        );
        assert_eq!(spout.processing_ticks, 7);
        assert_eq!(
            effect.completed.unwrap().block.as_deref(),
            Some("minecraft:grass_block")
        );
        assert_eq!(block, "minecraft:grass_block");
        assert_eq!(fluid, Fluid::empty());
    }

    #[test]
    fn restart_restores_ticks_but_reselects_recipe_and_resets_to_one_hundred() {
        let recipe = grass_recipe();
        let mut spout = BlockSpout::default();
        let mut block = "minecraft:dirt".to_owned();
        let mut fluid = Fluid {
            id: "minecraft:water".into(),
            amount_mb: 500,
        };
        let mut random = Random::new(2);
        spout.tick(
            &mut block,
            &mut fluid,
            std::slice::from_ref(&recipe),
            |_, _, _| false,
            &mut random,
        );
        for _ in 0..42 {
            spout.tick(
                &mut block,
                &mut fluid,
                std::slice::from_ref(&recipe),
                |_, _, _| false,
                &mut random,
            );
        }
        assert_eq!(spout.processing_ticks, 58);
        let bytes = fastnbt::to_bytes(&spout.save()).unwrap();
        let fields: HashMap<String, Nbt> = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(fields.get("ProcessingTicks"), Some(&Nbt::Int(58)));
        assert_eq!(fields.len(), 1);
        let saved: SpoutSave = fastnbt::from_bytes(&bytes).unwrap();
        let mut restored = BlockSpout::load(saved);
        assert!(restored.active_recipe.is_none());
        assert!(
            restored
                .tick(
                    &mut block,
                    &mut fluid,
                    &[recipe],
                    |_, _, _| false,
                    &mut random
                )
                .started
        );
        assert_eq!(restored.processing_ticks, 100);
    }

    #[test]
    fn first_block_result_chance_failure_does_not_drop_that_block_item() {
        let mut recipe = grass_recipe();
        recipe.results[0].chance = 0.0;
        let mut spout = BlockSpout::default();
        let mut block = "minecraft:dirt".to_owned();
        let mut fluid = Fluid {
            id: "minecraft:water".into(),
            amount_mb: 500,
        };
        let mut random = Random::new(3);
        spout.tick(
            &mut block,
            &mut fluid,
            std::slice::from_ref(&recipe),
            |_, _, _| false,
            &mut random,
        );
        for _ in 0..93 {
            let effect = spout.tick(
                &mut block,
                &mut fluid,
                std::slice::from_ref(&recipe),
                |_, _, _| false,
                &mut random,
            );
            if let Some(done) = effect.completed {
                assert!(done.block.is_none());
                assert!(done.drops.is_empty());
            }
        }
        assert_eq!(block, "minecraft:air");
    }

    #[test]
    fn non_block_first_result_drops_all_outputs_and_transforms_to_air() {
        let json = br#"{
            "type":"cmr:block_spouting",
            "ingredients":[
                {"item":"minecraft:dirt"},
                {"type":"fluid_stack","fluid":"minecraft:water","amount":250}
            ],
            "results":[
                {"item":{"id":"minecraft:diamond","count":2}},
                {"item":{"id":"minecraft:emerald"}}
            ]
        }"#;
        let recipe = Recipe::parse("cmr:test", json, |_| false).unwrap();
        let mut spout = BlockSpout::default();
        let mut block = "minecraft:dirt".to_owned();
        let mut fluid = Fluid {
            id: "minecraft:water".into(),
            amount_mb: 250,
        };
        let mut random = Random::new(4);
        spout.tick(
            &mut block,
            &mut fluid,
            std::slice::from_ref(&recipe),
            |_, _, _| false,
            &mut random,
        );
        for _ in 0..93 {
            let effect = spout.tick(
                &mut block,
                &mut fluid,
                std::slice::from_ref(&recipe),
                |_, _, _| false,
                &mut random,
            );
            if let Some(done) = effect.completed {
                assert!(done.block.is_none());
                assert_eq!(done.drops.len(), 2);
                assert_eq!(done.drops[0].id, "minecraft:diamond");
                assert_eq!(done.drops[0].count, 2);
                assert_eq!(done.drops[1].id, "minecraft:emerald");
            }
        }
        assert_eq!(block, "minecraft:air");
    }
}
