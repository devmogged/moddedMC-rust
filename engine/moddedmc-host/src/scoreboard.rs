//! Native server scoreboard operations. Snapshot rows before invoking mod code.

use moddedmc_api::abi::{self, ScoreRowVisit, ScoreboardV1, Str};
use pumpkin_core::{
    server::Server,
    world::{
        World,
        scoreboard::{
            CollisionRule, NameTagVisibility, Scoreboard, ScoreboardObjective, ScoreboardTarget,
            Team,
        },
    },
};
use pumpkin_data::statistic::StatisticCategory;
use pumpkin_protocol::java::client::play::RenderType;
use pumpkin_util::text::{TextComponent, color::NamedColor};
use std::{
    collections::BTreeSet,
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
    team_exists,
    sync_team,
    set_team_member,
    remove_team,
    set_friendly_fire,
    flush,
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

unsafe extern "C" fn team_exists(name: Str) -> i32 {
    // SAFETY: the name is borrowed for the synchronous call.
    let name = unsafe { name.str() };
    let Some(server) = server().filter(|_| valid_name(name)) else {
        return abi::SCOREBOARD_UNAVAILABLE;
    };
    let board = server
        .scoreboard
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if board.get_team(name).is_some() {
        abi::SCOREBOARD_FOUND
    } else {
        abi::SCOREBOARD_MISSING
    }
}

fn team_color(color: u8) -> Option<NamedColor> {
    [
        NamedColor::Black,
        NamedColor::DarkBlue,
        NamedColor::DarkGreen,
        NamedColor::DarkAqua,
        NamedColor::DarkRed,
        NamedColor::DarkPurple,
        NamedColor::Gold,
        NamedColor::Gray,
        NamedColor::DarkGray,
        NamedColor::Blue,
        NamedColor::Green,
        NamedColor::Aqua,
        NamedColor::Red,
        NamedColor::LightPurple,
        NamedColor::Yellow,
        NamedColor::White,
    ]
    .get(usize::from(color))
    .copied()
}

fn reconcile_team(
    board: &mut Scoreboard,
    target: &impl ScoreboardTarget,
    mut definition: Team,
    players: &BTreeSet<&str>,
) {
    let name = definition.name.clone();
    if let Some(existing) = board.get_team(&name) {
        // Only the supplied metadata is owned by this operation.
        let mut team = existing.clone();
        let options = (team.options & !3) | definition.options;
        if team.display_name != definition.display_name
            || team.color != definition.color
            || team.options != options
        {
            team.display_name = definition.display_name;
            team.color = definition.color;
            team.options = options;
            board.update_team(target, team);
        }
    } else {
        definition.players.clear();
        board.add_team(target, definition);
    }
    // Non-player entities use UUID scoreboard holders. Preserve unloaded
    // entities, which are reconciled independently when they next load.
    let stale: Vec<_> = board
        .get_team(&name)
        .into_iter()
        .flat_map(|team| team.players.iter())
        .filter(|holder| {
            !players.contains(holder.as_str()) && uuid::Uuid::parse_str(holder).is_err()
        })
        .cloned()
        .collect();
    for holder in stale {
        board.remove_player_from_team(target, &name, &holder);
    }
    for &holder in players {
        if board
            .get_entity_team(holder)
            .is_none_or(|team| team.name != name)
        {
            board.add_player_to_team(target, &name, holder.to_owned());
        }
    }
}

unsafe extern "C" fn sync_team(
    name: Str,
    display: Str,
    color: u8,
    options: u8,
    players: *const Str,
    count: usize,
) -> bool {
    // SAFETY: both names and the player array are borrowed for this call.
    let (name, display) = unsafe { (name.str(), display.str()) };
    let Some(color) = team_color(color) else {
        return false;
    };
    if !valid_name(name)
        || !valid_name(display)
        || options > 3
        || count > 32_767
        || (count != 0 && players.is_null())
    {
        return false;
    }
    let players = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller supplies count initialized Str values, borrowed until return.
        unsafe { std::slice::from_raw_parts(players, count) }
    };
    let mut desired = BTreeSet::new();
    for &player in players {
        // SAFETY: each array element borrows its holder string for this call.
        let player = unsafe { player.str() };
        if !valid_name(player) || uuid::Uuid::parse_str(player).is_ok() {
            return false;
        }
        desired.insert(player);
    }
    let Some(server) = server() else { return false };
    let Some(world) = target(server) else {
        return false;
    };
    let mut board = server
        .scoreboard
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    reconcile_team(
        &mut board,
        &world,
        Team {
            name: name.to_owned(),
            display_name: TextComponent::text(display.to_owned()),
            options: options as i8,
            nametag_visibility: NameTagVisibility::Always,
            collision_rule: CollisionRule::Always,
            color,
            player_prefix: TextComponent::empty(),
            player_suffix: TextComponent::empty(),
            players: Vec::new(),
        },
        &desired,
    );
    true
}

unsafe extern "C" fn set_team_member(name: Str, holder: Str, present: bool) -> bool {
    // SAFETY: both names are borrowed for the synchronous call.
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
    let Some(team) = board.get_team(name) else {
        return !present;
    };
    let already_present = team.players.iter().any(|player| player == holder);
    if present && !already_present {
        board.add_player_to_team(&world, name, holder.to_owned());
    } else if !present && already_present {
        board.remove_player_from_team(&world, name, holder);
    }
    true
}

