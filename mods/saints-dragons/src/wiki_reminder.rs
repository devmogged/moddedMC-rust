//! One-time wiki reminder, persisted by player UUID in the world save.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    saved_data::{self, Key, SavedData},
};
use std::{
    collections::BTreeSet,
    sync::{Mutex, OnceLock, PoisonError},
};

static SAVES: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static WRITE: Mutex<()> = Mutex::new(());

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SAVES.set(saved_data::require()?);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let saves = SAVES.get().ok_or(RegistrationError::InvalidDefinition)?;
    let _ = KEY.set(saves.register(reg, "wiki_reminders")?);
    Ok(())
}

pub fn tick(world: World<'_>) {
    if !crate::config::gameplay("wikiReminderEnabled") {
        return;
    }
    let (Some(saves), Some(key), Some(entities), Some(mobs)) = (
        SAVES.get(),
        KEY.get(),
        crate::ENTITIES.get(),
        crate::MOBS.get(),
    ) else {
        return;
    };
    let _lock = WRITE.lock().unwrap_or_else(PoisonError::into_inner);
    let mut shown: BTreeSet<[u8; 16]> = saves
        .read(&world, *key)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    for id in entities.players(world) {
        entities.with_entity(world, id, |entity| {
            let (Some(uuid), Some(player)) = (mobs.uuid(entity), entity.as_player()) else { return };
            if shown.insert(uuid) {
                if serde_json::to_vec(&shown).is_ok_and(|bytes| saves.write(&world, *key, &bytes)) {
                    player.send_message("Need help with Saint's Dragons? Wiki: https://raevyx.miraheze.org/wiki/Main_Page");
                } else {
                    shown.remove(&uuid);
                }
            }
        });
    }
}
