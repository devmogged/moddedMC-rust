//! Create's mechanical crafting recipe type.
use super::{Json, ResultStack, Value, read_ingredient};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

pub(crate) const MAX_GRID_SIDE: usize = 9;

/// Fixed Java crafting inputs shared by the ordinary mixer and press routes.
/// Expanded ingredients retain their source identity so different, coincident
/// tag/alternative lists are not mistaken for Create's equal ordered lists.
pub(super) struct AutomaticCraft {
    pub id: String,
    pub serializer: String,
    pub shaped: bool,
    pub width: u8,
    pub height: u8,
    pub cells: Vec<Option<HashSet<String>>>,
    /// None when port tag order cannot prove the release's comparison.
    pub square_compression: Option<bool>,
}

impl AutomaticCraft {
    pub(super) fn parse(
        path: &str,
        bytes: &[u8],
        tags: &mut impl FnMut(&str) -> Vec<String>,
    ) -> Option<Self> {
        let (namespace, path) = path.split_once(":recipe/")?;
        let path = path.strip_suffix(".json")?;
        if path.ends_with("_manual_only") {
            return None;
        }
        let recipe: Json = serde_json::from_slice(bytes).ok()?;
        let serializer = recipe.get("type")?.as_str()?;
        let shaped = serializer == "minecraft:crafting_shaped";
        let mut raw = Vec::new();
        let (width, height) = if shaped {
            let rows = recipe
                .get("pattern")?
                .as_array()?
                .iter()
                .map(|row| Some(row.as_str()?.chars().collect::<Vec<_>>()))
                .collect::<Option<Vec<_>>>()?;
            let grid = trimmed(&rows)?;
            for row in &grid {
                for key in row.iter() {
                    raw.push(if *key == ' ' {
                        None
                    } else {
                        Some(recipe.get("key")?.get(key.to_string())?)
                    });
                }
            }
            (grid.first()?.len(), grid.len())
        } else if serializer == "minecraft:crafting_shapeless" {
            raw = recipe
                .get("ingredients")?
                .as_array()?
                .iter()
                .map(Some)
                .collect();
            (raw.len().min(3), raw.len().div_ceil(3))
        } else {
            return None;
        };
        if !(1..=3).contains(&width) || !(1..=3).contains(&height) || raw.len() > 9 {
            return None;
        }
        let mut cells = raw
            .iter()
            .map(|ingredient| {
                let Some(ingredient) = ingredient else {
                    return Some(None);
                };
                if !ordinary_ingredient(ingredient, true) {
                    return None;
                }
                let mut values = HashSet::new();
                read_ingredient(ingredient, tags, &mut values);
                (!values.is_empty()).then_some(Some(values))
            })
            .collect::<Option<Vec<_>>>()?;
        let square_compression = if !matches!(raw.len(), 4 | 9) || raw.iter().any(Option::is_none) {
            Some(false)
        } else if raw.iter().all(|cell| *cell == raw[0]) {
            Some(true)
        } else if cells.iter().any(|cell| *cell != cells[0]) {
            Some(false)
        } else {
            None
        };
        cells.resize(width * height, None);
        Some(Self {
            id: format!("{namespace}:{path}"),
            serializer: serializer.into(),
            shaped,
            width: width as u8,
            height: height as u8,
            cells,
            square_compression,
        })
    }
}

fn ordinary_ingredient(value: &Json, allow_list: bool) -> bool {
    match value {
        Json::String(id) => !id.is_empty(),
        Json::Array(list) if allow_list => {
            !list.is_empty() && list.iter().all(|child| ordinary_ingredient(child, false))
        }
        Json::Object(map) if map.len() == 1 => ["item", "tag"].into_iter().any(|key| {
            map.get(key)
                .and_then(Json::as_str)
                .is_some_and(|id| !id.is_empty())
        }),
        _ => false,
    }
}

fn trimmed(rows: &[Vec<char>]) -> Option<Vec<&[char]>> {
    let width = rows.first()?.len();
    if width > MAX_GRID_SIDE
        || rows.len() > MAX_GRID_SIDE
        || rows.iter().any(|row| row.len() != width)
    {
        return None;
    }
    let (mut left, mut right, mut top, mut bottom) = (width, 0, rows.len(), 0);
    for (y, row) in rows.iter().enumerate() {
        for (x, &ingredient) in row.iter().enumerate() {
            if ingredient != ' ' {
                left = left.min(x);
                right = right.max(x + 1);
                top = top.min(y);
                bottom = bottom.max(y + 1);
            }
        }
    }
    rows.get(top..bottom)?
        .iter()
        .map(|row| row.get(left..right))
        .collect()
}

