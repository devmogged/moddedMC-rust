//! Native server scoreboard operations. Snapshot rows before invoking mod code.

use moddedmc_api::abi::{self, ScoreRowVisit, ScoreboardV1, Str};
use pumpkin_core::{
    server::Server,
    world::{
        World,
        scoreboard::{Scoreboard, ScoreboardObjective},
    },
};
use pumpkin_data::statistic::StatisticCategory;
use pumpkin_protocol::java::client::play::RenderType;
use pumpkin_util::text::TextComponent;
use std::{
    ffi::c_void,
    sync::{Arc, PoisonError},
};

pub static TABLE: ScoreboardV1 = ScoreboardV1 {
    size: size_of::<ScoreboardV1>(),
    rows,
    ensure_dummy,
    set_dummy_score,
    online_statistics,
    set_friendly_invisibles,
};

fn server() -> Option<&'static Server> {
    let server = crate::native::SERVER.get()?;
    (!server.stop_token.is_cancelled()).then_some(server.as_ref())
}

fn target(server: &Server) -> Option<Arc<World>> {
    server
        .worlds
        .load()
        .iter()
        .find(|world| Arc::ptr_eq(&world.scoreboard, &server.scoreboard))
        .cloned()
}

// Vanilla strings are sent via the protocol's bounded string codec.
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32_767 && !name.chars().any(char::is_control)
}

unsafe extern "C" fn set_friendly_invisibles(name: Str, enabled: bool) -> bool {
    // SAFETY: the name is borrowed for this call.
    let name = unsafe { name.str() };
    if !name.is_empty() && !valid_name(name) {
        return false;
    }
    let Some(server) = server() else {
        return false;
    };
    let Some(world) = target(server) else {
        return false;
    };
    let mut board = server
        .scoreboard
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let teams = if name.is_empty() {
        board.get_teams().values().cloned().collect::<Vec<_>>()
    } else {
        let Some(team) = board.get_team(name) else {
            return false;
        };
        vec![team.clone()]
    };
    for mut team in teams {
        if team.can_see_friendly_invisibles() == enabled {
            continue;
        }
        if enabled {
            team.options |= 0x02;
        } else {
            team.options &= !0x02;
        }
        board.update_team(&world, team);
    }
    true
}

fn snapshot(board: &Scoreboard, name: &str) -> Option<Vec<(String, i32)>> {
    board.get_objective(name)?;
    let mut rows: Vec<_> = board
        .get_scores_for_objective(name)
        .into_iter()
        .flat_map(|scores| scores.values())
        .map(|score| (score.entity_name.clone(), score.value.0))
        .collect();
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Some(rows)
}

fn visit_snapshot(rows: &[(String, i32)], ctx: *mut c_void, visit: ScoreRowVisit) {
    for (name, value) in rows {
        // SAFETY: the host borrows the name only for this synchronous visitor.
        unsafe { visit(ctx, Str::from(name.as_str()), *value) };
    }
}

unsafe extern "C" fn rows(name: Str, ctx: *mut c_void, visit: ScoreRowVisit) -> i32 {
    // SAFETY: the caller keeps the name and visitor context live for this call.
    let name = unsafe { name.str() };
    let Some(server) = server().filter(|_| valid_name(name)) else {
        return abi::SCOREBOARD_UNAVAILABLE;
    };
    let result = {
        let board = server
            .scoreboard
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        snapshot(&board, name)
    };
    let Some(rows) = result else {
        return abi::SCOREBOARD_MISSING;
    };
    visit_snapshot(&rows, ctx, visit);
    abi::SCOREBOARD_FOUND
}

fn dummy(board: &Scoreboard, name: &str) -> bool {
    board
        .get_objective(name)
        .is_some_and(|objective| objective.criterion == "dummy")
}

unsafe extern "C" fn ensure_dummy(name: Str, display: Str) -> bool {
    // SAFETY: both strings are borrowed by the caller until this call returns.
    let (name, display) = unsafe { (name.str(), display.str()) };
    if !valid_name(name) || display.len() > 32_767 {
        return false;
    }
    let Some(server) = server() else { return false };
    let Some(world) = target(server) else {
        return false;
    };
    let mut board = server
        .scoreboard
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if board.get_objective(name).is_some() {
        return dummy(&board, name);
    }
    board.add_objective(
        &world,
        ScoreboardObjective::new(
            name,
            TextComponent::text(display.to_owned()),
            RenderType::Integer,
            None,
            "dummy",
        ),
    );
    true
}

unsafe extern "C" fn set_dummy_score(name: Str, holder: Str, value: i32) -> bool {
    // SAFETY: both strings are borrowed by the caller until this call returns.
    let (name, holder) = unsafe { (name.str(), holder.str()) };
    if !valid_name(name) || !valid_name(holder) {
        return false;
    }
    let Some(server) = server() else { return false };
    let Some(world) = target(server) else {
        return false;
    };
    let mut board = server
        .scoreboard
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if !dummy(&board, name) {
        return false;
    }
    if board.get_score_value(holder, name) != Some(value) {
        board.set_score_value(&world, holder, name, value);
    }
    true
}

unsafe extern "C" fn online_statistics(
    category: Str,
    stat: Str,
    ctx: *mut c_void,
    visit: ScoreRowVisit,
) -> bool {
    // SAFETY: both strings are borrowed by the caller until this call returns.
    let (Some(server), Some(category), stat) = (
        server(),
        StatisticCategory::from_registry_key(unsafe { category.str() }),
        unsafe { stat.str() },
    ) else {
        return false;
    };
    let Some(id) = crate::mobs::stat_id(category, stat) else {
        return false;
    };
    let mut rows: Vec<_> = server
        .get_all_players()
        .iter()
        .map(|player| {
            (
                player.gameprofile.name.clone(),
                player.get_stat(category, id),
            )
        })
        .collect();
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    visit_snapshot(&rows, ctx, visit);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_core::world::scoreboard::NoTarget;

    #[test]
    fn snapshots_distinguish_missing_and_empty_and_keep_offline_rows() {
        let mut board = Scoreboard::new();
        assert_eq!(snapshot(&board, "test"), None);
        board.add_objective(
            &NoTarget,
            ScoreboardObjective::new(
                "test",
                TextComponent::text("test"),
                RenderType::Integer,
                None,
                "dummy",
            ),
        );
        assert_eq!(snapshot(&board, "test"), Some(vec![]));
        board.set_score_value(&NoTarget, "Zulu", "test", -7);
        board.set_score_value(&NoTarget, "Alpha", "test", 0);
        assert_eq!(
            snapshot(&board, "test"),
            Some(vec![("Alpha".to_owned(), 0), ("Zulu".to_owned(), -7)])
        );
    }
}
