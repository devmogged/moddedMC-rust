use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::ContentModelPositionNoiseTint,
    content::{self, Block, State},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?.require_model_position_noise_tint()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().unwrap();
        let state = [State {
            properties: "",
            physical: "minecraft:stone",
            model: "abi_tints:block/sample",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        }];
        let mut noise = ContentModelPositionNoiseTint {
            seed: 4543543,
            octave_count: 9,
            octaves: [-4, -3, -2, -1, 0, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0],
            position_scale: 0.15,
            domain_warp: 2.,
            vertical_phase: std::f32::consts::FRAC_PI_4,
            hue_scale: 0.15,
            hue_offset: -0.25,
            saturation: 0.7,
            brightness: 0.8,
            item_fallback: 1,
            item_rgb: 0x723dcc,
        };
        for id in ["abi_tints:sample", "abi_tints:second"] {
            content.add_block(
                reg,
                &Block {
                    id,
                    display_name: "Tint fixture",
                    entity: "",
                    item_model: "abi_tints:block/sample",
                    states: &state,
                },
                None,
            )?;
            content.set_model_position_noise_tint(reg, id, 0, &noise)?;
            assert_eq!(
                content.set_model_position_noise_tint(reg, id, 0, &noise),
                Err(RegistrationError::DuplicateId)
            );
            noise.hue_offset = 0.25;
        }
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_tints");