unsafe extern "C" fn remove_team(name: Str) -> bool {
    // SAFETY: the name is borrowed for the synchronous call.
    let name = unsafe { name.str() };
    if !valid_name(name) {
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
    if board.get_team(name).is_some() {
        board.remove_team(&world, name);
    }
    true
}

unsafe extern "C" fn flush() -> bool {
    let Some(server) = server() else { return false };
    server
        .scoreboard
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .save(&server.basic_config.get_world_path())
        .is_ok()
}

unsafe extern "C" fn set_friendly_invisibles(name: Str, enabled: bool) -> bool {
    // SAFETY: the name is borrowed for this call.
    let name = unsafe { name.str() };
    set_team_flag(name, enabled, 0x02)
}

unsafe extern "C" fn set_friendly_fire(name: Str, enabled: bool) -> bool {
    // SAFETY: the name is borrowed for this call.
    let name = unsafe { name.str() };
    set_team_flag(name, enabled, 0x01)
}

fn set_team_flag(name: &str, enabled: bool, mask: i8) -> bool {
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
    update_team_flag(&mut board, &world, name, enabled, mask)
}

fn update_team_flag(
    board: &mut Scoreboard,
    target: &impl ScoreboardTarget,
    name: &str,
    enabled: bool,
    mask: i8,
) -> bool {
    let teams = if name.is_empty() {
        board.get_teams().values().cloned().collect::<Vec<_>>()
    } else {
        let Some(team) = board.get_team(name) else {
            return false;
        };
        vec![team.clone()]
    };
    for mut team in teams {
        if (team.options & mask != 0) == enabled {
            continue;
        }
        if enabled {
            team.options |= mask;
        } else {
            team.options &= !mask;
        }
        board.update_team(target, team);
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
    fn team_reconciliation_moves_players_and_preserves_entity_holders() {
        let mut board = Scoreboard::new();
        let definition = Team {
            name: "red".into(),
            display_name: TextComponent::text("Red"),
            options: 2,
            nametag_visibility: NameTagVisibility::Always,
            collision_rule: CollisionRule::Always,
            color: NamedColor::Red,
            player_prefix: TextComponent::empty(),
            player_suffix: TextComponent::empty(),
            players: Vec::new(),
        };
        let mut other = definition.clone();
        other.name = "blue".into();
        other.players.push("Joining".into());
        board.add_team(&NoTarget, other);
        reconcile_team(
            &mut board,
            &NoTarget,
            definition.clone(),
            &BTreeSet::from(["Leaving"]),
        );
        let entity = "00010203-0405-0607-0809-0a0b0c0d0e0f";
        board.add_player_to_team(&NoTarget, "red", entity.into());
        let mut changed = definition;
        changed.color = NamedColor::Gold;
        changed.options = 1;
        let desired = BTreeSet::from(["Joining", "Offline"]);
        reconcile_team(&mut board, &NoTarget, changed.clone(), &desired);
        reconcile_team(&mut board, &NoTarget, changed, &desired);
        assert_eq!(
            board
                .get_entity_team("Leaving")
                .map(|team| team.name.as_str()),
            None
        );
        assert_eq!(
            board
                .get_entity_team("Joining")
                .map(|team| team.name.as_str()),
            Some("red")
        );
        assert_eq!(
            board
                .get_entity_team("Offline")
                .map(|team| team.name.as_str()),
            Some("red")
        );
        assert_eq!(
            board.get_entity_team(entity).map(|team| team.name.as_str()),
            Some("red")
        );
        assert_eq!(
            board
                .get_team("red")
                .map(|team| (team.players.len(), team.color, team.options)),
            Some((3, NamedColor::Gold, 1))
        );
        assert_eq!(
            board.get_team("blue").map(|team| team.players.len()),
            Some(0)
        );
    }

    #[test]
    fn global_team_flags_preserve_other_options_and_members() {
        let mut board = Scoreboard::new();
        for (name, options) in [("red", 2), ("blue", 4)] {
            board.add_team(
                &NoTarget,
                Team {
                    name: name.into(),
                    display_name: TextComponent::text(name),
                    options,
                    nametag_visibility: NameTagVisibility::Always,
                    collision_rule: CollisionRule::Always,
                    color: NamedColor::Red,
                    player_prefix: TextComponent::empty(),
                    player_suffix: TextComponent::empty(),
                    players: vec![format!("{name}Player")],
                },
            );
        }
        assert!(update_team_flag(&mut board, &NoTarget, "", true, 1));
        assert!(update_team_flag(&mut board, &NoTarget, "red", false, 2));
        assert!(!update_team_flag(
            &mut board, &NoTarget, "missing", false, 1
        ));
        assert_eq!(
            board
                .get_team("red")
                .map(|team| (team.options, team.players.len())),
            Some((1, 1))
        );
        assert_eq!(
            board
                .get_team("blue")
                .map(|team| (team.options, team.players.len())),
            Some((5, 1))
        );
        assert!(update_team_flag(&mut board, &NoTarget, "", false, 1));
        assert_eq!(board.get_team("blue").map(|team| team.options), Some(4));
    }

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
