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
        #[cfg(feature = "mixed-sound")]
        moddedmc_api::block_physics::require()?.require_sound_profile()?;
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
            #[cfg(feature = "mixed-sound")]
            if path == "iron_ladder" || path == "warped_ladder" {
                use moddedmc_api::block_physics::{self, SoundProfile};
                let metal = path == "iron_ladder";
                block_physics::require()
                    .map_err(|_| RegistrationError::InvalidDefinition)?
                    .set_sound_profile(
                        registry,
                        &id,
                        SoundProfile {
                            break_sound: if metal {
                                "block.metal.break"
                            } else {
                                "block.ladder.break"
                            },
                            step_sound: "block.ladder.step",
                            place_sound: if metal {
                                "block.metal.place"
                            } else {
                                "block.ladder.place"
                            },
                            hit_sound: if metal {
                                "block.metal.hit"
                            } else {
                                "block.ladder.hit"
                            },
                            fall_sound: "block.ladder.fall",
                            volume: 1.0,
                            pitch: 1.0,
                        },
                    )?;
            }
        }
        #[cfg(feature = "mixed-sound")]
        {
            use moddedmc_api::block_physics::{self, SoundProfile};
            // A climbable ladder arrests falls. A solid test block with the
            // same fall event lets the client exercise an actual landing.
            let id = "zz_ladder_fixture:fall_probe";
            content.add_block(
                registry,
                &content::Block {
                    id,
                    display_name: "Fall sound probe",
                    entity: "",
                    item_model: "minecraft:block/stone",
                    states: &[content::State {
                        properties: "",
                        physical: "minecraft:stone",
                        model: "minecraft:block/stone",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0.0, 0.0, 0.0, 1.0],
                        shape: &[],
                    }],
                },
                None,
            )?;
            block_physics::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .set_sound_profile(
                    registry,
                    id,
                    SoundProfile {
                        break_sound: "block.stone.break",
                        step_sound: "block.stone.step",
                        place_sound: "block.stone.place",
                        hit_sound: "block.stone.hit",
                        fall_sound: "block.ladder.fall",
                        volume: 1.0,
                        pitch: 1.0,
                    },
                )?;
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture);
