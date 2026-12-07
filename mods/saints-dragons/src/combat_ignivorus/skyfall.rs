//! Ignivorus UltimateAbility and its expanding SkyfallEntity (0.9.88).
use super::*;
use moddedmc_api::effects::ParticleOption;

pub(super) const DURATION: i32 = 280;
const EXPLOSION: i32 = 125;
const PHASE2_OFFSET: i32 = 16;

pub(super) fn wild_ready(mob: Entity<'_>, s: &State) -> bool {
    let fraction = crate::dragon_config::extra("ignivorus", "ultimate_trigger_health_fraction", 0.6)
        .clamp(0.0, 1.0) as f32;
    !s.phase_two
        && !s.ultimate_used
        && !taming::is_tamed(mob)
        && fraction > 0.0
        && now() >= s.ready[Attack::Skyfall.index()]
        && MOBS
            .get()
            .and_then(|m| m.health(mob))
            .is_some_and(|(hp, max)| hp <= max * fraction)
}

fn offset(phase_two: bool, air: bool) -> i32 {
    if phase_two && !air { PHASE2_OFFSET } else { 0 }
}

pub(super) fn freeze(mob: Entity<'_>, air: bool) {
    if air && let Some(mobs) = MOBS.get() {
        mobs.set_no_gravity(mob, true);
    }
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion: [0.0; 3],
        ..Default::default()
    });
    mob.reset_fall_distance();
}

pub(super) fn animation(s: &State) -> &'static str {
    if s.skyfall_air {
        "skyfall_air"
    } else if s.skyfall_offset != 0 {
        "skyfall_phase2"
    } else {
        "skyfall"
    }
}

pub(super) fn begin(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    view: EntityView,
    aerial: bool,
) {
    // UltimateAbility selects its controller using isAerial(), not physical
    // ground contact: a jumping dragon still uses the ground animation.
    s.skyfall_air = aerial;
    s.skyfall_offset = offset(s.phase_two, s.skyfall_air);
    s.age = s.skyfall_offset;
    s.skyfall_transition = s.rider.is_none()
        && wild_ready(mob, s)
        && (aerial || abilities::grounded_for_action(world, mob, false));
    if s.skyfall_transition {
        s.wild_phase_target = Some(s.target);
    }
    if s.skyfall_transition {
        s.ultimate_used = true;
    }
    s.locked_until = now() + i64::from(DURATION - s.skyfall_offset);
    s.phase_animation = None;
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    freeze(mob, s.skyfall_air);
    let clip = animation(s);
    crate::multipart::trigger(world, mob, clip);
    let duration = match clip {
        "skyfall_air" => 300,
        "skyfall_phase2" => 264,
        _ => 280,
    };
    tracked_sound(world, mob, view.position, clip, 1.0, 1.0, duration);
}

pub(super) fn unlock(mob: Entity<'_>, s: &mut State) {
    if s.skyfall_air
        && let Some(mobs) = MOBS.get()
    {
        mobs.set_no_gravity(mob, false);
    }
    s.locked_until = now();
}

pub(super) fn interrupt(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    crate::multipart::stop(world, mob, animation(s));
    unlock(mob, s);
}

pub(super) fn finish_ai(mob: Entity<'_>, s: &mut State) {
    unlock(mob, s);
    if s.skyfall_transition {
        s.skyfall_transition = false;
        if s.skyfall_air {
            s.queue_phase_landing(now());
        } else {
            s.skyfall_idle_until = Some(now() + 10);
            s.locked_until = now() + 11;
        }
    }
}

pub(super) fn advance_transition(
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    view: EntityView,
) -> bool {
    if s.skyfall_wait_landing {
        if taming::is_tamed(mob) || crate::stun::ignivorus_stunned(mob) || s.phase_two {
            s.skyfall_wait_landing = false;
            return false;
        }
        if !view.on_ground {
            crate::combat::air::land_at(world, mob, view, view.position, 0.0, 0.45);
            return true;
        }
        if s.attack.is_some() || now() < s.locked_until || now() < s.leap.recovery_until {
            return false;
        }
        crate::combat::air::stop(mob);
        s.skyfall_wait_landing = false;
        s.skyfall_idle_until = Some(now() + 10);
        s.locked_until = now() + 11;
    }
    if let Some(until) = s.skyfall_idle_until {
        if taming::is_tamed(mob) || crate::stun::ignivorus_stunned(mob) || !view.on_ground {
            s.skyfall_idle_until = None;
            return false;
        }
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        freeze(mob, false);
        if now() >= until {
            s.skyfall_idle_until = None;
            s.phase_two = true;
            s.ultimate_used = true;
            s.phase_ready = 0;
            s.locked_until = now() + 17;
            s.phase_animation = Some(true);
            crate::multipart::trigger(world, mob, "phase2_enter");
            tracked_sound(world, mob, view.position, "phase2_enter", 1.0, 1.0, 47);
        }
        return true;
    }
    if s.phase_animation == Some(true) && now() < s.locked_until {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        freeze(mob, false);
        return true;
    }
    false
}

