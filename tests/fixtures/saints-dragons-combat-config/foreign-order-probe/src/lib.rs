//! Private fixture for proving composition of two independent module owners.
//! Paper carriers have no attack modifier. The scenario sets the player's base to six.
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    content::{self, World},
    entities::{self, Entity},
    equipment::{self, Equipment},
    interaction::{self, Interaction},
    items::{self, Item, Items},
};
use std::sync::OnceLock;

const PLUS: &str = "foreignprobe:plus_one";
const INVALID: &str = "foreignprobe:invalid";
const EQUIPPED: &str = "foreignprobe:plus_one_then_equipment";
static APIS: OnceLock<(Items, Interaction, Equipment)> = OnceLock::new();
struct OrderProbe;

fn item_owner(item: &str, _target: &str, damage: f32) -> f32 {
    match item {
        PLUS | EQUIPPED => damage + 1.0,
        INVALID => f32::NAN,
        _ => damage,
    }
}

fn equipment_owner(
    _world: World<'_>,
    item: &str,
    _attacker: Entity<'_>,
    _target: Entity<'_>,
    _damage_type: &str,
    damage: f32,
) -> f32 {
    if item == EQUIPPED {
        damage + 3.0
    } else {
        damage
    }
}

impl Mod for OrderProbe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        // The weapon trampoline borrows these tables even when the fixture's callback
        // needs only the supplied item and damage.
        let _ = content::require()?;
        let _ = entities::require()?;
        let _ = APIS.set((
            items::require()?,
            interaction::require()?,
            equipment::require()?,
        ));
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let &(items, interaction, equipment) =
            APIS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (id, display_name) in [
            (PLUS, "Order +1"),
            (INVALID, "Order invalid"),
            (EQUIPPED, "Order +1 then equipment +3"),
        ] {
            items.add_item(
                registry,
                &Item {
                    id,
                    display_name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
        interaction.on_melee_damage(registry, item_owner)?;
        equipment.on_weapon_hit(registry, EQUIPPED, equipment_owner)
    }
}
moddedmc_api::export_mod!(OrderProbe);
