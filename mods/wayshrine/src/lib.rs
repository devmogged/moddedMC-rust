//! `wayshrine:shrine`: a Waystones-style hand port. Using a shrine discovers it
//! for that player and opens a menu of every other shrine they have discovered;
//! picking one teleports them there. `/wayshrine` gives one.
//!
//! Shrines and discoveries live in `shrines.txt` in the mod's data folder.
//! Block state stays empty: the shrine list is world-wide, not per block.

mod shrines;

use std::{
    collections::{HashMap, HashSet, hash_map::RandomState},
    hash::BuildHasher,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use moddedmc_api::{
    Block, BlockDef, BlockEntityDef, Command, Menu, MenuButton, Mod, Player, Pos, Position,
    RegistrationError, Registry, UseResult,
};
use shrines::{Shrine, Shrines, Site};

const BLOCK_ID: &str = "wayshrine:shrine";
const STATE_VERSION: u32 = 1;
const GO_PREFIX: &str = "wayshrine:go/";
const MENU_LIFETIME: Duration = Duration::from_secs(30);
const REACH_SQUARED: f64 = 36.0;

static SHRINES: LazyLock<Mutex<Shrines>> = LazyLock::new(Mutex::default);
static TRAVEL_MENUS: LazyLock<Mutex<HashMap<String, TravelMenu>>> = LazyLock::new(Mutex::default);

struct TravelMenu {
    origin: Site,
    token: u64,
    expires: Instant,
    destinations: HashSet<String>,
}

impl TravelMenu {
    fn new(origin: Site, known: &[Shrine], now: Instant) -> Self {
        Self {
            origin,
            token: RandomState::new().hash_one(0_u8),
            expires: now + MENU_LIFETIME,
            destinations: known.iter().map(|shrine| shrine.site.key()).collect(),
        }
    }
}

fn near(origin: &Site, dimension: &str, pos: Position) -> bool {
    origin.dimension == dimension
        && (pos.x - f64::from(origin.x) - 0.5).powi(2)
            + (pos.y - f64::from(origin.y) - 0.5).powi(2)
            + (pos.z - f64::from(origin.z) - 0.5).powi(2)
            <= REACH_SQUARED
}

/// Take a matching menu once. A stale token must not consume a newer menu.
fn take_menu(
    menus: &mut HashMap<String, TravelMenu>,
    player: &str,
    token: u64,
    key: &str,
    dimension: &str,
    pos: Position,
    now: Instant,
) -> Option<Site> {
    if menus.get(player)?.token != token {
        return None;
    }
    let menu = menus.remove(player)?;
    (now < menu.expires && near(&menu.origin, dimension, pos) && menu.destinations.contains(key))
        .then_some(menu.origin)
}

fn site(dimension: &str, pos: Pos) -> Site {
    Site {
        dimension: dimension.to_owned(),
        x: pos.x,
        y: pos.y,
        z: pos.z,
    }
}

/// Runs `f` on the shrine list and saves it if `f` returns true.
fn update(f: impl FnOnce(&mut Shrines) -> bool) {
    let mut shrines = SHRINES.lock().unwrap_or_else(PoisonError::into_inner);
    if !f(&mut shrines) {
        return;
    }
    let path = moddedmc_api::data_dir().join("shrines.txt");
    if let Err(error) = shrines.write_file(&path) {
        moddedmc_api::error(&format!(
            "wayshrine: could not save {}: {error}",
            path.display()
        ));
    }
}

fn with_shrines<R>(f: impl FnOnce(&Shrines) -> R) -> R {
    f(&SHRINES.lock().unwrap_or_else(PoisonError::into_inner))
}

fn menu(here_name: &str, known: &[Shrine], token: u64) -> Menu {
    Menu {
        title: "Wayshrines".into(),
        body: format!("You are at {here_name}. Choose a destination."),
        buttons: known
            .iter()
            .map(|s| MenuButton {
                label: s.name.clone(),
                tooltip: format!(
                    "{} {} {} in {}",
                    s.site.x, s.site.y, s.site.z, s.site.dimension
                ),
                // A resource location allows one ':', so the dimension's own ':' becomes '/'.
                action: format!(
                    "{GO_PREFIX}{token:016x}/{}",
                    s.site.key().replacen(':', "/", 1)
                ),
            })
            .collect(),
    }
}

const fn message(text: String) -> UseResult {
    UseResult {
        state: None,
        message: Some(text),
    }
}

struct Wayshrine;

impl Mod for Wayshrine {
    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let path = moddedmc_api::data_dir().join("shrines.txt");
        let saved = Shrines::read_file(&path).map_err(|error| {
            moddedmc_api::error(&format!(
                "wayshrine: could not load {}: {error}",
                path.display()
            ));
            RegistrationError::InvalidDefinition
        })?;
        *SHRINES.lock().unwrap_or_else(PoisonError::into_inner) = saved;
        registry.add_block_entity(BlockEntityDef {
            id: BLOCK_ID.into(),
            state_version: STATE_VERSION,
            initial_state: vec![],
            tick_interval: None,
        })?;
        registry.add_block(BlockDef {
            id: BLOCK_ID.into(),
            display_name: "Wayshrine".into(),
            stand_in: "minecraft:barrel".into(),
            block_entity: BLOCK_ID.into(),
        })?;
        registry.add_command("wayshrine", "Give yourself a wayshrine", 0)
    }

    fn place_block(&self, block: Block<'_>) -> Option<Vec<u8>> {
        let here = site(block.dimension, block.pos);
        let owner = block
            .player
            .map_or_else(String::new, |p| p.name().to_owned());
        update(|s| {
            let name = s.add(here.clone(), owner);
            moddedmc_api::info(&format!("wayshrine: placed {name} at {}", here.key()));
            true
        });
        None
    }

    fn break_block(&self, block: Block<'_>) {
        let here = site(block.dimension, block.pos);
        update(|s| s.remove(&here));
        let key = here.key();
        TRAVEL_MENUS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, menu| menu.origin != here && !menu.destinations.contains(&key));
    }

    fn use_block(&self, block: Block<'_>) -> UseResult {
        let here = site(block.dimension, block.pos);
        let Some(player) = block.player else {
            return UseResult::default();
        };
        let player_name = player.name();
        TRAVEL_MENUS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(player_name);
        if !near(&here, player.dimension(), player.position()) {
            return UseResult::default();
        }
        let mut newly = false;
        update(|s| {
            newly = s.discover(player_name, &here);
            newly
        });
        let (known, name) = with_shrines(|s| {
            (
                s.known_by(player_name, &here),
                s.get(&here).map(|s| s.name.clone()),
            )
        });
        let Some(name) = name else {
            // Placed before the mod saw it (e.g. data file lost): nothing to offer.
            return message("This wayshrine is not attuned.".into());
        };
        if known.is_empty() {
            return message(if newly {
                format!("Discovered {name}. Discover another shrine to travel.")
            } else {
                format!("{name}: you know no other shrines.")
            });
        }
        let now = Instant::now();
        let session = TravelMenu::new(here, &known, now);
        let token = session.token;
        {
            let mut menus = TRAVEL_MENUS.lock().unwrap_or_else(PoisonError::into_inner);
            menus.retain(|_, menu| now < menu.expires);
            menus.insert(player_name.to_owned(), session);
        }
        player.show_menu(&menu(&name, &known, token));
        message(if newly {
            format!("Discovered {name}.")
        } else {
            name
        })
    }

    /// Only a one-time choice from a recent shrine interaction can start travel.
    fn menu_click(&self, player: Player<'_>, action: &str) {
        let Some(path) = action.strip_prefix(GO_PREFIX) else {
            return;
        };
        let player_name = player.name();
        let authorized = path.split_once('/').and_then(|(token, path)| {
            let token = u64::from_str_radix(token, 16).ok()?;
            let key = path.replacen('/', ":", 1);
            let origin = take_menu(
                &mut TRAVEL_MENUS.lock().unwrap_or_else(PoisonError::into_inner),
                player_name,
                token,
                &key,
                player.dimension(),
                player.position(),
                Instant::now(),
            )?;
            // Both shrines must still exist and be discovered by this player.
            with_shrines(|s| {
                s.travel_target(player_name, &origin.key())?;
                s.travel_target(player_name, &key)
            })
        });
        let Some(target) = authorized else {
            moddedmc_api::warn(&format!(
                "wayshrine: {player_name} asked for travel without a valid shrine menu"
            ));
            return;
        };
        let site = &target.site;
        if player.teleport(
            &site.dimension,
            f64::from(site.x) + 0.5,
            f64::from(site.y) + 1.0,
            f64::from(site.z) + 0.5,
            None,
        ) {
            moddedmc_api::info(&format!(
                "wayshrine: {player_name} travelled to {}",
                target.name
            ));
        }
    }

    fn command(&self, _tag: u64, command: Command<'_>) -> i32 {
        command
            .player
            .map_or(0, |p| i32::from(p.give_block(BLOCK_ID)))
    }
}

