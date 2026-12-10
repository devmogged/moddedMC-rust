//! AmbientDiscsModule's eight jukebox records and skeleton-caused spider drops.
use std::{fs, io::ErrorKind, sync::OnceLock};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, WorldExtension},
    entities::Entity,
    living_death::{self, Death},
    mobs, resources,
};

use crate::endermosh;

const SONGS: [&str; 8] = [
    "drips", "ocean", "rain", "wind", "fire", "clock", "crickets", "chatter",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Settings {
    enabled: bool,
    drop_on_spider_kill: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            drop_on_spider_kill: true,
        }
    }
}

impl Settings {
    fn parse(text: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut settings = Self::default();
        for (key, value) in value.as_object()? {
            match key.as_str() {
                "enabled" => settings.enabled = value.as_bool()?,
                "dropOnSpiderKill" => settings.drop_on_spider_kill = value.as_bool()?,
                // The release's volume is client-side; retain the independent
                // option without pretending stock jukebox playback loops yet.
                "volume" => {
                    value.as_f64()?;
                }
                _ => return None,
            }
        }
        Some(settings)
    }
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

fn settings() -> &'static Settings {
    SETTINGS.get_or_init(|| {
        match fs::read_to_string(moddedmc_api::data_dir().join("ambient-discs.json")) {
            Ok(text) => Settings::parse(&text).unwrap_or_else(|| {
                moddedmc_api::error("quark: invalid ambient-discs.json; using release defaults");
                Settings::default()
            }),
            Err(error) if error.kind() == ErrorKind::NotFound => Settings::default(),
            Err(error) => {
                moddedmc_api::error(&format!(
                    "quark: cannot read ambient-discs.json: {error}; using release defaults"
                ));
                Settings::default()
            }
        }
    })
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let settings = settings();
    if settings.enabled && settings.drop_on_spider_kill {
        living_death::require()?;
        content::require()?.require_extension(WorldExtension::Random)?;
        mobs::require()?;
    }
    Ok(())
}

fn qualifies(victim: &str, causing: &str) -> bool {
    let victim = victim.strip_prefix("minecraft:").unwrap_or(victim);
    let causing = causing.strip_prefix("minecraft:").unwrap_or(causing);
    // CaveSpider extends Spider. Stray, WitherSkeleton and Bogged are
    // AbstractSkeleton subclasses, not Skeleton subclasses in 4.1-489.
    matches!(victim, "spider" | "cave_spider") && causing == "skeleton"
}

fn vanilla_type(entity: Entity<'_>) -> Option<&'static str> {
    // Custom mob carriers are not themselves the Java class being modeled.
    mobs::require()
        .ok()?
        .kind(entity)
        .is_none()
        .then(|| entity.type_id())
}

fn disc_drop(death: Death<'_>) -> Vec<Vec<u8>> {
    let Some(victim) = vanilla_type(death.victim) else {
        return Vec::new();
    };
    let Some(causing) = death.causing.and_then(vanilla_type) else {
        return Vec::new();
    };
    if !qualifies(victim, causing) {
        return Vec::new();
    }
    let Some(song) = death
        .world
        .random_int(8)
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| SONGS.get(i))
    else {
        return Vec::new();
    };
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": format!("quark:music_disc_{song}"),
        "count": 1i32,
    }))
    .ok()
    .into_iter()
    .collect()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let settings = settings();
    if settings.enabled {
        for song in SONGS {
            endermosh::register_disc(
                registry,
                &format!("quark:music_disc_{song}"),
                "Ambience Disc",
                &format!("quark:item/music_disc_{song}"),
                &format!("quark:ambient/{song}"),
            )?;
        }
        if settings.drop_on_spider_kill {
            living_death::require()
                .map_err(|_| RegistrationError::InvalidDefinition)?
                .subscribe(registry, disc_drop)?;
        }
    } else {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for song in SONGS {
            resources.disable_pack_item(registry, &format!("quark:music_disc_{song}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_config_and_independent_switches() {
        assert_eq!(Settings::parse("{}"), Some(Settings::default()));
        assert_eq!(
            Settings::parse(r#"{"dropOnSpiderKill":false,"volume":2.5}"#),
            Some(Settings {
                enabled: true,
                drop_on_spider_kill: false
            })
        );
        assert_eq!(
            Settings::parse(r#"{"enabled":false}"#),
            Some(Settings {
                enabled: false,
                drop_on_spider_kill: true
            })
        );
        assert!(Settings::parse(r#"{"dropOnSpiderKill":1}"#).is_none());
    }

    #[test]
    fn native_class_predicate_matches_release() {
        assert!(qualifies("spider", "skeleton"));
        assert!(qualifies("minecraft:cave_spider", "minecraft:skeleton"));
        for kind in ["stray", "wither_skeleton", "bogged", "player", "arrow", ""] {
            assert!(!qualifies("spider", kind));
        }
        assert!(!qualifies("zombie", "skeleton"));
        assert!(!qualifies("example:spider", "skeleton"));
    }
}
