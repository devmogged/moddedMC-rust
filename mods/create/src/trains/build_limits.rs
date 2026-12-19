//! The three construction bounds in Create 6.0.10 CTrains, independent of
//! running train speed/fuel. Configuration is read from Create's server.toml.
use serde::Deserialize;
use std::{fs::File, io::Read, sync::LazyLock};

#[derive(Clone, Copy)]
pub(super) struct BuildLimits {
    pub(super) track: i32,
    pub(super) assembly: i32,
    pub(super) bogeys: usize,
}

impl Default for BuildLimits {
    fn default() -> Self {
        Self {
            track: 32,
            assembly: 128,
            bogeys: 20,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ServerSettings {
    trains: Settings,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    max_track_placement_length: Option<i32>,
    max_assembly_length: Option<i32>,
    max_bogey_count: Option<i32>,
}

impl From<Settings> for BuildLimits {
    fn from(settings: Settings) -> Self {
        let default = Self::default();
        Self {
            track: settings
                .max_track_placement_length
                .filter(|v| (16..=128).contains(v))
                .unwrap_or(default.track),
            assembly: settings
                .max_assembly_length
                .filter(|v| (5..=512).contains(v))
                .unwrap_or(default.assembly),
            bogeys: settings
                .max_bogey_count
                .filter(|v| (1..=200).contains(v))
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(default.bogeys),
        }
    }
}

const MAX_SETTINGS_BYTES: u64 = 64 * 1024;

pub(super) fn train_impacts_enabled() -> bool {
    static ENABLED: LazyLock<bool> = LazyLock::new(|| parse_impacts(&SETTINGS));
    *ENABLED
}

fn parse_impacts(source: &str) -> bool {
    toml::from_str::<toml::Value>(source)
        .ok()
        .and_then(|root| root.get("trains")?.get("trainsCauseDamage")?.as_bool())
        .unwrap_or(true)
}

#[cfg(test)]
#[test]
fn train_impacts_default_on_and_obey_the_released_server_switch() {
    assert!(parse_impacts(""));
    assert!(!parse_impacts("[trains]\ntrainsCauseDamage = false"));
    assert!(parse_impacts(
        "[trains.trainStats]\ntrainsCauseDamage = false"
    ));
}

static SETTINGS: LazyLock<String> = LazyLock::new(|| {
    let path = moddedmc_api::data_dir().join("server.toml");
    let result = (|| {
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
            Err(err) => return Err(err.to_string()),
        };
        let mut source = String::new();
        file.take(MAX_SETTINGS_BYTES + 1)
            .read_to_string(&mut source)
            .map_err(|err| err.to_string())?;
        if source.len() as u64 > MAX_SETTINGS_BYTES {
            return Err("server.toml exceeds the configuration size limit".into());
        }
        Ok(source)
    })();
    result.unwrap_or_else(|error| {
        moddedmc_api::warn(&format!(
            "Create: cannot read train configuration from {}: {error}",
            path.display()
        ));
        String::new()
    })
});

pub(super) static LIMITS: LazyLock<BuildLimits> =
    LazyLock::new(|| match toml::from_str::<ServerSettings>(&SETTINGS) {
        Ok(settings) => settings.trains.into(),
        Err(error) => {
            moddedmc_api::warn(&format!(
                "Create: cannot parse train construction settings: {error}"
            ));
            BuildLimits::default()
        }
    });

/// The released Train maxSpeed/maxTurnSpeed/acceleration units per tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MotionLimits {
    straight: f64,
    turn: f64,
    pub(super) acceleration: f64,
}

impl MotionLimits {
    pub(super) const REGULAR: Self = Self::from_release(28.0, 14.0, 3.0);
    const POWERED: Self = Self::from_release(40.0, 20.0, 3.0);

    const fn from_release(straight: f64, turn: f64, acceleration: f64) -> Self {
        Self {
            straight: straight / 20.0,
            turn: turn / 20.0,
            acceleration: acceleration / 400.0,
        }
    }

