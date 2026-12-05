//! The seven pinned upstream spawn eggs, with stock-client item models.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    commands::{Argument, Commands, Node},
    interaction::{Interaction, UseOnBlock, UseResult},
    items::{self, Item},
};

use crate::model::{Class, Recruit};

pub(crate) const ADMIN_SPAWN: u64 = 1313;
const EGGS: [(Class, &str); 7] = [
    (Class::Recruit, "Recruit Spawn Egg"),
    (Class::Shieldman, "Recruit Shieldman Spawn Egg"),
    (Class::Bowman, "Bowman Spawn Egg"),
    (Class::Crossbowman, "Crossbowman Spawn Egg"),
    (Class::Horseman, "Horseman Spawn Egg"),
    (Class::Nomad, "Nomad Spawn Egg"),
    (Class::Noble, "Villager Noble Spawn Egg"),
];

fn class(id: &str) -> Option<Class> {
    let kind = Class::from_id(id.strip_suffix("_spawn_egg")?)?;
    EGGS.iter().any(|(class, _)| *class == kind).then_some(kind)
}

pub(crate) fn register(
    reg: &mut Registry<'_>,
    interaction: Interaction,
) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (class, label) in EGGS {
        items.add_item(
            reg,
            &Item {
                id: &format!("{}_spawn_egg", class.profile().id),
                display_name: label,
                carrier: "minecraft:villager_spawn_egg",
                model: "minecraft:item/villager_spawn_egg",
            },
        )?;
    }
    interaction.on_use_on_block(reg, use_egg)
}

fn destination(pos: Pos, face: u8) -> Option<Pos> {
    let [x, y, z] = *[
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(usize::from(face))?;
    Some(Pos {
        x: pos.x.checked_add(x)?,
        y: pos.y.checked_add(y)?,
        z: pos.z.checked_add(z)?,
    })
}

fn use_egg(ctx: &mut UseOnBlock<'_>) -> UseResult {
    let Some(class) = class(ctx.item) else {
        return UseResult::Pass;
    };
    if ctx.stack.count() == 0 {
        return UseResult::Fail;
    }
    let Some(pos) = destination(ctx.position, ctx.face) else {
        return UseResult::Fail;
    };
    if ![0, 1].into_iter().all(|dy| {
        pos.y.checked_add(dy).is_some_and(|y| {
            ctx.world
                .collision_shape(Pos { y, ..pos })
                .is_some_and(|shape| shape.is_empty())
        })
    }) {
        return UseResult::Fail;
    }
    let position = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ];
    let state = Recruit::new(class, position);
    if crate::units::spawn_hired(ctx.world, &state, None).is_none() {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    UseResult::Success
}

pub(crate) fn register_admin(nodes: &mut Vec<Node<'static>>, root: u32) {
    let parent = nodes.len() as u32;
    nodes.extend([
        Node {
            parent: Some(root),
            name: "debugManager",
            argument: Argument::Literal,
            tag: None,
        },
        Node {
            parent: Some(parent),
            name: "spawnFromEgg",
            argument: Argument::Literal,
            tag: None,
        },
        Node {
            parent: Some(parent + 1),
            name: "Amount",
            argument: Argument::Integer { min: 0, max: 1024 },
            tag: Some(ADMIN_SPAWN),
        },
    ]);
}

pub(crate) fn command(command: moddedmc_api::Command<'_>, commands: Commands) -> i32 {
    let Some(player) = command.player else {
        return 0;
    };
    let Some(amount) = commands.integer(&command, "Amount") else {
        return 0;
    };
    let result = player
        .with_entity_context(|world, entity| {
            let stack = entity
                .player_selected_slot()
                .and_then(|slot| entity.player_inventory_stack(slot))?;
            let class = class(&crate::model::item_id(&stack)?)?;
            let position = entity.view()?.position;
            let state = Recruit::new(class, position);
            let mut count = 0;
            for _ in 0..amount {
                if crate::units::spawn_hired(world, &state, None).is_none() {
                    break;
                }
                count += 1;
            }
            Some(count)
        })
        .flatten();
    match result {
        Some(count) => {
            command.reply(&format!("Spawned {count} recruits from egg"));
            i32::from(count == amount)
        }
        None => {
            command.reply("Hold a Recruits spawn egg");
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_egg_ids_resolve_only_registered_classes() {
        for (kind, _) in EGGS {
            assert_eq!(
                class(&format!("{}_spawn_egg", kind.profile().id)),
                Some(kind)
            );
        }
        assert_eq!(class("recruits:captain_spawn_egg"), None);
        assert_eq!(class("minecraft:villager_spawn_egg"), None);
    }
}
