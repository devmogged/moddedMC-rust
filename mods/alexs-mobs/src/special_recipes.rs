//! Alex's Mobs 1.22.9 crafting serializers.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    crafting::{self, Finished, NativeRecipe},
    stacks::{self, ItemStacks, StacksExtension},
};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;

const BISON: &str = "alexsmobs:bison_upgrade";
const FUR: &str = "alexsmobs:bison_fur_block";
const MIMIC: &str = "alexsmobs:mimicream_repair";
const MIMICREAM: &str = "alexsmobs:mimicream";

pub fn require() -> Result<(), InterfaceUnavailable> {
    stacks::require()?.require_extension(StacksExtension::Component)?;
    crafting::require()?.require_native_serializers()
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crafting::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_native_serializers(
            registry,
            &[(BISON, Some(FUR)), (MIMIC, Some(MIMICREAM))],
            match_recipe,
        )
}

fn item_id(stack: &Compound) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}

fn component(stacks: ItemStacks, stack: &[u8], id: &str) -> Option<Value> {
    let bytes = stacks.component(stack, id)?;
    fastnbt::from_bytes::<Compound>(&bytes)
        .ok()?
        .remove("value")
}

fn compound_entry<'a>(fields: &'a mut Compound, key: &str) -> Option<&'a mut Compound> {
    match fields
        .entry(key.to_owned())
        .or_insert_with(|| Value::Compound(Compound::new()))
    {
        Value::Compound(data) => Some(data),
        _ => None,
    }
}

fn has_bison_fur(stack: &Compound) -> bool {
    matches!(
        stack.get("components"),
        Some(Value::Compound(components))
            if matches!(components.get("minecraft:custom_data"),
                Some(Value::Compound(data)) if matches!(data.get("BisonFur"), Some(Value::Byte(flag)) if *flag != 0))
    )
}

fn bison_slot(grid: &[Option<Compound>], is_feet: impl Fn(usize) -> bool) -> Option<usize> {
    let mut fur = 0;
    let mut boots = None;
    for (slot, stack) in grid
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((i, s.as_ref()?)))
    {
        if item_id(stack) == Some(FUR) {
            fur += 1;
        } else if !has_bison_fur(stack) && is_feet(slot) {
            // The source picks the last eligible feet stack in row order.
            boots = Some(slot);
        }
    }
    (fur == 1).then_some(boots).flatten()
}

fn bison_output(mut stack: Compound) -> Option<Vec<u8>> {
    stack.insert("count".into(), Value::Int(1));
    let components = compound_entry(&mut stack, "components")?;
    compound_entry(components, "minecraft:custom_data")?.insert("BisonFur".into(), Value::Byte(1));
    fastnbt::to_bytes(&stack).ok()
}

fn mimic_slot(
    grid: &[Option<Compound>],
    damageable: impl Fn(usize, &str) -> Option<i32>,
) -> Option<(usize, i32)> {
    let mut cream = 0;
    let mut target = None;
    for (slot, stack) in grid
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((i, s.as_ref()?)))
    {
        let id = item_id(stack)?;
        if id == MIMICREAM {
            cream += 1;
        } else if let Some(max) = damageable(slot, id) {
            target = Some((slot, max));
        }
    }
    (cream >= 8).then_some(target).flatten()
}

fn mimic_output(
    mut stack: Compound,
    max_damage: i32,
    enchantments: Option<Value>,
) -> Option<Vec<u8>> {
    let ghostly = item_id(&stack) == Some(super::ghostly_pickaxe::ID);
    stack.insert("count".into(), Value::Int(1));
    let components = compound_entry(&mut stack, "components")?;
    components.insert("minecraft:damage".into(), Value::Int(max_damage));
    if let Some(Value::Compound(mut enchantments)) = enchantments {
        enchantments.remove("minecraft:mending");
        components.insert(
            "minecraft:enchantments".into(),
            Value::Compound(enchantments),
        );
    }
    if ghostly && let Some(Value::Compound(data)) = components.get_mut("minecraft:custom_data") {
        data.remove("Items");
    }
    fastnbt::to_bytes(&stack).ok()
}

