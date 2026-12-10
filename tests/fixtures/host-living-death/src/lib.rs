use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    entities::Entity,
    living_death::{self, Death},
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        living_death::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        living_death::require().unwrap().subscribe(reg, observe)
    }
}

fn is_type(entity: Entity<'_>, kind: &str) -> bool {
    let name = entity.type_id();
    name.strip_prefix("minecraft:").unwrap_or(name) == kind
}

fn stack(id: &str, count: i32) -> Vec<u8> {
    fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": count})).unwrap()
}

fn observe(death: Death<'_>) -> Vec<Vec<u8>> {
    if is_type(death.victim, "cow")
        && death.direct.is_some_and(|e| is_type(e, "arrow"))
        && death.causing.is_some_and(|e| is_type(e, "skeleton"))
        && matches!(death.damage_type, Some("minecraft:arrow" | "arrow"))
    {
        moddedmc_api::info("living death fixture arrow and causing skeleton");
        return vec![stack("minecraft:diamond", 2)];
    }
    if is_type(death.victim, "pig")
        && death.direct.is_none()
        && death.causing.is_none()
        && matches!(death.damage_type, Some("minecraft:generic" | "generic"))
    {
        moddedmc_api::info("living death fixture source-free");
        return vec![stack("minecraft:emerald", 1)];
    }
    if is_type(death.victim, "sheep") {
        // A valid first entry must not escape an invalid output batch.
        return vec![stack("minecraft:gold_ingot", 1), vec![255]];
    }
    Vec::new()
}

moddedmc_api::export_mod!(Fixture, id = "abi_living_death");
