//! Persistent fish state travels through the native bucket's mod data compound.
use moddedmc_api::{entities::Entity, mobs};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[derive(Serialize, Deserialize)]
struct FishState {
    state: String,
}

pub(super) fn load<T: DeserializeOwned>(mob: Entity<'_>, key: &str) -> Option<T> {
    if let Some(data) = mob.data(key) {
        let stored: FishState = fastnbt::from_bytes(&data).ok()?;
        return serde_json::from_str(&stored.state).ok();
    }
    // Worlds saved before the bucket binding stored the same state in Mobs.
    serde_json::from_slice(&mobs::require().ok()?.state(mob)?).ok()
}

pub(super) fn save<T: Serialize>(mob: Entity<'_>, key: &str, state: &T) -> bool {
    let Ok(state) = serde_json::to_string(state) else {
        return false;
    };
    fastnbt::to_bytes(&FishState { state }).is_ok_and(|bytes| mob.set_data(key, &bytes))
}
