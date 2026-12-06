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
static REWARD_LOCK: Mutex<()> = Mutex::new(());
const TROPHY_ADVANCEMENT: &str = "lootr:100loot";
const TROPHY_REWARD: &str = "lootr:reward/trophy";
const TROPHY_SCORE: i32 = 100;
const REWARD_PENDING: i8 = 1;
const REWARD_GIVEN: i8 = 2;
static TOTALS: Mutex<BTreeMap<[u8; 16], Credit>> = Mutex::new(BTreeMap::new());
const LOOTED_STAT: &str = "lootr:looted_stat";

#[derive(Default, serde::Deserialize, serde::Serialize)]
struct Scores {
    counts: BTreeMap<String, i32>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    trophies: BTreeMap<String, i8>,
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

fn advancement_completed(world: World<'_>, player: Entity<'_>, id: &str) {
    if id == TROPHY_ADVANCEMENT
        && let Some(runtime) = crate::RUNTIME.get().copied()
    {
        let _ = settle_trophy(runtime, world, player, true);
    }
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

pub(crate) fn container_trigger(kind: Variant) -> &'static str {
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

/// Highest known absolute score and the completed Lootr trigger kinds.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct Credit {
    score: i32,
    triggers: i32,
    #[serde(default)]
    trophy_earned: bool,
}

impl Credit {
    pub fn valid(self) -> bool {
        self.score > 0
            && (!self.trophy_earned || self.score >= TROPHY_SCORE)
            && (1..(1 << TRIGGERS.len())).contains(&self.triggers)
    }

    fn merge(&mut self, another: Self) {
        self.score = self.score.max(another.score);
        self.triggers |= another.triggers;
        self.trophy_earned |= another.trophy_earned;
    }

    fn increment(self, trigger: &str) -> Option<Self> {
        let kind = TRIGGERS.iter().position(|&id| id == trigger)?;
        let score = self.score.saturating_add(1);
        Some(Self {
            score,
            triggers: 1 << kind,
            trophy_earned: score == TROPHY_SCORE,
        })
    }
}

fn saved_credit(runtime: crate::Runtime, world: World<'_>, uuid: [u8; 16]) -> Option<Credit> {
    let owner = crate::owner_hex(uuid);
    let mut credit = Credit::default();
    for old in crate::shards::previous_credits(&crate::ShardStore { runtime, world }, &owner)? {
        credit.merge(old);
    }
    for (index, &key) in runtime.keys.iter().enumerate() {
        if let Some(bytes) = runtime.api.saved.read(&world, key) {
            let shard = crate::shards::Shard::decode(index, &bytes)?;
            if let Some(award) = shard.progression.get(&owner) {
                credit.merge(*award);
            }
        }
    }
    Some(credit)
}

#[derive(Clone, Copy)]
pub(crate) struct Award {
    uuid: [u8; 16],
    credit: Credit,
}

impl Award {
    /// Called under the archive lock only after the claim is durable.
    pub fn committed(self) {
        if let Ok(mut totals) = TOTALS.lock() {
            totals.entry(self.uuid).or_default().merge(self.credit);
        }
    }

