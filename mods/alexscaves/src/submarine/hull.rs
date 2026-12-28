//! The released Submarine's physical hull lifecycle. The helm still owns
//! travel; the exact actor identity and persisted hull own damage and aging.

use moddedmc_api::{
    entities::{ENTITY_ALIVE, Entity},
    native_entity::DamageEvent,
};
use serde::{Deserialize, Serialize};

use super::{API, ID, sound};

pub(super) const DAMAGE_THRESHOLD: f64 = 10.;
const PARTIAL_DECAY_TICKS: i32 = 200;
const MAX_OXIDATION: u8 = 3;
const MAX_DAMAGE: u8 = 4;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Hull {
    kind: String,
    version: u8,
    pub(super) lights: bool,
    pub(super) damage: u8,
    pub(super) oxidation: u8,
    pub(super) waxed: bool,
    pub(super) initial_yaw: Option<f32>,
    #[serde(default)]
    pub(super) oxidize_time: Option<u32>,
    #[serde(default)]
    pub(super) damage_sustained: f64,
}

impl Hull {
    pub(super) fn new(yaw: Option<f32>) -> Self {
        Self {
            kind: ID.into(),
            version: 1,
            lights: false,
            damage: 0,
            oxidation: 0,
            waxed: false,
            initial_yaw: yaw,
            oxidize_time: None,
            damage_sustained: 0.,
        }
    }

    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let hull: Self = serde_json::from_slice(bytes).ok()?;
        (hull.kind == ID
            && hull.version == 1
            && hull.damage <= MAX_DAMAGE
            && hull.oxidation <= MAX_OXIDATION
            && hull.initial_yaw.is_none_or(f32::is_finite)
            && hull.oxidize_time.is_none_or(|v| v <= 72_000)
            && (-1. ..DAMAGE_THRESHOLD).contains(&hull.damage_sustained))
        .then_some(hull)
    }

    pub(super) fn on_load(&mut self, actor: Entity<'_>) {
        if self.oxidize_time.is_none() {
            self.oxidize_time = oxidation_interval(actor);
        }
        // The authored save writes a double and the authored reload reads
        // its integer value. Preserve that cold boundary without rounding
        // every live hit before it joins the cumulative damage.
        self.damage_sustained = self.damage_sustained.trunc();
    }

    pub(super) fn age(&mut self, actor: Entity<'_>) -> bool {
        let aging = self.age_oxidation(|| oxidation_interval(actor));
        let decayed = self.decay_hit_load(actor.age().unwrap_or(1));
        aging || decayed
    }

    fn age_oxidation(&mut self, interval: impl FnOnce() -> Option<u32>) -> bool {
        if self.waxed || self.oxidation == MAX_OXIDATION {
            return false;
        }
        match self.oxidize_time {
            Some(n) if n > 0 => {
                self.oxidize_time = Some(n - 1);
                true
            }
            previous => {
                let Some(next) = interval() else { return false };
                self.oxidize_time = Some(next);
                if previous == Some(0) {
                    self.oxidation += 1;
                }
                true
            }
        }
    }

    fn decay_hit_load(&mut self, tick: i32) -> bool {
        if tick % PARTIAL_DECAY_TICKS == 0 && self.damage_sustained > 0. {
            self.damage_sustained -= 1.;
            true
        } else {
            false
        }
    }

    /// True only when a full additional threshold strikes a critical hull.
    fn take_hit(&mut self, amount: f32) -> bool {
        self.damage_sustained += f64::from(amount);
        if self.damage_sustained < DAMAGE_THRESHOLD {
            return false;
        }
        self.damage_sustained = 0.;
        if self.damage == MAX_DAMAGE {
            true
        } else {
            self.damage += 1;
            false
        }
    }
}

pub(super) fn oxidation_interval(actor: Entity<'_>) -> Option<u32> {
    let roll = u32::try_from(actor.combat_random_int(2)?).ok()?;
    Some(24_000 * (2 + roll))
}

