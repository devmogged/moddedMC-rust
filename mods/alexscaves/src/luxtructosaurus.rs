//! Released Luxtructosaurus encounter phases and attacks (2.0.2).
mod jump;
mod terrain;

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_LIVING, ENTITY_PLAYER, EntityChange, EntityView, SET_BODY_YAW,
        SET_HEAD_YAW, SET_MOTION, death_drop_flags, native_target_predicate,
    },
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control},
    mobs, tags,
};

pub(crate) const ID: &str = "alexscaves:luxtructosaurus";
const WINDUP: &str = "alexscaves:luxtructosaurus_attack_stomp";
const JUMP: &str = "alexscaves:luxtructosaurus_jump";
const KICK: &str = "alexscaves:luxtructosaurus_kick";
const STOMP: &str = "alexscaves:luxtructosaurus_stomp";
const SUMMON: &str = "alexscaves:luxtructosaurus_summon";
const TAIL: &str = "alexscaves:luxtructosaurus_tail";
const ROAR: &str = "alexscaves:luxtructosaurus_roar";
const BREATH: &str = "alexscaves:luxtructosaurus_breath";
const DEATH_RELEASE: u8 = 111;
const SHIELD_COOLDOWN: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Summon,
    Jump,
    Stomp,
    Kick { left: bool },
    Tail { left: bool },
    Roar,
    Breath,
}

impl Action {
    const fn duration(self) -> i64 {
        match self {
            Self::Summon => 120,
            Self::Jump => jump::DURATION,
            Self::Stomp => 50,
            Self::Kick { .. } => 20,
            Self::Tail { .. } => 40,
            Self::Roar => 60,
            Self::Breath => 80,
        }
    }