fn match_recipe(input: &NativeRecipe<'_>) -> Option<Finished> {
    let stacks = stacks::require().ok()?;
    let mut grid = input
        .grid
        .iter()
        .map(|&raw| {
            if raw.is_empty() {
                Some(None)
            } else {
                fastnbt::from_bytes(raw).ok().map(Some)
            }
        })
        .collect::<Option<Vec<_>>>()?;
    match input.serializer {
        BISON if grid.len() >= 2 => {
            let slot = bison_slot(&grid, |i| {
                matches!(component(stacks, input.grid[i], "minecraft:equippable"),
                    Some(Value::Compound(data)) if matches!(data.get("slot"), Some(Value::String(slot)) if slot == "feet"))
            })?;
            Some(Finished {
                result: bison_output(grid[slot].take()?)?,
                remainders: Vec::new(),
            })
        }
        MIMIC if input.width == 3 && input.height == 3 => {
            let (slot, max_damage) = mimic_slot(&grid, |i, item| {
                if !super::config::mimicream_allowed(item)
                    || stacks
                        .component(input.grid[i], "minecraft:unbreakable")
                        .is_some()
                {
                    return None;
                }
                match component(stacks, input.grid[i], "minecraft:max_damage")? {
                    Value::Int(max) if max > 0 => Some(max),
                    _ => None,
                }
            })?;
            let raw = input.grid[slot];
            let mut original = grid[slot].take()?;
            let enchantments = component(stacks, raw, "minecraft:enchantments");
            let result = mimic_output(original.clone(), max_damage, enchantments)?;
            let remainders = if crafting::require().ok()?.remainder(raw).is_some() {
                Vec::new()
            } else {
                original.insert("count".into(), Value::Int(1));
                vec![(slot, fastnbt::to_bytes(&original).ok()?)]
            };
            Some(Finished { result, remainders })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str) -> Compound {
        Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
        ])
    }

    #[test]
    fn bison_uses_the_last_unfurred_feet_stack_and_requires_one_fur_cell() {
        let boots = stack("minecraft:iron_boots");
        let mut grid = [
            Some(boots.clone()),
            Some(stack(FUR)),
            Some(boots.clone()),
            None,
        ];
        assert_eq!(bison_slot(&grid, |slot| slot != 1), Some(2));
        grid[2] = Some(fastnbt::from_bytes(&bison_output(boots).unwrap()).unwrap());
        assert_eq!(bison_slot(&grid, |slot| slot != 1), Some(0));
        grid[3] = Some(stack(FUR));
        assert_eq!(bison_slot(&grid, |_| true), None);
    }

    #[test]
    fn mimicream_matches_eight_cells_and_strips_only_mending_and_ghost_items() {
        let mut grid = std::array::from_fn::<_, 9, _>(|_| Some(stack(MIMICREAM)));
        let mut ghost = stack(super::super::ghostly_pickaxe::ID);
        let components = compound_entry(&mut ghost, "components").unwrap();
        let data = compound_entry(components, "minecraft:custom_data").unwrap();
        data.insert("Items".into(), Value::List(Vec::new()));
        data.insert("Other".into(), Value::Int(7));
        grid[2] = Some(ghost.clone());
        assert_eq!(mimic_slot(&grid, |_, _| Some(700)), Some((2, 700)));
        grid[3] = None;
        assert_eq!(mimic_slot(&grid, |_, _| Some(700)), None);
        let enchants = Value::Compound(Compound::from([
            ("minecraft:mending".into(), Value::Int(1)),
            ("minecraft:efficiency".into(), Value::Int(4)),
        ]));
        let mut output: Compound =
            fastnbt::from_bytes(&mimic_output(ghost, 700, Some(enchants)).unwrap()).unwrap();
        let components = compound_entry(&mut output, "components").unwrap();
        assert_eq!(components["minecraft:damage"], Value::Int(700));
        let enchantments = compound_entry(components, "minecraft:enchantments").unwrap();
        assert!(!enchantments.contains_key("minecraft:mending"));
        assert_eq!(enchantments["minecraft:efficiency"], Value::Int(4));
        let data = compound_entry(components, "minecraft:custom_data").unwrap();
        assert!(!data.contains_key("Items"));
        assert_eq!(data["Other"], Value::Int(7));
    }
}