// The native particle interface accepts vanilla particle types only. Preserve
// the source's timing, positions, counts and directions using vanilla visuals.
const CUES: [(i32, &str, u32); 8] = [
    (100, "minecraft:reverse_portal", 40),
    (101, "minecraft:flame", 32),
    (105, "minecraft:small_flame", 64),
    (107, "minecraft:lava", 24),
    (117, "minecraft:crit", 48),
    (119, "minecraft:explosion", 1),
    (119, "minecraft:flash", 1),
    (121, "minecraft:firework", 32),
];

fn viewers(world: World<'_>, base: [f64; 3]) -> Vec<i32> {
    let Some(entities) = ENTITIES.get() else {
        return Vec::new();
    };
    entities
        .players(world)
        .into_iter()
        .filter(|id| {
            entities
                .with_entity(world, *id, |e| {
                    e.view()
                        .is_some_and(|v| length(sub(v.position, base)) <= 128.0)
                })
                .unwrap_or(false)
        })
        .collect()
}

fn emit(
    world: World<'_>,
    ids: &[i32],
    kind: &str,
    at: [f64; 3],
    spread: [f64; 3],
    speed: f32,
    count: u32,
) {
    if let Some(effects) = EFFECTS.get() {
        for &id in ids {
            effects.particles_with_options(
                world,
                kind,
                at,
                spread,
                speed,
                count,
                ParticleOption::None,
                Some(id),
            );
        }
    }
}

fn random() -> f64 {
    crate::ai::random(1 << 24) as f64 / (1 << 24) as f64
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>, s: &mut State, at: [f64; 3], yaw: f32) {
    let base = add(at, [0.0, 20.0, 0.0]);
    for (tick, kind, count) in CUES {
        if s.age == tick {
            emit(
                world,
                &viewers(world, base),
                kind,
                base,
                [2.0; 3],
                0.1,
                count,
            );
        }
    }
    if s.age != EXPLOSION {
        return;
    }
    let center = add(at, [0.0, 1.0, 0.0]);
    crate::effect_actors::skyfall::spawn_nova(world, mob, at, s.skyfall_air);
    if let Some(effects) = EFFECTS.get() {
        crate::config::screen_shake(effects, world, mob.id(), 30.0, 3.5, 0, 0.025);
    }
    let ids = viewers(world, base);
    emit(
        world,
        &ids,
        "minecraft:explosion_emitter",
        base,
        [0.0; 3],
        0.0,
        1,
    );
    emit(world, &ids, "minecraft:firework", base, [0.0; 3], 0.0, 1);
    if !s.skyfall_air {
        for side in 0..4 {
            let dir = forward(yaw + side as f32 * 90.0);
            emit(
                world,
                &ids,
                "minecraft:flame",
                add(center, scale(dir, 2.0)),
                scale(dir, 4.0),
                1.0,
                0,
            );
        }
        emit(
            world,
            &ids,
            "minecraft:campfire_cosy_smoke",
            add(at, [0.0, 0.24, 0.0]),
            [4.0, 0.0, 4.0],
            0.1,
            40,
        );
    }
    emit(world, &ids, "minecraft:smoke", at, [4.0; 3], 0.1, 32);
    for i in 0..160 {
        let theta = random() * std::f64::consts::TAU;
        let phi = (1.0 - random() * 1.4).acos();
        let dir = [theta.cos() * phi.sin(), phi.cos(), theta.sin() * phi.sin()];
        let pos = add(base, scale(dir, 8.0 + random() * 8.0));
        let vel = add(
            scale(dir, 1.2 + random()),
            [0.0, 0.05 + random() * 0.25, 0.0],
        );
        emit(
            world,
            &ids,
            if i < 96 {
                "minecraft:flame"
            } else {
                "minecraft:firework"
            },
            pos,
            vel,
            1.0,
            0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skyfall_ability_timing_matches_java() {
        assert_eq!(DURATION, 280);
        assert_eq!(EXPLOSION - offset(true, false), 109);
        assert_eq!(DURATION - offset(true, false), 264);
        assert_eq!(offset(true, true), 0);
        assert_eq!(
            CUES.map(|cue| cue.0),
            [100, 101, 105, 107, 117, 119, 119, 121]
        );
    }
}
