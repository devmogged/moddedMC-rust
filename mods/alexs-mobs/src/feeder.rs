//! BlockHummingbirdFeeder from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, Placement, ShapeBox, State, WorldExtension},
    interaction::{self, BlockUseResult, UseBlock},
    tags,
};

const ID: &str = "alexsmobs:hummingbird_feeder";
// The Java constant contains a typo; the released datapack uses this spelling.
const SWEETENERS: &str = "alexsmobs:hummingbird_feeder_sweeteners";

pub fn require() -> Result<(), InterfaceUnavailable> {
    let content = content::require()?;
    content.require_block_material()?;
    for extension in [WorldExtension::CompareState, WorldExtension::FaceSturdy] {
        content.require_extension(extension)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Feeder {
    contents: u8,
    hanging: bool,
    waterlogged: bool,
}

impl Feeder {
    fn all() -> impl Iterator<Item = Self> {
        (0..4).flat_map(|contents| {
            [false, true].into_iter().flat_map(move |hanging| {
                [false, true].into_iter().map(move |waterlogged| Self {
                    contents,
                    hanging,
                    waterlogged,
                })
            })
        })
    }

    fn properties(self) -> String {
        format!(
            "contents={},hanging={},waterlogged={}",
            self.contents, self.hanging, self.waterlogged
        )
    }

    fn id(self, content: content::Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.properties()))
    }

    fn filled(self, ingredient: Ingredient) -> Option<Self> {
        let contents = match (self.contents, ingredient) {
            (0, Ingredient::Water) => 1,
            (0, Ingredient::Sweetener) => 2,
            (1, Ingredient::Sweetener) | (2, Ingredient::Water) => 3,
            _ => return None,
        };
        Some(Self { contents, ..self })
    }
}

#[derive(Clone, Copy)]
enum Ingredient {
    Water,
    Sweetener,
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let content = content::require().map_err(missing)?;
    let variants: Vec<_> = Feeder::all().collect();
    let properties: Vec<_> = variants.iter().map(|state| state.properties()).collect();
    let states: Vec<_> = variants
        .iter()
        .zip(&properties)
        .map(|(state, properties)| State {
            properties,
            // Non-luminous waterloggable physical carrier; the source shape
            // and material are registered independently below.
            physical: if state.waterlogged {
                "minecraft:iron_chain[axis=y,waterlogged=true]"
            } else {
                "minecraft:iron_chain[axis=y,waterlogged=false]"
            },
            model: if state.hanging {
                "minecraft:block/hanging_lantern"
            } else {
                "minecraft:block/lantern"
            },
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: if state.hanging {
                &[ShapeBox {
                    min: [4, 0, 4],
                    max: [12, 16, 12],
                }]
            } else {
                &[ShapeBox {
                    min: [4, 0, 4],
                    max: [12, 12, 12],
                }]
            },
        })
        .collect();
    content.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Hummingbird Feeder",
            entity: "",
            item_model: "minecraft:item/lantern",
            states: &states,
        },
        Some(place),
    )?;
    content.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:lantern",
            hardness: Some(0.5),
            map_color: Some("color_orange"),
        },
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_block(reg, use_feeder)
}

fn place(placement: Placement<'_>) -> Option<u32> {
    let content = content::require().ok()?;
    let waterlogged = placement.world.fluid_id(placement.position)?.as_str() == "minecraft:water";
    let prefer_hanging = placement.pitch < 0.;
    // shortcut: full-face support approximates vanilla center support; the
    // placement ABI cannot reject an unsupported placement.
    for hanging in [prefer_hanging, !prefer_hanging] {
        let support = Pos {
            y: placement.position.y + if hanging { 1 } else { -1 },
            ..placement.position
        };
        if placement
            .world
            .face_sturdy(support, if hanging { 0 } else { 1 })
        {
            return Feeder {
                contents: 0,
                hanging,
                waterlogged,
            }
            .id(content);
        }
    }
    None
}

