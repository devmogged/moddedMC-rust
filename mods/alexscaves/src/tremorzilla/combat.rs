//! Rider and autonomous melee share the released hit, immunity and terrain paths.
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
    mob_ai,
    mobs::{self, Mobs, TameFamily},
    player_actions::{self, ACTION_HELD, ACTION_PRESSED, ACTION_RELEASED},
};

use super::{ID, Key, tail, terrain};

const ACTION: &str = "alexscaves:tremorzilla_attack";
// The companion sends a renewal every four client ticks while held and a
// release edge. A missed release can never become continuous autonomous fire.
const HELD_LEASE: i64 = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Attack {
    Scratch,
    Stomp(bool),
    Bite,
    Tail(bool),
    Roar(bool),
}

impl Attack {
    fn impact(self) -> i64 {
        if self == Self::Bite { 10 } else { 18 }
    }

    fn duration(self) -> i64 {
        match self {
            Self::Bite => 25,
            Self::Tail(_) => 40,
            Self::Roar(_) => 60,
            _ => 35,
        }
    }

    fn sound(self) -> &'static str {
        match self {
            Self::Scratch => "alexscaves:tremorzilla_scratch_attack",
            Self::Stomp(_) => "alexscaves:tremorzilla_stomp_attack",
            Self::Bite => "alexscaves:tremorzilla_bite",
            Self::Tail(_) => "alexscaves:tremorzilla_tail_attack",
            Self::Roar(_) => "alexscaves:tremorzilla_roar",
        }
    }

    /// Local strike centre, radius, knockback, horizontal distance only.
    fn geometry(self, scale: f64) -> ([f64; 3], f64, f64, bool) {
        match self {
            Self::Scratch => ([0., 5. * scale, 6. * scale], 6., 2., true),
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
            Self::Bite => ([0., 7. * scale, 5. * scale], 7.5, 2., true),
            Self::Tail(_) | Self::Roar(_) => unreachable!("not an ordinary strike"),
        }
    }

    fn wild(
        random: f32,
        water: bool,
        adult: bool,
        side: impl FnOnce() -> Option<bool>,
    ) -> Option<Self> {
        if random < 0.25 {
            let _ = side()?;
            Some(Self::Scratch)
        } else if random < 0.5 && adult && !water {
            Some(Self::Stomp(side()?))
        } else if random < 0.75 && adult && !water {
            Some(Self::Tail(side()?))
        } else {
            Some(Self::Bite)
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
    initial_yaw: f32,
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
    roar_ready: i64,
    last_scare: i64,
    tail: Option<tail::Pose>,
    prior_body_yaw: Option<f32>,
    swim_blend: f32,
}

static LIVE: LazyLock<Mutex<HashMap<Key, Combat>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    player_actions::require()?;
    moddedmc_api::loaded_volume::require_movement_shapes()?;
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
    Some(Windup {
        what,
        began: now,
        initial_yaw: view.body_yaw,
    })
}

pub(super) fn fixes_wild_look(key: Key, now: i64) -> bool {
    LIVE.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .and_then(|combat| combat.strike)
        .is_some_and(|strike| {
            (0..strike.what.duration()).contains(&(now - strike.began))
                && matches!(strike.what, Attack::Stomp(_) | Attack::Tail(_))
        })
}

