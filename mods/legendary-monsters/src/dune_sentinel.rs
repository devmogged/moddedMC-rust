//! Ruined Pyramid Dune Sentinel, pinned Legendary Monsters 2.2.4.
//!
//! The stationary cannon's original 170HP, 3.5-block melee windup, four-by-
//! three-block slam, radial knockback and target rules are native. Melee and
//! ranged cooldowns are stored per entity and survive save/reload. The source
//! fires a custom BombEntity and creates delayed Evoker Fangs rings. Those
//! exact owner/collision callbacks are not in the current SDK; never replace
//! the source's moving projectile with an instantaneous synthetic hit.

use crate::{EFFECTS, ENTITIES, MOB_AI, MOBS};
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    effects::SOUND_NEUTRAL,
    entities::{ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, Entity, EntityChange, SET_MOTION},
    mob_ai::{Goal, goal_control, goal_phase},
    mobs::Mob,
};

pub const ID: &str = "legendary_monsters:dune_sentinel";
const TARGET: u64 = 0x4c4d_7001;
const MELEE: u64 = 0x4c4d_7002;
const IDLE: u64 = 0x4c4d_7003;
const PERSIST: u64 = 0x4c4d_7004;
const FOLLOW: f64 = 30.0;
const MELEE_REACH_SQUARED: f64 = 12.25;
const MELEE_START: u8 = 9;
const MELEE_RECOVERY: u8 = 18;
const RANGED_COOLDOWN: u8 = 40;
const SLAM_WIDTH: f64 = 4.0;
const SLAM_HEIGHT: f64 = 3.0;
const KNOCKBACK_WIDTH: f64 = 5.0;
const SLAM_DAMAGE: f32 = 16.0;
const MAGIC: [u8; 5] = *b"LMDS\x01";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Combat {
    melee: u8,
    shoot: u8,
    shoot_anim: u8,
    began: bool,
}

impl Default for Combat {
    fn default() -> Self {
        Self {
            melee: MELEE_START,
            shoot: 0,
            shoot_anim: 0,
            began: false,
        }
    }
}

impl Combat {
    fn encode(self) -> [u8; 9] {
        let mut bytes = [0; 9];
        bytes[..5].copy_from_slice(&MAGIC);
        bytes[5] = self.melee;
        bytes[6] = self.shoot;
        bytes[7] = self.shoot_anim;
        bytes[8] = u8::from(self.began);
        bytes
    }

    fn decode(bytes: &[u8]) -> Self {
        if let [b'L', b'M', b'D', b'S', 1, melee, shoot, shoot_anim, began] = bytes
            && *melee <= MELEE_RECOVERY
            && *shoot <= RANGED_COOLDOWN
            && *shoot_anim <= RANGED_COOLDOWN
            && *began <= 1
        {
            return Self {
                melee: *melee,
                shoot: *shoot,
                shoot_anim: *shoot_anim,
                began: *began != 0,
            };
        }
        Self::default()
    }

    /// On the source melee goal's start, 9 windup ticks precede the first
    /// strike. Subsequent attacks have 18 ticks. Out of reach resets to 18.
    fn advance_melee(&mut self, in_range: bool) -> bool {
        if !self.began {
            self.began = true;
            self.melee = MELEE_START;
        }
        if !in_range {
            self.melee = MELEE_RECOVERY;
            return false;
        }
        if self.melee > 0 {
            self.melee -= 1;
            return false;
        }
        self.melee = MELEE_RECOVERY;
        self.shoot = RANGED_COOLDOWN;
        self.shoot_anim = RANGED_COOLDOWN;
        true
    }

    fn advance_cooldowns(&mut self) {
        self.shoot = self.shoot.saturating_sub(1);
        self.shoot_anim = self.shoot_anim.saturating_sub(1);
    }
}

pub fn damage_allowed(damage: &str) -> bool {
    // DuneSentinelEntity.hurt in the release: exact typed immunity. The
    // Duneprojectile config is true by default, but only AbstractArrow hits
    // are checked by class, so it does not grant immunity to every projectile.
    !matches!(
        damage,
        "minecraft:in_fire"
            | "minecraft:arrow"
            | "minecraft:fall"
            | "minecraft:explosion"
            | "minecraft:player_explosion"
            | "minecraft:mob_projectile"
            | "minecraft:trident"
    )
}