fn water_bottle(stack: &super::MobNbt) -> bool {
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == "minecraft:potion") {
        return false;
    }
    let Some(Value::Compound(components)) = stack.get("components") else {
        return false;
    };
    let Some(Value::Compound(potion)) = components.get("minecraft:potion_contents") else {
        return false;
    };
    // ItemStack.isSameItemSameTags with a freshly created water bottle.
    components.len() == 1
        && potion.len() == 1
        && matches!(potion.get("potion"), Some(Value::String(id)) if id == "minecraft:water")
}

fn use_feeder(click: &mut UseBlock<'_>) -> BlockUseResult {
    let Ok(content) = content::require() else {
        return BlockUseResult::Pass;
    };
    let Some(state) = Feeder::all().find(|state| state.id(content) == Some(click.state)) else {
        return BlockUseResult::Pass;
    };
    let Some(stack) = click
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
    else {
        return BlockUseResult::Fail;
    };
    let ingredient = if water_bottle(&stack) {
        Ingredient::Water
    } else if matches!(stack.get("id"), Some(Value::String(id)) if tags::require().is_ok_and(|tags| tags.contains("item", SWEETENERS, id)))
    {
        Ingredient::Sweetener
    } else {
        return BlockUseResult::Fail;
    };
    let Some(next) = state.filled(ingredient).and_then(|state| state.id(content)) else {
        return BlockUseResult::Fail;
    };
    if click.stack.count() == 0 || !click.world.compare_state(click.position, click.state, next) {
        return BlockUseResult::Fail;
    }
    if !click.creative {
        if matches!(ingredient, Ingredient::Water) {
            let bottle = super::MobNbt::from([
                ("id".into(), Value::String("minecraft:glass_bottle".into())),
                ("count".into(), Value::Int(1)),
            ]);
            if !fastnbt::to_bytes(&bottle).is_ok_and(|bytes| click.give(&bytes)) {
                click.world.compare_state(click.position, next, click.state);
                return BlockUseResult::Fail;
            }
        }
        click.stack.shrink(1);
    }
    BlockUseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feeder_accepts_each_ingredient_once_in_either_order() {
        let empty = Feeder {
            contents: 0,
            hanging: true,
            waterlogged: true,
        };
        let water = empty.filled(Ingredient::Water).unwrap();
        let sugar = empty.filled(Ingredient::Sweetener).unwrap();
        assert_eq!((water.contents, sugar.contents), (1, 2));
        assert!(water.filled(Ingredient::Water).is_none());
        assert!(sugar.filled(Ingredient::Sweetener).is_none());
        let full = water.filled(Ingredient::Sweetener).unwrap();
        assert_eq!(Some(full), sugar.filled(Ingredient::Water));
        assert_eq!(
            full,
            Feeder {
                contents: 3,
                ..empty
            }
        );
        assert!(full.filled(Ingredient::Water).is_none());
        assert!(full.filled(Ingredient::Sweetener).is_none());
        assert_eq!(Feeder::all().count(), 16);
    }

    #[test]
    fn only_plain_water_potions_are_valid() {
        let mut stack = super::super::MobNbt::from([
            ("id".into(), Value::String("minecraft:potion".into())),
            (
                "components".into(),
                Value::Compound(super::super::MobNbt::from([(
                    "minecraft:potion_contents".into(),
                    Value::Compound(super::super::MobNbt::from([(
                        "potion".into(),
                        Value::String("minecraft:water".into()),
                    )])),
                )])),
            ),
        ]);
        assert!(water_bottle(&stack));
        stack.insert("id".into(), Value::String("minecraft:splash_potion".into()));
        assert!(!water_bottle(&stack));
        stack.insert("id".into(), Value::String("minecraft:potion".into()));
        if let Some(Value::Compound(components)) = stack.get_mut("components") {
            components.insert(
                "minecraft:custom_name".into(),
                Value::String("Water".into()),
            );
        }
        assert!(!water_bottle(&stack));
    }
}