moddedmc_api::export_mod!(Wayshrine);

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32) -> Site {
        site("minecraft:overworld", Pos { x, y: 64, z: 0 })
    }

    #[test]
    fn travel_requires_matching_recent_nearby_menu() {
        let now = Instant::now();
        let origin = at(0);
        let destination = at(100);
        let known = [Shrine {
            site: destination.clone(),
            name: "B".into(),
        }];
        let key = destination.key();
        let pos = Position {
            x: 0.5,
            y: 65.0,
            z: 0.5,
            ..Position::default()
        };
        let open = || {
            let menu = TravelMenu::new(origin.clone(), &known, now);
            let token = menu.token;
            (HashMap::from([("alice".to_owned(), menu)]), token)
        };
        let (mut menus, token) = open();
        assert!(take_menu(&mut menus, "bob", token, &key, &origin.dimension, pos, now).is_none());
        assert!(
            take_menu(
                &mut menus,
                "alice",
                token ^ 1,
                &key,
                &origin.dimension,
                pos,
                now
            )
            .is_none()
        );
        assert_eq!(
            take_menu(
                &mut menus,
                "alice",
                token,
                &key,
                &origin.dimension,
                pos,
                now
            ),
            Some(origin.clone())
        );
        assert!(
            take_menu(
                &mut menus,
                "alice",
                token,
                &key,
                &origin.dimension,
                pos,
                now
            )
            .is_none()
        );

        let (mut menus, token) = open();
        assert!(
            take_menu(
                &mut menus,
                "alice",
                token,
                &key,
                &origin.dimension,
                Position { x: 50.0, ..pos },
                now
            )
            .is_none()
        );
        let (mut menus, token) = open();
        assert!(
            take_menu(
                &mut menus,
                "alice",
                token,
                &key,
                "minecraft:the_nether",
                pos,
                now
            )
            .is_none()
        );
        let (mut menus, token) = open();
        assert!(
            take_menu(
                &mut menus,
                "alice",
                token,
                &key,
                &origin.dimension,
                pos,
                now + MENU_LIFETIME
            )
            .is_none()
        );
        let (mut menus, token) = open();
        assert!(
            take_menu(
                &mut menus,
                "alice",
                token,
                &origin.key(),
                &origin.dimension,
                pos,
                now
            )
            .is_none()
        );
    }
}
