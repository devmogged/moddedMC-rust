use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    scoreboard::{self, ObjectiveRows, ScoreRow, Scoreboard},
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
        reg.add_command("abi_sb_verify", "Check exact persistent score rows", 2)
    }

    fn command(&self, tag: u64, _command: Command<'_>) -> i32 {
        let board = scoreboard::require().unwrap();
        let passed = match tag {
            0 => prepare(board),
            1 => sync(board),
            2 => verify(board),
            _ => false,
        };
        moddedmc_api::info(&format!("abi scoreboard tag={tag} passed={passed}"));
        i32::from(passed)
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_scoreboard");