    pub(super) fn speed(self, turning: bool) -> f64 {
        if turning { self.turn } else { self.straight }
    }
}

pub(super) fn motion_limits(powered: bool) -> MotionLimits {
    MOTION.limits[usize::from(powered)]
}

pub(super) fn manual_speed_modifier() -> f64 {
    MOTION.manual
}

struct MotionSettings {
    limits: [MotionLimits; 2],
    manual: f64,
}

impl Default for MotionSettings {
    fn default() -> Self {
        Self {
            limits: [MotionLimits::REGULAR, MotionLimits::POWERED],
            manual: 0.75,
        }
    }
}

fn release_float(value: Option<&toml::Value>) -> Option<f64> {
    let value = value?;
    value
        .as_float()
        .or_else(|| {
            value
                .as_integer()
                .and_then(|n| i32::try_from(n).ok().map(f64::from))
        })
        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= f64::from(f32::MAX))
}

fn parse_motion(source: &str) -> Option<MotionSettings> {
    let root: toml::Value = toml::from_str(source).ok()?;
    let trains = root.get("trains");
    let defaults = MotionSettings::default();
    let read = |group: &str, names: [&str; 3], defaults: MotionLimits| {
        let group = trains.and_then(|t| t.get(group));
        let value = |name, scale, fallback| {
            release_float(group.and_then(|g| g.get(name))).map_or(fallback, |v| v / scale)
        };
        MotionLimits {
            straight: value(names[0], 20.0, defaults.straight),
            turn: value(names[1], 20.0, defaults.turn),
            acceleration: value(names[2], 400.0, defaults.acceleration),
        }
    };
    Some(MotionSettings {
        limits: [
            read(
                "trainStats",
                ["trainTopSpeed", "trainTurningTopSpeed", "trainAcceleration"],
                defaults.limits[0],
            ),
            read(
                "poweredTrainStats",
                [
                    "poweredTrainTopSpeed",
                    "poweredTrainTurningTopSpeed",
                    "poweredTrainAcceleration",
                ],
                defaults.limits[1],
            ),
        ],
        manual: release_float(trains.and_then(|t| t.get("manualTrainSpeedModifier")))
            .unwrap_or(defaults.manual),
    })
}