pub fn owns_goal(key: u64) -> bool {
    matches!(key, TARGET | MELEE | IDLE | PERSIST)
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
}

fn target_candidate(entity: Entity<'_>) -> Option<(u8, [f64; 3])> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    if view.kind & ENTITY_PLAYER != 0 {
        return MOBS
            .get()?
            .game_mode(entity)
            .filter(|mode| *mode == 0 || *mode == 2)
            .map(|_| (0, view.position));
    }
    // Retaliation can select any attacker through last_hurt_by; the original
    // ambient targets are only players and the two Vanilla Golem kinds.
    match crate::vanilla_type_path(entity.type_id()) {
        "iron_golem" | "snow_golem" => Some((1, view.position)),
        _ => None,
    }
}

fn retaliatory_target(entity: Entity<'_>) -> Option<[f64; 3]> {
    let view = entity.view()?;
    if entity.flags() & ENTITY_ALIVE == 0 || view.kind & ENTITY_LIVING == 0 {
        return None;
    }
    if view.kind & ENTITY_PLAYER != 0
        && !MOBS
            .get()?
            .game_mode(entity)
            .is_some_and(|mode| mode == 0 || mode == 2)
    {
        return None;
    }
    Some(view.position)
}

fn select_target(world: World<'_>, mob: Entity<'_>) {
    let (Some(entities), Some(ai), Some(view)) = (ENTITIES.get(), MOB_AI.get(), mob.view()) else {
        return;
    };
    let from = view.position;
    let retaliation = ai.last_hurt_by(mob).map(|(id, _)| id).filter(|id| {
        *id != mob.id()
            && entities
                .with_entity(world, *id, retaliatory_target)
                .flatten()
                .is_some_and(|at| dist2(from, at) <= FOLLOW * FOLLOW)
    });
    let selected = retaliation.or_else(|| {
        entities
            .entities_matching(
                world,
                from.map(|n| n - FOLLOW),
                from.map(|n| n + FOLLOW),
                mob.id(),
                0,
            )
            .into_iter()
            .filter_map(|id| {
                let (rank, at) = entities.with_entity(world, id, target_candidate)??;
                (dist2(from, at) <= FOLLOW * FOLLOW).then_some((rank, dist2(from, at), id))
            })
            .min_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.total_cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            })
            .map(|(_, _, id)| id)
    });
    if ai.target(mob) != selected {
        ai.set_target(world, mob, selected);
    }
}

fn victim_position(world: World<'_>, id: i32) -> Option<[f64; 3]> {
    ENTITIES.get()?.with_entity(world, id, |entity| {
        target_candidate(entity).map(|(_, at)| at)
    })?
}

fn state(mob: Entity<'_>) -> Combat {
    MOBS.get()
        .and_then(|mobs| mobs.state(mob))
        .map_or_else(Combat::default, |bytes| Combat::decode(&bytes))
}

fn save(mob: Entity<'_>, before: Combat, after: Combat) {
    if after != before
        && let Some(mobs) = MOBS.get()
    {
        mobs.set_state(mob, &after.encode());
    }
}

fn in_slam_volume(origin: [f64; 3], victim: [f64; 3]) -> bool {
    (victim[0] - origin[0]).abs() <= SLAM_WIDTH
        && victim[1] >= origin[1]
        && victim[1] <= origin[1] + SLAM_HEIGHT
        && (victim[2] - origin[2]).abs() <= SLAM_WIDTH
}

fn valid_splash(world: World<'_>, id: i32, primary: i32, origin: [f64; 3]) -> bool {
    if id == primary {
        return false;
    }
    ENTITIES.get().is_some_and(|entities| {
        entities
            .with_entity(world, id, |entity| {
                entity.flags() & ENTITY_ALIVE != 0
                    && entity.view().is_some_and(|view| {
                        view.kind & ENTITY_LIVING != 0 && in_slam_volume(origin, view.position)
                    })
                    && MOBS.get().and_then(|mobs| mobs.kind(entity))
                        != Some("legendary_monsters:mossy_golem")
            })
            .unwrap_or(false)
    })
}

