//! Deep One donor credit from the pinned 2.0.2 altar and reaction bytecode.
use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};

use fastnbt::{Value, nbt};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::target_reason,
    block_output::{self, ArchiveEdit},
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    content::{self, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, EntitiesExtension},
    lifecycle,
    mob_ai::{self, MobAiExtension},
    mobs::{self, MobsExtension},
    multi_entity_cas,
    player_transactions::{self, SlotEdit},
    saved_data::{self, Key},
    tags,
};

type Balances = BTreeMap<String, i32>;
static KEY: OnceLock<Key> = OnceLock::new();
const TRADE: &str = "alexscaves:deep_one_trade";
const NEUTRAL: &str = "alexscaves:deep_one_neutral";
const HELPFUL: &str = "alexscaves:deep_one_helpful";
pub(crate) const STALKED: &str = "alexscaves:stalked_by_deep_one";
const OFFERING: &str = "alexscaves:alexscaves/pearl_on_abyssal_altar";
const GAZING_PEARL: &str = "alexscaves:gazing_pearl";
type PearlNbt = HashMap<String, Value>;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    saved_data::require()?;
    carried_item_ticks::require()?;
    player_transactions::require()?;
    let content = content::require()?;
    content.require_extension(WorldExtension::GameTime)?;
    content.require_extension(WorldExtension::Dimension)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    multi_entity_cas::require_archive()?;
    entities::require()?.require_extension(EntitiesExtension::Player)?;
    lifecycle::require()?.require_components()?;
    entities::require()?.require_extension(EntitiesExtension::DamageAccepted)?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::DamageSource)?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    block_output::require_archive_drops()?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::CriterionTriggers)?;
    mobs.require_extension(MobsExtension::Advancements)?;
    mobs.require_extension(MobsExtension::Taming)?;
    entities::require()?.require_extension(EntitiesExtension::Players)?;
    entities::require()?.require_extension(EntitiesExtension::Pickable)?;
    tags::require()?;
    mob_ai::require_target_veto()?.require_active_filter()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = saved_data::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(registry, "deep_one_reputation")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)?;
    carried_item_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<GazingPearl>(registry, GAZING_PEARL)?;
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for trigger in [TRADE, NEUTRAL, HELPFUL, STALKED] {
        mobs.register_criterion_trigger(registry, trigger)?;
    }
    let api = entities::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let target = mob_ai::require_target_veto()
        .and_then(|v| v.require_active_filter())
        .map_err(|_| RegistrationError::InvalidDefinition)?;
    for id in [
        "alexscaves:deep_one",
        "alexscaves:deep_one_knight",
        "alexscaves:deep_one_mage",
    ] {
        api.on_damage_accepted(registry, id, crate::mob_catalog::accepted_hurt)?;
        target.register_active_filter(registry, id, proactive_target)?;
    }
    target.register_active_filter(registry, crate::watcher::ID, proactive_target)?;
    target.register(registry, native_target_change)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Reaction {
    Aggressive,
    Stalking,
    Neutral,
    Helpful,
}

impl Reaction {
    pub(crate) fn from_points(points: i32) -> Self {
        match points {
            ..=-10 => Self::Aggressive,
            -9..=10 => Self::Stalking,
            11..=30 => Self::Neutral,
            _ => Self::Helpful,
        }
    }

    fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::Aggressive => ("aggressive", "The Deep Ones now regard you with aggression"),
            Self::Stalking => ("stalking", "The Deep Ones now regard you with caution"),
            Self::Neutral => ("neutral", "The Deep Ones now regard you with neutrality"),
            Self::Helpful => ("helpful", "The Deep Ones now regard you as a friend"),
        }
    }
}

fn adjust(balances: &mut Balances, donor: [u8; 16], amount: i32) -> Option<Reaction> {
    let points = balances
        .entry(format!("{:032x}", u128::from_be_bytes(donor)))
        .or_default();
    let before = Reaction::from_points(*points);
    *points = points.wrapping_add(amount); // Java int addition in DeepOneBaseEntity.
    let after = Reaction::from_points(*points);
    (before != after).then_some(after)
}

