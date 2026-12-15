//! Farmer's Delight 1.3.4 CuttingBoardRecipe and ChanceResult.
//! Mirrors source method boundaries; runtime board integration is separate.

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum Ingredient {
    Name(String),
    Alternatives(Vec<Ingredient>),
    Item {
        item: String,
    },
    Tag {
        tag: String,
    },
    Compound {
        #[serde(rename = "type")]
        kind: String,
        children: Vec<Ingredient>,
    },
    Difference {
        #[serde(rename = "type")]
        kind: String,
        base: Box<Ingredient>,
        subtracted: Box<Ingredient>,
    },
    ItemAbility {
        #[serde(rename = "type")]
        kind: String,
        action: String,
    },
}

impl Ingredient {
    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::Name(name) => !name.is_empty() && name != "#",
            Self::Alternatives(items) => !items.is_empty() && items.iter().all(Self::valid),
            Self::Item { item } => !item.is_empty(),
            Self::Tag { tag } => !tag.is_empty(),
            Self::Compound { kind, children } => {
                kind == "neoforge:compound"
                    && !children.is_empty()
                    && children.iter().all(Self::valid)
            }
            Self::Difference {
                kind,
                base,
                subtracted,
            } => kind == "neoforge:difference" && base.valid() && subtracted.valid(),
            Self::ItemAbility { kind, action } => {
                kind == "farmersdelight:item_ability" && !action.is_empty()
            }
        }
    }

    /// Original ingredient predicate: vanilla id, tag, or mod item ability.
    pub fn matches(
        &self,
        item_id: &str,
        has_tag: &impl Fn(&str, &str) -> bool,
        has_ability: &impl Fn(&str, &str) -> bool,
    ) -> bool {
        match self {
            Self::Name(name) => name
                .strip_prefix('#')
                .map_or(name == item_id, |tag| has_tag(item_id, tag)),
            Self::Alternatives(items) => items
                .iter()
                .any(|item| item.matches(item_id, has_tag, has_ability)),
            Self::Item { item } => item == item_id,
            Self::Tag { tag } => has_tag(item_id, tag),
            Self::Compound { children, .. } => children
                .iter()
                .any(|child| child.matches(item_id, has_tag, has_ability)),
            Self::Difference {
                base, subtracted, ..
            } => {
                base.matches(item_id, has_tag, has_ability)
                    && !subtracted.matches(item_id, has_tag, has_ability)
            }
            Self::ItemAbility { action, .. } => has_ability(item_id, action),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ResultItem {
    pub id: String,
    #[serde(default = "one")]
    pub count: u32,
    #[serde(default)]
    pub components: Option<serde_json::Value>,
}

/// Item.ABSOLUTE_MAX_STACK_SIZE: the count range ItemStack.CODEC accepts is 1..=99.
const ABSOLUTE_MAX_STACK_SIZE: u32 = 99;

impl ResultItem {
    pub(crate) fn valid(&self) -> bool {
        !self.id.is_empty() && (1..=ABSOLUTE_MAX_STACK_SIZE).contains(&self.count)
    }
}

const fn one() -> u32 {
    1
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ChanceResult {
    pub item: ResultItem,
    #[serde(default = "default_chance")]
    pub chance: f32,
}

const fn default_chance() -> f32 {
    1.0
}

impl ChanceResult {
    /// Java ChanceResult.rollOutput: one random float per source stack item,
    /// even for guaranteed outcomes. Java promotes chance float to double.
    pub fn roll_output(
        &self,
        fortune_level: u32,
        fortune_bonus: f64,
        next_float: &mut impl FnMut() -> f32,
    ) -> Option<ResultItem> {
        let threshold = f64::from(self.chance) + fortune_bonus * f64::from(fortune_level);
        let mut count = 0;
        for _ in 0..self.item.count {
            if f64::from(next_float()) <= threshold {
                count += 1;
            }
        }
        (count > 0).then(|| ResultItem {
            count,
            ..self.item.clone()
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
struct SoundEvent {
    sound_id: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CuttingBoardRecipe {
    #[serde(rename = "type")]
    kind: String,
    pub ingredients: Vec<Ingredient>,
    pub tool: Ingredient,
    pub result: Vec<ChanceResult>,
    sound: Option<SoundEvent>,
}

impl CuttingBoardRecipe {
    /// The serializer reads one input and one tool ingredient, each of which can contain alternatives.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let recipe: Self = serde_json::from_str(json)?;
        if recipe.kind != "farmersdelight:cutting"
            || recipe.ingredients.len() != 1
            || !recipe.tool.valid()
            || !(1..=4).contains(&recipe.result.len())
            || !recipe.ingredients.iter().all(Ingredient::valid)
            || !recipe.result.iter().all(|r| r.item.valid())
        {
            return Err(<serde_json::Error as serde::de::Error>::custom(
                "invalid cutting recipe definition",
            ));
        }
        Ok(recipe)
    }

    pub fn matches(
        &self,
        input_id: &str,
        tool_id: &str,
        has_tag: impl Fn(&str, &str) -> bool,
        has_ability: impl Fn(&str, &str) -> bool,
    ) -> bool {
        self.ingredients[0].matches(input_id, &has_tag, &has_ability)
            && self.tool.matches(tool_id, &has_tag, &has_ability)
    }

    pub fn sound(&self) -> Option<&str> {
        self.sound.as_ref().map(|sound| sound.sound_id.as_str())
    }

    pub fn matches_input(&self, input_id: &str, has_tag: impl Fn(&str, &str) -> bool) -> bool {
        self.ingredients[0].matches(input_id, &has_tag, &|_, _| false)
    }

    pub fn roll_results(
        &self,
        fortune_level: u32,
        fortune_bonus: f64,
        mut next_float: impl FnMut() -> f32,
    ) -> Vec<ResultItem> {
        self.result
            .iter()
            .filter_map(|result| result.roll_output(fortune_level, fortune_bonus, &mut next_float))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::CuttingBoardRecipe;

    #[test]
    fn single_tool_and_alternatives_check_the_held_stack() -> Result<(), serde_json::Error> {
        let parse = |tool: &str| {
            CuttingBoardRecipe::from_json(
                &r##"{"type":"farmersdelight:cutting","ingredients":[{"item":"demo:bread"}],
                    "tool":TOOL,"result":[{"item":{"id":"demo:slice","count":3}}]}"##
                    .replace("TOOL", tool),
            )
        };
        for tool in [
            r#"{"tag":"demo:knives"}"#,
            r#"[{"type":"farmersdelight:item_ability","action":"knife_dig"},{"tag":"demo:knives"}]"#,
        ] {
            let recipe = parse(tool)?;
            let matches = |held: &str| {
                recipe.matches(
                    "demo:bread",
                    held,
                    |item, tag| item == "demo:knife" && tag == "demo:knives",
                    |_, _| false,
                )
            };
            assert!(matches("demo:knife"));
            assert!(!matches("minecraft:stick"));
        }
        for invalid in ["[]", "{}", r#"{"tag":""}"#] {
            assert!(parse(invalid).is_err());
        }
        Ok(())
    }
}
