//! Synthetic logical entity identities for CMR's capturable-type tag.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    mobs::{self, Mob},
    tags,
};

const SNOW: &str = "abi_cmr_capture:foreign_snow";
const PIG: &str = "abi_cmr_capture:tagged_pig";
const TAG: &str = "cmr:snowman_cooler_capturable";

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        mobs::require()?;
        tags::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (id, carrier) in [(SNOW, "minecraft:snow_golem"), (PIG, "minecraft:pig")] {
            mobs.add_mob(
                reg,
                &Mob {
                    id,
                    carrier,
                    attributes: &[],
                },
            )?;
        }
        reg.add_command(
            "abi_cmr_capture_tag",
            "Read exact capturable tag membership",
            0,
        )
    }

    fn command(&self, _: u64, _: Command<'_>) -> i32 {
        let Ok(tags) = tags::require() else {
            return 0;
        };
        let member = |id| tags.contains("entity_type", TAG, id);
        moddedmc_api::info(&format!(
            "CMR capture tag vanilla_snow={} foreign_snow={} vanilla_pig={} tagged_pig={}",
            member("minecraft:snow_golem"),
            member(SNOW),
            member("minecraft:pig"),
            member(PIG),
        ));
        1
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_cmr_capture");