    const fn impact(self) -> Option<(i64, [f64; 3], f64, f32)> {
        match self {
            Self::Stomp => Some((30, [0.; 3], 10., 1.2)),
            Self::Kick { left } => Some((8, [if left { 2. } else { -2. }, 0., 2.5], 5., 0.8)),
            Self::Tail { .. } | Self::Roar | Self::Breath | Self::Summon | Self::Jump => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Stomp,
    Kick,
    Tail,
}

fn choose(separation: f64, reach: f64, on_ground: bool, roll: f32) -> Option<Choice> {
    if separation >= reach + 4. {
        None
    } else if f64::from(roll) < 0.33 && on_ground {
        Some(Choice::Stomp)
    } else if f64::from(roll) < 0.66 && separation < reach + 1. {
        Some(Choice::Kick)
    } else {
        Some(Choice::Tail)
    }
}

#[derive(Clone, Copy)]
struct Beat {
    action: Action,
    began: i64,
    last: i64,
    // The body and procedural sauropod joints are server-side; the public
    // appearance need not expose those virtual joints to compute damage.
    tail: Joint,
    neck: Joint,
    enraged_until: i64,
    jump: Option<jump::Landing>,
}

#[derive(Clone, Copy, Default)]
struct Joint {
    pitch: f32,
    yaw: f32,
}

impl Joint {
    fn rotate_toward(&mut self, pitch: f32, yaw: f32, step: f32) {
        self.pitch = crate::mob_catalog::turn(self.pitch, pitch, step);
        self.yaw = crate::mob_catalog::turn(self.yaw, yaw, step);
    }
}

impl Beat {
    fn new(action: Action, now: i64, enraged_until: i64, previous: Option<Self>) -> Self {
        Self {
            action,
            began: now,
            last: now,
            tail: previous.map_or_else(Joint::default, |beat| beat.tail),
            neck: previous.map_or(
                Joint {
                    pitch: -30.,
                    yaw: 0.,
                },
                |beat| beat.neck,
            ),
            enraged_until,
            jump: None,
        }
    }
}

type Key = (&'static str, [u8; 16]);
static BEATS: Mutex<Option<HashMap<Key, Beat>>> = Mutex::new(None);
static BRACED: Mutex<Option<HashMap<Key, i64>>> = Mutex::new(None);

fn key(world: World<'_>, mob: Entity<'_>) -> Option<Key> {
    Some((world.dimension_id()?, mobs::require().ok()?.uuid(mob)?))
}

fn active(key: Key, now: i64) -> Option<Beat> {
    let mut map = BEATS.lock().unwrap_or_else(PoisonError::into_inner);
    let beats = map.as_mut()?;
    beats.retain(|&(dimension, _), beat| dimension != key.0 || now.saturating_sub(beat.last) <= 2);
    beats.get(&key).copied()
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    terrain::require(content)?;
    crate::amber_monolith::require(content)?;
    tags::require()?;
    let es = entities::require()?;
    for feature in [
        EntitiesExtension::Movement,
        EntitiesExtension::CollisionBox,
        EntitiesExtension::Carriers,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::CombatRandom,
        EntitiesExtension::IncomingDamage,
        EntitiesExtension::DamageAccepted,
        EntitiesExtension::Players,
        EntitiesExtension::PerceptionState,
    ] {
        es.require_extension(feature)?;
    }
    let ai = mob_ai::require()?;
    for feature in [
        MobAiExtension::Combat,
        MobAiExtension::VanillaGoals,
        MobAiExtension::NavigationQueries,
        MobAiExtension::BoundedRoutes,
        MobAiExtension::DamageSource,
    ] {
        ai.require_extension(feature)?;
    }
    ai.require_native_panic_state()?;
    mob_ai::require_goals()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_timed_goals()?;
    mob_ai::require_stateful_goals()?;
    mobs::require_living_falls()?;
    mobs::require_lifecycle()?.require_monster_class()?;
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    mobs::require_health()?.require_death_animation()?;
    mobs::require_loot()?.require_deferred_death_drops()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    mobs::require_living_falls()
        .map_err(missing)?
        .register(reg, jump::living_fall)?;
    ai.replace_goals(reg, ID)?;
    ai.on_hurt(reg, ID, crate::mob_catalog::before_hurt)?;
    entities::require().map_err(missing)?.on_damage_accepted(
        reg,
        ID,
        crate::mob_catalog::accepted_hurt,
    )?;
    let normal = mob_ai::require_goals().map_err(missing)?;
    normal.add(reg, ID, 0, NativeGoal::Swim)?;
    normal.add(
        reg,
        ID,
        1,
        NativeGoal::Revenge {
            alert_others: false,
        },
    )?;
    normal.add(
        reg,
        ID,
        3,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 30.,
        },
    )?;
    normal.add(reg, ID, 4, NativeGoal::LookAround)?;
    let timed = mob_ai::require_timed_goals().map_err(missing)?;
    timed.add_stroll(reg, ID, 2, 1., 10)?;
    timed.add_target(
        reg,
        ID,
        2,
        NearestTarget {
            target: "minecraft:player",
            check_interval: 10,
            check_visibility: false,
            check_can_navigate: false,
        },
    )?;
    mob_ai::require_stateful_goals()
        .map_err(missing)?
        .add::<Pursue>(
            reg,
            &Goal {
                kind: ID,
                key: 0x6c75_7873_7472_6b65,
                priority: 1,
                controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
            },
        )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    mobs::require().map_err(missing)?.on_death(reg, ID, death)
}

pub(crate) fn awaken(world: World<'_>, mob: Entity<'_>) {
    let (Some(key), Some(now)) = (key(world, mob), world.game_time()) else {
        return;
    };
    BEATS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(key, Beat::new(Action::Summon, now, 0, None));
}

fn death(world: World<'_>, mob: Entity<'_>) {
    crate::amber_monolith::boss_defeated(world, mob);
    if let Some(key) = key(world, mob)
        && let Some(beats) = BEATS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
    {
        beats.remove(&key);
    }
    if let (Ok(health), Ok(loot)) = (mobs::require_health(), mobs::require_loot())
        && health.set_death_animation_ticks(mob, DEATH_RELEASE)
    {
        // The original holds the rolled boss loot until animationTick > 110.
        // Keep native player attribution, Looting and the real entity loot table.
        loot.defer_death_drops(mob, death_drop_flags::GLOWING, 10, None);
    }
}

pub(crate) fn brace_after_hit(world: World<'_>, mob: Entity<'_>) {
    let (Some(key), Some(now)) = (key(world, mob), world.game_time()) else {
        return;
    };
    let mut braced = BRACED.lock().unwrap_or_else(PoisonError::into_inner);
    let ranges = braced.get_or_insert_with(HashMap::new);
    ranges.retain(|&(dimension, _), until| dimension != key.0 || *until > now);
    // Successful follow-ups in the window do not restart its original clock.
    ranges.entry(key).or_insert(now + 10);
}

fn braced(world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(key), Some(now)) = (key(world, mob), world.game_time()) else {
        return false;
    };
    BRACED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|ranges| ranges.get(&key))
        .is_some_and(|until| now < *until)
}