fn is_immune(key: &str) -> bool {
    // Alex's Caves 2.0.2's seven explicit native DamageTypes keys, over
    // and above ordinary removed/invulnerable actor admission.
    matches!(
        key,
        "minecraft:drown"
            | "minecraft:dry_out"
            | "minecraft:cactus"
            | "minecraft:hot_floor"
            | "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:fall"
    )
}

pub(super) fn hurt(event: DamageEvent<'_>) -> bool {
    let (Some(api), Some(key), Some(view)) = (API.get(), event.registry_key, event.actor.view())
    else {
        return false;
    };
    if is_immune(key)
        || event.actor.flags() & ENTITY_ALIVE == 0
        || !event.amount.is_finite()
        || event.amount <= 0.
    {
        return false;
    }
    let Some(mut hull) = api.actors.data(event.actor).as_deref().and_then(Hull::read) else {
        return false;
    };
    if hull.take_hit(event.amount) {
        let copper =
            fastnbt::to_bytes(&fastnbt::nbt!({"id": "minecraft:copper_ingot", "count": 1}))
                .expect("fixed copper salvage stack");
        let actor = event.actor;
        // The old loop re-draws its stopping bound on every condition,
        // including the two required pieces. Do not roll one uniform 2..4.
        let mut count = 0;
        while let Some(draw) = actor.combat_random_int(3) {
            if count >= 2 + draw {
                break;
            }
            count += 1;
        }
        if count < 2 {
            return false;
        }
        let jitter = || f64::from(actor.combat_random_float().unwrap_or(0.5)) * 0.2 - 0.1;
        let motions: Vec<_> = (0..count).map(|_| [jitter(), 0.2, jitter()]).collect();
        if !actor.discard() {
            return false;
        }
        for motion in motions {
            api.tools.spawn(event.world, view.position, motion, &copper);
        }
        sound(
            api,
            event.world,
            view.position,
            "alexscaves:submarine_destroy",
        );
        return true;
    }
    if key == "minecraft:lightning_bolt" && hull.oxidation > 0 && !hull.waxed {
        hull.oxidation = 0;
        hull.oxidize_time = oxidation_interval(event.actor);
    }
    if serde_json::to_vec(&hull).is_ok_and(|data| api.actors.set_data(event.actor, &data)) {
        sound(api, event.world, view.position, "alexscaves:submarine_hit");
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaded_hulls_advance_after_expiry_and_wax_freezes_the_exact_clock() {
        let mut hull = Hull::new(None);
        hull.oxidize_time = Some(1);
        assert!(hull.age_oxidation(|| unreachable!()));
        assert_eq!((hull.oxidation, hull.oxidize_time), (0, Some(0)));
        hull.waxed = true;
        assert!(!hull.age_oxidation(|| unreachable!()));
        assert_eq!((hull.oxidation, hull.oxidize_time), (0, Some(0)));
        hull.waxed = false;
        assert!(hull.age_oxidation(|| Some(48_000)));
        assert_eq!((hull.oxidation, hull.oxidize_time), (1, Some(48_000)));
        hull.oxidation = 3;
        assert!(!hull.age_oxidation(|| unreachable!()));
    }

    #[test]
    fn damage_is_cumulative_decays_and_overkill_does_not_skip_tiers() {
        let mut hull = Hull::new(None);
        hull.damage = 2;
        assert!(!hull.take_hit(5.25));
        assert!(!hull.decay_hit_load(199));
        assert!(hull.decay_hit_load(200));
        assert_eq!(hull.damage_sustained, 4.25);
        assert!(!hull.take_hit(5.75));
        assert_eq!((hull.damage, hull.damage_sustained), (3, 0.));
        assert!(!hull.take_hit(100.));
        assert_eq!(hull.damage, 4);
        assert!(hull.take_hit(10.));
        assert!(is_immune("minecraft:fall"));
        assert!(!is_immune("minecraft:player_attack"));
    }
}