static MOTION: LazyLock<MotionSettings> = LazyLock::new(|| {
    parse_motion(&SETTINGS).unwrap_or_else(|| {
        moddedmc_api::warn("Create: cannot parse train motion settings");
        MotionSettings::default()
    })
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn train_motion_release_defaults_and_powered_units() {
        let [regular, powered] = parse_motion("").unwrap().limits;
        assert_eq!(regular, MotionLimits::from_release(28.0, 14.0, 3.0));
        assert_eq!(powered, MotionLimits::from_release(40.0, 20.0, 3.0));
        let [regular, powered] = parse_motion(
            r#"
            [trains.trainStats]
            trainTopSpeed = 8
            trainTurningTopSpeed = 2.5
            trainAcceleration = 0

            [trains.poweredTrainStats]
            poweredTrainTopSpeed = 6.0
            poweredTrainTurningTopSpeed = 3
            poweredTrainAcceleration = 1.5
        "#,
        )
        .unwrap()
        .limits;
        assert_eq!(regular, MotionLimits::from_release(8.0, 2.5, 0.0));
        assert_eq!(powered, MotionLimits::from_release(6.0, 3.0, 1.5));
    }

    #[test]
    fn invalid_motion_siblings_do_not_erase_good_settings_or_construction() {
        let settings = r#"
            [trains]
            maxTrackPlacementLength = 20
            [trains.trainStats]
            trainTopSpeed = -1
            trainTurningTopSpeed = 4.5
            trainAcceleration = "slow"
            [trains.poweredTrainStats]
            poweredTrainTopSpeed = 1.0e80
            poweredTrainTurningTopSpeed = 0
            poweredTrainAcceleration = 5
        "#;
        let [regular, powered] = parse_motion(settings).unwrap().limits;
        assert_eq!(regular, MotionLimits::from_release(28.0, 4.5, 3.0));
        assert_eq!(powered, MotionLimits::from_release(40.0, 0.0, 5.0));
        assert_eq!(limits(settings).track, 20);
    }

    #[test]
    fn manual_modifier_accepts_zero_or_boost_without_changing_other_train_settings() {
        assert_eq!(parse_motion("").unwrap().manual, 0.75);
        for modifier in ["-0.5", "nan", "inf", "1e80", "\"disabled\""] {
            let source = format!("[trains]\nmanualTrainSpeedModifier = {modifier}");
            assert_eq!(parse_motion(&source).unwrap().manual, 0.75);
        }
        for (value, expected) in [("0", 0.0), ("0.125", 0.125), ("2", 2.0)] {
            let source = format!(
                "[trains]\nmanualTrainSpeedModifier = {value}\n[trains.trainStats]\ntrainTopSpeed = 20"
            );
            let parsed = parse_motion(&source).unwrap();
            assert_eq!(parsed.manual, expected);
            assert_eq!(parsed.limits[0].speed(false), 1.0);
            assert_eq!(parsed.limits[1], MotionLimits::POWERED);
        }
    }

    fn limits(text: &str) -> BuildLimits {
        toml::from_str::<ServerSettings>(text)
            .unwrap()
            .trains
            .into()
    }

    #[test]
    fn construction_bounds_match_release_and_keep_other_sections() {
        let default = limits("[recipes]\nbulkPressing=true");
        assert_eq!(
            (default.track, default.assembly, default.bogeys),
            (32, 128, 20)
        );
        for (track, assembly, bogeys) in [(16, 5, 1), (128, 512, 200)] {
            let value = limits(&format!(
                "[trains]\nmaxTrackPlacementLength={track}\nmaxAssemblyLength={assembly}\nmaxBogeyCount={bogeys}"
            ));
            assert_eq!(
                (value.track, value.assembly, value.bogeys),
                (track, assembly, bogeys)
            );
        }
    }

    #[test]
    fn invalid_bound_does_not_discard_valid_sibling() {
        let value =
            limits("[trains]\nmaxTrackPlacementLength=129\nmaxAssemblyLength=9\nmaxBogeyCount=-1");
        assert_eq!((value.track, value.assembly, value.bogeys), (32, 9, 20));
    }

    #[test]
    fn configured_reach_is_applied_to_straight_and_curved_geometry() {
        use crate::trains::{
            item::{self, Reject},
            math::Vec3,
            placement::curve_placement,
            track::TrackShape,
        };
        use moddedmc_api::{Pos, services::create_tracks::Gauge};
        let max = limits("[trains]\nmaxTrackPlacementLength=16").track;
        let origin = Pos { x: 0, y: 100, z: 0 };
        let along_x = Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        };
        let along_z = Vec3 {
            x: 0.0,
            y: 0.0,
            z: -1.0,
        };
        let source = item::select(origin, TrackShape::XOrtho, along_x).unwrap();
        let straight = |x| {
            item::straight(
                source,
                Pos { x, ..origin },
                TrackShape::XOrtho,
                TrackShape::XOrtho,
                max,
                |_| true,
            )
        };
        assert_eq!(straight(16).unwrap().cost, 15);
        assert!(matches!(straight(17), Err(Reject::TooFar)));
        let curve = |side: i32, limit| {
            let end = item::select(
                Pos {
                    x: side,
                    z: side,
                    ..origin
                },
                TrackShape::ZOrtho,
                along_z,
            )
            .unwrap();
            curve_placement(source, end, Gauge::Standard, limit)
        };
        assert!(curve(8, max).is_some());
        assert!(curve(12, max).is_none());
        assert!(curve(12, BuildLimits::default().track).is_some());
    }
}
