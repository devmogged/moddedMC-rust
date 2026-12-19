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
pub(super) static LIMITS: LazyLock<BuildLimits> = LazyLock::new(|| {
    let path = moddedmc_api::data_dir().join("server.toml");
    let result = (|| {
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(BuildLimits::default());
            }
            Err(err) => return Err(err.to_string()),
        };
        let mut source = String::new();
        file.take(MAX_SETTINGS_BYTES + 1)
            .read_to_string(&mut source)
            .map_err(|err| err.to_string())?;
        if source.len() as u64 > MAX_SETTINGS_BYTES {
            return Err("server.toml exceeds the configuration size limit".into());
        }
        toml::from_str::<ServerSettings>(&source)
            .map(|settings| settings.trains.into())
            .map_err(|err| err.to_string())
    })();
    result.unwrap_or_else(|error| {
        moddedmc_api::warn(&format!(
            "Create: cannot read train limits from {}: {error}",
            path.display()
        ));
        BuildLimits::default()
    })
});

#[cfg(test)]
mod tests {
    use super::*;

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
