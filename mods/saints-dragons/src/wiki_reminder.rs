//! One-time wiki reminder, persisted by player UUID in the world save.
use moddedmc_api::{
    InterfaceUnavailable, Player, RegistrationError, Registry,
    content::World,
    lifecycle::{self, Lifecycle},
    saved_data::{self, Key, SavedData},
};
use std::{
    collections::BTreeSet,
    sync::{Mutex, OnceLock, PoisonError},
};

static SAVES: OnceLock<SavedData> = OnceLock::new();
static LIFECYCLE: OnceLock<Lifecycle> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static WRITE: Mutex<()> = Mutex::new(());

const WIKI_COMPONENT: &str = r#"{"translate":"saintsdragons.message.wiki_prompt","extra":[{"text":" "},{"text":"https://raevyx.miraheze.org/wiki/Main_Page","color":"aqua","underlined":true,"click_event":{"action":"open_url","url":"https://raevyx.miraheze.org/wiki/Main_Page"}}]}"#;

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SAVES.set(saved_data::require()?);
    let _ = LIFECYCLE.set(
        lifecycle::require()?
            .require_player_join()?
            .require_components()?,
    );
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let saves = SAVES.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(saves.register(reg, "wiki_reminders")?);
    LIFECYCLE
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_player_join(reg, on_join)
}

fn on_join(world: World<'_>, player: Player<'_>, uuid: [u8; 16]) {
    if !crate::config::gameplay("wikiReminderEnabled") {
        return;
    }
    let (Some(saves), Some(key), Some(lifecycle)) = (SAVES.get(), KEY.get(), LIFECYCLE.get())
    else {
        return;
    };
    let _lock = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let previous = saves.read(&world, *key);
    if mark_shown_if_first(previous.as_deref(), uuid, |bytes| {
        saves.write(&world, *key, bytes)
    }) {
        lifecycle.send_component(player, WIKI_COMPONENT, false);
    }
}

fn mark_shown_if_first(
    previous: Option<&[u8]>,
    uuid: [u8; 16],
    write: impl FnOnce(&[u8]) -> bool,
) -> bool {
    // Missing is a new record; present invalid bytes must never become one.
    let mut shown: BTreeSet<[u8; 16]> = match previous {
        None => BTreeSet::new(),
        Some(bytes) => {
            let Ok(shown) = serde_json::from_slice(bytes) else {
                return false;
            };
            shown
        }
    };
    shown.insert(uuid) && serde_json::to_vec(&shown).is_ok_and(|bytes| write(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_and_valid_reminders_keep_existing_admission_and_write_results() {
        let first = [1; 16];
        let second = [2; 16];
        let mut saved = Vec::new();
        assert!(mark_shown_if_first(None, first, |bytes| {
            saved = bytes.to_vec();
            true
        }));
        assert_eq!(
            serde_json::from_slice::<BTreeSet<[u8; 16]>>(&saved).unwrap(),
            BTreeSet::from([first])
        );
        assert!(!mark_shown_if_first(Some(&saved), first, |_| {
            panic!("duplicate must not write")
        }));
        let mut written = Vec::new();
        assert!(!mark_shown_if_first(Some(&saved), second, |bytes| {
            written = bytes.to_vec();
            false
        }));
        assert_eq!(
            serde_json::from_slice::<BTreeSet<[u8; 16]>>(&written).unwrap(),
            BTreeSet::from([first, second])
        );
        assert!(mark_shown_if_first(Some(&saved), second, |bytes| {
            bytes == written
        }));
    }

    #[test]
    fn malformed_present_reminders_never_request_a_replacement() {
        let first = [1; 16];
        let short = [3; 15];
        let partially_valid = serde_json::to_vec(&serde_json::json!([first, short])).unwrap();
        for bytes in [
            &b""[..],
            &b"null"[..],
            &b"{}"[..],
            &b"["[..],
            partially_valid.as_slice(),
        ] {
            assert!(!mark_shown_if_first(Some(bytes), [2; 16], |_| {
                panic!("malformed present record must never write")
            }));
        }
    }
}