pub(crate) struct DonorCredit {
    key: Key,
    uuid: [u8; 16],
    before: Option<Vec<u8>>,
    after: Vec<u8>,
    change: Option<Reaction>,
}

impl DonorCredit {
    /// Capture the exact archive image. Malformed data is not treated as empty.
    pub(crate) fn prepare(world: World<'_>, uuid: [u8; 16]) -> Option<Self> {
        Self::prepare_delta(world, uuid, 5)
    }

    fn prepare_delta(world: World<'_>, uuid: [u8; 16], amount: i32) -> Option<Self> {
        Self::prepare_if(world, uuid, |_| Some(amount))
    }

    fn prepare_if(
        world: World<'_>,
        uuid: [u8; 16],
        amount: impl FnOnce(i32) -> Option<i32>,
    ) -> Option<Self> {
        let key = *KEY.get()?;
        let before = saved_data::require().ok()?.read(&world, key);
        let mut balances: Balances = match &before {
            None => Balances::new(),
            Some(data) => serde_json::from_slice(data).ok()?,
        };
        let prior = balances
            .get(&format!("{:032x}", u128::from_be_bytes(uuid)))
            .copied()
            .unwrap_or_default();
        let change = adjust(&mut balances, uuid, amount(prior)?);
        let after = serde_json::to_vec(&balances).ok()?;
        Some(Self {
            key,
            uuid,
            before,
            after,
            change,
        })
    }

    pub(crate) fn archive(&self) -> ArchiveEdit<'_> {
        ArchiveEdit {
            key: self.key,
            expected: self.before.as_deref(),
            replacement: &self.after,
        }
    }

    /// Client feedback is post-commit only. Offline donors keep their earned balance.
    pub(crate) fn notify(self, world: World<'_>) {
        let (Some(change), Ok(players), Ok(messages)) =
            (self.change, entities::require(), lifecycle::require())
        else {
            return;
        };
        let (name, fallback) = change.text();
        let component = serde_json::json!({
            "translate": format!("entity.alexscaves.deep_one.reaction_{name}"),
            "fallback": fallback,
        })
        .to_string();
        players.with_entity_uuid(world, self.uuid, |local, entity| {
            if local.dimension_id() == world.dimension_id()
                && let Some(player) = entity.as_player()
            {
                if let Some(trigger) = match change {
                    Reaction::Neutral => Some(NEUTRAL),
                    Reaction::Helpful => Some(HELPFUL),
                    Reaction::Stalking | Reaction::Aggressive => None,
                } && let Ok(mobs) = mobs::require()
                {
                    mobs.fire_criterion_trigger(entity, trigger, "{}");
                }
                messages.send_component(player, &component, true);
            }
        });
    }
}

pub(crate) fn donor_points(world: World<'_>, uuid: [u8; 16]) -> Option<i32> {
    let data = saved_data::require().ok()?;
    match data.read(&world, *KEY.get()?) {
        None => Some(0),
        Some(image) => {
            let balances: Balances = serde_json::from_slice(&image).ok()?;
            Some(
                *balances
                    .get(&format!("{:032x}", u128::from_be_bytes(uuid)))
                    .unwrap_or(&0),
            )
        }
    }
}

fn gazing_pearl_line(points: i32) -> Value {
    let (key, fallback) = match Reaction::from_points(points) {
        Reaction::Aggressive => (
            "item.alexscaves.gazing_pearl.desc_aggressive",
            "The pearl glistens with malevolence...",
        ),
        Reaction::Stalking => (
            "item.alexscaves.gazing_pearl.desc_stalking",
            "The gleam of the pearl wanes cautiously...",
        ),
        Reaction::Neutral => (
            "item.alexscaves.gazing_pearl.desc_neutral",
            "The pearl reflects a neutral light...",
        ),
        Reaction::Helpful => (
            "item.alexscaves.gazing_pearl.desc_helpful",
            "The pearl beams with a joyous shine...",
        ),
    };
    nbt!({"translate": key, "fallback": fallback, "color": "gray", "italic": 1i8})
}

