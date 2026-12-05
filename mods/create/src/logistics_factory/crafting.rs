//! FactoryPanelScreen's recipe lookup and 3x3 package arrangement.
use super::*;
use moddedmc_api::crafting::DiscoveredRecipe;

pub(super) fn active(panel: &Compound) -> bool {
    matches!(panel.get("Craft"), Some(Value::List(items)) if !items.is_empty())
}

/// A connected gauge can be edited after the recipe was configured. Do not
/// ship a different item or quantity under an obsolete crafting arrangement.
pub(super) fn inputs_match(panel: &Compound, inputs: &[(Value, i32)]) -> bool {
    let Some(Value::List(cells)) = panel.get("Craft") else {
        return true;
    };
    if cells.is_empty() {
        return true;
    }
    cells.len() <= 9
        && inputs.iter().all(|(item, amount)| {
            *amount > 0
                && cells
                    .iter()
                    .filter(|cell| same_item(cell, item, true))
                    .count()
                    == *amount as usize
        })
        && cells.iter().all(|cell| {
            item_id(cell).is_none_or(|id| id == "minecraft:air")
                || inputs.iter().any(|(item, _)| same_item(cell, item, true))
        })
}

fn inputs(world: World<'_>, pos: Pos, panel: &Compound) -> Option<Vec<(Connection, Value)>> {
    let connections = list::<Connection>(panel, "TargetedBy")?;
    if connections.is_empty() || connections.len() > 9 {
        return None;
    }
    connections
        .into_iter()
        .map(|connection| {
            let (source, slot) = connection.position.location()?;
            if !near(pos, source) {
                return None;
            }
            let (_, _, fields) = snapshot(world, source)?;
            let gauge = slot_fields(&fields, slot)?;
            let item = with_count(filter(&gauge)?, 1);
            Some((connection, item))
        })
        .collect()
}

fn lookup(
    world: World<'_>,
    panel: &Compound,
    inputs: &[(Connection, Value)],
) -> Option<DiscoveredRecipe> {
    let output = item_id(filter(panel)?)?;
    let candidates: Vec<_> = inputs
        .iter()
        .map(|(_, item)| fastnbt::to_bytes(item).ok())
        .collect::<Option<_>>()?;
    crate::CRAFTING.get()?.discover_recipe(
        world,
        output,
        &candidates,
        "create:automation_ignore",
        "_manual_only",
    )
}

pub(super) fn discover(world: World<'_>, pos: Pos, panel: &Compound) -> Option<DiscoveredRecipe> {
    lookup(world, panel, &inputs(world, pos, panel)?)
}

/// The released screen centres one-cell-wide and one-row-tall patterns;
/// larger patterns start at the upper left. Keep all holes for repackaging.
fn arrangement(recipe: &DiscoveredRecipe) -> Option<Vec<Value>> {
    let width = usize::from(recipe.width);
    let height = if recipe.shaped {
        usize::from(recipe.height)
    } else {
        // Java's shapeless preview uses floor(n/3)+1, capped at three.
        (recipe.cells.iter().filter(|c| !c.is_empty()).count() / 3 + 1).min(3)
    };
    if !(1..=3).contains(&width)
        || !(1..=3).contains(&height)
        || recipe.cells.len() > width * height
    {
        return None;
    }
    let empty = fastnbt::nbt!({"id":"minecraft:air","count":1i32});
    let mut cells = vec![empty; 9];
    for (index, bytes) in recipe.cells.iter().enumerate() {
        if bytes.is_empty() {
            continue;
        }
        let item: Value = fastnbt::from_bytes(bytes).ok()?;
        if item_id(&item).is_none_or(|id| id == "minecraft:air") {
            return None;
        }
        let x = index % width + usize::from(width == 1);
        let y = index / width + usize::from(height == 1);
        *cells.get_mut(y * 3 + x)? = with_count(&item, 1);
    }
    Some(cells)
}

pub(super) fn activate(world: World<'_>, pos: Pos, panel: &mut Compound) -> bool {
    let Some(inputs) = inputs(world, pos, panel) else {
        return false;
    };
    let Some(recipe) = lookup(world, panel, &inputs) else {
        return false;
    };
    apply(panel, &recipe, inputs)
}

