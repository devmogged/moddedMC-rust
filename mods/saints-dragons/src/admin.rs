//! Operator commands from DragonTameCommand, DragonSetGenderCommand and DragonSetVariantCommand.
use moddedmc_api::{
    Command, RegistrationError, Registry,
    commands::{Argument, Node},
};

use crate::{COMMANDS, CONTENT, MOBS};

const TAME: u64 = 9100;
const TAME_PLAYER: u64 = 9101;
const GENDER: u64 = 9102;
const VARIANT: u64 = 9103;

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let commands = COMMANDS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (name, description, tag, argument, value) in [
        (
            "tame",
            "Tame a dragon",
            TAME_PLAYER,
            Argument::Player,
            "player",
        ),
        (
            "setgender",
            "Set dragon gender",
            GENDER,
            Argument::String,
            "gender",
        ),
        (
            "setvariant",
            "Set dragon variant",
            VARIANT,
            Argument::String,
            "variant",
        ),
    ] {
        commands.add(
            reg,
            name,
            description,
            2,
            &[
                Node {
                    parent: None,
                    name: "dragon",
                    argument: Argument::Entity,
                    tag: (tag == TAME_PLAYER).then_some(TAME),
                },
                Node {
                    parent: Some(0),
                    name: value,
                    argument,
                    tag: Some(tag),
                },
            ],
        )?;
    }
    Ok(())
}

pub fn command(tag: u64, command: &Command<'_>) -> Option<i32> {
    if !matches!(tag, TAME | TAME_PLAYER | GENDER | VARIANT) {
        return None;
    }
    let (Some(commands), Some(mobs), Some(content)) = (COMMANDS.get(), MOBS.get(), CONTENT.get())
    else {
        return Some(0);
    };
    let mut owner = None;
    if tag == TAME {
        owner = command
            .player
            .as_ref()
            .and_then(|player| player.with_entity_context(|_, entity| mobs.uuid(entity)))
            .flatten();
    } else if tag == TAME_PLAYER {
        commands.select(command, "player", Argument::Player, |_, entity, _| {
            owner = mobs.uuid(entity);
        });
    }
    if matches!(tag, TAME | TAME_PLAYER) && owner.is_none() {
        commands.failure(command, "A player is required to tame a dragon.");
        return Some(0);
    }
    let value = match tag {
        GENDER => commands.string(command, "gender"),
        VARIANT => commands.string(command, "variant"),
        _ => None,
    };
    let dimension = content
        .command_world(command)
        .and_then(|world| world.dimension_id());
    let mut result = 0;
    commands.select(command, "dragon", Argument::Entity, |world, mob, _| {
        let species = mobs
            .kind(mob)
            .and_then(|kind| kind.strip_prefix("saintsdragons:"))
            .filter(|kind| crate::hunger::DRAGONS.contains(kind));
        let Some(species) = species.filter(|_| world.dimension_id() == dimension) else {
            commands.failure(command, "Dragon not found in this dimension.");
            return;
        };
        let changed = match tag {
            TAME | TAME_PLAYER => {
                let Some(owner) = owner else {
                    return;
                };
                crate::taming::admin_tame(world, mob, owner)
            }
            GENDER => match value.as_deref().map(str::to_ascii_lowercase).as_deref() {
                Some("male") => crate::appearance::change_gender(mob, false),
                Some("female") => crate::appearance::change_gender(mob, true),
                _ => false,
            },
            VARIANT => value
                .as_deref()
                .and_then(|name| crate::dragon_variants::command_variant(species, name))
                .is_some_and(|id| crate::appearance::change_variant(mob, species, &id)),
            _ => false,
        };
        if changed {
            commands.feedback(
                command,
                &format!("Updated {}.", crate::roster::display(species)),
            );
            result = 1;
        } else {
            commands.failure(
                command,
                "Invalid value, dragon already owned, or update failed.",
            );
        }
    });
    Some(result)
}
