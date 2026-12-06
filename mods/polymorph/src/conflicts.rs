use std::{fmt::Write as _, fs, io, path::Path, sync::Mutex, thread};

use moddedmc_api::crafting::{Crafting, RecipeDefinition, RecipeKind};

const KINDS: [(RecipeKind, &str); 5] = [
    (RecipeKind::Crafting, "minecraft:crafting"),
    (RecipeKind::Smelting, "minecraft:smelting"),
    (RecipeKind::Blasting, "minecraft:blasting"),
    (RecipeKind::Smoking, "minecraft:smoking"),
    (RecipeKind::Smithing, "minecraft:smithing"),
];

static SCAN: Mutex<()> = Mutex::new(());

pub(super) fn start(crafting: Crafting) -> io::Result<()> {
    thread::Builder::new().name("recipe-conflicts".into()).spawn(move || {
        let Ok(_scan) = SCAN.try_lock() else {
            moddedmc_api::info("A Polymorph conflict scan is already running.");
            return;
        };
        match write_report(crafting) {
            Ok(count) => moddedmc_api::info(&format!(
                "Polymorph found {count} recipe conflict group(s). See logs/polymorph-conflicts.log."
            )),
            Err(error) => moddedmc_api::warn(&format!("Polymorph conflict scan failed. {error}")),
        }
    })?;
    Ok(())
}

fn write_report(crafting: Crafting) -> io::Result<usize> {
    let recipes = crafting.recipe_catalog().ok_or_else(|| {
        io::Error::other("Recipe catalog unavailable or changed during the scan.")
    })?;
    let (text, count) = report(&recipes);
    let server = moddedmc_api::data_dir()
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("Server directory unavailable."))?;
    let logs = server.join("logs");
    fs::create_dir_all(&logs)?;
    let temp = logs.join("polymorph-conflicts.tmp");
    fs::write(&temp, text)?;
    fs::rename(temp, logs.join("polymorph-conflicts.log"))?;
    Ok(count)
}

fn overlaps(a: &RecipeDefinition, b: &RecipeDefinition) -> bool {
    a.ingredients.len() == b.ingredients.len()
        && !matches!((a.shape, b.shape), (Some(a), Some(b)) if a != b)
        && a.ingredients
            .iter()
            .zip(&b.ingredients)
            .all(|(a, b)| match (a, b) {
                (None, None) => true,
                (Some(a), Some(b)) => a.iter().any(|item| b.binary_search(item).is_ok()),
                _ => false,
            })
}

fn groups<'a>(recipes: &[&'a RecipeDefinition]) -> Vec<Vec<&'a str>> {
    let mut used = vec![false; recipes.len()];
    let mut groups = Vec::new();
    for (i, recipe) in recipes.iter().enumerate() {
        if used[i] || recipe.ingredients.is_empty() {
            continue;
        }
        let mut group = vec![recipe.id.as_str()];
        for (j, other) in recipes.iter().enumerate().skip(i + 1) {
            if !used[j] && overlaps(recipe, other) {
                used[j] = true;
                group.push(other.id.as_str());
            }
        }
        if group.len() > 1 {
            group.sort_unstable();
            groups.push(group);
        }
    }
    groups
}

fn report(recipes: &[RecipeDefinition]) -> (String, usize) {
    let mut count = 0;
    let mut output = String::new();
    for (kind, title) in KINDS {
        let recipes: Vec<_> = recipes
            .iter()
            .filter(|recipe| recipe.kind == kind)
            .collect();
        let groups = groups(&recipes);
        count += groups.len();
        let _ = writeln!(output, "{title} recipe conflicts ({})", groups.len());
        for (i, group) in groups.iter().enumerate() {
            let _ = writeln!(output, "{}. {}", i + 1, group.join(", "));
        }
        let mut skipped: Vec<_> = recipes
            .iter()
            .filter(|recipe| recipe.ingredients.is_empty())
            .map(|recipe| recipe.id.as_str())
            .collect();
        skipped.sort_unstable();
        if !skipped.is_empty() {
            let _ = writeln!(output, "Skipped special recipes");
            for id in skipped {
                let _ = writeln!(output, "{id}");
            }
        }
        output.push('\n');
    }
    (output, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cooking(id: &str, alternatives: &[&str]) -> RecipeDefinition {
        RecipeDefinition {
            id: id.into(),
            kind: RecipeKind::Smelting,
            shape: None,
            ingredients: vec![Some(
                alternatives.iter().map(|item| (*item).into()).collect(),
            )],
        }
    }

    #[test]
    fn catalog_groups_overlapping_ingredients_within_the_same_recipe_type() {
        let primary = cooking("test:a", &["stone"]);
        let overlap = cooking("test:b", &["cobblestone", "stone"]);
        let unrelated = cooking("test:c", &["cobblestone"]);
        let other_type = RecipeDefinition {
            kind: RecipeKind::Blasting,
            ..cooking("test:d", &["stone"])
        };
        let (report, count) = report(&[primary, overlap, unrelated, other_type]);
        assert_eq!(count, 1);
        assert!(report.contains("minecraft:smelting recipe conflicts (1)\n1. test:a, test:b"));
        assert!(report.contains("minecraft:blasting recipe conflicts (0)"));
        assert!(!report.contains("test:c"));
    }

    #[test]
    fn shaped_conflicts_require_matching_cells_and_dimensions() {
        let horizontal = RecipeDefinition {
            shape: Some((2, 1)),
            ingredients: vec![Some(vec!["stone".into()]), None],
            ..cooking("test:horizontal", &[])
        };
        let vertical = RecipeDefinition {
            shape: Some((1, 2)),
            ..cooking("test:vertical", &[])
        };
        let vertical = RecipeDefinition {
            ingredients: horizontal.ingredients.clone(),
            ..vertical
        };
        assert!(!overlaps(&horizontal, &vertical));
    }
}
