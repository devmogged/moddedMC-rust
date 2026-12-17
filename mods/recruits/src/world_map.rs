//! Server equivalent of the Recruits 1.15.2 world map's MessageTeleportPlayer.
//! The request supplies a column only, never a player, dimension or target Y.
use moddedmc_api::{
    Command, RegistrationError, Registry,
    abi::heightmap,
    commands::{Argument, Commands, Node},
};

pub(crate) const TELEPORT: u64 = 1315;
const DENIED: &str = "Map teleport requires a creative operator";

// Keep the large main tree within the host's 320-node limit, as with
// /recruits-faction and /recruitsclaimadmin. Gate this entire root at op 2.
pub(crate) fn register(
    reg: &mut Registry<'_>,
    commands: Commands,
) -> Result<(), RegistrationError> {
    const COORD: Argument = Argument::Integer {
        min: -30_000_000,
        max: 29_999_999,
    };
    commands.add(
        reg,
        "recruits-map",
        "Teleport yourself to a map column in Creative mode",
        2,
        &[
            Node {
                parent: None,
                name: "teleport",
                argument: Argument::Literal,
                tag: None,
            },
            Node {
                parent: Some(0),
                name: "x",
                argument: COORD,
                tag: None,
            },
            Node {
                parent: Some(1),
                name: "z",
                argument: COORD,
                tag: Some(TELEPORT),
            },
        ],
    )
}

fn allowed(mode: Option<i32>, permission: Option<u8>) -> bool {
    mode == Some(1) && permission.is_some_and(|level| level >= 2)
}

pub(crate) fn teleport(command: Command<'_>, commands: Commands) -> i32 {
    let (Some(x), Some(z)) = (
        commands.integer(&command, "x"),
        commands.integer(&command, "z"),
    ) else {
        return 0;
    };
    let Some(player) = command.player else {
        command.reply(DENIED);
        return 0;
    };
    let result = player.with_entity_context(|world, entity| {
        let mode = crate::MOBS.get().and_then(|mobs| mobs.game_mode(entity));
        if !allowed(mode, player.permission_level()) {
            return Err(DENIED);
        }
        world
            .surface_height(x, z, heightmap::MOTION_BLOCKING_NO_LEAVES)
            .zip(world.min_y())
            .map(|(y, floor)| y.max(floor))
            .ok_or("Map teleport: destination column unavailable")
    });
    let y = match result.unwrap_or(Err(DENIED)) {
        Ok(y) => y,
        Err(reason) => {
            command.reply(reason);
            return 0;
        }
    };
    if !player.teleport(
        player.dimension(),
        f64::from(x) + 0.5,
        f64::from(y),
        f64::from(z) + 0.5,
        None,
    ) {
        command.reply("Map teleport failed");
        return 0;
    }
    command.reply(&format!("Map teleport: {x} {y} {z}"));
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creative_and_level_two_are_independently_required() {
        for mode in [None, Some(0), Some(1), Some(2), Some(3)] {
            for level in [None, Some(0), Some(1), Some(2), Some(3), Some(4)] {
                assert_eq!(
                    allowed(mode, level),
                    matches!((mode, level), (Some(1), Some(2..=4)))
                );
            }
        }
    }
}