fn compound_entry<'a>(fields: &'a mut PearlNbt, key: &str) -> Option<&'a mut PearlNbt> {
    match fields
        .entry(key.to_owned())
        .or_insert_with(|| Value::Compound(PearlNbt::new()))
    {
        Value::Compound(value) => Some(value),
        _ => None,
    }
}

// Stock items cannot execute the released client tooltip callback. Carry the
// exact localized reaction line as real lore, without replacing unrelated
// authored lore or trying to represent the pearl's time-dependent color.
fn gazing_pearl_lore(components: &mut PearlNbt, previous: Option<i32>, points: i32) {
    if components.contains_key("!minecraft:lore") {
        return;
    }
    let Value::List(lines) = components
        .entry("minecraft:lore".to_owned())
        .or_insert_with(|| Value::List(Vec::new()))
    else {
        return;
    };
    let line = gazing_pearl_line(points);
    if let Some(previous) = previous {
        let old = gazing_pearl_line(previous);
        if let Some(index) = lines.iter().rposition(|existing| *existing == old) {
            lines[index] = line;
            return;
        }
    }
    // Respect the native lore cap. Normalize a list of plain string
    // components to equivalent text compounds only if needed for NBT's list
    // type; never delete or rewrite a styled or compound-authored line.
    if lines.len() >= 256 {
        return;
    }
    if lines.iter().all(|line| matches!(line, Value::String(_))) {
        for existing in lines.iter_mut() {
            if let Value::String(text) = existing {
                *existing = nbt!({"text": text.as_str()});
            }
        }
    }
    if lines.iter().all(|line| matches!(line, Value::Compound(_))) {
        lines.push(line);
    }
}

fn refresh_gazing_pearl(
    raw: &[u8],
    now: i64,
    points: impl FnOnce() -> Option<i32>,
) -> Option<Vec<u8>> {
    if now < 0 {
        return None;
    }
    let mut fields: PearlNbt = fastnbt::from_bytes(raw).ok()?;
    if fields.get("id") != Some(&Value::String(GAZING_PEARL.to_owned()))
        || fields.get("count") != Some(&Value::Int(1))
    {
        return None;
    }
    let components = compound_entry(&mut fields, "components")?;
    if components.contains_key("!minecraft:custom_data") {
        return None;
    }
    let data = compound_entry(components, "minecraft:custom_data")?;
    let stamp = match data.get("LastReputationTimestamp") {
        None => 0,
        Some(Value::Long(stamp)) => *stamp,
        _ => return None,
    };
    // Released code treats a missing or nonpositive stamp as due, and uses
    // a strict greater-than comparison for positive stamps.
    if stamp > 0 && now.wrapping_sub(stamp) <= 100 {
        return None;
    }
    let old_points = match (data.get("HasReputation"), data.get("Reputation")) {
        (Some(Value::Byte(1)), Some(Value::Int(points))) => Some(*points),
        _ => None,
    };
    let points = points()?;
    data.insert("LastReputationTimestamp".into(), Value::Long(now));
    data.insert("HasReputation".into(), Value::Byte(1));
    data.insert("Reputation".into(), Value::Int(points));
    gazing_pearl_lore(components, old_points, points);
    fastnbt::to_bytes(&fields).ok()
}

struct GazingPearl;

impl CarriedItem for GazingPearl {
    fn inventory_tick(event: InventoryTick<'_>) {
        // The released ACWorldData is overworld-owned. This is the existing
        // ordinary overworld donor ledger; do not report a different world's
        // unqualified local balance as if it were that global reputation.
        if event.item != GAZING_PEARL
            || event.count != 1
            || !(event.slot < 36 || event.slot == 40)
            || event.world.dimension_id() != Some("minecraft:overworld")
        {
            return;
        }
        let (Some(raw), Some(now), Ok(mobs), Ok(transactions)) = (
            event.player.player_inventory_stack(event.slot),
            event.world.game_time(),
            mobs::require(),
            player_transactions::require(),
        ) else {
            return;
        };
        let Some(after) = refresh_gazing_pearl(&raw, now, || {
            donor_points(event.world, mobs.uuid(event.player)?)
        }) else {
            return;
        };
        // Compare the physical slot's complete current image, including the
        // player's marks, name and all other components. A replaced or moved
        // stack is never overwritten with a detached inventory-tick snapshot.
        transactions.compare(
            event.world,
            event.player,
            &[SlotEdit {
                slot: event.slot,
                expected: &raw,
                replacement: &after,
            }],
            None,
        );
    }
}