fn ordinary_dinosaur(kind: &str) -> bool {
    matches!(
        kind,
        "alexscaves:atlatitan"
            | "alexscaves:grottoceratops"
            | ID
            | "alexscaves:relicheirus"
            | "alexscaves:subterranodon"
            | "alexscaves:tremorsaurus"
            | "alexscaves:vallumraptor"
    )
}

pub(crate) fn mitigate(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    let mut result = if braced(world, mob) {
        amount * 0.35
    } else {
        amount
    };
    if let (Some((causing, direct)), Ok(entities)) = (
        mob_ai::require().ok().and_then(|ai| ai.damage_source()),
        entities::require(),
    ) {
        if causing >= 0
            && entities.with_entity(world, causing, |source| {
                ordinary_dinosaur(crate::mob_catalog::logical_entity_id(source))
            }) == Some(true)
        {
            result = (f64::from(result) * 0.65) as f32;
        }
        if direct >= 0
            && let Some(factor) = entities.with_entity(world, direct, |source| {
                match crate::mob_catalog::logical_entity_id(source) {
                    "minecraft:iron_golem" | "minecraft:snow_golem" | "minecraft:shulker" => 0.5,
                    "minecraft:warden" => 0.25,
                    _ => 1.,
                }
            })
        {
            result *= factor;
        }
    }
    if tags::require()
        .is_ok_and(|tags| tags.contains("damage_type", "minecraft:is_projectile", damage))
    {
        result *= 0.55;
    }
    result == amount || mob.set_incoming_damage(result) == Some(true)
}

#[derive(Default)]
struct Pursue {
    flame_ready: i64,
    roar_ready: i64,
    enraged_until: i64,
    navigation_check: i64,
    jump_ready: i64,
}

fn target(mob: Entity<'_>) -> Option<i32> {
    let ai = mob_ai::require_goal_control().ok()?;
    let other = ai.target(mob)?;
    (ai.target_predicates(mob, other) & native_target_predicate::CAN_ATTACK != 0).then_some(other)
}

