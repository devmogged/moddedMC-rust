//! Alex's Mobs 1.22.9 crafting serializers.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    crafting::{self, Crafting, Finished, NativeRecipe},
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
    crafting::require()?.require_native_exact_remainders()
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    crafting::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_native_serializers_exact(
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

pub(super) fn bison_fur_stack(stack: &[u8]) -> bool {
    fastnbt::from_bytes::<Compound>(stack).is_ok_and(|stack| has_bison_fur(&stack))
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
    let entries = components
        .entry("minecraft:lore".into())
        .or_insert_with(|| Value::List(Vec::new()));
    if let Value::List(lines) = entries
        && lines.len() < 256
    {
        // Normalize existing plain text so the NBT list can also hold the styled line.
        for line in &mut *lines {
            if let Value::String(text) = line {
                *line = Value::Compound(Compound::from([(
                    "text".into(),
                    Value::String(text.clone()),
                )]));
            }
        }
        lines.push(Value::Compound(Compound::from([
            (
                "translate".into(),
                Value::String("item.alexsmobs.insulated_with_fur".into()),
            ),
            (
                "fallback".into(),
                Value::String("Insulated from Snow".into()),
            ),
            ("color".into(), Value::String("aqua".into())),
            ("italic".into(), Value::Byte(0)),
        ])));
    }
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
    if ghostly {
        components.remove(super::ghostly_pickaxe::CONTENTS);
        if let Some(Value::Compound(data)) = components.get_mut("minecraft:custom_data") {
            data.remove("Items");
        }
    }
    fastnbt::to_bytes(&stack).ok()
}

fn native_remainders(crafting: Crafting, grid: &[&[u8]]) -> Vec<(usize, Vec<u8>)> {
    grid.iter()
        .enumerate()
        .filter_map(|(slot, raw)| crafting.remainder(raw).map(|item| (slot, item)))
        .collect()
}

fn mimic_remainders(
    grid: &[Option<Compound>],
    native: impl Fn(usize) -> Option<Vec<u8>>,
    depletable: impl Fn(usize, &Compound) -> bool,
) -> Option<Vec<(usize, Vec<u8>)>> {
    let mut result = Vec::new();
    for (slot, stack) in grid
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((i, s.as_ref()?)))
    {
        if let Some(remainder) = native(slot) {
            result.push((slot, remainder));
        } else if depletable(slot, stack) {
            let mut original = stack.clone();
            original.insert("count".into(), Value::Int(1));
            result.push((slot, fastnbt::to_bytes(&original).ok()?));
            break;
        }
    }
    Some(result)
}

fn match_recipe(input: &NativeRecipe<'_>) -> Option<Finished> {
    let stacks = stacks::require().ok()?;
    let crafting = crafting::require().ok()?;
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
                remainders: native_remainders(crafting, &input.grid),
            })
        }
        MIMIC if input.width >= 3 && input.height >= 3 => {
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
            let remainders = mimic_remainders(
                &grid,
                |i| crafting.remainder(input.grid[i]),
                |_, item| {
                    let Some(id) = item_id(item) else {
                        return false;
                    };
                    let bare = Compound::from([
                        ("id".into(), Value::String(id.into())),
                        ("count".into(), Value::Int(1)),
                    ]);
                    fastnbt::to_bytes(&bare).is_ok_and(|bytes| {
                        matches!(component(stacks, &bytes, "minecraft:max_damage"), Some(Value::Int(max)) if max > 0)
                    })
                },
            )?;
            let enchantments = component(stacks, input.grid[slot], "minecraft:enchantments");
            let result = mimic_output(grid[slot].take()?, max_damage, enchantments)?;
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
    fn mimicream_return_stops_after_the_first_depletable_item_without_a_remainder() {
        let grid = [
            Some(stack("minecraft:water_bucket")),
            Some(stack("minecraft:wooden_pickaxe")),
            Some(stack("minecraft:diamond_pickaxe")),
            Some(stack("minecraft:water_bucket")),
        ];
        let bucket = fastnbt::to_bytes(&stack("minecraft:bucket")).unwrap();
        let remainders = mimic_remainders(
            &grid,
            |slot| (slot == 0 || slot == 3).then(|| bucket.clone()),
            |slot, _| slot == 1 || slot == 2,
        )
        .unwrap();
        assert_eq!(remainders.len(), 2);
        assert_eq!(remainders[0], (0, bucket));
        assert_eq!(remainders[1].0, 1);
        assert_eq!(
            fastnbt::from_bytes::<Compound>(&remainders[1].1).ok(),
            grid[1]
        );
    }

    #[test]
    fn mimicream_matches_eight_cells_and_strips_only_mending_and_ghost_items() {
        let mut grid = std::array::from_fn::<_, 9, _>(|_| Some(stack(MIMICREAM)));
        let mut ghost = stack(super::super::ghostly_pickaxe::ID);
        let components = compound_entry(&mut ghost, "components").unwrap();
        let contents = super::super::ghostly_pickaxe::CONTENTS;
        components.insert(
            contents.into(),
            Value::List(vec![Value::Compound(Compound::from([
                ("slot".into(), Value::Int(0)),
                ("item".into(), Value::Compound(stack("minecraft:diamond"))),
            ]))]),
        );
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
            fastnbt::from_bytes(&mimic_output(ghost.clone(), 700, Some(enchants)).unwrap())
                .unwrap();
        assert!(
            compound_entry(&mut ghost, "components")
                .unwrap()
                .contains_key(contents)
        );
        let components = compound_entry(&mut output, "components").unwrap();
        assert!(!components.contains_key(contents));
        assert_eq!(components["minecraft:damage"], Value::Int(700));
        let enchantments = compound_entry(components, "minecraft:enchantments").unwrap();
        assert!(!enchantments.contains_key("minecraft:mending"));
        assert_eq!(enchantments["minecraft:efficiency"], Value::Int(4));
        let data = compound_entry(components, "minecraft:custom_data").unwrap();
        assert!(!data.contains_key("Items"));
        assert_eq!(data["Other"], Value::Int(7));
    }
}
