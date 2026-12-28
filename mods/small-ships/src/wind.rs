use crate::config::{self, Config};
use moddedmc_api::{
    Command, InterfaceUnavailable, RegistrationError, Registry,
    commands::{self, Argument, Branch, Node},
    content::World,
    saved_data::{self, Key, SavedData},
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Wind {
    pub direction: f64,
    pub strength: f64,
}

impl Wind {
    pub const CALM: Self = Self {
        direction: 0.,
        strength: 0.,
    };

    pub fn sail_factor(self, kind: usize, yaw: f64, sail: u8) -> f64 {
        // Head, side and tail multipliers from the seven released hull classes.
        let profiles = [
            [0.30, 1.10, 1.50],
            [0.25, 1.20, 1.40],
            [0.70, 1.40, 1.00],
            [0.60, 1.20, 1.00],
            [0.30, 1.10, 1.40],
            [1.10, 1.15, 0.80],
            [0.00, 0.80, 1.50],
        ];
        1. + (profiles[kind][self.zone(yaw)] - 1.) * self.strength * f64::from(sail) / 4.
    }

    pub(crate) fn show(
        self,
        effects: moddedmc_api::effects::Effects,
        rider: moddedmc_api::entities::Entity<'_>,
        origin: [f64; 3],
    ) {
        if self.strength < 0.15 {
            return;
        }
        let (sin, cos) = self.direction.to_radians().sin_cos();
        let speed = 0.075 + 0.2 * self.strength;
        let velocity = [-sin * speed, 0., cos * speed];
        let mut random = rand::rng();
        for _ in 0..(3. * self.strength).ceil() as u8 {
            let at = [
                origin[0] + random.random_range(-64. ..64.),
                origin[1].floor() + 3.02,
                origin[2] + random.random_range(-64. ..64.),
            ];
            effects.private_custom_particle(rider, "smallships:wind_line", at, velocity);
        }
    }

    fn zone(self, yaw: f64) -> usize {
        let angle = wrap(self.direction - yaw).abs();
        if angle <= 45. {
            2
        } else if angle >= 135. {
            0
        } else {
            1
        }
    }

    pub(crate) fn helm_message(self, yaw: f32) -> String {
        if self.strength < 0.15 {
            return "Calm wind".into();
        }
        let relative = ["Headwind", "Crosswind", "Tailwind"][self.zone(f64::from(yaw))];
        // The release stores the direction the wind moves toward in entity yaw.
        let from_north = self.direction.rem_euclid(360.);
        let sector = ((from_north + 22.5) / 45.) as usize % 8;
        let source = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"][sector];
        format!("{relative} from {source} · {:.0}%", self.strength * 100.)
    }

    fn valid(self) -> bool {
        self.direction.is_finite()
            && (-180. ..180.).contains(&self.direction)
            && (0. ..=1.).contains(&self.strength)
    }
}

fn wrap(degrees: f64) -> f64 {
    (degrees + 180.).rem_euclid(360.) - 180.
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct State {
    current: Wind,
    target: Wind,
    transition: u32,
    next_change: u32,
}

impl Default for State {
    fn default() -> Self {
        let wind = Wind {
            direction: 0.,
            strength: 0.5,
        };
        Self {
            current: wind,
            target: wind,
            transition: 0,
            next_change: 100,
        }
    }
}

impl State {
    fn valid(&self) -> bool {
        self.current.valid()
            && self.target.valid()
            && self.transition <= i32::MAX as u32
            && self.next_change <= i32::MAX as u32
    }

    fn tick(&mut self, c: &Config, rain: bool, thunder: bool, rng: &mut impl Rng) {
        if !c.wind_enable {
            return;
        }
        if self.transition > 0 {
            let fraction = 1. / f64::from(self.transition);
            self.current.direction = wrap(
                self.current.direction
                    + wrap(self.target.direction - self.current.direction) * fraction,
            );
            self.current.strength += (self.target.strength - self.current.strength) * fraction;
            self.transition -= 1;
        }
        self.next_change = self.next_change.saturating_sub(1);
        if self.next_change == 0 {
            let span = if rng.random::<f64>() < 0.1 {
                360.
            } else {
                180.
            };
            self.target.direction =
                wrap(self.current.direction + (rng.random::<f64>() - 0.5) * span);
            let floor = if thunder {
                c.wind_storm_min_strength
            } else if rain {
                c.wind_rain_min_strength
            } else {
                0.
            };
            self.target.strength = ((rng.random::<f64>() + rng.random::<f64>()) * 0.5).max(floor);
            self.transition = c.wind_transition_time * 20;
            if self.transition == 0 {
                self.current = self.target;
            }
            let min = c.wind_change_interval_min * 20;
            let max = c.wind_change_interval_max * 20;
            self.next_change = min + rng.random_range(0..(max - min).max(1));
        }
    }
}

static DATA: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
// Save-global data is shared across dimensions; cache parsed states and flush on change
// or every FLUSH_INTERVAL ticks to avoid 60x/sec JSON round-trips across all dimensions.
const FLUSH_INTERVAL: u32 = 20;

struct WindCache {
    states: Option<States>,
    worlds: Vec<usize>,
    dirty_ticks: u32,
}

impl WindCache {
    const fn new() -> Self {
        Self {
            states: None,
            worlds: Vec::new(),
            dirty_ticks: 0,
        }
    }

    fn load(&mut self, world: World<'_>, data: SavedData, key: Key) -> Option<&mut States> {
        let id = world.id();
        if self.states.is_none() || !self.worlds.contains(&id) {
            let states = read(world, data, key)?;
            self.states = Some(states);
            if self.worlds.len() >= 16 {
                self.worlds.clear();
            }
            self.worlds.push(id);
            self.dirty_ticks = 0;
        }
        self.states.as_mut()
    }
}

static CACHE: Mutex<WindCache> = Mutex::new(WindCache::new());

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = DATA.set(saved_data::require()?);
    commands::require()?.require_branches()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let data = DATA.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(data.register(reg, "wind")?);
    commands::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_branches(
            reg,
            "smallships",
            "Small Ships wind",
            0,
            &[
                Branch {
                    op_level: 0,
                    node: Node {
                        parent: None,
                        name: "wind",
                        argument: Argument::Literal,
                        tag: Some(0),
                    },
                },
                Branch {
                    op_level: 0,
                    node: Node {
                        parent: Some(0),
                        name: "info",
                        argument: Argument::Literal,
                        tag: Some(0),
                    },
                },
                Branch {
                    op_level: 2,
                    node: Node {
                        parent: Some(0),
                        name: "setDirection",
                        argument: Argument::Literal,
                        tag: None,
                    },
                },
                Branch {
                    op_level: 0,
                    node: Node {
                        parent: Some(2),
                        name: "degrees",
                        argument: Argument::Float { min: 0., max: 360. },
                        tag: Some(1),
                    },
                },
                Branch {
                    op_level: 2,
                    node: Node {
                        parent: Some(0),
                        name: "setStrength",
                        argument: Argument::Literal,
                        tag: None,
                    },
                },
                Branch {
                    op_level: 0,
                    node: Node {
                        parent: Some(4),
                        name: "strength",
                        argument: Argument::Float { min: 0., max: 1. },
                        tag: Some(2),
                    },
                },
            ],
        )
}

pub fn command(tag: u64, command: &Command<'_>) -> i32 {
    let Some(api) = crate::API.get() else {
        return 0;
    };
    let Some(world) = api.content.command_world(command) else {
        return 0;
    };
    if tag == 0 {
        let wind = current(world);
        command.reply(&format!(
            "Wind: {:.0} degrees, strength {:.2}",
            (wind.direction + 180.).rem_euclid(360.),
            wind.strength
        ));
        return 1;
    }
    let Ok(cmds) = commands::require() else {
        return 0;
    };
    let name = match tag {
        1 => "degrees",
        2 => "strength",
        _ => return 0,
    };
    let Some(value) = cmds.float(command, name).map(f64::from) else {
        return 0;
    };
    let (Some(data), Some(key), Some(dim)) = (DATA.get(), KEY.get(), world.dimension_id()) else {
        return 0;
    };
    let mut cache = CACHE.lock().unwrap();
    let Some(states) = cache.load(world, *data, *key) else {
        return 0;
    };
    if !apply_manual_target(states, dim, tag == 1, value, |bytes| {
        data.write(&world, *key, bytes)
    }) {
        return 0;
    }
    cache.dirty_ticks = 0;
    command.reply(&format!("Wind {name} set to {value:.2}"));
    1
}

type States = BTreeMap<String, State>;

// A refused write must leave the live cache untouched, including absent dimensions.
fn apply_manual_target(
    states: &mut States,
    dim: &str,
    direction: bool,
    value: f64,
    write: impl FnOnce(&[u8]) -> bool,
) -> bool {
    let mut proposed = states.clone();
    let state = proposed.entry(dim.to_owned()).or_default();
    if direction {
        state.target.direction = wrap(value - 180.);
    } else {
        state.target.strength = value;
    }
    state.transition = 40;
    let Ok(bytes) = serde_json::to_vec(&proposed) else {
        return false;
    };
    if !write(&bytes) {
        return false;
    }
    *states = proposed;
    true
}

fn read(world: World<'_>, data: SavedData, key: Key) -> Option<States> {
    match data.read(&world, key) {
        None => Some(States::new()),
        Some(bytes) => {
            let states: States = serde_json::from_slice(&bytes).ok()?;
            states.values().all(State::valid).then_some(states)
        }
    }
}

pub fn current(world: World<'_>) -> Wind {
    if !config::get().wind_enable {
        return Wind::CALM;
    }
    let (Some(data), Some(key), Some(dim)) = (DATA.get(), KEY.get(), world.dimension_id()) else {
        return Wind::CALM;
    };
    let mut cache = CACHE.lock().unwrap();
    cache.load(world, *data, *key).map_or(Wind::CALM, |states| {
        states
            .get(dim)
            .map_or_else(|| State::default().current, |s| s.current)
    })
}

pub fn tick(world: World<'_>) {
    let c = config::get();
    if !c.wind_enable {
        return;
    }
    let (Some(data), Some(key), Some(dim)) = (DATA.get(), KEY.get(), world.dimension_id()) else {
        return;
    };
    let mut cache = CACHE.lock().unwrap();
    let Some(states) = cache.load(world, *data, *key) else {
        return;
    };
    let weather = world.weather_state().unwrap_or_default();
    let state = if let Some(existing) = states.get_mut(dim) {
        existing
    } else {
        states.entry(dim.to_owned()).or_default()
    };
    let before_current = state.current;
    let before_target = state.target;
    state.tick(&c, weather.raining, weather.thundering, &mut rand::rng());
    let wind_changed = state.current != before_current || state.target != before_target;
    cache.dirty_ticks = cache.dirty_ticks.saturating_add(1);
    if wind_changed || cache.dirty_ticks >= FLUSH_INTERVAL {
        if let Some(states) = cache.states.as_ref()
            && let Ok(bytes) = serde_json::to_vec(states)
        {
            data.write(&world, *key, &bytes);
        }
        cache.dirty_ticks = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, State, States, Wind, apply_manual_target};
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn zero_transition_applies_new_wind_on_the_scheduling_tick() {
        let config = Config {
            wind_transition_time: 0,
            wind_storm_min_strength: 1.,
            ..Config::default()
        };
        let mut rng = StdRng::seed_from_u64(7);
        let mut state = State {
            next_change: 1,
            ..State::default()
        };
        let before = state.current;

        state.tick(&config, true, true, &mut rng);

        assert_ne!(state.target, before);
        assert_eq!(state.current, state.target);
        assert_eq!(state.transition, 0);
    }

    #[test]
    fn positive_transition_still_interpolates_after_the_scheduling_tick() {
        let config = Config {
            wind_transition_time: 1,
            wind_storm_min_strength: 1.,
            ..Config::default()
        };
        let mut rng = StdRng::seed_from_u64(7);
        let mut state = State {
            next_change: 1,
            ..State::default()
        };
        let before = state.current;

        state.tick(&config, true, true, &mut rng);
        assert_ne!(state.target, before);
        assert_eq!(state.current, before);
        assert_eq!(state.transition, 20);

        state.tick(&config, true, true, &mut rng);
        assert!(state.current.strength > before.strength);
        assert!(state.current.strength < state.target.strength);
        assert_eq!(state.transition, 19);
    }

    #[test]
    fn disabled_wind_does_not_schedule_a_new_target() {
        let config = Config {
            wind_enable: false,
            wind_transition_time: 0,
            ..Config::default()
        };
        let mut rng = StdRng::seed_from_u64(7);
        let mut state = State {
            next_change: 1,
            ..State::default()
        };
        let before = state.current;

        state.tick(&config, true, true, &mut rng);

        assert_eq!(state.current, before);
        assert_eq!(state.target, before);
        assert_eq!(state.transition, 0);
        assert_eq!(state.next_change, 1);
    }

    #[test]
    fn refused_manual_wind_write_keeps_all_cached_dimensions() -> Result<(), serde_json::Error> {
        let mut states = States::from([
            (
                "minecraft:overworld".into(),
                State {
                    current: Wind {
                        direction: 15.,
                        strength: 0.25,
                    },
                    target: Wind {
                        direction: 30.,
                        strength: 0.75,
                    },
                    transition: 9,
                    next_change: 12,
                },
            ),
            ("minecraft:the_nether".into(), State::default()),
        ]);
        let before = serde_json::to_vec(&states)?;
        let mut proposed = states.clone();
        let mut changed = proposed.get("minecraft:overworld").cloned().unwrap();
        changed.target.direction = -180.;
        changed.transition = 40;
        proposed.insert("minecraft:overworld".into(), changed);
        let expected = serde_json::to_vec(&proposed)?;
        let mut attempted = Vec::new();
        assert!(!apply_manual_target(
            &mut states,
            "minecraft:overworld",
            true,
            360.,
            |bytes| {
                attempted.extend_from_slice(bytes);
                false
            }
        ));
        assert_eq!(attempted, expected);
        assert_eq!(serde_json::to_vec(&states)?, before);

        assert!(!apply_manual_target(
            &mut states,
            "minecraft:new_dimension",
            false,
            0.875,
            |_| false
        ));
        assert_eq!(serde_json::to_vec(&states)?, before);
        assert!(!states.contains_key("minecraft:new_dimension"));
        Ok(())
    }

    #[test]
    fn accepted_manual_wind_write_publishes_exact_proposal() -> Result<(), serde_json::Error> {
        let mut states = States::from([
            (
                "minecraft:overworld".into(),
                State {
                    current: Wind {
                        direction: -30.,
                        strength: 0.25,
                    },
                    target: Wind {
                        direction: 45.,
                        strength: 0.75,
                    },
                    transition: 3,
                    next_change: 50,
                },
            ),
            ("minecraft:the_nether".into(), State::default()),
        ]);
        let mut proposed = states.clone();
        let changed = proposed.get_mut("minecraft:overworld").unwrap();
        changed.target.direction = 90.;
        changed.transition = 40;
        let mut written = Vec::new();
        assert!(apply_manual_target(
            &mut states,
            "minecraft:overworld",
            true,
            270.,
            |bytes| {
                written.extend_from_slice(bytes);
                true
            }
        ));
        assert_eq!(written, serde_json::to_vec(&proposed)?);
        assert_eq!(serde_json::to_vec(&states)?, written);

        let changed = proposed.get_mut("minecraft:overworld").unwrap();
        changed.target.strength = 0.125;
        written.clear();
        assert!(apply_manual_target(
            &mut states,
            "minecraft:overworld",
            false,
            0.125,
            |bytes| {
                written.extend_from_slice(bytes);
                true
            }
        ));
        assert_eq!(written, serde_json::to_vec(&proposed)?);
        assert_eq!(serde_json::to_vec(&states)?, written);
        Ok(())
    }
}