impl StatefulGoal for Pursue {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        target(mob).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn start(&mut self, world: World<'_>, _: Entity<'_>) {
        self.flame_ready = 0;
        self.roar_ready = 0;
        // A released counter at zero is post-decremented before the first probe.
        self.navigation_check = world.game_time().map_or(0, |now| now + 1);
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(id), Some(own), Some(bbox), Some(now), Some(key), Ok(ai), Ok(entities)) = (
            target(mob),
            mob.view(),
            mob.body(),
            world.game_time(),
            key(world, mob),
            mob_ai::require(),
            entities::require(),
        ) else {
            return;
        };
        let previous = active(key, now);
        let current = previous
            .filter(|beat| now - beat.began < beat.action.duration())
            .map(|beat| beat.action);
        if matches!(current, Some(Action::Summon | Action::Jump)) {
            ai.stop(mob);
            return;
        }
        entities.with_entity(world, id, |prey| {
            let (Some(view), Some(body)) = (prey.view(), prey.body()) else {
                return;
            };
            if crate::mob_catalog::logical_entity_id(prey) == ID {
                return;
            }
            let offset = difference(view.position, own.position);
            let distance = length_squared(offset).sqrt();
            let reach = bbox.max[0] - bbox.min[0] + body.max[0] - body.min[0];
            if distance > reach {
                ai.walk_to(mob, view.position, 1.);
            }
            if matches!(
                current,
                Some(Action::Kick { .. } | Action::Tail { .. } | Action::Breath)
            ) {
                let before = own.body_yaw;
                let facing = -(offset[0].atan2(offset[2]) as f32).to_degrees();
                let yaw = crate::mob_catalog::turn(before, facing, 15.);
                mob.change(&EntityChange {
                    mask: SET_BODY_YAW | SET_HEAD_YAW,
                    body_yaw: yaw,
                    head_yaw: yaw,
                    ..EntityChange::default()
                });
                ai.look_at(mob, view.position);
            }
            if current.is_some() {
                self.observe_route_probe(mob, own, now);
                return;
            }
            let enraged = now < self.enraged_until;
            let far = distance >= reach + 4.;
            let choice = (!far)
                .then(|| mob.combat_random_float())
                .flatten()
                .and_then(|roll| choose(distance, reach, own.on_ground, roll));
            let mut action = match choice {
                Some(Choice::Stomp) => {
                    play(world, mob, WINDUP, 3., voice_pitch(mob));
                    Some(Action::Stomp)
                }
                Some(Choice::Kick) => {
                    play(world, mob, KICK, 3., voice_pitch(mob));
                    let Some(side) = mob.combat_random_int(2) else {
                        return;
                    };
                    Some(Action::Kick { left: side == 0 })
                }
                Some(Choice::Tail) => {
                    play(world, mob, TAIL, 3., voice_pitch(mob));
                    mob.combat_random_int(2)
                        .map(|side| Action::Tail { left: side == 0 })
                }
                None if far && enraged && now >= self.flame_ready => {
                    self.flame_ready = now + random_between(mob, 200, 300);
                    Some(Action::Breath)
                }
                None => None,
            };
            let roar_odds = (if far { 90 } else { 150 }) + if enraged { 200 } else { 0 };
            let wounded = !enraged
                && mobs::require()
                    .ok()
                    .and_then(|api| api.health(mob))
                    .is_some_and(|(current, max)| current < max * 0.25);
            if (now >= self.roar_ready && mob.combat_random_int(roar_odds) == Some(0)) || wounded {
                self.roar_ready = now + random_between(mob, 100, 200);
                self.enraged_until = now + random_between(mob, 500, 200);
                action = Some(Action::Roar);
            }
            let probe = self.observe_route_probe(mob, own, now);
            let blocked = probe
                && action.is_none()
                && (distance > 50.
                    || jump::route_failed(
                        ai,
                        mob,
                        view.position,
                        (bbox.max[0] - bbox.min[0]) as f32,
                    ));
            let landing = blocked.then(|| {
                self.jump_ready = now + random_between(mob, 100, 200);
                play(world, mob, JUMP, 5., voice_pitch(mob));
                action = Some(Action::Jump);
                jump::Landing::new(view.position, own.on_ground)
            });
            let Some(action) = action else { return };
            let mut beat = Beat::new(action, now, self.enraged_until, previous);
            beat.jump = landing;
            BEATS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(HashMap::new)
                .insert(key, beat);
        });
    }
}

impl Pursue {
    fn observe_route_probe(&mut self, mob: Entity<'_>, own: EntityView, now: i64) -> bool {
        if now < self.navigation_check || now < self.jump_ready {
            return false;
        }
        if !own.on_ground && !mob.water_contact().is_some_and(|wet| wet.2) {
            return false;
        }
        self.navigation_check = now + 1 + random_between(mob, 20, 40);
        true
    }
}

fn random_between(mob: Entity<'_>, start: i64, count: i32) -> i64 {
    start + i64::from(mob.combat_random_int(count).unwrap_or(0))
}

