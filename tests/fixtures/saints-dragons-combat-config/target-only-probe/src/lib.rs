//! Stock fixture: one module owns held items and entity, without the generic item callback.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    commands::{self, Argument, Commands, Node},
    content::{self, Content, World},
    entities::{self, Entity},
    equipment::{self, Equipment},
    items::{self, Item, Items},
    mobs::{self, Mob, Mobs},
    target_primary_melee::{self, Modifier, TargetPrimaryMelee},
};
use std::sync::OnceLock;

const KIND: &str = "targetonlyprobe:carrier";
const MARKED: &str = "targetonlyprobe:marked";
const PLAIN: &str = "targetonlyprobe:plain";
const EQUIPPED: &str = "targetonlyprobe:equipment_marked";
static APIS: OnceLock<(
    Content,
    Commands,
    Items,
    Mobs,
    TargetPrimaryMelee,
    Equipment,
)> = OnceLock::new();
struct TargetOnly;

impl Modifier for TargetOnly {
    fn damage(item: &str, target: &str, base: f32) -> f32 {
        if matches!(item, MARKED | EQUIPPED) && target == KIND {
            base + 5.0
        } else {
            base
        }
    }
}

fn equipment_hit(
    _world: World<'_>,
    item: &str,
    _attacker: Entity<'_>,
    _target: Entity<'_>,
    _damage_type: &str,
    damage: f32,
) -> f32 {
    if item == EQUIPPED {
        damage + 2.0
    } else {
        damage
    }
}

impl Mod for TargetOnly {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        // The weapon trampoline borrows these tables even when the fixture's callback
        // needs only the supplied item and damage.
        let _ = entities::require()?;
        let _ = APIS.set((
            content::require()?,
            commands::require()?,
            items::require()?,
            mobs::require()?,
            target_primary_melee::require()?,
            equipment::require()?,
        ));
        Ok(())
    }
    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let &(_, commands, items, mobs, hook, equipment) =
            APIS.get().ok_or(RegistrationError::InvalidDefinition)?;
        for (id, display_name) in [
            (MARKED, "Marked probe"),
            (PLAIN, "Plain probe"),
            (EQUIPPED, "Equipment marked probe"),
        ] {
            items.add_item(
                reg,
                &Item {
                    id,
                    display_name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
        mobs.add_mob(
            reg,
            &Mob {
                id: KIND,
                carrier: "minecraft:ravager",
                attributes: &[
                    ("minecraft:max_health", 450.),
                    ("minecraft:armor", 0.),
                    ("minecraft:knockback_resistance", 1.),
                ],
            },
        )?;
        hook.on_hit::<Self>(reg, KIND)?;
        equipment.on_weapon_hit(reg, EQUIPPED, equipment_hit)?;
        // Do not subscribe with interaction::on_melee_damage: its absence is the case under test.
        commands.add(
            reg,
            "targetonlyprobe",
            "Spawn the isolated ownership fixture",
            4,
            &[Node {
                parent: None,
                name: "spawn",
                argument: Argument::Literal,
                tag: Some(1),
            }],
        )
    }
    fn command(&self, tag: u64, cmd: Command<'_>) -> i32 {
        if tag != 1 {
            return 0;
        }
        let Some(&(content, _, _, mobs, _, _)) = APIS.get() else {
            return 0;
        };
        let Some(world) = content.command_world(&cmd) else {
            return 0;
        };
        let Some(id) = mobs.spawn(world, KIND, [1027.5, 120., 1032.5]) else {
            return 0;
        };
        cmd.reply(&format!("Spawned target-only fixture {id}"));
        1
    }
}
moddedmc_api::export_mod!(TargetOnly);
