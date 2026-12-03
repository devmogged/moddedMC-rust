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
    let mut shown: BTreeSet<[u8; 16]> = saves
        .read(&world, *key)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    if shown.insert(uuid)
        && serde_json::to_vec(&shown).is_ok_and(|bytes| saves.write(&world, *key, &bytes))
    {
        lifecycle.send_component(player, WIKI_COMPONENT, false);
    }
}

#[cfg(test)]
mod tests {
    use super::WIKI_COMPONENT;
    use serde_json::{Value, json};

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn wiki_prompt_matches_java_component() {
        let component: Value = serde_json::from_str(WIKI_COMPONENT).unwrap();
        let url = "https://raevyx.miraheze.org/wiki/Main_Page";
        assert_eq!(
            component,
            json!({
                "translate": "saintsdragons.message.wiki_prompt",
                "extra": [
                    {"text": " "},
                    {"text": url, "color": "aqua", "underlined": true,
                     "click_event": {"action": "open_url", "url": url}}
                ]
            })
        );
        let lang: Value = serde_json::from_str(include_str!(
            "../resources/assets/saintsdragons/lang/en_us.json"
        ))
        .unwrap();
        assert_eq!(
            lang["saintsdragons.message.wiki_prompt"],
            "Need help with Saint's Dragons? Wiki:"
        );
    }
}