fn slam(world: World<'_>, mob: Entity<'_>, primary: i32) {
    let (Some(entities), Some(ai), Some(view)) = (ENTITIES.get(), MOB_AI.get(), mob.view()) else {
        return;
    };
    let origin = view.position;
    let low = [origin[0] - SLAM_WIDTH, origin[1], origin[2] - SLAM_WIDTH];
    let high = [
        origin[0] + SLAM_WIDTH,
        origin[1] + SLAM_HEIGHT,
        origin[2] + SLAM_WIDTH,
    ];
    let mut hit = entities
        .entities_matching(world, low, high, mob.id(), 0)
        .into_iter()
        .filter(|id| valid_splash(world, *id, primary, origin))
        .collect::<Vec<_>>();
    hit.sort_unstable();
    hit.dedup();
    for id in hit {
        ai.attack(world, mob, id, SLAM_DAMAGE);
    }
    // Source BigCannonAttackGoal also pushes living entities away after its
    // area attack. Preserve per-victim direction and avoid a zero-distance /
    // NaN impulse if the target occupies the cannon's exact center.
    let low = origin.map(|n| n - KNOCKBACK_WIDTH);
    let high = origin.map(|n| n + KNOCKBACK_WIDTH);
    let mut nearby = entities.entities_matching(world, low, high, mob.id(), 0);
    nearby.sort_unstable();
    nearby.dedup();
    for id in nearby {
        entities.with_entity(world, id, |other| {
            if other.flags() & ENTITY_ALIVE == 0
                || other
                    .view()
                    .is_none_or(|view| view.kind & ENTITY_LIVING == 0)
            {
                return;
            }
            let Some(view) = other.view() else { return };
            let dx = view.position[0] - origin[0];
            let dz = view.position[2] - origin[2];
            let separation = (dx * dx + dz * dz).sqrt();
            if separation <= f64::EPSILON || separation > KNOCKBACK_WIDTH {
                return;
            }
            let push = 1.0 + 0.5 * (KNOCKBACK_WIDTH - separation);
            other.change(&EntityChange {
                mask: SET_MOTION,
                motion: [
                    view.motion[0] + dx / separation * push,
                    view.motion[1] + 0.4,
                    view.motion[2] + dz / separation * push,
                ],
                ..EntityChange::default()
            });
        });
    }
    // Source sound is FATAL_MORTAR_ATTACK. Use a stock sound until a rights-
    // cleared optional client pack can supply the original asset.
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            origin,
            "minecraft:entity.iron_golem.attack",
            SOUND_NEUTRAL,
            1.0,
            0.9,
        );
    }
    // The source additionally schedules Evoker Fangs rings at radii 2.5,
    // 3.5, 4.5, 5.5 and 6.5. Those require delayed native-entity ownership.
    ai.attack(world, mob, primary, SLAM_DAMAGE);
}

