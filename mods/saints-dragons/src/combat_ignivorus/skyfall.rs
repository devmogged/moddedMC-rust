//! Ignivorus UltimateAbility and its expanding SkyfallEntity (0.9.88).
use super::*;
use moddedmc_api::effects::ParticleOption;

pub(super) const DURATION: i32 = 280;
const EXPLOSION: i32 = 125;
const PHASE2_OFFSET: i32 = 16;
const NOVA_DURATION: i64 = 20;
const NOVA_RADIUS: f64 = 48.0;

#[derive(Serialize, Deserialize)]
pub(super) struct Nova {
    center: [f64; 3],
    start: i64,
    damage: f32,
    air: bool,
    hit: Vec<i32>,
}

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
}

pub(super) fn begin(world: World<'_>, mob: Entity<'_>, s: &mut State, view: EntityView) {
    s.skyfall_air = !view.on_ground;
    s.skyfall_offset = offset(s.phase_two, s.skyfall_air);
    s.age = s.skyfall_offset;
    s.skyfall_transition = s.rider.is_none() && wild_ready(mob, s);
    if s.skyfall_transition && s.skyfall_air {
        s.ultimate_used = true;
    }
    s.locked_until = now() + i64::from(DURATION - s.skyfall_offset);
    s.phase_animation = None;
    if let Some(ai) = MOB_AI.get() {
        ai.stop(mob);
    }
    freeze(mob, s.skyfall_air);
    let (cue, duration) = if s.skyfall_air {
        ("skyfall_air", 300)
    } else if s.skyfall_offset != 0 {
        ("skyfall_phase2", 264)
    } else {
        ("skyfall", 280)
    };
    tracked_sound(world, mob, view.position, cue, 1.0, 1.0, duration);
}

pub(super) fn unlock(mob: Entity<'_>, s: &mut State) {
    if s.skyfall_air
        && let Some(mobs) = MOBS.get()
    {
        mobs.set_no_gravity(mob, false);
    }
    s.locked_until = now();
}

pub(super) fn finish_ai(mob: Entity<'_>, s: &mut State) {
    unlock(mob, s);
    if s.skyfall_transition {
        s.skyfall_transition = false;
        if s.skyfall_air {
            s.skyfall_wait_landing = true;
        } else {
            s.skyfall_idle_until = Some(now() + 10);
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
        if !view.on_ground {
            crate::combat::air::land(world, mob, view, view.position, 0.45);
            return true;
        }
        crate::combat::air::stop(mob);
        s.skyfall_wait_landing = false;
        s.skyfall_idle_until = Some(now() + 10);
    }
    if let Some(until) = s.skyfall_idle_until {
        if let Some(ai) = MOB_AI.get() {
            ai.stop(mob);
        }
        freeze(mob, false);
        if now() >= until {
            s.skyfall_idle_until = None;
            s.phase_two = true;
            s.ultimate_used = true;
            s.locked_until = now() + 17;
            s.phase_animation = Some(true);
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
    s.skyfall_nova = Some(Nova {
        center,
        start: now(),
        damage: crate::dragon_config::damage("ignivorus", "ultimate", 200.0),
        air: s.skyfall_air,
        hit: Vec::new(),
    });
    if let Some(effects) = EFFECTS.get() {
        effects.screen_shake(world, mob.id(), 30.0, 3.5, 0, 0.025);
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

fn radius(age: i64) -> Option<f64> {
    (1..NOVA_DURATION)
        .contains(&age)
        .then_some(NOVA_RADIUS * age as f64 / NOVA_DURATION as f64)
}

pub(super) fn advance_nova(world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    let Some(nova) = s.skyfall_nova.as_mut() else {
        return false;
    };
    let age = now() - nova.start;
    if age >= NOVA_DURATION {
        s.skyfall_nova = None;
        return true;
    }
    let Some(radius) = radius(age) else {
        return false;
    };
    let Some(entities) = ENTITIES.get() else {
        return false;
    };
    let center = nova.center;
    for id in entities.entities_in(
        world,
        sub(center, [radius; 3]),
        add(center, [radius; 3]),
        mob.id(),
    ) {
        if nova.hit.contains(&id) {
            continue;
        }
        let valid = entities
            .with_entity(world, id, |e| {
                e.is_attackable() == Some(true)
                    && !abilities::fire_immune(e)
                    && !(MOBS.get().and_then(|m| m.kind(e)) == Some("saintsdragons:ignivorus")
                        && crate::eggs::is_juvenile(e))
                    && e.view()
                        .is_some_and(|v| length(sub(v.position, center)) <= radius)
            })
            .unwrap_or(false);
        if valid
            && strike(
                world,
                mob,
                id,
                center,
                Hit {
                    damage: nova.damage,
                    fire: 160,
                    push: 1.2,
                    lift: 0.4,
                    melee: false,
                    learn: false,
                },
            )
        {
            nova.hit.push(id);
        }
    }
    // A fixed expanding sphere, plus a ground-only ring, approximates the
    // original rendered nova actors on clients without their custom renderer.
    let ids = viewers(world, center);
    for i in 0..24 {
        let theta = f64::from(i) * std::f64::consts::TAU / 24.0;
        let (sin, cos) = theta.sin_cos();
        let y = 1.0 - (f64::from(i) + 0.5) / 12.0;
        let r = (1.0 - y * y).sqrt();
        emit(
            world,
            &ids,
            "minecraft:flame",
            add(center, scale([cos * r, y, sin * r], radius)),
            [0.0; 3],
            0.0,
            1,
        );
        if !nova.air {
            emit(
                world,
                &ids,
                "minecraft:flame",
                add(center, [radius * cos, -0.9, radius * sin]),
                [0.0; 3],
                0.0,
                1,
            );
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skyfall_timing_and_radius_match_java() {
        assert_eq!(DURATION, 280);
        assert_eq!(EXPLOSION - offset(true, false), 109);
        assert_eq!(DURATION - offset(true, false), 264);
        assert_eq!(offset(true, true), 0);
        assert_eq!(radius(0), None);
        assert_eq!(radius(1), Some(2.4));
        assert_eq!(radius(10), Some(24.0));
        assert_eq!(radius(19), Some(45.6));
        assert_eq!(radius(20), None);
        assert_eq!(
            CUES.map(|cue| cue.0),
            [100, 101, 105, 107, 117, 119, 119, 121]
        );
    }
}
