//! Fixed, operator-only probes for the disposable Recruits territory test world.
use moddedmc_api::{
    Command, RegistrationError, Registry,
    commands::{self, Argument, Node},
    effects, entities, mobs,
};

const CENTER: [f64; 3] = [1032.5, 201.1, 1032.5];
// One stable job; repeated admission is not a second event.
const JOB: [u8; 16] = *b"mmc-territory-01";

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let Ok(commands) = commands::require() else {
        return Ok(());
    };
    let nodes = [
        ("direct_survival", 10),
        ("attributed", 11),
        ("queued", 12),
        ("direct_creative_guest", 13),
        ("direct_creative_operator", 14),
    ]
    .map(|(name, tag)| Node {
        parent: None,
        name,
        argument: Argument::Literal,
        tag: Some(tag),
    });
    commands.add(
        reg,
        "abi_territory_probe",
        "Run fixed isolated territory samples",
        2,
        &nodes,
    )
}

pub(super) fn run(tag: u64, command: &Command<'_>) -> i32 {
    // The runner's console is the only caller. This fixture is not part of the normal mod.
    if command.player.is_some() {
        return 0;
    }
    let (Ok(commands), Ok(effects), Ok(mobs)) =
        (commands::require(), effects::require(), mobs::require())
    else {
        return 0;
    };
    // The command visitor only borrows the selected entity after this mod initializes its table.
    if entities::require().is_err() {
        moddedmc_api::info("territory probe: the entity interface is unavailable");
        return 0;
    }
    let mut visited = false;
    let mut identified = false;
    let mut dispatched = false;
    let found = commands.online_player(command, "alice", |world, player, name| {
        visited = true;
        identified = name == "alice"
            && player.as_player().is_some()
            && mobs.uuid(player).is_some_and(|uuid| uuid != [0; 16]);
        if !identified {
            return;
        }
        dispatched = match tag {
            10 | 13 | 14 => world.mob_explosion_from(player, CENTER, 4.0, false) == Some(true),
            11 => effects.mob_explosion(world, CENTER, 4.0, false, Some(player.id())),
            12 => mobs.uuid(player).is_some_and(|owner| {
                moddedmc_api::info(&format!(
                    "territory queue source={:032x}",
                    u128::from_be_bytes(owner)
                ));
                effects.queue_mob_explosion(world, JOB, CENTER, 65.0, false, owner)
            }),
            _ => false,
        };
    });
    // One unique receipt per requested case; do not split identity and dispatch
    // across two independently delivered console lines.
    moddedmc_api::info(&format!(
        "territory probe tag={tag} found={found} visited={visited} identified={identified} dispatched={dispatched}"
    ));
    i32::from(found && dispatched)
}