fn voice_pitch(mob: Entity<'_>) -> f32 {
    let one = mob.combat_random_float().unwrap_or(0.5);
    let two = mob.combat_random_float().unwrap_or(0.5);
    1. + (one - two) * 0.2
}

// Released nearest-player search includes survival, creative, and adventure
// players (even dead ones), but excludes spectators. The cutoff is strict.
fn player_prevents_healing(mode: i32, own: [f64; 3], player: [f64; 3]) -> Option<bool> {
    match mode {
        3 => Some(false),
        0..=2 => {
            let [x, y, z] = difference(player, own);
            let squared = x * x + y * y + z * z;
            squared.is_finite().then_some(squared < 150. * 150.)
        }
        _ => None,
    }
}

fn heal_without_nearby_player(world: World<'_>, mob: Entity<'_>) {
    let (Some(age), Ok(lifecycle)) = (
        mob.perception_state().map(|state| state.age),
        mobs::require_lifecycle(),
    ) else {
        return;
    };
    if age % 10 != 0 || mob.flags() & ENTITY_ALIVE == 0 || lifecycle.no_ai(mob) != Some(false) {
        return;
    }
    let (Some(own), Ok(ai), Ok(entities), Ok(native)) = (
        mob.view(),
        mob_ai::require_goal_control(),
        entities::require(),
        mobs::require(),
    ) else {
        return;
    };
    if !own.position.into_iter().all(f64::is_finite) {
        return;
    }
    let Some(target) = ai.target(mob) else {
        return;
    };
    if entities.with_entity(world, target, |other| {
        other.flags() & ENTITY_ALIVE != 0
            && other.view().is_some_and(|view| {
                view.kind & ENTITY_LIVING != 0 && view.kind & ENTITY_PLAYER == 0
            })
    }) != Some(true)
    {
        return;
    }
    for player in entities.players(world) {
        let nearby = entities
            .with_entity(world, player, |other| {
                let view = other.view()?;
                if view.kind & ENTITY_PLAYER == 0 {
                    return None;
                }
                player_prevents_healing(native.game_mode(other)?, own.position, view.position)
            })
            .flatten();
        if nearby != Some(false) {
            return;
        }
    }
    native.heal(mob, 6.);
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    tick_encounter(world, mob);
    heal_without_nearby_player(world, mob);
}

