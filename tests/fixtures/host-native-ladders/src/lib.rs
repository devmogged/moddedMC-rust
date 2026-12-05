//! Eleven independent ladder variants, matching the number requested by Quark.
//! Test-only content; the optional release mode exercises actual Quark models
//! and IDs without enabling the production port.
use moddedmc_api::{InterfaceUnavailable, Mod, RegistrationError, Registry, content};

struct Fixture;

#[cfg(feature = "quark-release")]
const RELEASE_LADDERS: [&str; 11] = [
    "acacia_ladder",
    "bamboo_ladder",
    "birch_ladder",
    "cherry_ladder",
    "crimson_ladder",
    "dark_oak_ladder",
    "iron_ladder",
    "jungle_ladder",
    "mangrove_ladder",
    "spruce_ladder",
    "warped_ladder",
];

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require().map(|_| ())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        let selectors = std::array::from_fn::<_, 8, _>(|index| {
            let (facing, y) =
                [("north", 0), ("east", 90), ("south", 180), ("west", 270)][index / 2];
            let properties = format!("facing={facing},waterlogged={}", index % 2 != 0);
            let physical = format!("minecraft:ladder[{properties}]");
            (properties, physical, y)
        });
        for index in 0..11 {
            #[cfg(not(feature = "quark-release"))]
            let path = format!("ladder_{index:02}");
            #[cfg(not(feature = "quark-release"))]
            let id = format!("zz_ladder_fixture:{path}");
            #[cfg(not(feature = "quark-release"))]
            let model = format!("zz_ladder_fixture:block/{path}");
            #[cfg(not(feature = "quark-release"))]
            let item_model = model.clone();
            #[cfg(feature = "quark-release")]
            let (path, id, model, item_model) = {
                let path = RELEASE_LADDERS[index].to_owned();
                let id = format!("quark:{path}");
                let model = format!("quark:block/{path}");
                let item_model = format!("quark:item/{path}");
                (path, id, model, item_model)
            };
            let states = selectors
                .each_ref()
                .map(|(properties, physical, y)| content::State {
                    properties,
                    physical,
                    model: &model,
                    rotating_model: "",
                    x: 0,
                    y: *y,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    shape: &[],
                });
            content.add_block(
                registry,
                &content::Block {
                    id: &id,
                    display_name: &path,
                    entity: "",
                    item_model: &item_model,
                    states: &states,
                },
                None,
            )?;
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture);