fn melee(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    let enemy = ai
        .target(mob)
        .and_then(|id| victim_position(world, id).map(|at| (id, at)));
    let in_range = enemy
        .zip(mob.view())
        .is_some_and(|((_, at), from)| dist2(from.position, at) <= MELEE_REACH_SQUARED);
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => in_range,
        goal_phase::START => {
            let before = state(mob);
            if !before.began {
                save(
                    mob,
                    before,
                    Combat {
                        began: true,
                        ..before
                    },
                );
            }
            false
        }
        goal_phase::STOP => {
            let before = state(mob);
            let mut after = before;
            if after.began {
                after.melee = MELEE_RECOVERY;
            }
            save(mob, before, after);
            false
        }
        goal_phase::TICK => {
            let (Some((id, at)), Some(view)) = (enemy, mob.view()) else {
                return false;
            };
            ai.look_at(mob, at);
            let before = state(mob);
            let mut next = before;
            if next.advance_melee(dist2(view.position, at) <= MELEE_REACH_SQUARED) {
                slam(world, mob, id);
            }
            save(mob, before, next);
            false
        }
        _ => false,
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(ai) = MOB_AI.get() else { return false };
    match key {
        TARGET => {
            if phase == goal_phase::TICK {
                select_target(world, mob);
                let before = state(mob);
                let mut after = before;
                after.advance_cooldowns();
                save(mob, before, after);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        MELEE => melee(phase, world, mob),
        IDLE => {
            if phase == goal_phase::TICK
                && ai.target(mob).is_none()
                && let Some(view) = mob.view()
            {
                let tick = moddedmc_api::tick_count();
                let angle = ((tick / 60 + mob.id() as u64) % 360) as f64;
                let radians = angle.to_radians();
                ai.look_at(
                    mob,
                    [
                        view.position[0] + radians.cos() * 3.0,
                        view.position[1] + 0.5,
                        view.position[2] + radians.sin() * 3.0,
                    ],
                );
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        PERSIST => {
            if phase == goal_phase::TICK
                && let Some(mobs) = MOBS.get()
            {
                mobs.make_persistent(mob);
            }
            matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
        }
        _ => false,
    }
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let mobs = MOBS.get().ok_or(missing)?;
    mobs.add_mob(
        registry,
        &Mob {
            id: ID,
            // 26.3 stock clients lack the original 1.25x4.0 model. Iron
            // Golem is an armored living vanilla carrier; source AI replaces
            // all its built-in healing/retaliation/targeting goals.
            carrier: "minecraft:iron_golem",
            attributes: &[
                ("minecraft:max_health", 170.0),
                ("minecraft:knockback_resistance", 100.0),
                ("minecraft:explosion_knockback_resistance", 100.0),
                ("minecraft:follow_range", FOLLOW),
                ("minecraft:armor", 16.0),
                ("minecraft:movement_speed", 0.0),
                ("minecraft:attack_knockback", 0.5),
                ("minecraft:attack_damage", 16.0),
            ],
        },
    )?;
    let ai = MOB_AI.get().ok_or(missing)?;
    ai.replace_goals(registry, ID)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (MELEE, 1, goal_control::LOOK),
        (IDLE, 3, goal_control::LOOK),
        (PERSIST, 0, 0),
    ] {
        ai.add_goal(
            registry,
            &Goal {
                kind: ID,
                key,
                priority,
                controls,
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_melee_cadence_retains_all_timers_on_restart() {
        let mut state = Combat::default();
        let mut hits = vec![];
        for tick in 1..=50 {
            if state.advance_melee(true) {
                hits.push(tick);
            }
        }
        assert_eq!(hits, [10, 29, 48]);
        assert_eq!(state.shoot, RANGED_COOLDOWN);
        assert_eq!(state.shoot_anim, RANGED_COOLDOWN);
        assert_eq!(Combat::decode(&state.encode()), state);
        assert_eq!(
            Combat::decode(b"LMDS\x02\x00\x00\x00\x01"),
            Combat::default()
        );
        assert_eq!(
            Combat::decode(b"LMDS\x01\xff\x00\x00\x01"),
            Combat::default()
        );
    }

    #[test]
    fn source_volumes_and_damage_types_are_exact() {
        assert_eq!(MELEE_REACH_SQUARED, 3.5f64.powi(2));
        assert!(in_slam_volume([0.0; 3], [4.0, 3.0, -4.0]));
        assert!(!in_slam_volume([0.0; 3], [4.01, 2.0, 0.0]));
        assert!(!in_slam_volume([0.0; 3], [0.0, -0.01, 0.0]));
        assert!(!in_slam_volume([0.0; 3], [0.0, 3.01, 0.0]));
        for immunity in [
            "minecraft:in_fire",
            "minecraft:arrow",
            "minecraft:fall",
            "minecraft:explosion",
            "minecraft:player_explosion",
            "minecraft:mob_projectile",
            "minecraft:trident",
        ] {
            assert!(!damage_allowed(immunity), "{immunity}");
        }
        for ordinary in ["minecraft:generic", "minecraft:lava", "minecraft:in_wall"] {
            assert!(damage_allowed(ordinary), "{ordinary}");
        }
    }

    #[test]
    fn out_of_melee_range_resets_recovery_not_entire_mob_state() {
        let mut state = Combat::default();
        for _ in 0..4 {
            assert!(!state.advance_melee(true));
        }
        let previous = state;
        assert!(!state.advance_melee(false));
        assert_eq!(state.melee, MELEE_RECOVERY);
        assert_eq!(state.shoot, previous.shoot);
        assert_eq!(state.shoot_anim, previous.shoot_anim);
        for _ in 0..18 {
            assert!(!state.advance_melee(true));
        }
        assert!(state.advance_melee(true));
        state.advance_cooldowns();
        assert_eq!(state.shoot, 39);
    }
}
