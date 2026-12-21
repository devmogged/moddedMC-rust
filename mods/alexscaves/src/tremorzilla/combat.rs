//! Ordinary rider-directed melee from Alex's Caves 2.0.2. Tail/beam and
//! the original mob-griefing block pass use different release mechanics.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{
        EntityChange, EntityView, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW, SOUND_NEUTRAL,
    },
    content::World,
    effects,
    entities::{self, ENTITY_ALIVE, ENTITY_LIVING, Entity},
    mobs::{self, Mobs, TameFamily},
    player_actions::{self, ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED},
};

use super::{ID, Key};

const ACTION: &str = "alexscaves:tremorzilla_attack";
// The companion sends a renewal every four client ticks while held and a
// release edge. A missed release can never become continuous autonomous fire.
const HELD_LEASE: i64 = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Attack {
    Scratch,
    Stomp(bool),
    Bite,
}

impl Attack {
    fn impact(self) -> i64 {
        if self == Self::Bite { 10 } else { 18 }
    }

    fn duration(self) -> i64 {
        if self == Self::Bite { 25 } else { 35 }
    }

    fn sound(self) -> &'static str {
        match self {
            Self::Scratch => "alexscaves:tremorzilla_scratch_attack",
            Self::Stomp(_) => "alexscaves:tremorzilla_stomp_attack",
            Self::Bite => "alexscaves:tremorzilla_bite",
        }
    }

    /// Local strike centre, radius, knockback, horizontal distance only.
    fn geometry(self) -> ([f64; 3], f64, f64, bool) {
        // Only adult owners enter the ride path; adult release scale is one.
        match self {
            Self::Scratch => ([0., 5., 6.], 6., 2., true),
            Self::Stomp(left) => (
                [
                    if left {
                        f64::from(2.2_f32)
                    } else {
                        -f64::from(2.2_f32)
                    },
                    0.,
                    f64::from(1.2_f32),
                ],
                f64::from(0.3_f32 + 2. + 5.),
                0.5,
                false,
            ),
            Self::Bite => ([0., 7., 5.], 7.5, 2., true),
        }
    }

    fn choose(random: f32, water: bool, side: impl FnOnce() -> Option<bool>) -> Option<Self> {
        if random < 0.33 {
            // Scratch sides have the same live geometry and sound, but both
            // spend the release's side draw before that common effect.
            let _ = side()?;
            Some(Self::Scratch)
        } else if random < 0.66 && !water {
            Some(Self::Stomp(side()?))
        } else {
            Some(Self::Bite)
        }
    }
}

#[derive(Clone, Copy)]
struct Windup {
    what: Attack,
    began: i64,
}

#[derive(Clone, Copy)]
struct Held {
    rider: i32,
    expires: i64,
}

#[derive(Default)]
struct Combat {
    last_advanced: Option<i64>,
    held: Option<Held>,
    strike: Option<Windup>,
}

static LIVE: LazyLock<Mutex<HashMap<Key, Combat>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    player_actions::require()?;
    effects::require()?.require_entity_sound()
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    player_actions::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add(
            registry,
            ACTION,
            "key.alexscaves.tremorzilla_attack",
            "moddedmc:mounted_attack/alexscaves:tremorzilla",
            ACTION_PRESSED | ACTION_HELD | ACTION_RELEASED,
            on_action,
        )
}

pub(super) fn controlling(mob: Entity<'_>, player: Entity<'_>) -> Option<EntityView> {
    let api = mobs::require().ok()?;
    if api.kind(mob) != Some(ID)
        || mob.flags() & ENTITY_ALIVE == 0
        || api.age(mob).is_none_or(|age| age < 0)
        || player.flags() & ENTITY_ALIVE == 0
        || api.passengers(mob).first() != Some(&player.id())
        || player.vehicle() != Some(mob.id())
    {
        return None;
    }
    let owner = api.pet_owner(mob)?;
    (api.uuid(player) == Some(owner)).then(|| player.view())?
}

pub(super) fn melee_in_progress(key: Key, now: i64) -> bool {
    LIVE.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .and_then(|combat| combat.strike)
        .is_some_and(|strike| (0..strike.what.duration()).contains(&(now - strike.began)))
}

fn reset_after_gap(state: &mut Combat, now: i64) {
    if state
        .last_advanced
        .is_some_and(|last| now < last || now.saturating_sub(last) > 2)
    {
        *state = Combat::default();
    }
}

fn begin(mob: Entity<'_>, view: EntityView, now: i64) -> Option<Windup> {
    let in_water = mob.fluid_depths()?[0] > 0.;
    let what = Attack::choose(mob.combat_random_float()?, in_water, || {
        mob.combat_random_int(2).map(|value| value == 0)
    })?;
    mob.change(&EntityChange {
        mask: SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
        yaw: view.head_yaw,
        head_yaw: view.head_yaw,
        body_yaw: view.head_yaw,
        ..Default::default()
    });
    mob.set_pitch(view.pitch);
    Some(Windup { what, began: now })
}