/// Carry on the animation after the selector moves or loses its target.
/// Do not start another while the mounted lease, chew or beam owns the body.
pub(super) fn wild_begin(world: World<'_>, mob: Entity<'_>, key: Key, now: i64, close: bool) {
    let (Ok(mobs), Some(view)) = (mobs::require(), mob.view()) else {
        return;
    };
    if super::chewing(key, mob) || super::beam::has_animation(key) {
        return;
    }
    let adult = mobs.age(mob).is_some_and(|age| age >= 0);
    let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let state = live.entry(key).or_default();
    reset_after_gap(state, now);
    if state
        .strike
        .is_some_and(|s| now - s.began < s.what.duration())
    {
        return;
    }
    state.strike = None;
    let what = if close {
        let (Some(random), Some(depths)) = (mob.combat_random_float(), mob.fluid_depths()) else {
            return;
        };
        let Some(attack) = Attack::wild(random, depths[0] > 0., adult, || {
            mob.combat_random_int(2).map(|value| value == 0)
        }) else {
            return;
        };
        attack
    } else {
        if !adult
            || now < state.roar_ready
            || super::beam::pending(mob)
            || effects::require()
                .is_ok_and(|fx| fx.has_effect(mob, "alexscaves:stunned") == Some(true))
        {
            return;
        }
        // Both animation variants have distinct active fear windows and
        // share the released 300..699 loaded-tick cooldown.
        let (Some(alt), Some(delay)) = (mob.combat_random_int(2), mob.combat_random_int(400))
        else {
            return;
        };
        state.roar_ready = now.saturating_add(300 + i64::from(delay));
        Attack::Roar(alt == 0)
    };
    state.strike = Some(Windup {
        what,
        began: now,
        initial_yaw: view.body_yaw,
    });
    drop(live);
    if matches!(what, Attack::Roar(_))
        && let Ok(fx) = effects::require()
    {
        fx.play_entity_sound(world, mob.id(), what.sound(), SOUND_NEUTRAL, 8., 1.);
    }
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

enum Impact {
    Ordinary(Attack),
    Tail([[f64; 3]; 5]),
    Scare { reset: bool },
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>, key: Key, now: i64) {
    let (Some(mut view), Some(body), Some(depths), Ok(api)) =
        (mob.view(), mob.body(), mob.fluid_depths(), mobs::require())
    else {
        return;
    };
    let swimming = depths.into_iter().any(|depth| depth > 2.);
    let sitting = api.ordered_to_sit(mob);
    let adult = api.age(mob).is_some_and(|age| age >= 0);
    let height = body.max[1] - body.min[1];
    let previous_yaw = view.body_yaw;
    let (sound, impact) = {
        let mut live = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if mob.flags() & ENTITY_ALIVE == 0 {
            live.remove(&key);
            return;
        }
        if now.rem_euclid(32) == 0 {
            live.retain(|&(dimension, _, _), state| {
                dimension != key.0
                    || state
                        .last_advanced
                        .or(state.strike.map(|s| s.began))
                        .is_some_and(|last| now.saturating_sub(last) <= 40)
            });
        }
        let state = live.entry(key).or_default();
        // A lifecycle callback may be repeated within one game tick.
        if state.last_advanced == Some(now) {
            return;
        }
        reset_after_gap(state, now);
        state.last_advanced = Some(now);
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
        if state.strike.is_none()
            && let Some(held) = state.held
            && let Ok(entities) = entities::require()
            && let Some(Some(view)) =
                entities.with_entity(world, held.rider, |player| controlling(mob, player))
            && !super::chewing(key, mob)
            && !super::beam::has_animation(key)
        {
            state.strike = begin(mob, view, now);
        }

        let tail_frame = state.strike.and_then(|s| match s.what {
            Attack::Tail(left) => Some((s.initial_yaw, left, now - s.began)),
            _ => None,
        });
        if let Some((initial_yaw, left, frame)) = tail_frame {
            view.body_yaw = tail::whip_yaw(
                initial_yaw,
                state.prior_body_yaw.unwrap_or(view.body_yaw),
                left,
                frame,
            );
        }
        state.prior_body_yaw = Some(view.body_yaw);
        state.swim_blend = (state.swim_blend + if swimming { 0.2 } else { -0.2 }).clamp(0., 1.);
        let tail = state
            .tail
            .get_or_insert_with(|| tail::Pose::new(view.body_yaw));
        if !swimming {
            tail.settle_feet(
                world,
                mob,
                view,
                previous_yaw,
                if adult { 1. } else { 0.15 },
            );
        }
        tail.step(
            view,
            tail::TailStep {
                age: mob.age().unwrap_or_default(),
                swimming,
                swim_blend: state.swim_blend,
                sitting,
                whip: tail_frame.map(|(yaw, _, frame)| (yaw, frame)),
            },
        );
        let Some(strike) = state.strike else { return };
        let frame = now - strike.began;
        let impact = match strike.what {
            Attack::Tail(_) if (10..25).contains(&frame) => Some(Impact::Tail(tail.centres(
                view,
                height,
                swimming,
                tail.leg_offset(state.swim_blend),
            ))),
            Attack::Roar(second) if ((if second { 16 } else { 11 })..50).contains(&frame) => {
                let reset = now.saturating_sub(state.last_scare) > 5;
                if reset {
                    state.last_scare = now;
                }
                Some(Impact::Scare { reset })
            }
            Attack::Tail(_) | Attack::Roar(_) => None,
            attack if frame == attack.impact() => Some(Impact::Ordinary(attack)),
            _ => None,
        };
        (
            (frame == 2 && !matches!(strike.what, Attack::Roar(_))).then_some(strike.what.sound()),
            impact,
        )
    };
    if view.body_yaw != previous_yaw {
        mob.change(&EntityChange {
            mask: SET_BODY_YAW,
            body_yaw: view.body_yaw,
            ..Default::default()
        });
    }
    if let (Some(sound), Ok(effects)) = (sound, effects::require()) {
        let pitch = (if adult { 1. } else { 1.5 })
            + (mob.combat_random_float().unwrap_or(0.5) - mob.combat_random_float().unwrap_or(0.5))
                * 0.2;
        effects.play_entity_sound(world, mob.id(), sound, SOUND_NEUTRAL, 4., pitch);
    }
    match impact {
        Some(Impact::Ordinary(attack)) => {
            let (local, radius, strength, horizontal) =
                attack.geometry(if adult { 1. } else { f64::from(0.15_f32) });
            let location = centre(view, local);
            hit(
                world,
                mob,
                location,
                radius,
                strength,
                horizontal,
                !matches!(attack, Attack::Stomp(_)),
            );
            match attack {
                Attack::Scratch => terrain::melee(world, mob, location, 3.),
                Attack::Bite => terrain::melee(world, mob, location, 4.),
                _ => {}
            }
        }
        Some(Impact::Tail(centres)) => {
            for (i, center) in centres.into_iter().enumerate() {
                hit(
                    world,
                    mob,
                    center,
                    if i < 3 { 4. } else { 3. },
                    2.,
                    true,
                    true,
                );
            }
            for (i, center) in centres.into_iter().enumerate() {
                terrain::melee(world, mob, center, if i < 3 { 2. } else { 1. });
            }
        }
        Some(Impact::Scare { reset }) => {
            if let Ok(ai) = mob_ai::require() {
                use crate::tremorsaurus_hunt::{Roar, scare};
                scare(world, mob, ai, reset, Roar::LargeKaiju);
            }
        }
        None => {}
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

fn hit(
    world: World<'_>,
    mob: Entity<'_>,
    location: [f64; 3],
    radius: f64,
    strength: f64,
    horizontal: bool,
    hits_kaiju: bool,
) {
    let (Some(view), Ok(api), Ok(entities)) = (mob.view(), mobs::require(), entities::require())
    else {
        return;
    };
    let owner = api.pet_owner(mob);
    for id in entities.entities_matching(
        world,
        location.map(|axis| axis - radius),
        location.map(|axis| axis + radius),
        mob.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |other| {
            let Some(target) = other.view() else { return };
            let kind = crate::mob_catalog::logical_entity_id(other);
            let kaiju = is_kaiju(kind);
            if target.kind & ENTITY_LIVING == 0
                || other.flags() & ENTITY_ALIVE == 0
                || kind == ID
                || kaiju && !hits_kaiju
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
        assert!(Attack::Stomp(true).geometry(1.).0[0] > 0.);
        assert!(Attack::Stomp(false).geometry(1.).0[0] < 0.);
        assert!((Attack::Stomp(true).geometry(1.).1 - 7.3).abs() < 0.00001);
    }

    #[test]
    fn wild_quarters_do_not_draw_a_side_for_juvenile_or_wet_fallbacks() {
        assert_eq!(
            Attack::wild(0.249, true, false, || Some(true)),
            Some(Attack::Scratch)
        );
        assert_eq!(
            Attack::wild(0.25, false, true, || Some(false)),
            Some(Attack::Stomp(false))
        );
        assert_eq!(
            Attack::wild(0.5, false, true, || Some(true)),
            Some(Attack::Tail(true))
        );
        for (draw, water, adult) in [(0.3, true, true), (0.6, false, false), (0.75, false, true)] {
            assert_eq!(
                Attack::wild(draw, water, adult, || unreachable!()),
                Some(Attack::Bite)
            );
        }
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
        let scratch = centre(view, Attack::Scratch.geometry(1.).0);
        assert!((scratch[0] - 4.).abs() < 0.0001 && (scratch[2] - 20.).abs() < 0.0001);
        assert!(!in_reach(scratch, [4., 3., 20.], 6., false));
        assert!(in_reach(scratch, [4., 3., 20.], 6., true));
        assert_eq!(knockback(view, [10., 5., 23.], 2.), Some([0.1, 0.4, 2.]));
        assert_eq!(knockback(view, [10., 5., 23.], 0.), None);
    }
}
