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
    let state = if let Some(existing) = states.get_mut(dim) {
        existing
    } else {
        states.entry(dim.to_owned()).or_default()
    };
    if tag == 1 {
        state.target.direction = wrap(value - 180.);
    } else {
        state.target.strength = value;
    }
    state.transition = 40;
    let Ok(bytes) = serde_json::to_vec(states) else {
        return 0;
    };
    if !data.write(&world, *key, &bytes) {
        return 0;
    }
    cache.dirty_ticks = 0;
    command.reply(&format!("Wind {name} set to {value:.2}"));
    1
}

type States = BTreeMap<String, State>;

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
    use super::*;

    #[test]
    fn helm_wind_reports_source_and_angle_from_the_bow() {
        let wind = Wind {
            direction: 90.,
            strength: 0.7,
        };
        assert_eq!(wind.helm_message(90.), "Tailwind from E · 70%");
        assert_eq!(wind.helm_message(0.), "Crosswind from E · 70%");
        assert_eq!(wind.helm_message(-90.), "Headwind from E · 70%");
        assert_eq!(Wind::CALM.helm_message(0.), "Calm wind");
    }
    use rand::{SeedableRng, rngs::StdRng};

    #[test]
    fn zones_and_reefing_use_released_profiles() {
        let wind = Wind {
            direction: 0.,
            strength: 1.,
        };
        let head = [0.30, 0.25, 0.70, 0.60, 0.30, 1.10, 0.00];
        let side = [1.10, 1.20, 1.40, 1.20, 1.10, 1.15, 0.80];
        let tail = [1.50, 1.40, 1.00, 1.00, 1.40, 0.80, 1.50];
        for kind in 0..7 {
            for (yaw, expected) in [
                (45., tail[kind]),
                (90., side[kind]),
                (135., head[kind]),
                (180., head[kind]),
            ] {
                assert!((wind.sail_factor(kind, yaw, 4) - expected).abs() < 1e-9);
                assert!(
                    (wind.sail_factor(kind, yaw, 2) - (1. + (expected - 1.) / 2.)).abs() < 1e-9
                );
            }
        }
    }

    #[test]
    fn shortest_transition_weather_floor_and_persistent_countdown() {
        let mut rng = StdRng::seed_from_u64(31);
        let c = Config::default();
        let mut s = State {
            current: Wind {
                direction: 170.,
                strength: 0.,
            },
            target: Wind {
                direction: -170.,
                strength: 1.,
            },
            transition: 2,
            next_change: 100,
        };
        s.tick(&c, false, false, &mut rng);
        assert_eq!(
            s.current,
            Wind {
                direction: -180.,
                strength: 0.5
            }
        );
        let bytes = serde_json::to_vec(&s).unwrap();
        let mut restored: State = serde_json::from_slice(&bytes).unwrap();
        assert!(restored.valid());
        restored.tick(&c, false, false, &mut rng);
        assert_eq!(restored.current, restored.target);
        restored.next_change = 1;
        restored.tick(&c, true, true, &mut rng);
        assert!(restored.target.strength >= 0.7);
        assert_eq!(restored.transition, 900);
        assert!((2400..12000).contains(&restored.next_change));
        let before = restored.next_change;
        restored.tick(
            &Config {
                wind_enable: false,
                ..c
            },
            false,
            false,
            &mut rng,
        );
        assert_eq!(restored.next_change, before);
    }
}