fn apply(
    panel: &mut Compound,
    recipe: &DiscoveredRecipe,
    inputs: Vec<(Connection, Value)>,
) -> bool {
    let Some(cells) = arrangement(recipe) else {
        return false;
    };
    let Ok(output) = fastnbt::from_bytes::<Value>(&recipe.recipe.result) else {
        return false;
    };
    if item_id(&output) != filter(panel).and_then(item_id) || !(1..=4096).contains(&count(&output))
    {
        return false;
    }
    let mut connections = Vec::with_capacity(inputs.len());
    for (mut connection, item) in inputs {
        connection.amount = cells
            .iter()
            .filter(|cell| same_item(cell, &item, true))
            .count() as i32;
        if connection.amount == 0 {
            return false;
        }
        connections.push(connection);
    }
    if !put_list(panel, "TargetedBy", &connections) {
        return false;
    }
    number(panel, "RecipeOutput", count(&output));
    panel.insert("Craft".into(), Value::List(cells));
    true
}

pub(super) fn description(panel: &Compound) -> String {
    let Some(Value::List(cells)) = panel.get("Craft") else {
        return String::new();
    };
    if cells.len() != 9 {
        return String::new();
    }
    let mut result = String::from("\nCrafting arrangement:");
    for row in cells.chunks(3) {
        result.push('\n');
        result.push_str(
            &row.iter()
                .map(|cell| match item_id(cell) {
                    Some(id) if id != "minecraft:air" => {
                        id.strip_prefix("minecraft:").unwrap_or(id)
                    }
                    _ => "—",
                })
                .collect::<Vec<_>>()
                .join(" | "),
        );
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::crafting::RecipeMatch;

    fn stack(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&fastnbt::nbt!({"id":id,"count":count})).unwrap()
    }

    #[test]
    fn released_centering_and_sparse_cells() {
        let plank = stack("minecraft:oak_planks", 1);
        let recipe = DiscoveredRecipe {
            recipe: RecipeMatch::default(),
            width: 1,
            height: 2,
            shaped: true,
            cells: vec![plank.clone(), plank.clone()],
        };
        let layout = arrangement(&recipe).unwrap();
        let occupied = layout
            .iter()
            .enumerate()
            .filter_map(|(i, v)| (item_id(v) != Some("minecraft:air")).then_some(i))
            .collect::<Vec<_>>();
        assert_eq!(occupied, [1, 4]);

        let recipe = DiscoveredRecipe {
            width: 3,
            height: 1,
            shaped: true,
            cells: vec![plank.clone(), Vec::new(), plank],
            ..recipe
        };
        let layout = arrangement(&recipe).unwrap();
        assert_eq!(item_id(&layout[3]), Some("minecraft:oak_planks"));
        assert_eq!(item_id(&layout[4]), Some("minecraft:air"));
        assert_eq!(item_id(&layout[5]), Some("minecraft:oak_planks"));
    }

    #[test]
    fn activation_sets_exact_ingredient_quantities_and_output() {
        let mut panel = Compound::new();
        panel.insert(
            "Filter".into(),
            fastnbt::nbt!({"id":"minecraft:stick","count":1i32}),
        );
        let mut connection = Connection {
            position: PanelPosition::new(Pos { x: 1, y: 2, z: 3 }, 0),
            amount: 19,
            arrow_bending: -1,
        };
        let plank = stack("minecraft:oak_planks", 1);
        let item = fastnbt::from_bytes::<Value>(&plank).unwrap();
        let recipe = DiscoveredRecipe {
            recipe: RecipeMatch {
                result: stack("minecraft:stick", 4),
                ..Default::default()
            },
            width: 1,
            height: 2,
            shaped: true,
            cells: vec![plank.clone(), plank],
        };
        assert!(apply(&mut panel, &recipe, vec![(connection.clone(), item)]));
        connection.amount = 2;
        assert_eq!(
            list::<Connection>(&panel, "TargetedBy"),
            Some(vec![connection])
        );
        assert_eq!(integer(&panel, "RecipeOutput", 0), 4);
        assert!(active(&panel));
        let item = fastnbt::from_bytes::<Value>(&stack("minecraft:oak_planks", 1)).unwrap();
        assert!(inputs_match(&panel, &[(item.clone(), 2)]));
        assert!(!inputs_match(&panel, &[(item, 1)]));
        let changed = fastnbt::from_bytes::<Value>(&stack("minecraft:spruce_planks", 1)).unwrap();
        assert!(!inputs_match(&panel, &[(changed, 2)]));
    }
}
