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
const LOOTED_STAT: &str = "lootr:looted_stat";

#[derive(Default, serde::Deserialize)]
struct Scores {
    counts: BTreeMap<String, i32>,
}

impl Scores {
    fn count(&self, uuid: [u8; 16]) -> i32 {
        self.counts
            .get(&crate::owner_hex(uuid))
            .copied()
            .unwrap_or(0)
            .max(0)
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

fn legacy_count(
    saved: SavedData,
    keys: &[Key; SCORE_SHARDS],
    world: World<'_>,
    uuid: [u8; 16],
) -> Option<i32> {
    let key = keys[usize::from(uuid[0] & 15)];
    let scores: Scores = match saved.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok()?,
        None => Scores::default(),
    };
    Some(scores.count(uuid))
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
    mobs.register_custom_stat(registry, LOOTED_STAT)?;
    for id in TRIGGERS {
        mobs.register_criterion_trigger(registry, id)?;
    }
    mobs.on_advancement_completed(registry, advancement_completed)?;
    Ok(())
}

fn advancement_completed(_world: World<'_>, player: Entity<'_>, id: &str) {
    // Native resource IDs cannot contain JSON metacharacters. Check the
    // identifier before embedding it in a criterion payload.
    if let Some(api) = crate::API.get()
        && id.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b":_./-".contains(&byte)
        })
    {
        let payload = format!(r#"{{"advancement":"{id}"}}"#);
        api.mobs
            .fire_criterion_trigger(player, "lootr:advancement", &payload);
    }
}

fn container_trigger(kind: Variant) -> &'static str {
    match kind.id {
        "lootr:chest" => "lootr:chest_opened",
        "lootr:barrel" => "lootr:barrel_opened",
        "lootr:shulker_box" => "lootr:shulker_opened",
        "lootr:decorated_pot" => "lootr:pot_opened",
        "lootr:suspicious_sand" => "lootr:sand_brushed",
        "lootr:suspicious_gravel" => "lootr:gravel_brushed",
        id => id,
    }
}

/// Only the first actual open of an owner's claim fires the criterion.
/// Sneak-use clears a visual marker, not the claim.
pub(crate) fn opened(runtime: crate::Runtime, world: World<'_>, player: Entity<'_>, kind: Variant) {
    opened_trigger(runtime, world, player, container_trigger(kind));
}

pub(crate) fn opened_trigger(
    runtime: crate::Runtime,
    world: World<'_>,
    player: Entity<'_>,
    trigger: &str,
) {
    let mobs = runtime.api.mobs;
    mobs.fire_criterion_trigger(player, trigger, "{}");
    if let Some(count) = increment_native(runtime, world, player) {
        mobs.fire_criterion_trigger(player, "lootr:score", &format!(r#"{{"score":{count}}}"#));
    } else {
        moddedmc_api::warn("Lootr could not increment the player's native looted statistic");
    }
}

fn increment_native(runtime: crate::Runtime, world: World<'_>, player: Entity<'_>) -> Option<i32> {
    let _guard = SCORE_LOCK.lock().ok()?;
    let mobs = runtime.api.mobs;
    let current = mobs.custom_stat(player, LOOTED_STAT)?;
    // Import existing port counts on the first award. Subsequent awards use
    // the native player statistic, independent of a shared inventory owner.
    let amount = if current == 0 {
        legacy_count(
            runtime.api.saved,
            &runtime.score_keys,
            world,
            mobs.uuid(player)?,
        )?
        .saturating_add(1)
    } else {
        1
    };
    mobs.increment_custom_stat(player, LOOTED_STAT, amount)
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
                "lootr:pot_opened",
                "lootr:sand_brushed",
                "lootr:gravel_brushed",
            ]
        );
        assert!(ids.iter().all(|id| TRIGGERS.contains(id)));
    }

    #[test]
    fn legacy_scores_import_individual_player_counts() {
        #[derive(serde::Serialize)]
        struct LegacyScores {
            counts: BTreeMap<String, i32>,
        }
        let bytes = fastnbt::to_bytes(&LegacyScores {
            counts: BTreeMap::from([
                (crate::owner_hex([1; 16]), 9),
                (crate::owner_hex([2; 16]), 1),
            ]),
        })
        .expect("encode legacy scores");
        let restored: Scores = fastnbt::from_bytes(&bytes).expect("decode legacy scores");
        assert_eq!(restored.count([1; 16]), 9);
        assert_eq!(restored.count([2; 16]), 1);
        assert_eq!(restored.count([3; 16]), 0);
    }
}