pub(crate) fn pearl_offered(player: entities::Entity<'_>) {
    if let Ok(mobs) = mobs::require() {
        mobs.award_advancement(player, OFFERING, "use_charcoal");
    }
}

// DeepOneBaseEntity's released non-combat witness query credits nearby
// eligible players at settlement, not only the UUID that bought the reward.
pub(crate) fn reward_witnesses(world: World<'_>, actor: entities::Entity<'_>) {
    let (Ok(entities), Ok(mobs), Ok(ai), Some(at)) = (
        entities::require(),
        mobs::require(),
        mob_ai::require(),
        actor.view(),
    ) else {
        return;
    };
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if player.flags() & ENTITY_ALIVE != 0
                && player.is_pickable() == Some(true)
                && player
                    .view()
                    .is_some_and(|view| distance2(view.position, at.position) < 20_f64.powi(2))
                && ai.can_see(actor, player)
            {
                mobs.fire_criterion_trigger(player, TRADE, "{}");
            }
        });
    }
}

pub(crate) fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

/// DeepOneBaseEntity.isAlliedTo covers the whole faction and any player
/// with the Helpful response, including the actual caller of a Conch ally.
pub(crate) fn friendly_to(
    world: World<'_>,
    deep_one: entities::Entity<'_>,
    other: entities::Entity<'_>,
) -> bool {
    let Ok(api) = mobs::require() else {
        return false;
    };
    if api.allied(deep_one, other) {
        return true;
    }
    if !crate::abyssal_waves::is_deep_one(deep_one) {
        return false;
    }
    if crate::abyssal_waves::is_deep_one(other) {
        return true;
    }
    if other.as_player().is_none() {
        return false;
    }
    api.uuid(other).is_some_and(|uuid| {
        crate::magic_conch::called_by(deep_one, uuid)
            || donor_points(world, uuid)
                .is_some_and(|p| Reaction::from_points(p) == Reaction::Helpful)
    })
}

/// The nearest-target selector's filter does not run when a revenge goal
/// attempts its native target change. Route both direct and family revenge
/// reasons through the existing target-change veto, without filtering peers.
fn native_target_change(
    world: World<'_>,
    mob: entities::Entity<'_>,
    candidate: entities::Entity<'_>,
    reason: u32,
) -> bool {
    // The released proactive attack goal belongs to Oven-born actors. A Town
    // resident still retaliates, but its Husk carrier must not hunt peaceful visitors.
    if matches!(
        reason,
        target_reason::CLOSEST_PLAYER
            | target_reason::CLOSEST_ENTITY
            | target_reason::RANDOM_TARGET
    ) && crate::mob_catalog::logical_entity_id(mob) == crate::confection_oven::MAN
    {
        return crate::confection_oven::oven_born(mob);
    }
    if !matches!(
        reason,
        target_reason::RETALIATION | target_reason::ALLY_RETALIATION
    ) || !crate::abyssal_waves::is_deep_one(mob)
    {
        if crate::mob_catalog::logical_entity_id(mob) == crate::gummy_bear::ID {
            // An ordinary unpossessed logical Gummy is not a vanilla Polar Bear
            // family member. Do not admit a native carrier's ally alarm.
            if reason == target_reason::ALLY_RETALIATION
                && !crate::licowitch::has_possession_marker(mob)
            {
                return false;
            }
            if reason == target_reason::RETALIATION {
                return crate::gummy_bear::combat::accepts_retaliation(mob, candidate);
            }
        }
        return true;
    }
    !friendly_to(world, mob, candidate)
}