fn on_action(world: World<'_>, player: Entity<'_>, _: &str, phase: u8) {
    let (Some(vehicle), Ok(entities), Ok(api)) =
        (player.vehicle(), entities::require(), mobs::require())
    else {
        return;
    };
    entities.with_entity(world, vehicle, |mob| {
        let (Some(view), Some((key, now, _))) =
            (controlling(mob, player), super::location(world, mob, api))
        else {
            return;
        };
        let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if phase == ACTION_RELEASED {
            if let Some(state) = live.get_mut(&key)
                && state.held.is_some_and(|held| held.rider == player.id())
            {
                state.held = None;
            }
            return;
        }
        live.retain(|&(dimension, _, _), state| {
            dimension != key.0
                || state
                    .last_advanced
                    .or(state.strike.map(|strike| strike.began))
                    .is_some_and(|last| now.saturating_sub(last) <= 40)
        });
        let state = live.entry(key).or_default();
        reset_after_gap(state, now);
        state.held = Some(Held {
            rider: player.id(),
            expires: now.saturating_add(HELD_LEASE),
        });
        if state.strike.is_none() && !super::chewing(key, mob) {
            state.strike = begin(mob, view, now);
        }
    });
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>, key: Key, now: i64) {
    let (sound, impact) = {
        let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(state) = live.get_mut(&key) else {
            return;
        };
        // A lifecycle callback may be repeated within one game tick.
        if state.last_advanced == Some(now) {
            return;
        }
        reset_after_gap(state, now);
        state.last_advanced = Some(now);
        if mob.flags() & ENTITY_ALIVE == 0 {
            live.remove(&key);
            return;
        }
        if let Some(strike) = state.strike
            && now - strike.began >= strike.what.duration()
        {
            state.strike = None;
        }
        if let Some(held) = state.held
            && held.expires < now
        {
            state.held = None;
        }
        if state.strike.is_none() {
            if let Some(held) = state.held
                && let Ok(entities) = entities::require()
                && let Some(Some(view)) =
                    entities.with_entity(world, held.rider, |player| controlling(mob, player))
                && !super::chewing(key, mob)
                && !super::beam::has_animation(key)
            {
                state.strike = begin(mob, view, now);
            } else {
                live.remove(&key);
                return;
            }
        }
        let Some(strike) = state.strike else { return };
        let frame = now - strike.began;
        (
            (frame == 2).then_some(strike.what.sound()),
            (frame == strike.what.impact()).then_some(strike.what),
        )
    };
    if let (Some(sound), Ok(effects)) = (sound, effects::require()) {
        effects.play_entity_sound(world, mob.id(), sound, SOUND_NEUTRAL, 4., 1.);
    }
    if let Some(attack) = impact {
        hit(world, mob, attack);
    }
}

fn centre(view: EntityView, local: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = local;
    let [bx, by, bz] = view.position;
    let (sine, cosine) = (-view.body_yaw.to_radians()).sin_cos();
    let (sine, cosine) = (f64::from(sine), f64::from(cosine));
    [
        bx + x * cosine + z * sine,
        by + y,
        bz + z * cosine - x * sine,
    ]
}

pub(super) const fn is_kaiju(id: &str) -> bool {
    // These release classes implement KaijuMob directly or via SauropodBase.
    matches!(
        id.as_bytes(),
        b"alexscaves:atlatitan"
            | b"alexscaves:luxtructosaurus"
            | b"alexscaves:hullbreaker"
            | b"alexscaves:gum_worm"
            | b"alexscaves:gum_worm_segment"
            | b"alexscaves:tremorzilla"
    )
}