    pub fn project(self, runtime: crate::Runtime, player: Entity<'_>) {
        project(runtime, player, self.credit, false);
    }
}

/// Add the recovery record to the same image as the claim. The archive lock
/// serializes target allocation across all container kinds and shards.
pub(crate) fn book(
    runtime: crate::Runtime,
    world: World<'_>,
    actor: Entity<'_>,
    trigger: &str,
    shard: &mut crate::shards::Shard,
) -> Option<Award> {
    let uuid = runtime.api.mobs.uuid(actor)?;
    let mut totals = TOTALS.lock().ok()?;
    let base = if let Some(cached) = totals.get(&uuid) {
        *cached
    } else {
        let mut credit = saved_credit(runtime, world, uuid)?;
        credit.score = credit
            .score
            .max(runtime.api.mobs.custom_stat(actor, LOOTED_STAT)?)
            .max(legacy_count(
                runtime.api.saved,
                &runtime.score_keys,
                world,
                uuid,
            )?);
        totals.insert(uuid, credit);
        credit
    };
    let credit = base.increment(trigger)?;
    shard
        .progression
        .entry(crate::owner_hex(uuid))
        .or_default()
        .merge(credit);
    Some(Award { uuid, credit })
}

pub(crate) fn joined(world: World<'_>, player: moddedmc_api::Player<'_>, uuid: [u8; 16]) {
    let Some(runtime) = crate::RUNTIME.get().copied() else {
        return;
    };
    let credit = {
        let Ok(_guard) = crate::LOCK.lock() else {
            return;
        };
        if let Ok(mut totals) = TOTALS.lock() {
            totals.remove(&uuid);
        }
        saved_credit(runtime, world, uuid).unwrap_or_default()
    };
    player.with_entity_context(|_, actor| {
        if credit.valid() {
            project(runtime, actor, credit, true);
        }
        let _ = settle_trophy(runtime, world, actor, credit.trophy_earned);
    });
}

fn settle_trophy(
    runtime: crate::Runtime,
    world: World<'_>,
    actor: Entity<'_>,
    request: bool,
) -> Option<()> {
    let _reward = REWARD_LOCK.lock().ok()?;
    let uuid = runtime.api.mobs.uuid(actor)?;
    let key = runtime.score_keys[usize::from(uuid[0] & 15)];
    let saved = runtime.api.saved;
    let mut before = saved.read(&world, key);
    let mut scores: Scores = match before.as_deref() {
        Some(bytes) => fastnbt::from_bytes(bytes).ok()?,
        None => Scores::default(),
    };
    let owner = crate::owner_hex(uuid);
    match scores.trophies.get(&owner) {
        Some(&REWARD_GIVEN) => return Some(()),
        Some(&REWARD_PENDING) => {}
        None if request => {
            scores.trophies.insert(owner.clone(), REWARD_PENDING);
            let pending = fastnbt::to_bytes(&scores).ok()?;
            (saved.commit(&world, key, &pending) == Some(true)).then_some(())?;
            before = Some(pending);
        }
        None => return Some(()),
        Some(_) => return None,
    }
    let player = actor.as_player()?;
    let pos = player.position();
    let pos = moddedmc_api::Pos {
        x: pos.x.floor() as i32,
        y: pos.y.floor() as i32,
        z: pos.z.floor() as i32,
    };
    let trophy = runtime
        .api
        .loot
        .first_stack(world, &player, TROPHY_REWARD, 0, pos)??;
    scores.trophies.insert(owner, REWARD_GIVEN);
    let after = fastnbt::to_bytes(&scores).ok()?;
    runtime
        .api
        .reward_give
        .give_archive(world, actor, &trophy, key, before.as_deref()?, &after)
        .then_some(())
}

fn project(runtime: crate::Runtime, player: Entity<'_>, credit: Credit, recovering: bool) {
    let Ok(_guard) = SCORE_LOCK.lock() else {
        return;
    };
    let mobs = runtime.api.mobs;
    let Some(current) = mobs.custom_stat(player, LOOTED_STAT) else {
        return;
    };
    let missing = credit.score.saturating_sub(current).max(0);
    if missing != 0
        && mobs
            .increment_custom_stat(player, LOOTED_STAT, missing)
            .is_none()
    {
        moddedmc_api::warn("Lootr could not restore a saved looted statistic");
        return;
    };
    for (index, trigger) in TRIGGERS.iter().enumerate() {
        if credit.triggers & (1 << index) != 0 {
            mobs.fire_criterion_trigger(player, trigger, "{}");
        }
    }
    if recovering {
        // The release tests exact counts. Replaying only the highest
        // target would skip a reward if a crash left several unapplied.
        for milestone in [10, 25, 50, 100]
            .into_iter()
            .filter(|count| *count < credit.score)
        {
            mobs.fire_criterion_trigger(
                player,
                "lootr:score",
                &format!(r#"{{"score":{milestone}}}"#),
            );
        }
    }
    let score = credit.score;
    mobs.fire_criterion_trigger(player, "lootr:score", &format!(r#"{{"score":{score}}}"#));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::variants::VARIANTS;

    #[test]
    fn recovery_uses_the_maximum_absolute_target_and_all_triggers() {
        let mut shard = crate::shards::Shard::new(0, crate::state::Archive::default());
        let mut previous = Credit::default().increment("lootr:chest_opened").unwrap();
        let next = previous.increment("lootr:cart_opened").unwrap();
        previous.merge(next);
        let uuid = crate::owner_hex([9; 16]);
        shard.progression.insert(uuid.clone(), previous);
        let restored = crate::shards::Shard::decode(0, &shard.encode().unwrap()).unwrap();
        let credit = restored.progression[&uuid];
        assert_eq!(credit.score, 2);
        assert_eq!(credit.triggers, 1 | (1 << 2));
        assert_eq!(credit.increment("lootr:score").unwrap().score, 3);
    }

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