fn proactive_target(
    world: World<'_>,
    mob: entities::Entity<'_>,
    candidate: entities::Entity<'_>,
    reason: u32,
) -> bool {
    if crate::mob_catalog::logical_entity_id(mob) == crate::watcher::ID {
        return !matches!(
            reason,
            target_reason::RETALIATION | target_reason::ALLY_RETALIATION
        ) || crate::watcher::accepts_retaliation(candidate);
    }
    if friendly_to(world, mob, candidate) {
        return false;
    }
    if matches!(
        crate::mob_catalog::logical_entity_id(mob),
        crate::deep_one_combat::ID | crate::deep_one_knight::ID | crate::deep_one_mage::ID
    ) && matches!(
        reason,
        target_reason::RETALIATION | target_reason::ALLY_RETALIATION
    ) {
        return match crate::mob_catalog::logical_entity_id(candidate) {
            "alexscaves:deep_one" | "alexscaves:deep_one_knight" | "alexscaves:deep_one_mage" => {
                false
            }
            "minecraft:player" => mobs::require()
                .ok()
                .and_then(|api| api.uuid(candidate))
                .and_then(|uuid| donor_points(world, uuid))
                .is_some_and(|points| Reaction::from_points(points) != Reaction::Helpful),
            _ => true,
        };
    }
    // This is the vanilla proactive player-goal path only: do not intercept
    // retaliation, owner/ally alerts, or non-player threat selection.
    if !matches!(
        reason,
        target_reason::CLOSEST_PLAYER
            | target_reason::CLOSEST_ENTITY
            | target_reason::RANDOM_TARGET
    ) || candidate.as_player().is_none()
    {
        return true;
    }
    let Some(uuid) = mobs::require().ok().and_then(|api| api.uuid(candidate)) else {
        return false;
    };
    donor_points(world, uuid)
        .is_some_and(|points| Reaction::from_points(points) == Reaction::Aggressive)
}

