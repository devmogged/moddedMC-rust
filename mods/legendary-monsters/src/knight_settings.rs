//! Optional startup override of the reviewed idle-healing default for the two Knights.
use std::{
    fs::{self, File},
    io::{ErrorKind, Read},
    path::Path,
    sync::OnceLock,
};

use moddedmc_api::RegistrationError;

use crate::{mini_boss::IdleHealing, release_settings};

const FILE: &str = "knight_idle_healing.txt";
const MAX_CONFIG_BYTES: u64 = 4096;
static CONFIG: OnceLock<Choice> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Choice {
    allow_boss_nature_heal: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            allow_boss_nature_heal: release_settings::ALLOW_BOSS_NATURE_HEAL,
        }
    }
}

impl Choice {
    fn parse(input: &str) -> Option<Self> {
        let mut choice = Self::default();
        let mut seen = false;
        for line in input.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=')?;
            if key.trim() != "allow_boss_nature_heal" || seen {
                return None;
            }
            choice.allow_boss_nature_heal = value.trim().parse().ok()?;
            seen = true;
        }
        Some(choice)
    }

    fn read(input: impl Read) -> Result<Self, RegistrationError> {
        let invalid = RegistrationError::InvalidDefinition;
        let mut text = String::new();
        let length = input
            .take(MAX_CONFIG_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|_| invalid)?;
        if u64::try_from(length).map_err(|_| invalid)? > MAX_CONFIG_BYTES {
            return Err(invalid);
        }
        Self::parse(&text).ok_or(invalid)
    }

    fn load(path: &Path) -> Result<Self, RegistrationError> {
        let invalid = RegistrationError::InvalidDefinition;
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Ok(info) if info.is_file() && info.len() <= MAX_CONFIG_BYTES => {}
            _ => return Err(invalid),
        }
        let file = File::open(path).map_err(|_| invalid)?;
        let info = file.metadata().map_err(|_| invalid)?;
        if !info.is_file() || info.len() > MAX_CONFIG_BYTES {
            return Err(invalid);
        }
        Self::read(file)
    }

    fn install(self, config: &OnceLock<Self>) -> Result<(), RegistrationError> {
        if *config.get_or_init(|| self) != self {
            return Err(RegistrationError::InvalidDefinition);
        }
        Ok(())
    }

    fn tick(self, healing: &mut IdleHealing, age: i32, engaged: bool, idle: bool) -> bool {
        self.allow_boss_nature_heal && healing.tick(age, engaged, idle)
    }
}

/// Read the optional file before the mod stages any registry entries. The
/// choice is immutable for this mod instance; a restart is required to change it.
pub(super) fn configure() -> Result<(), RegistrationError> {
    Choice::load(&moddedmc_api::data_dir().join(FILE))?.install(&CONFIG)
}

pub(super) fn tick(healing: &mut IdleHealing, age: i32, engaged: bool, idle: bool) -> bool {
    CONFIG
        .get()
        .copied()
        .unwrap_or_default()
        .tick(healing, age, engaged, idle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_explicit_true_preserve_the_pinned_choice() {
        let default = Choice::default();
        assert!(default.allow_boss_nature_heal);
        assert_eq!(Choice::parse("# defaults\n\n"), Some(default));
        assert_eq!(
            Choice::parse(" allow_boss_nature_heal = true \n"),
            Some(default)
        );
        assert_eq!(
            Choice::parse("allow_boss_nature_heal = false\n"),
            Some(Choice {
                allow_boss_nature_heal: false
            })
        );
    }

    #[test]
    fn rejects_unknown_duplicate_malformed_and_oversized_choices() {
        for invalid in [
            "allow_boss_nature_heal=1",
            "allow_boss_nature_heal=False",
            "allow_boss_nature_heal=",
            "allow_boss_nature_heal=false=true",
            "allow_boss_nature_heal=true\nallow_boss_nature_heal=true",
            "allow_boss_nature_heal=false\nallow_boss_nature_heal=true",
            "can_bosses_teleport_back_to_spawn=false",
            "allow_boss_nature_heal",
        ] {
            assert!(Choice::parse(invalid).is_none(), "{invalid}");
        }
        assert!(Choice::read(&[0xff][..]).is_err());
        let exact = format!("#{}", "x".repeat(4095));
        assert_eq!(u64::try_from(exact.len()).ok(), Some(MAX_CONFIG_BYTES));
        assert_eq!(Choice::read(exact.as_bytes()).ok(), Some(Choice::default()));
        let excess = format!("{exact}x");
        assert!(Choice::read(excess.as_bytes()).is_err());
    }

    struct OwnedConfig(std::path::PathBuf);

    impl Drop for OwnedConfig {
        fn drop(&mut self) {
            let path = self.0.join(FILE);
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir(&path);
            let _ = fs::remove_file(self.0.join("regular-target.txt"));
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn config_path_defaults_and_refuses_wrong_file_type() -> std::io::Result<()> {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "moddedmc-knight-healing-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&root)?;
        let owned = OwnedConfig(root);
        let path = owned.0.join(FILE);
        assert_eq!(Choice::load(&path).ok(), Some(Choice::default()));
        fs::write(&path, "allow_boss_nature_heal = false\n")?;
        assert_eq!(
            Choice::load(&path).ok(),
            Some(Choice {
                allow_boss_nature_heal: false
            })
        );
        fs::write(&path, "unknown = true\n")?;
        assert!(Choice::load(&path).is_err());
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(Choice::load(&path).is_err());
        fs::remove_dir(&path)?;
        #[cfg(unix)]
        {
            let target = owned.0.join("regular-target.txt");
            fs::write(&target, "allow_boss_nature_heal = false\n")?;
            assert!(Choice::load(&target).is_ok());
            std::os::unix::fs::symlink(&target, &path)?;
            assert!(Choice::load(&path).is_err());
        }
        Ok(())
    }

    #[test]
    fn installed_choice_cannot_change_without_a_new_instance() {
        let config = OnceLock::new();
        let enabled = Choice::default();
        let disabled = Choice {
            allow_boss_nature_heal: false,
        };
        assert!(disabled.install(&config).is_ok());
        assert!(disabled.install(&config).is_ok());
        assert!(enabled.install(&config).is_err());
        assert_eq!(config.get(), Some(&disabled));
    }

    #[test]
    fn disabled_choice_does_not_advance_or_emit_the_shared_idle_clock() {
        let disabled = Choice {
            allow_boss_nature_heal: false,
        };
        let enabled = Choice::default();
        let mut suppressed = IdleHealing::default();
        let mut ordinary = IdleHealing::default();
        for age in 1..=59 {
            assert!(!disabled.tick(&mut suppressed, age, false, true));
            assert!(!enabled.tick(&mut ordinary, age, false, true));
        }
        assert!(!disabled.tick(&mut suppressed, 60, false, true));
        assert!(enabled.tick(&mut ordinary, 60, false, true));
        assert_eq!(suppressed.remaining(), 60);
        assert_eq!(ordinary.remaining(), 0);
        for age in 61..=180 {
            assert!(!disabled.tick(&mut suppressed, age, age == 75, age != 90));
        }
        assert_eq!(suppressed.remaining(), 60);
        assert!(!enabled.tick(&mut ordinary, 75, true, false));
        assert_eq!(ordinary.remaining(), 60);
        assert!(!enabled.tick(&mut ordinary, 90, false, false));
        assert_eq!(ordinary.remaining(), 60);
        assert_eq!(IdleHealing::default().remaining(), 60);
    }
}
