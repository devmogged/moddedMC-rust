//! Fabric CDPItems and CDPLoots. CEI enables the template via its metadata.

use moddedmc_api::{
    RegistrationError, Registry,
    container_loot::{self, LootResult, LootResultTransform},
    items::{self, Item},
    resources,
};

const TEMPLATE: &str = "create_dragons_plus:blaze_upgrade_smithing_template";
const TABLES: [(&str, i32); 5] = [
    ("minecraft:chests/bastion_treasure", 1),
    ("minecraft:chests/bastion_other", 10),
    ("minecraft:chests/bastion_bridge", 10),
    ("minecraft:chests/bastion_hoglin_stable", 10),
    ("minecraft:chests/nether_bridge", 10),
];

struct Template;

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    items::require().map_err(missing)?.add_item(
        registry,
        &Item {
            id: TEMPLATE,
            display_name: "Smithing Template",
            carrier: "minecraft:paper",
            model: "create_dragons_plus:item/blaze_upgrade_smithing_template",
        },
    )?;
    if resources::require()
        .map_err(missing)?
        .packaged_mod_present("create-enchantment-industry")
        .ok_or(RegistrationError::InvalidDefinition)?
    {
        let loot = container_loot::require().map_err(missing)?;
        for (table, _) in TABLES {
            loot.register_result_transform::<Template>(registry, table)?;
        }
    }
    Ok(())
}

impl LootResultTransform for Template {
    fn transform(roll: &mut LootResult<'_>) -> Option<Vec<Vec<u8>>> {
        let &(_, weight) = TABLES.iter().find(|(table, _)| *table == roll.table())?;
        // One roll, weight 1 for the item and weight - 1 for the empty entry.
        // A single eligible entry never draws from the table's random stream.
        if weight > 1 && roll.next_bounded_i32(weight)? != 0 {
            return None;
        }
        let mut items = roll.stacks().map(<[u8]>::to_vec).collect::<Vec<_>>();
        items.push(
            fastnbt::to_bytes(&fastnbt::nbt!({
                "id": TEMPLATE, "count": 1, "components": {}
            }))
            .ok()?,
        );
        Some(items)
    }
}