// Java DeepOneBaseEntity.hurt only penalizes an accepted hit attributed to
// a player, using the causing entity (for example an arrow's shooter).
pub(crate) fn accepted_hit(
    world: World<'_>,
    mob: entities::Entity<'_>,
    damage_type: &str,
    _: f32,
    _: f32,
    _: f32,
) {
    let (Ok(ai), Ok(entities), Ok(tags), Ok(mobs), Some(view)) = (
        mob_ai::require(),
        entities::require(),
        tags::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    if tags.contains("damage_type", "alexscaves:deep_one_ignores", damage_type) {
        return;
    }
    let Some((causing, _)) = ai.damage_source() else {
        return;
    };
    let Some(Some(uuid)) = entities.with_entity(world, causing, |owner| {
        owner.as_player().and_then(|_| mobs.uuid(owner))
    }) else {
        return;
    };
    let amount = if mob.flags() & ENTITY_ALIVE != 0 {
        -5
    } else {
        -15
    };
    apply_delta(world, view.position, uuid, amount);
}

pub(crate) fn apply_delta(world: World<'_>, at: [f64; 3], uuid: [u8; 16], amount: i32) {
    let (Ok(output), Some(change)) = (
        block_output::require_archive_drops(),
        DonorCredit::prepare_delta(world, uuid, amount),
    ) else {
        return;
    };
    // Only publish client feedback after the existing exact archive CAS.
    if output.spawn(world, at, &[], change.archive(), None) {
        change.notify(world);
    }
}

/// 2.0.2 adjusts only a negative balance on a sourced Guardian death. The
/// released WorldData write does not show the Deep One trade/attack message.
pub(crate) fn recover_from_guardian(
    world: World<'_>,
    guardian: entities::Entity<'_>,
    uuid: [u8; 16],
) {
    let (Ok(data), Some(credit)) = (
        saved_data::require_checked(),
        DonorCredit::prepare_if(world, uuid, |prior| {
            if prior < 0 {
                guardian.combat_random_int(3).map(|roll| roll + 1)
            } else {
                None
            }
        }),
    ) else {
        return;
    };
    // A sourced death already ran; there is no item payout or source block
    // to checkpoint. Write only the exact current saved reputation image.
    let _ = data.write(world, credit.archive());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gazing_pearl_uses_strict_carried_clock_and_preserves_marked_lore() {
        let initial = fastnbt::to_bytes(&nbt!({
            "id": GAZING_PEARL,
            "count": 1i32,
            "components": {
                "minecraft:custom_data": {"PearlPaid": 7831i32},
                "minecraft:lore": [{"text": "Private lore", "color": "gold", "italic": 0i8}],
            },
        }))
        .unwrap();
        let first = refresh_gazing_pearl(&initial, 20, || Some(0)).unwrap();
        assert!(refresh_gazing_pearl(&first, 120, || panic!("old stamp is not due")).is_none());
        let refreshed = refresh_gazing_pearl(&first, 121, || Some(-10)).unwrap();
        let saved: PearlNbt = fastnbt::from_bytes(&refreshed).unwrap();
        let Value::Compound(components) = saved.get("components").unwrap() else {
            panic!("components")
        };
        assert_eq!(
            components.get("minecraft:custom_data"),
            Some(&nbt!({
                "PearlPaid": 7831i32, "LastReputationTimestamp": 121i64,
                "HasReputation": 1i8, "Reputation": -10i32,
            }))
        );
        assert_eq!(
            components.get("minecraft:lore"),
            Some(&Value::List(vec![
                nbt!({"text": "Private lore", "color": "gold", "italic": 0i8}),
                gazing_pearl_line(-10),
            ]))
        );
        assert!(refresh_gazing_pearl(&refreshed, 121, || panic!("same tick")).is_none());
    }

    #[test]
    fn gazing_pearl_first_nonpositive_and_capacity_controls() {
        let raw = |id: &str, stamp: i64| {
            fastnbt::to_bytes(&nbt!({
            "id": id, "count": 1i32, "components": {"minecraft:custom_data": {"LastReputationTimestamp": stamp}},
        })).unwrap()
        };
        for stamp in [0, -1] {
            assert!(refresh_gazing_pearl(&raw(GAZING_PEARL, stamp), 1, || Some(31)).is_some());
        }
        assert!(
            refresh_gazing_pearl(&raw("minecraft:paper", 0), 1, || panic!("wrong item")).is_none()
        );
        assert!(refresh_gazing_pearl(&raw(GAZING_PEARL, 0), 1, || None).is_none());
        let mut components = PearlNbt::from([(
            "minecraft:lore".into(),
            Value::List(vec![nbt!({"text": "Untouched", "color": "gold"}); 256]),
        )]);
        let before = components.clone();
        gazing_pearl_lore(&mut components, None, 11);
        assert_eq!(components, before);
        assert_ne!(gazing_pearl_line(-10), gazing_pearl_line(-9));
        assert_ne!(gazing_pearl_line(10), gazing_pearl_line(11));
        assert_ne!(gazing_pearl_line(30), gazing_pearl_line(31));
    }

    #[test]
    fn exact_inclusive_reaction_thresholds() {
        assert_eq!(
            [-11, -10, -9, 0, 10, 11, 30, 31].map(Reaction::from_points),
            [
                Reaction::Aggressive,
                Reaction::Aggressive,
                Reaction::Stalking,
                Reaction::Stalking,
                Reaction::Stalking,
                Reaction::Neutral,
                Reaction::Neutral,
                Reaction::Helpful
            ],
        );
    }

    #[test]
    fn one_owner_crosses_three_and_seven_trades_without_crediting_another() {
        let mut ledger = Balances::new();
        let donor = [1; 16];
        let other = [2; 16];
        assert_eq!(adjust(&mut ledger, other, 5), None);
        assert_eq!(
            std::array::from_fn::<_, 7, _>(|_| adjust(&mut ledger, donor, 5)),
            [
                None,
                None,
                Some(Reaction::Neutral),
                None,
                None,
                None,
                Some(Reaction::Helpful)
            ],
        );
        assert_eq!(ledger.values().copied().collect::<Vec<_>>(), vec![35, 5]);
        let bytes = serde_json::to_vec(&ledger).unwrap();
        assert_eq!(serde_json::from_slice::<Balances>(&bytes).unwrap(), ledger);
    }
}
