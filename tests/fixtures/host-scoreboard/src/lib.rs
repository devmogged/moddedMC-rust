use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry, commands,
    scoreboard::{self, ObjectiveRows, ScoreRow, Scoreboard, TeamLookup},
};

const OBJECTIVE: &str = "abi_deaths";
const EMPTY: &str = "abi_empty";
const GUARDED: &str = "abi_guard";

fn contains(rows: &[ScoreRow], holder: &str, value: i32) -> bool {
    rows.iter()
        .any(|row| row.holder == holder && row.value == value)
}

fn prepare(board: Scoreboard) -> bool {
    board.rows(OBJECTIVE) == ObjectiveRows::Missing
        && board.rows(EMPTY) == ObjectiveRows::Missing
        && board.ensure_dummy(OBJECTIVE, "Native deaths")
        && board.ensure_dummy(EMPTY, "Empty")
        && board.rows(OBJECTIVE) == ObjectiveRows::Found(vec![])
        && board.rows(EMPTY) == ObjectiveRows::Found(vec![])
        && !board.ensure_dummy(GUARDED, "Must not replace")
        && !board.set_dummy_score(GUARDED, "Blocked", 99)
        && !board.set_dummy_score("missing", "Blocked", 99)
        && board.rows(GUARDED) == ObjectiveRows::Found(vec![])
        && board
            .online_statistics("minecraft:custom", "minecraft:unknown_stat")
            .is_none()
        && board.set_dummy_score(OBJECTIVE, "Offline", -7)
        && board.set_dummy_score(OBJECTIVE, "Zero", 0)
        && board.ensure_dummy(OBJECTIVE, "Must not rename")
}

fn sync(board: Scoreboard) -> bool {
    let Some(rows) = board.online_statistics("minecraft:custom", "minecraft:deaths") else {
        return false;
    };
    let mut report = format!("abi scoreboard sync online={}", rows.len());
    for row in &rows {
        if !board.set_dummy_score(OBJECTIVE, &row.holder, row.value) {
            return false;
        }
        use std::fmt::Write as _;
        let _ = write!(report, " {}={}", row.holder, row.value);
    }
    moddedmc_api::info(&format!("{report} passed=true"));
    true
}

fn verify(board: Scoreboard) -> bool {
    let ObjectiveRows::Found(rows) = board.rows(OBJECTIVE) else {
        return false;
    };
    for row in &rows {
        moddedmc_api::info(&format!("abi scoreboard row {}={}", row.holder, row.value));
    }
    rows.windows(2).all(|pair| pair[0].holder < pair[1].holder)
        && rows.len() == 5
        && contains(&rows, "Offline", -7)
        && contains(&rows, "Zero", 0)
        && contains(&rows, "Vanilla", 12)
        && contains(&rows, "CrossDim", 4)
        && (contains(&rows, "tester", 1) || contains(&rows, "TestClient", 1))
        && board.rows(EMPTY) == ObjectiveRows::Found(vec![])
        && board.rows("missing") == ObjectiveRows::Missing
        && !board.ensure_dummy(GUARDED, "Must not replace")
        && !board.set_dummy_score(GUARDED, "Blocked", 99)
        && board.rows(GUARDED) == ObjectiveRows::Found(vec![])
}

fn verify_team(board: Scoreboard, command: &Command<'_>, expected: Option<&str>) -> bool {
    if board.require_team_lookup().is_err() {
        return false;
    }
    let Some(uuid) = commands::require()
        .ok()
        .and_then(|commands| commands.cached_player_uuid(command, "tester"))
    else {
        return false;
    };
    let expected = expected.map_or(TeamLookup::Missing, |team| TeamLookup::Found(team.into()));
    board.holder_team("tester") == expected
        && board.player_team(uuid) == expected
        && board.holder_team("OfflineHolder") == TeamLookup::Found("abi_red".into())
        && board.holder_team("offlineholder") == TeamLookup::Missing
        && board.holder_team("NeverJoined") == TeamLookup::Missing
        && board.holder_team("") == TeamLookup::Unavailable
        && board.player_team([0; 16]) == TeamLookup::Unavailable
}

struct Fixture;
impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        scoreboard::require()?;
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command(
            "abi_sb_prepare",
            "Create and check scoreboard objectives",
            0,
        )?;
        reg.add_command("abi_sb_sync", "Copy online death statistics", 1)?;
        reg.add_command("abi_sb_verify", "Check exact persistent score rows", 2)?;
        reg.add_command("abi_sb_team_red", "Check native red team lookup", 3)?;
        reg.add_command("abi_sb_team_blue", "Check native blue team lookup", 4)?;
        reg.add_command("abi_sb_team_none", "Check absent native team", 5)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let board = scoreboard::require().unwrap();
        let passed = match tag {
            0 => prepare(board),
            1 => sync(board),
            2 => verify(board),
            3 => verify_team(board, &command, Some("abi_red")),
            4 => verify_team(board, &command, Some("abi_blue")),
            5 => verify_team(board, &command, None),
            _ => false,
        };
        moddedmc_api::info(&format!("abi scoreboard tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_scoreboard");
