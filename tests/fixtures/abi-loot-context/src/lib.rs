use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    container_loot::{self, LootContext, LootPool},
};

struct Fixture;

fn pools(key: &str, context: LootContext<'_>) -> Vec<LootPool> {
    if key != "minecraft:blocks/diamond_block"
        || context.tool_id != Some("minecraft:diamond_pickaxe")
        || context.tool_nbt.is_empty()
        || context.silk_touch > 0
    {
        return Vec::new();
    }
    vec![LootPool {
        item: "minecraft:emerald".into(),
        count: 1 + context.fortune.max(0) as u32,
        chance: 1.0,
    }]
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        container_loot::require()?.require_context_pools()
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        container_loot::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .register_context_pools(registry, pools)
    }
}

moddedmc_api::export_mod!(Fixture);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_only_appends_for_the_requested_tool_and_table() {
        let context = |tool_id, silk_touch, fortune| LootContext {
            tool_id,
            tool_nbt: &[1],
            silk_touch,
            fortune,
            luck: 0.0,
        };
        let key = "minecraft:blocks/diamond_block";
        let pick = Some("minecraft:diamond_pickaxe");
        assert_eq!(pools(key, context(pick, 0, 3))[0].count, 4);
        assert!(pools(key, context(pick, 1, 0)).is_empty());
        assert!(pools(key, context(None, 0, 0)).is_empty());
        assert!(pools("minecraft:blocks/stone", context(pick, 0, 3)).is_empty());
    }
}
