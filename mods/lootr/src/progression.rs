//! The Fabric release's named advancement triggers.
use crate::variants::Variant;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    mobs::Mobs,
    saved_data::{Key, SavedData},
};
use std::{collections::BTreeMap, sync::Mutex};

pub(crate) const SCORE_SHARDS: usize = 16;
static SCORE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct Scores {
    counts: BTreeMap<String, i32>,
}

impl Scores {
    fn increment(&mut self, uuid: [u8; 16]) -> i32 {
        let count = self.counts.entry(crate::owner_hex(uuid)).or_default();
        *count = count.saturating_add(1);
        *count
    }
}

pub(crate) fn register_scores(
    saved: SavedData,
    registry: &mut Registry<'_>,
) -> Result<[Key; SCORE_SHARDS], RegistrationError> {
    let first = saved.register(registry, "looted_scores/0")?;
    let mut keys = [first; SCORE_SHARDS];
    for (index, key) in keys.iter_mut().enumerate().skip(1) {
        *key = saved.register(registry, &format!("looted_scores/{index:x}"))?;
    }
    Ok(keys)
}

fn increment(
    saved: SavedData,
    keys: &[Key; SCORE_SHARDS],
    world: World<'_>,
    uuid: [u8; 16],
) -> Option<i32> {
    let _guard = SCORE_LOCK.lock().ok()?;
    let key = keys[usize::from(uuid[0] & 15)];
    let mut scores: Scores = match saved.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok()?,
        None => Scores::default(),
    };
    let count = scores.increment(uuid);
    let bytes = fastnbt::to_bytes(&scores).ok()?;
    saved.write(&world, key, &bytes).then_some(count)
}

const TRIGGERS: [&str; 16] = [
    "lootr:chest_opened",
    "lootr:barrel_opened",
    "lootr:cart_opened",
    "lootr:shulker_opened",
    "lootr:advancement",
    "lootr:score",
    "lootr:gravel_brushed",
    "lootr:sand_brushed",
    "lootr:pot_opened",
    "lootr:item_frame_looted",
    "lootr:trapped_chest",
    "lootr:copper_chest",
    "lootr:exposed_copper_chest",
    "lootr:weathered_copper_chest",
    "lootr:oxidized_copper_chest",
    "lootr:emergency_escape_hatch",
];

pub(crate) fn register(mobs: Mobs, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for id in TRIGGERS {
        mobs.register_criterion_trigger(registry, id)?;
    }
    Ok(())
}

fn container_trigger(kind: Variant) -> &'static str {
    match kind.id {
        "lootr:chest" => "lootr:chest_opened",
        "lootr:barrel" => "lootr:barrel_opened",
        "lootr:shulker_box" => "lootr:shulker_opened",
        id => id,
    }
}

/// Only the first actual open of an owner's claim fires the criterion.
/// Sneak-use clears a visual marker, not the claim.
pub(crate) fn opened(runtime: crate::Runtime, world: World<'_>, player: Entity<'_>, kind: Variant) {
    let mobs = runtime.api.mobs;
    mobs.fire_criterion_trigger(player, container_trigger(kind), "{}");
    // Vanilla's custom-stat registry is fixed on this host. Keep the exact
    // milestone count in separate saved data, keyed by the actual player,
    // not the potentially shared inventory owner.
    let Some(uuid) = mobs.uuid(player) else {
        return;
    };
    if let Some(count) = increment(runtime.api.saved, &runtime.score_keys, world, uuid) {
        mobs.fire_criterion_trigger(player, "lootr:score", &format!(r#"{{"score":{count}}}"#));
    } else {
        moddedmc_api::warn("Lootr could not persist the player's looted score");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::variants::VARIANTS;

    #[test]
    fn every_supported_container_has_its_own_registered_trigger() {
        let ids: Vec<_> = VARIANTS.into_iter().map(container_trigger).collect();
        assert_eq!(
            ids,
            [
                "lootr:chest_opened",
                "lootr:trapped_chest",
                "lootr:barrel_opened",
                "lootr:copper_chest",
                "lootr:exposed_copper_chest",
                "lootr:weathered_copper_chest",
                "lootr:oxidized_copper_chest",
                "lootr:shulker_opened",
            ]
        );
        assert!(ids.iter().all(|id| TRIGGERS.contains(id)));
    }

    #[test]
    fn score_survives_reload_and_is_individual_to_each_player() {
        let mut scores = Scores::default();
        for count in 1..10 {
            assert_eq!(scores.increment([1; 16]), count);
        }
        assert_eq!(scores.increment([2; 16]), 1);
        let bytes = fastnbt::to_bytes(&scores).expect("encode scores");
        let mut restored: Scores = fastnbt::from_bytes(&bytes).expect("decode scores");
        assert_eq!(restored.increment([1; 16]), 10);
        assert_eq!(restored.increment([2; 16]), 2);
    }
}