fn tick_encounter(world: World<'_>, mob: Entity<'_>) {
    let clock = key(world, mob).zip(world.game_time());
    let grounded_late_jump = clock.is_some_and(|(key, now)| {
        active(key, now).is_some_and(|beat| {
            beat.action == Action::Jump
                && jump::suppress_body_contact(
                    now - beat.began,
                    mob.view().is_some_and(|view| view.on_ground),
                )
        })
    });
    if mob.flags() & ENTITY_ALIVE != 0 && !grounded_late_jump {
        terrain::body_contact(world, mob);
    }
    let Some((key, now)) = clock else {
        return;
    };
    let (beat, elapsed, touched_down) = {
        let mut map = BEATS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(beats) = map.as_mut() else { return };
        let Some(beat) = beats.get_mut(&key) else {
            return;
        };
        let elapsed = now - beat.began;
        if now.saturating_sub(beat.last) > 2
            || elapsed >= beat.action.duration() + 25
            || mob.flags() & ENTITY_ALIVE == 0
        {
            beats.remove(&key);
            return;
        }
        if beat.last == now {
            return;
        }
        beat.last = now;
        match beat.action {
            Action::Tail { left } if elapsed < 40 => {
                let side = if left == (elapsed <= 24) { -70. } else { 70. };
                beat.tail
                    .rotate_toward(if elapsed <= 20 { 20. } else { -20. }, side, 60.);
            }
            _ => beat.tail.rotate_toward(0., 0., 10.),
        }
        match beat.action {
            Action::Breath if elapsed < 70 => beat.neck.rotate_toward(
                60. + (elapsed as f32 * 0.4).sin() * 10.,
                (elapsed as f32 * 0.15).sin() * 40.,
                70.,
            ),
            Action::Roar if elapsed < 50 => {
                beat.neck
                    .rotate_toward(-140., (elapsed as f32 * 0.2).sin() * 40., 30.)
            }
            _ => beat.neck.rotate_toward(-30., 0., 10.),
        }
        let touched_down = beat.jump.as_mut().is_some_and(|jump| {
            mob.view()
                .is_some_and(|view| jump.observe_ground(view.on_ground))
        });
        (*beat, elapsed, touched_down)
    };
    if elapsed >= beat.action.duration() {
        return;
    }
    if let (Some(jump), Some(view)) = (beat.jump, mob.view()) {
        if touched_down && !jump::powered(elapsed) {
            hit(world, mob, [0.; 3], 10., 0.5);
        }
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: jump.velocity(view.position, view.motion, elapsed),
            ..Default::default()
        });
    }
    if beat.action == Action::Summon {
        if elapsed == 6 {
            play(world, mob, SUMMON, 3., 1.);
        }
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
    if let Some((frame, local, radius, scale)) =
        beat.action.impact().filter(|args| args.0 == elapsed)
    {
        if frame == 30 {
            play(world, mob, STOMP, 3., 1.);
        }
        hit(world, mob, local, radius, scale);
    }
    match beat.action {
        Action::Roar if elapsed == 2 => play(world, mob, ROAR, 5., voice_pitch(mob)),
        Action::Roar if (11..50).contains(&elapsed) => {
            if let Ok(ai) = mob_ai::require() {
                crate::tremorsaurus_hunt::scare(
                    world,
                    mob,
                    ai,
                    (elapsed - 11) % 6 == 0,
                    crate::tremorsaurus_hunt::Roar::LargeKaiju,
                );
            }
        }
        Action::Breath if elapsed == 10 => play(world, mob, BREATH, 5., voice_pitch(mob)),
        Action::Breath if (11..70).contains(&elapsed) => breath(world, mob, beat.neck),
        Action::Tail { .. } if (21..30).contains(&elapsed) => {
            if let (Some(view), Some(body), Some(attribute)) = (
                mob.view(),
                mob.body(),
                mob.attribute_value("minecraft:attack_damage"),
            ) {
                let at = tail_endpoint(view, (body.max[1] - body.min[1]) * 0.5, beat.tail);
                damage_at(
                    world,
                    mob,
                    at,
                    Impact {
                        radius: 12.,
                        damage: attribute as f32,
                        push: 2.,
                        ignite: now < beat.enraged_until,
                        disrupt_shield: true,
                    },
                );
            }
        }
        _ => {}
    }
}

fn play(world: World<'_>, mob: Entity<'_>, sound: &str, volume: f32, pitch: f32) {
    if let Ok(sound_api) = effects::require() {
        sound_api.play_entity_sound(world, mob.id(), sound, SOUND_HOSTILE, volume, pitch);
    }
}