fn hit(world: World<'_>, mob: Entity<'_>, attack: Attack) {
    let (Some(view), Ok(api), Ok(entities)) = (mob.view(), mobs::require(), entities::require())
    else {
        return;
    };
    let (local, radius, strength, horizontal) = attack.geometry();
    let location = centre(view, local);
    let owner = api.pet_owner(mob);
    for id in entities.entities_in(
        world,
        location.map(|axis| axis - radius),
        location.map(|axis| axis + radius),
        mob.id(),
    ) {
        entities.with_entity(world, id, |other| {
            let Some(target) = other.view() else { return };
            let kind = crate::mob_catalog::logical_entity_id(other);
            let kaiju = is_kaiju(kind);
            if target.kind & ENTITY_LIVING == 0
                || other.flags() & ENTITY_ALIVE == 0
                || kind == ID
                || kaiju && matches!(attack, Attack::Stomp(_))
                || protected(world, entities, api, mob, other, kind, owner)
                || api.game_mode(other) == Some(3)
                || !in_reach(location, target.position, radius, horizontal)
                || other.hurt_by(mob.id(), "minecraft:mob_attack", 10.) != Some(true)
            {
                return;
            }
            // The original's resistance and velocity inputs come from the
            // *attacker*, not the victim's normal knockback attributes.
            let adjusted = if kaiju {
                strength
                    * (1.
                        - mob
                            .attribute_value("minecraft:knockback_resistance")
                            .unwrap_or(1.))
            } else {
                strength
            };
            if let Some(motion) = knockback(view, target.position, adjusted) {
                other.change(&EntityChange {
                    mask: SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        });
    }
}

pub(super) fn protected(
    world: World<'_>,
    entities: entities::Entities,
    api: Mobs,
    mob: Entity<'_>,
    target: Entity<'_>,
    kind: &str,
    owner: Option<[u8; 16]>,
) -> bool {
    if api.allied(target, mob) {
        return true;
    }
    let Some(owner) = owner else {
        return api.allied(mob, target);
    };
    if api.uuid(target) == Some(owner) {
        return true;
    }
    // DinosaurEntity treats another TamableAnimal separately from the
    // owner's team. Use the release class for Caves' disguised carriers.
    let tamable = api.tame_status(target, TameFamily::TamableAnimal).is_some()
        || matches!(
            kind,
            "alexscaves:atlatitan"
                | "alexscaves:candicorn"
                | "alexscaves:grottoceratops"
                | "alexscaves:luxtructosaurus"
                | "alexscaves:raycat"
                | "alexscaves:relicheirus"
                | "alexscaves:subterranodon"
                | "alexscaves:tremorsaurus"
                | "alexscaves:tremorzilla"
                | "alexscaves:vallumraptor"
        );
    if tamable {
        return api.pet_owner(target) == Some(owner);
    }
    entities
        .with_entity_uuid(world, owner, |local, player| {
            local.dimension_id() == world.dimension_id() && api.allied(player, target)
        })
        .unwrap_or_else(|| api.allied(mob, target))
}

fn in_reach(centre: [f64; 3], target: [f64; 3], radius: f64, horizontal: bool) -> bool {
    let [dx, dy, dz] = std::array::from_fn(|n| target[n] - centre[n]);
    dx * dx + dz * dz + if horizontal { 0. } else { dy * dy } <= radius * radius
}

pub(super) fn knockback(view: EntityView, target: [f64; 3], strength: f64) -> Option<[f64; 3]> {
    if strength <= 0. {
        return None;
    }
    let dx = target[0] - view.position[0];
    let dz = target[2] - view.position[2];
    let len = dx.hypot(dz);
    let factor = if len < 1e-4 { 0. } else { strength / len };
    let [x, y, z] = view.motion;
    let up = if view.on_ground {
        0.4_f64.min(y * 0.5 + strength)
    } else {
        y
    };
    Some([x * 0.5 + dx * factor, up, z * 0.5 + dz * factor])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_thresholds_and_wet_refusal_keep_distinct_frames() {
        assert_eq!(
            Attack::choose(0.329, false, || Some(true)),
            Some(Attack::Scratch)
        );
        assert_eq!(
            Attack::choose(0.33, false, || Some(true)),
            Some(Attack::Stomp(true))
        );
        assert_eq!(
            Attack::choose(0.65, false, || Some(false)),
            Some(Attack::Stomp(false))
        );
        assert_eq!(
            Attack::choose(0.65, true, || panic!("no side draw for wet bite")),
            Some(Attack::Bite)
        );
        assert_eq!(
            Attack::choose(0.66, false, || panic!("no side draw for bite")),
            Some(Attack::Bite)
        );
        assert_eq!(
            (Attack::Scratch.impact(), Attack::Scratch.duration()),
            (18, 35)
        );
        assert_eq!((Attack::Bite.impact(), Attack::Bite.duration()), (10, 25));
        assert!(Attack::Stomp(true).geometry().0[0] > 0.);
        assert!(Attack::Stomp(false).geometry().0[0] < 0.);
        assert!((Attack::Stomp(true).geometry().1 - 7.3).abs() < 0.00001);
    }

    #[test]
    fn rotated_release_centres_and_attacker_based_knockback() {
        let view = EntityView {
            position: [10., 5., 20.],
            body_yaw: 90.,
            on_ground: true,
            motion: [0.2, 0., 0.],
            ..Default::default()
        };
        let scratch = centre(view, Attack::Scratch.geometry().0);
        assert!((scratch[0] - 4.).abs() < 0.0001 && (scratch[2] - 20.).abs() < 0.0001);
        assert!(!in_reach(scratch, [4., 3., 20.], 6., false));
        assert!(in_reach(scratch, [4., 3., 20.], 6., true));
        assert_eq!(knockback(view, [10., 5., 23.], 2.), Some([0.1, 0.4, 2.]));
        assert_eq!(knockback(view, [10., 5., 23.], 0.), None);
    }
}