#[derive(Deserialize)]
struct RawRecipe {
    pattern: Vec<String>,
    key: HashMap<char, Json>,
    accept_mirrored: bool,
    result: ResultStack,
}

pub(super) struct MechanicalRecipe {
    grid: Vec<Vec<Option<HashSet<String>>>>,
    accept_mirrored: bool,
    result: Value,
}

impl MechanicalRecipe {
    pub(super) fn parse(bytes: &[u8], tags: &mut impl FnMut(&str) -> Vec<String>) -> Option<Self> {
        let raw: RawRecipe = serde_json::from_slice(bytes).ok()?;
        let rows: Vec<Vec<_>> = raw
            .pattern
            .iter()
            .map(|line| line.chars().collect())
            .collect();
        let keys: HashMap<_, _> = raw
            .key
            .into_iter()
            .map(|(symbol, value)| {
                let mut ingredients = HashSet::new();
                read_ingredient(&value, tags, &mut ingredients);
                (symbol, ingredients)
            })
            .collect();
        let grid = trimmed(&rows)?
            .into_iter()
            .map(|row| {
                row.iter()
                    .map(|symbol| {
                        if *symbol == ' ' {
                            Some(None)
                        } else {
                            keys.get(symbol).cloned().map(Some)
                        }
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            grid,
            accept_mirrored: raw.accept_mirrored,
            result: raw.result.into_nbt()?,
        })
    }

    pub(super) fn matching_result(&self, grid: &[Vec<Option<&str>>]) -> Option<&Value> {
        if self.matches(grid, false) || self.accept_mirrored && self.matches(grid, true) {
            Some(&self.result)
        } else {
            None
        }
    }

    fn matches(&self, grid: &[Vec<Option<&str>>], mirrored: bool) -> bool {
        self.grid.len() == grid.len()
            && self.grid.iter().zip(grid).all(|(recipe, row)| {
                recipe.len() == row.len()
                    && recipe.iter().enumerate().all(|(x, required)| {
                        let x = if mirrored { row.len() - 1 - x } else { x };
                        match (required, row[x]) {
                            (None, None) => true,
                            (Some(allowed), Some(item)) => allowed.contains(item),
                            _ => false,
                        }
                    })
            })
    }
}

#[cfg(test)]
mod automation_tests {
    use super::*;

    #[test]
    fn automation_keeps_shape_holes_and_exact_compression_operands() {
        let path = "example:recipe/proof.json";
        let mut tags = |_: &str| vec!["minecraft:iron_ingot".to_owned()];
        let shaped = br#"{"type":"minecraft:crafting_shaped","pattern":["   "," XX"," XX"],"key":{"X":{"item":"minecraft:iron_ingot"}}}"#;
        let shape = AutomaticCraft::parse(path, shaped, &mut tags).unwrap();
        assert_eq!((shape.width, shape.height), (2, 2));
        assert_eq!(shape.square_compression, Some(true));
        let holed = br#"{"type":"minecraft:crafting_shaped","pattern":["XX","X "],"key":{"X":{"item":"minecraft:iron_ingot"}}}"#;
        let shape = AutomaticCraft::parse(path, holed, &mut tags).unwrap();
        assert!(shape.cells[3].is_none());
        assert_eq!(shape.square_compression, Some(false));
        let ambiguous = br##"{"type":"minecraft:crafting_shapeless","ingredients":["minecraft:iron_ingot","minecraft:iron_ingot","minecraft:iron_ingot","#example:iron"]}"##;
        let shape = AutomaticCraft::parse(path, ambiguous, &mut tags).unwrap();
        assert_eq!(shape.square_compression, None);
        assert!(
            AutomaticCraft::parse("example:recipe/proof_manual_only.json", shaped, &mut tags)
                .is_none()
        );
        let custom = br#"{"type":"minecraft:crafting_shapeless","ingredients":[{"type":"neoforge:components","item":"minecraft:iron_ingot"}]}"#;
        assert!(AutomaticCraft::parse(path, custom, &mut tags).is_none());
    }
}