fn difference(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn length_squared(delta: [f64; 3]) -> f64 {
    delta.into_iter().map(|value| value * value).sum()
}

fn center(view: EntityView, [x, y, z]: [f64; 3]) -> [f64; 3] {
    let (sin, cos) = (-view.body_yaw.to_radians()).sin_cos();
    let (sin, cos) = (f64::from(sin), f64::from(cos));
    [
        view.position[0] + x * cos + z * sin,
        view.position[1] + y,
        view.position[2] + z * cos - x * sin,
    ]
}

fn offset(at: [f64; 3], [y, z]: [f64; 2], pitch: f32, yaw: f32) -> [f64; 3] {
    let (pitch_sin, pitch_cos) = f64::from(-pitch.to_radians()).sin_cos();
    center(
        EntityView {
            position: at,
            body_yaw: yaw,
            ..EntityView::default()
        },
        [
            0.,
            y * pitch_cos + z * pitch_sin,
            z * pitch_cos - y * pitch_sin,
        ],
    )
}

fn tail_endpoint(view: EntityView, half_height: f64, joint: Joint) -> [f64; 3] {
    let at = center(view, [0., half_height, 0.]);
    let first = offset(
        at,
        [-0.5, -3.5],
        joint.pitch / 3.,
        view.body_yaw + joint.yaw / 3.,
    );
    let mut second = offset(
        first,
        [-0.25, -3.25],
        joint.pitch / 3.,
        view.body_yaw + joint.yaw * (2. / 3.),
    );
    // Unlike breath's head centre, this call uses the tail part's bottom Y.
    second[1] -= 1.5 * 0.5;
    second
}

fn mouth(view: EntityView, half_height: f64, joint: Joint) -> [f64; 3] {
    let at = center(view, [0., half_height, 0.]);
    [[2., 5.], [0., 2.5], [0., 2.], [0., 2.5]]
        .into_iter()
        .enumerate()
        .fold(at, |end, (index, link)| {
            offset(
                end,
                link,
                joint.pitch * 0.25,
                view.body_yaw + joint.yaw * ((index + 1) as f32 * 0.25),
            )
        })
}

fn breath(world: World<'_>, mob: Entity<'_>, neck: Joint) {
    let (Some(view), Some(body)) = (mob.view(), mob.body()) else {
        return;
    };
    let head = mouth(view, (body.max[1] - body.min[1]) * 0.5, neck);
    let yaw = view.body_yaw + neck.yaw;
    for (distance, radius) in [(0., 2.), (2., 3.), (5., 4.), (9., 5.)] {
        let at = offset(head, [0., distance], 0., yaw);
        terrain::breath(world, mob, at, distance as f32);
        damage_at(
            world,
            mob,
            at,
            Impact {
                radius,
                damage: 3.,
                push: 0.3,
                ignite: true,
                disrupt_shield: false,
            },
        );
    }
}

fn hit(world: World<'_>, mob: Entity<'_>, local: [f64; 3], radius: f64, scale: f32) {
    let (Some(view), Some(damage)) = (mob.view(), mob.attribute_value("minecraft:attack_damage"))
    else {
        return;
    };
    damage_at(
        world,
        mob,
        center(view, local),
        Impact {
            radius,
            damage: damage as f32 * scale,
            push: 2.,
            ignite: false,
            disrupt_shield: false,
        },
    );
}

struct Impact {
    radius: f64,
    damage: f32,
    push: f64,
    ignite: bool,
    disrupt_shield: bool,
}

impl Impact {
    fn hurt(&self, mob: Entity<'_>, target: Entity<'_>) -> bool {
        const DAMAGE: &str = "minecraft:mob_attack";
        if self.disrupt_shield
            && let Some(applied) =
                target.hurt_by_disabling_shield(mob.id(), DAMAGE, self.damage, SHIELD_COOLDOWN)
        {
            return applied;
        }
        target.hurt_by(mob.id(), DAMAGE, self.damage) == Some(true)
    }
}

fn damage_at(world: World<'_>, mob: Entity<'_>, at: [f64; 3], impact: Impact) {
    let (Ok(native), Ok(entities)) = (mobs::require(), entities::require()) else {
        return;
    };
    let radius = impact.radius;
    for id in entities.entities_matching(
        world,
        at.map(|a| a - radius),
        at.map(|a| a + radius),
        mob.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        entities.with_entity(world, id, |target| {
            let Some(candidate) = target.view() else {
                return;
            };
            if candidate.kind & ENTITY_LIVING == 0
                || target.flags() & ENTITY_ALIVE == 0
                || crate::mob_catalog::logical_entity_id(target) == ID
                || native.allied(target, mob)
                || native.allied(mob, target)
                || matches!(native.game_mode(target), Some(1 | 3))
                || length_squared(difference(candidate.position, at)) > radius * radius
                || !impact.hurt(mob, target)
            {
                return;
            }
            if impact.ignite {
                native.set_on_fire(target, 200);
            }
            knockback(target, at, impact.push);
        });
    }
}

fn knockback(target: Entity<'_>, at: [f64; 3], push: f64) {
    let Some(view) = target.view() else { return };
    let [x, _, z] = difference(view.position, at);
    let length = x.hypot(z);
    let strength = push
        * (1.
            - target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.));
    if strength <= 0. || length < 1e-4 {
        return;
    }
    target.change(&EntityChange {
        mask: SET_MOTION,
        motion: [
            view.motion[0] * 0.5 + x * strength / length,
            if view.on_ground {
                (view.motion[1] * 0.5 + strength).min(0.4)
            } else {
                view.motion[1]
            },
            view.motion[2] * 0.5 + z * strength / length,
        ],
        ..EntityChange::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_healing_player_range_excludes_only_spectators_and_uses_strict_radius() {
        let origin = [0.; 3];
        for mode in 0..=2 {
            assert_eq!(
                player_prevents_healing(mode, origin, [149.999, 0., 0.]),
                Some(true)
            );
            assert_eq!(
                player_prevents_healing(mode, origin, [150., 0., 0.]),
                Some(false)
            );
            assert_eq!(
                player_prevents_healing(mode, origin, [90., 120., 0.]),
                Some(false)
            );
        }
        assert_eq!(player_prevents_healing(3, origin, [0.; 3]), Some(false));
        assert_eq!(player_prevents_healing(4, origin, [0.; 3]), None);
        assert_eq!(player_prevents_healing(0, origin, [f64::NAN, 0., 0.]), None);
    }

    #[test]
    fn released_ground_and_width_select_distinct_attack_windows() {
        assert_eq!(choose(9., 6.6, true, 0.32), Some(Choice::Stomp));
        assert_eq!(choose(9., 6.6, false, 0.32), Some(Choice::Tail));
        assert_eq!(choose(7., 6.6, true, 0.4), Some(Choice::Kick));
        assert_eq!(choose(8., 6.6, true, 0.4), Some(Choice::Tail));
        assert_eq!(choose(10.6, 6.6, true, 0.1), None);
    }

    #[test]
    fn stomp_and_side_kicks_use_the_released_physical_frames_and_centres() {
        let origin = EntityView {
            position: [10., 5., 20.],
            ..EntityView::default()
        };
        let (frame, local, radius, damage) = Action::Stomp.impact().unwrap();
        assert_eq!(
            (frame, center(origin, local), radius, damage),
            (30, origin.position, 10., 1.2)
        );
        for (left, x) in [(true, 12.), (false, 8.)] {
            let (frame, local, radius, damage) = Action::Kick { left }.impact().unwrap();
            assert_eq!(
                (frame, center(origin, local), radius, damage),
                (8, [x, 5., 22.5], 5., 0.8)
            );
        }
        assert!(Action::Tail { left: true }.impact().is_none());
    }

    #[test]
    fn two_tail_links_and_four_mouth_links_rotate_about_the_body_not_the_target() {
        let view = EntityView {
            position: [10., 5., 20.],
            ..EntityView::default()
        };
        assert_eq!(tail_endpoint(view, 3., Joint::default()), [10., 6.5, 13.25]);
        assert_eq!(mouth(view, 3., Joint::default()), [10., 10., 32.]);
        let mirrored = [-70., 70.].map(|yaw| tail_endpoint(view, 3., Joint { pitch: 20., yaw }));
        assert!(mirrored[0][0] < 10. && mirrored[1][0] > 10.);
        assert!((mirrored[0][0] + mirrored[1][0] - 20.).abs() < 1e-9);
        assert_eq!(mirrored[0][2], mirrored[1][2]);
    }

    #[test]
    fn released_damage_classes_do_not_follow_visual_carriers() {
        assert!(ordinary_dinosaur("alexscaves:relicheirus"));
        assert!(!ordinary_dinosaur("alexscaves:tremorzilla"));
        assert!(!ordinary_dinosaur("minecraft:ravager"));
    }
}
