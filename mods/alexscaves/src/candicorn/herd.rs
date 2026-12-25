//! The released wild Candicorn's baby-only herd alert.
//! Owner and mounted combat remain separate native selectors.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    RegistrationError, Registry,
    abi::{ENTITY_ALIVE, ENTITY_NON_LIVING, ENTITY_PASSENGER, native_target_predicate},
    content::World,
    entities::{self, Entity},
    mob_ai::{self, Goal, StatefulGoal, goal_control},
    mobs::{self, Mobs, TameFamily},
};

use super::ID;

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mob_ai::require_stateful_goals()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add::<FamilyTarget>(
            reg,
            &Goal {
                kind: ID,
                key: 0x6361_6e64_6865_7264,
                priority: 3,
                controls: goal_control::TARGET,
            },
        )
}

fn wild(mob: Entity<'_>, native: Mobs) -> bool {
    crate::mob_catalog::logical_entity_id(mob) == ID
        && mob.flags() & (ENTITY_ALIVE | ENTITY_PASSENGER) == ENTITY_ALIVE
        && native.tame_status(mob, TameFamily::AbstractHorse) == Some(false)
        && native.pet_owner(mob).is_none()
        && native.passengers(mob).is_empty()
        // The possession subsystem owns its own targets, including during
        // the caster's temporary unload.
        && mob.data("alexscaves:licowitch_owner").is_none()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Threat {
    id: i32,
    uuid: [u8; 16],
}

fn threat(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<Threat> {
    let (api, goals, native, origin, range) = (
        entities::require().ok()?,
        mob_ai::require_goal_control().ok()?,
        mobs::require().ok()?,
        mob.view()?.position,
        mob.attribute_value("minecraft:follow_range")?,
    );
    if id == mob.id()
        || !range.is_finite()
        || range <= 0.
        || goals.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK == 0
    {
        return None;
    }
    api.with_entity(world, id, |target| {
        if target.flags() & (ENTITY_ALIVE | ENTITY_NON_LIVING) != ENTITY_ALIVE
            || crate::mob_catalog::logical_entity_id(target) == ID
            || native.allied(mob, target)
            || matches!(native.game_mode(target), Some(1 | 3))
        {
            return None;
        }
        let distance = target
            .view()?
            .position
            .into_iter()
            .zip(origin)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>();
        (distance <= range * range).then_some(Threat {
            id,
            uuid: native.uuid(target)?,
        })
    })?
}

// Only a successful live alert from this goal can lease wild-adult melee.
// The native target remains authoritative. Runtime ids alone are not identity.
type Key = (usize, [u8; 16]);

#[derive(Clone, Copy)]
struct Alert {
    threat: Threat,
    touched: u64,
}

const ALERT_IDLE: u64 = 1_200;
static ALERTS: LazyLock<Mutex<HashMap<Key, Alert>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn key(world: World<'_>, mob: Entity<'_>) -> Option<Key> {
    Some((world.id(), mobs::require().ok()?.uuid(mob)?))
}

fn remember(key: Key, target: Threat) {
    ALERTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            key,
            Alert {
                threat: target,
                touched: moddedmc_api::tick_count(),
            },
        );
}

fn recorded(key: Key) -> Option<Alert> {
    ALERTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .copied()
}

fn forget(world: World<'_>, mob: Entity<'_>, target: Threat) -> bool {
    let Some(key) = key(world, mob) else {
        return false;
    };
    let mut alerts = ALERTS.lock().unwrap_or_else(PoisonError::into_inner);
    if alerts.get(&key).is_some_and(|alert| alert.threat == target) {
        alerts.remove(&key);
        return true;
    }
    false
}

fn clear_owned_target(world: World<'_>, mob: Entity<'_>, target: Threat) {
    let (Ok(ai), Ok(native), Ok(api)) = (mob_ai::require(), mobs::require(), entities::require())
    else {
        return;
    };
    if ai.target(mob) != Some(target.id)
        || api.with_entity(world, target.id, |source| native.uuid(source))
            != Some(Some(target.uuid))
    {
        return;
    }
    // Preserve a genuine newly assigned owner target if the same native
    // actor has been adopted by a higher-priority owner selector.
    if let Some(owner_uuid) = native.pet_owner(mob)
        && let Some(id) = native.by_uuid(world, &owner_uuid)
        && api.with_entity(world, id, |owner| {
            native.uuid(owner) == Some(owner_uuid)
                && (native
                    .last_hurt_mob(owner)
                    .is_some_and(|(id, _)| id == target.id)
                    || native
                        .last_hurt_by_mob(owner)
                        .is_some_and(|(id, _)| id == target.id))
        }) == Some(true)
    {
        return;
    }
    // A newly possessed animal can have received this same target from the
    // actual caster instead. Leave that independent owner in charge.
    if let Some(caster) = crate::licowitch::live_owner(world, mob)
        && api.with_entity(world, caster, |witch| ai.target(witch)) == Some(Some(target.id))
    {
        return;
    }
    ai.set_target(world, mob, None);
}

pub(super) fn retire_if_not_wild(world: World<'_>, mob: Entity<'_>, native: Mobs) {
    if !wild(mob, native) {
        retire_alert(world, mob);
    }
}

fn retire_alert(world: World<'_>, mob: Entity<'_>) {
    let Some(entry) = key(world, mob).and_then(recorded) else {
        return;
    };
    if forget(world, mob, entry.threat) {
        clear_owned_target(world, mob, entry.threat);
    }
}

// One entry per actual recipient. Expire inactive leases before distributing
// another alert; never retain a borrowed handle or act on a remote world.
fn prune(world: World<'_>) {
    let now = moddedmc_api::tick_count();
    let stale = {
        let mut alerts = ALERTS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stale = Vec::new();
        alerts.retain(|&(realm, uuid), alert| {
            if now.saturating_sub(alert.touched) <= ALERT_IDLE {
                return true;
            }
            if realm == world.id() {
                stale.push((uuid, alert.threat));
            }
            false
        });
        stale
    };
    let (Ok(native), Ok(api)) = (mobs::require(), entities::require()) else {
        return;
    };
    for (uuid, target) in stale {
        if let Some(id) = native.by_uuid(world, &uuid) {
            api.with_entity(world, id, |peer| {
                if crate::mob_catalog::logical_entity_id(peer) == ID
                    && native.uuid(peer) == Some(uuid)
                    && key(world, peer).and_then(recorded).is_none()
                {
                    clear_owned_target(world, peer, target);
                }
            });
        }
    }
}

fn alert_target(world: World<'_>, mob: Entity<'_>, id: i32) -> Option<Threat> {
    let native = mobs::require().ok()?;
    let ai = mob_ai::require().ok()?;
    let key = key(world, mob)?;
    let expected = recorded(key)?;
    if ai.target(mob) != Some(id) || expected.threat.id != id {
        if forget(world, mob, expected.threat) {
            clear_owned_target(world, mob, expected.threat);
        }
        return None;
    }
    let now = moddedmc_api::tick_count();
    if !wild(mob, native)
        || native.age(mob).is_none_or(|age| age < 0)
        || threat(world, mob, id) != Some(expected.threat)
        || now.saturating_sub(expected.touched) > ALERT_IDLE
    {
        if forget(world, mob, expected.threat) {
            clear_owned_target(world, mob, expected.threat);
        }
        return None;
    }
    let mut alerts = ALERTS.lock().unwrap_or_else(PoisonError::into_inner);
    let alert = alerts.get_mut(&key)?;
    if alert.threat != expected.threat {
        return None;
    }
    alert.touched = now;
    Some(expected.threat)
}

pub(super) fn owns_target(world: World<'_>, mob: Entity<'_>, id: i32) -> bool {
    alert_target(world, mob, id).is_some()
}

#[derive(Default)]
struct FamilyTarget {
    last_hurt: Option<i32>,
    pending: Option<i32>,
    target: Option<Threat>,
    adult: bool,
    active: bool,
    saw_at: i32,
}

impl StatefulGoal for FamilyTarget {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(ai), Ok(native), Ok(api)) =
            (mob_ai::require(), mobs::require(), entities::require())
        else {
            return false;
        };
        self.pending = None;
        self.target = None;
        self.active = false;
        if !wild(mob, native) {
            retire_alert(world, mob);
            return false;
        }
        let Some(age) = native.age(mob) else {
            retire_alert(world, mob);
            return false;
        };
        self.adult = age >= 0;
        if self.adult {
            if let Some(id) = ai.target(mob) {
                self.target = alert_target(world, mob, id);
            } else {
                retire_alert(world, mob);
            }
            return self.target.is_some();
        }
        retire_alert(world, mob);

        // Actual native HurtByTargetGoal admission, not a scan for a nearby
        // player. Only a new genuine hurt timestamp on the baby alerts peers.
        let Some((id, timestamp)) = ai.last_hurt_by(mob) else {
            return false;
        };
        if timestamp <= 0
            || self.last_hurt == Some(timestamp)
            || api.with_entity(world, id, |victim| {
                crate::mob_catalog::logical_entity_id(victim) != "minecraft:player"
                    || native.boolean_gamerule(world, "minecraft:universal_anger") == Some(false)
            }) != Some(true)
        {
            return false;
        }
        self.target = threat(world, mob, id);
        self.pending = self.target.map(|_| timestamp);
        self.target.is_some()
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(target), Ok(ai), Ok(goals), Ok(api), Ok(native)) = (
            self.target,
            mob_ai::require(),
            mob_ai::require_goal_control(),
            entities::require(),
            mobs::require(),
        ) else {
            return;
        };
        if !wild(mob, native) || threat(world, mob, target.id) != Some(target) {
            return;
        }
        self.saw_at = mob.age().unwrap_or_default();
        if self.adult {
            self.active = alert_target(world, mob, target.id) == Some(target);
            return;
        }

        let (Some(timestamp), Some(origin), Some(range)) = (
            self.pending.take(),
            mob.view(),
            mob.attribute_value("minecraft:follow_range"),
        ) else {
            return;
        };
        if native.age(mob).is_none_or(|age| age >= 0)
            || ai.last_hurt_by(mob) != Some((target.id, timestamp))
            || !goals.set_target(world, mob, Some(target.id))
        {
            return;
        }
        self.last_hurt = Some(timestamp);
        self.active = true;
        prune(world);
        // The inherited Java alert uses the lower-corner unit cube inflated
        // by the hurt animal's follow range and ten blocks vertically.
        let [x, y, z] = origin.position;
        for id in api.entities_in(
            world,
            [x - range, y - 10., z - range],
            [x + range + 1., y + 11., z + range + 1.],
            mob.id(),
        ) {
            api.with_entity(world, id, |peer| {
                let Some(peer_key) = key(world, peer) else {
                    return;
                };
                if wild(peer, native)
                    && native.age(peer).is_some_and(|age| age >= 0)
                    && goals.target(peer).is_none()
                    && threat(world, peer, target.id) == Some(target)
                    && goals.set_target(world, peer, Some(target.id))
                    && goals.target(peer) == Some(target.id)
                {
                    remember(peer_key, target);
                }
            });
        }
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(target), Some(now), Ok(ai), Ok(api), Ok(native)) = (
            self.target,
            mob.age(),
            mob_ai::require(),
            entities::require(),
            mobs::require(),
        ) else {
            return false;
        };
        if !self.active
            || !wild(mob, native)
            || native.age(mob).is_none_or(|age| (age >= 0) != self.adult)
            || ai.target(mob) != Some(target.id)
            || threat(world, mob, target.id) != Some(target)
            || (self.adult && alert_target(world, mob, target.id) != Some(target))
        {
            return false;
        }
        if api.with_entity(world, target.id, |source| ai.can_see(mob, source)) == Some(true) {
            self.saw_at = now;
        }
        now.saturating_sub(self.saw_at) <= 300
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.pending = None;
        if let Some(target) = self.target.take()
            && self.active
            && (!self.adult || forget(world, mob, target))
        {
            clear_owned_target(world, mob, target);
        }
        self.active = false;
    }
}
