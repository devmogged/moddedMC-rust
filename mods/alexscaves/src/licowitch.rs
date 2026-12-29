//! Alex's Caves 2.0.2: Licowitch pursuit, spells, summons and Hunger splash.
mod body;
pub(crate) mod crucible;
mod potion;
mod relocation;

use fastnbt::IntArray;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{native_target_predicate, vanilla_spawn_reason},
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, NearestTarget, StatefulGoal, goal_control},
    mobs::{self, Mobs, MobsExtension},
};
use serde::{Deserialize, Serialize};

use crate::{
    abyssal_waves::{read_uuid, uuid_words},
    mob_catalog::logical_entity_id,
    sugar_staff,
};

pub(crate) const ID: &str = "alexscaves:licowitch";
const WITCH: &str = "minecraft:witch";
const OWNER_KEY: &str = "alexscaves:licowitch_owner";
const SUMMONS: [(f32, &str); 6] = [
    (0.10, "alexscaves:candicorn"),
    (0.20, "alexscaves:gummy_bear"),
    (0.50, "alexscaves:gumbeeper"),
    (0.65, "alexscaves:caramel_cube"),
    (0.75, "alexscaves:gingerbread_man"),
    (1.0, "alexscaves:caniac"),
];

/// Released Licowitch adds only Hunger to the native effect rejection path.
pub(crate) fn effect_allowed(effect: &str) -> bool {
    effect != potion::HUNGER
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    body::require(content)?;
    potion::require()?;
    relocation::require(content)?;
    content.require_extension(WorldExtension::Random)?;
    content.require_extension(WorldExtension::ClipColliders)?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::WorldRandom)?;
    entities.require_extension(EntitiesExtension::Data)?;
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::RuntimeNavigator)?;
    mob_ai::require_goals()?;
    mob_ai::require_goal_control()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_timed_goals()?;
    mobs::require_lifecycle()?;
    mobs::require_fall_damage_reduction()?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    effects::require()?.require_effect_veto()?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    body::register(reg)?;
    let missing = |_| RegistrationError::InvalidDefinition;
    // The release subtracts two from the calculated physical fall integer, not
    // from raw FALL damage or ordinary incoming combat damage.
    mobs::require_fall_damage_reduction()
        .map_err(missing)?
        .configure(reg, ID, 2)?;
    effects::require()
        .map_err(missing)?
        .on_effect(reg, ID, crate::mob_catalog::effect_allowed)?;
    mob_ai::require().map_err(missing)?.replace_goals(reg, ID)?;
    let goals = mob_ai::require_goals().map_err(missing)?;
    goals.add(reg, ID, 0, NativeGoal::Swim)?;
    goals.add(
        reg,
        ID,
        4,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 15.,
        },
    )?;
    goals.add(reg, ID, 5, NativeGoal::LookAround)?;
    let targets = mob_ai::require_timed_goals().map_err(missing)?;
    targets.add_stroll(reg, ID, 3, 1., 45)?;
    // The native logical-kind filter excludes Gingerbread Men from the Husk selector.
    for target in ["minecraft:player", "minecraft:husk"] {
        targets.add_target(
            reg,
            ID,
            2,
            NearestTarget {
                target,
                check_interval: 10,
                check_visibility: true,
                check_can_navigate: false,
            },
        )?;
    }
    let custom = mob_ai::require_stateful_goals().map_err(missing)?;
    custom.add::<Retaliate>(
        reg,
        &Goal {
            kind: ID,
            key: 0x6c69_636f_2d68_7572,
            priority: 1,
            controls: goal_control::TARGET,
        },
    )?;
    custom.add::<Attack>(
        reg,
        &Goal {
            kind: ID,
            key: 0x6c69_636f_2d63_6173,
            priority: 1,
            controls: goal_control::MOVE | goal_control::LOOK | goal_control::REDUCED_TICK,
        },
    )?;
    crucible::register(reg)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    mobs::require()
        .map_err(missing)?
        .on_death(reg, ID, release_on_death)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Spell {
    Mints,
    Hex,
    Hunger,
}

impl Spell {
    fn range(self) -> f64 {
        match self {
            Self::Mints | Self::Hunger => 10.,
            Self::Hex => 7.,
        }
    }

    fn fire_tick(self) -> u8 {
        match self {
            Self::Mints => 18,
            Self::Hex => 36,
            Self::Hunger => 6,
        }
    }

    fn duration(self) -> u8 {
        match self {
            Self::Mints => 45,
            Self::Hex => 50,
            Self::Hunger => 20,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Approaching(Spell),
    Casting { spell: Spell, tick: u8 },
}

#[derive(Default)]
struct SpellClock {
    mint_wait: u8,
    hex_wait: u8,
    potion_wait: u8,
    phase: Option<Phase>,
    deferred: Option<Spell>,
}

impl SpellClock {
    fn tick_cooldowns(&mut self) {
        self.mint_wait = self.mint_wait.saturating_sub(1);
        self.hex_wait = self.hex_wait.saturating_sub(1);
        self.potion_wait = self.potion_wait.saturating_sub(1);
    }

    fn advance_casting(&mut self, step: u8, pay: bool) -> Option<Spell> {
        let Some(Phase::Casting { spell, tick }) = self.phase else {
            return None;
        };
        let next = tick.saturating_add(step);
        let release = tick < spell.fire_tick() && next >= spell.fire_tick();
        if release && !pay {
            // The animation still advances during teleport, but the original
            // never emits then and still owns the unspent queued spell.
            self.deferred = Some(spell);
        }
        self.phase = if next < spell.duration() {
            Some(Phase::Casting { spell, tick: next })
        } else {
            self.deferred.take().map(Phase::Approaching)
        };
        (release && pay).then_some(spell)
    }

    fn advance_without_release(&mut self, animation_step: u8) {
        self.tick_cooldowns();
        self.advance_casting(animation_step, false);
    }

    #[cfg(test)]
    fn advance(
        &mut self,
        visible: bool,
        distance: f64,
        animation_step: u8,
        mut coin: impl FnMut() -> bool,
    ) -> Option<Spell> {
        self.advance_with_potion(visible, distance, animation_step, false, &mut coin)
    }

    fn advance_with_potion(
        &mut self,
        visible: bool,
        distance: f64,
        animation_step: u8,
        hunger_free: bool,
        mut coin: impl FnMut() -> bool,
    ) -> Option<Spell> {
        self.tick_cooldowns();
        match self.phase {
            Some(Phase::Casting { .. }) => self.advance_casting(animation_step, true),
            Some(Phase::Approaching(spell)) => {
                if distance < spell.range() {
                    self.phase = Some(Phase::Casting { spell, tick: 0 });
                }
                None
            }
            None => {
                if visible {
                    if self.mint_wait == 0 && coin() {
                        self.phase = Some(Phase::Approaching(Spell::Mints));
                        self.mint_wait = 80;
                    } else if self.hex_wait == 0 && coin() {
                        self.phase = Some(Phase::Approaching(Spell::Hex));
                        self.hex_wait = 200;
                    } else if self.potion_wait == 0
                        && hunger_free
                        && distance < Spell::Hunger.range()
                    {
                        self.phase = Some(Phase::Approaching(Spell::Hunger));
                        self.potion_wait = 100;
                    }
                }
                None
            }
        }
    }

    fn stop(&mut self) {
        // The released goal clears cooldowns on interruption, not the enqueued spell.
        // Native client-carrier animation is not restored mid-windup on reacquisition.
        let pending = match self.phase {
            Some(Phase::Approaching(spell)) => Some(Phase::Approaching(spell)),
            Some(Phase::Casting { spell, tick }) if tick < spell.fire_tick() => {
                Some(Phase::Approaching(spell))
            }
            _ => None,
        };
        *self = Self {
            phase: pending.or(self.deferred.map(Phase::Approaching)),
            ..Self::default()
        };
    }

    fn before_release(&self) -> bool {
        self.deferred.is_some()
            || match self.phase {
                Some(Phase::Approaching(_)) => true,
                Some(Phase::Casting { spell, tick }) => tick < spell.fire_tick(),
                None => false,
            }
    }

    fn cast_pose(&self) -> Option<body::CastPose> {
        match self.phase {
            Some(Phase::Approaching(Spell::Hunger))
            | Some(Phase::Casting {
                spell: Spell::Hunger,
                tick: 0..6,
            }) => Some(body::CastPose::Potion),
            Some(Phase::Casting {
                spell: Spell::Hunger,
                ..
            }) => Some(body::CastPose::Unarmed),
            Some(Phase::Casting { .. }) => Some(body::CastPose::Staff),
            _ => None,
        }
    }
}

fn target_is_eligible(witch: Entity<'_>, victim: Entity<'_>) -> bool {
    let need = native_target_predicate::VALID | native_target_predicate::CAN_ATTACK;
    victim.flags() & ENTITY_ALIVE != 0
        && mob_ai::require_goal_control()
            .is_ok_and(|g| g.target_predicates(witch, victim.id()) & need == need)
}

#[derive(Default)]
struct Retaliate {
    attacker: Option<i32>,
    seen_hurt: Option<i32>,
}

impl StatefulGoal for Retaliate {
    fn can_start(&mut self, world: World<'_>, witch: Entity<'_>) -> bool {
        let (Ok(ai), Ok(entities)) = (mob_ai::require(), entities::require()) else {
            return false;
        };
        let Some((attacker, stamp)) = ai.last_hurt_by(witch) else {
            return false;
        };
        if self.seen_hurt == Some(stamp) {
            return false;
        }
        self.seen_hurt = Some(stamp);
        let eligible = entities.with_entity(world, attacker, |victim| {
            !matches!(logical_entity_id(victim), ID | WITCH) && target_is_eligible(witch, victim)
        }) == Some(true);
        self.attacker = eligible.then_some(attacker);
        self.attacker.is_some()
    }

    fn start(&mut self, world: World<'_>, witch: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.set_target(world, witch, self.attacker);
        }
    }

    fn should_continue(&mut self, world: World<'_>, witch: Entity<'_>) -> bool {
        let (Ok(ai), Ok(es), Some(id), Some(view), Some(range)) = (
            mob_ai::require(),
            entities::require(),
            self.attacker,
            witch.view(),
            witch.attribute_value("minecraft:follow_range"),
        ) else {
            return false;
        };
        ai.target(witch) == Some(id)
            && es.with_entity(world, id, |victim| {
                target_is_eligible(witch, victim)
                    && victim.view().is_some_and(|v| {
                        (0..3)
                            .map(|i| (v.position[i] - view.position[i]).powi(2))
                            .sum::<f64>()
                            <= range * range
                    })
            }) == Some(true)
    }

    fn stop(&mut self, world: World<'_>, witch: Entity<'_>) {
        if let Ok(ai) = mob_ai::require()
            && ai.target(witch) == self.attacker
        {
            ai.set_target(world, witch, None);
        }
        self.attacker = None;
    }
}

#[derive(Default)]
struct Attack {
    clock: SpellClock,
    relocation: relocation::Pursuit,
    previous_tick: Option<i32>,
}

struct Target {
    at: [f64; 3],
    eyes: [f64; 3],
    motion: [f64; 3],
    width: f64,
    visible: bool,
    hunger_free: bool,
}

fn target(world: World<'_>, witch: Entity<'_>) -> Option<Target> {
    let ai = mob_ai::require().ok()?;
    let id = ai.target(witch)?;
    entities::require().ok()?.with_entity(world, id, |victim| {
        if !target_is_eligible(witch, victim) {
            return None;
        }
        let view = victim.view()?;
        let at = view.position;
        let eyes = [at[0], at[1] + victim.eye_height()?, at[2]];
        Some(Target {
            at,
            eyes,
            motion: view.motion,
            width: crate::deep_one_combat::width(victim)?,
            visible: ai.can_see(witch, victim),
            hunger_free: effects::require().ok()?.has_effect(victim, potion::HUNGER) == Some(false),
        })
    })?
}

impl StatefulGoal for Attack {
    fn can_start(&mut self, world: World<'_>, witch: Entity<'_>) -> bool {
        target(world, witch).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, witch: Entity<'_>) -> bool {
        self.relocation.charging() || self.can_start(world, witch)
    }

    fn tick(&mut self, world: World<'_>, witch: Entity<'_>) {
        // The selector owns cooldowns; the body animation advances every
        // game tick, including while a combat relocation masks its release.
        let animation_step = witch.age().map_or(1, |now| {
            self.previous_tick.replace(now).map_or(1, |then| {
                now.saturating_sub(then).clamp(1, i32::from(u8::MAX)) as u8
            })
        });
        if let Ok(ai) = mob_ai::require()
            && (body::bowl_jump_pending(world, witch)
                || self.relocation.tick_jump(world, witch, ai))
        {
            self.clock.advance_without_release(animation_step);
            self.publish_cast_pose(world, witch);
            return;
        }
        let (Ok(ai), Some(victim), Some(view), Some(width)) = (
            mob_ai::require(),
            target(world, witch),
            witch.view(),
            crate::deep_one_combat::width(witch),
        ) else {
            return;
        };
        if self.relocation.pursue(world, witch, ai, victim.at) {
            self.clock.advance_without_release(animation_step);
            self.publish_cast_pose(world, witch);
            return;
        }
        let (recovering, movement_locked) = body::recovering(world, witch);
        if movement_locked {
            ai.stop(witch);
            self.clock.advance_without_release(animation_step);
            self.publish_cast_pose(world, witch);
            return;
        }
        let offset: [f64; 3] = std::array::from_fn(|i| victim.at[i] - view.position[i]);
        let horizontal = offset[0].hypot(offset[2]);
        let distance = horizontal.hypot(offset[1]);
        let comfort = width + victim.width + 5.;
        let hex_windup = matches!(
            self.clock.phase,
            Some(Phase::Casting {
                spell: Spell::Hex,
                ..
            })
        );
        ai.look_at(witch, victim.eyes);
        if (distance < comfort - 1. && !self.clock.before_release())
            || (hex_windup && horizontal < 6.)
        {
            ai.strafe(witch, -4., 0.);
            ai.stop(witch);
        } else if distance > comfort || !victim.visible {
            ai.walk_to(witch, victim.at, 1.);
        }
        if recovering {
            self.clock.advance_without_release(animation_step);
            self.publish_cast_pose(world, witch);
            return;
        }
        match self.clock.advance_with_potion(
            victim.visible,
            distance,
            animation_step,
            victim.hunger_free,
            || witch.world_random_int(2) == Some(0),
        ) {
            Some(Spell::Mints) if sugar_staff::licowitch_mints(world, witch, victim.at) => {
                play(world, witch, "alexscaves:licowitch_cast_peppermint");
            }
            Some(Spell::Hex) => {
                if try_summon(world, witch, &victim) {
                    play(world, witch, "alexscaves:licowitch_cast_summon");
                } else if sugar_staff::licowitch_hex(world, witch, victim.eyes) {
                    play(world, witch, "alexscaves:licowitch_cast_hex");
                }
            }
            Some(Spell::Hunger) => potion::throw(world, witch, &victim),
            _ => {}
        }
        self.publish_cast_pose(world, witch);
    }

    fn stop(&mut self, world: World<'_>, witch: Entity<'_>) {
        self.clock.stop();
        self.publish_cast_pose(world, witch);
        self.relocation.interrupt();
        self.previous_tick = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(witch);
        }
    }
}

impl Attack {
    fn publish_cast_pose(&self, world: World<'_>, witch: Entity<'_>) {
        body::casting(world, witch, self.clock.cast_pose());
    }
}

fn play(world: World<'_>, witch: Entity<'_>, cue: &str) {
    if let (Ok(sound), Some(pitch), Some(view)) =
        (effects::require(), world.random_float(), witch.view())
    {
        sound.play_sound(
            world,
            view.position.map(f64::floor),
            cue,
            SOUND_HOSTILE,
            0.3,
            0.9 + pitch * 0.2,
        );
    }
}

#[derive(Deserialize, Serialize)]
struct Owner {
    uuid: IntArray,
}

#[derive(Default, Deserialize, Serialize)]
struct Possessions {
    owned: Vec<IntArray>,
}

impl Possessions {
    const LIMIT: usize = 3;

    fn load(api: Mobs, witch: Entity<'_>) -> Self {
        api.state(witch)
            .as_deref()
            .and_then(|raw| fastnbt::from_bytes::<Self>(raw).ok())
            .filter(|p| p.owned.len() <= Self::LIMIT)
            .unwrap_or_default()
    }

    fn save(&self, api: Mobs, witch: Entity<'_>) -> bool {
        fastnbt::to_bytes(self)
            .ok()
            .is_some_and(|bytes| api.set_state(witch, &bytes))
    }

    fn contains(&self, uuid: [u8; 16]) -> bool {
        self.owned
            .iter()
            .any(|entry| read_uuid(entry) == Some(uuid))
    }
}

fn summon_kind(roll: f32) -> &'static str {
    SUMMONS
        .iter()
        .find(|(bound, _)| roll < *bound)
        .map_or(SUMMONS[5].1, |(_, kind)| kind)
}

fn summon_spot(world: World<'_>, target: &Target) -> Option<[f64; 3]> {
    let Target {
        at: [x, _, z],
        eyes,
        ..
    } = *target;
    for _ in 0..15 {
        let px = x + f64::from(world.random_int(20)? - 10);
        let py = eyes[1] + f64::from(world.random_int(4)?);
        let pz = z + f64::from(world.random_int(20)? - 10);
        if let Some(floor) = crate::melted_caramel::ground_below(world, [px, py, pz])
            && world
                .clip_colliders(eyes, [floor[0], floor[1] + 1., floor[2]])
                .is_some_and(|trace| !trace.hit)
        {
            return Some(floor);
        }
    }
    None
}

fn try_summon(world: World<'_>, witch: Entity<'_>, victim: &Target) -> bool {
    (|| {
        let api = mobs::require().ok()?;
        let es = entities::require().ok()?;
        let ai = mob_ai::require().ok()?;
        let mut possessions = Possessions::load(api, witch);
        if possessions.owned.len() >= Possessions::LIMIT || witch.world_random_int(2) != Some(0) {
            return None;
        }
        let position = summon_spot(world, victim)?;
        let kind = summon_kind(world.random_float()?);
        let owner = fastnbt::to_bytes(&Owner {
            uuid: uuid_words(api.uuid(witch)?),
        })
        .ok()?;
        let id =
            api.spawn_with_reason(world, kind, position, vanilla_spawn_reason::MOB_SUMMONED)?;
        es.with_entity(world, id, |mob| {
            if api.kind(mob) != Some(kind) {
                return false;
            }
            let Some(uuid) = api.uuid(mob) else {
                mob.discard();
                return false;
            };
            possessions.owned.push(uuid_words(uuid));
            if !mob.set_data(OWNER_KEY, &owner) || !possessions.save(api, witch) {
                mob.discard();
                return false;
            }
            ai.set_target(world, mob, ai.target(witch));
            true
        })
    })()
    .unwrap_or(false)
}

pub(crate) fn tick(world: World<'_>, witch: Entity<'_>) {
    relocation::tick_cooldown(witch);
    body::tick(world, witch);
    let (Ok(api), Ok(es), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require())
    else {
        return;
    };
    let mut possessions = Possessions::load(api, witch);
    if possessions.owned.is_empty() {
        return;
    }
    let prior = possessions.owned.len();
    let target = ai.target(witch);
    possessions.owned.retain(|entry| {
        let Some(uuid) = read_uuid(entry) else {
            return false;
        };
        let Some(id) = api.by_uuid(world, &uuid) else {
            // The source remembers UUIDs when that entity is not loaded.
            return true;
        };
        es.with_entity(world, id, |mob| {
            if mob.flags() & ENTITY_ALIVE == 0 || !is_possessable(logical_entity_id(mob)) {
                return false;
            }
            if ai.target(mob) != target {
                ai.set_target(world, mob, target);
            }
            true
        })
        .unwrap_or(true)
    });
    if possessions.owned.len() != prior {
        possessions.save(api, witch);
    }
}

fn release_on_death(world: World<'_>, witch: Entity<'_>) {
    body::death(world, witch);
    let (Ok(api), Ok(es)) = (mobs::require(), entities::require()) else {
        return;
    };
    for entry in Possessions::load(api, witch).owned {
        if let Some(id) = read_uuid(&entry).and_then(|uuid| api.by_uuid(world, &uuid)) {
            es.with_entity(world, id, |mob| {
                if is_possessable(logical_entity_id(mob)) {
                    mob.hurt("minecraft:magic", 300.);
                }
            });
        }
    }
}

pub(crate) fn prune_bodies(world: World<'_>) {
    body::prune(world);
}

fn is_possessable(kind: &str) -> bool {
    SUMMONS.iter().any(|(_, id)| *id == kind)
}

// The ordinary unpossessed path must not infer absence from an unresolved
// reverse reference. This only reads the registered owner marker.
pub(crate) fn has_possession_marker(minion: Entity<'_>) -> bool {
    minion.data(OWNER_KEY).is_some()
}

// The offspring retains its reverse reference across close/reload. Verify the
// caster's ownership before using it, so an unowned mob never gains protection.
pub(crate) fn live_owner(world: World<'_>, minion: Entity<'_>) -> Option<i32> {
    let owner = fastnbt::from_bytes::<Owner>(&minion.data(OWNER_KEY)?).ok()?;
    let api = mobs::require().ok()?;
    let own_uuid = api.uuid(minion)?;
    let id = api.by_uuid(world, &read_uuid(&owner.uuid)?)?;
    let valid = entities::require().ok()?.with_entity(world, id, |caster| {
        api.kind(caster) == Some(ID)
            && caster.flags() & ENTITY_ALIVE != 0
            && Possessions::load(api, caster).contains(own_uuid)
    })?;
    valid.then_some(id)
}

pub(crate) fn owner_spares(world: World<'_>, owner: Option<i32>, victim: Entity<'_>) -> bool {
    let (Some(owner), Ok(es), Ok(api)) = (owner, entities::require(), mobs::require()) else {
        return false;
    };
    owner == victim.id()
        || es.with_entity(world, owner, |witch| friendly_spell(api, witch, victim)) == Some(true)
}

pub(crate) fn friendly_spell(api: Mobs, witch: Entity<'_>, victim: Entity<'_>) -> bool {
    let kind = logical_entity_id(victim);
    if is_possessable(kind) {
        // The released isFriendlyFire returns solely by possession for these six species.
        return api
            .uuid(victim)
            .is_some_and(|uuid| Possessions::load(api, witch).contains(uuid));
    }
    kind == WITCH || api.allied(victim, witch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hunger_is_added_to_native_effect_rejections() {
        assert!(!effect_allowed("minecraft:hunger"));
        for effect in [
            "minecraft:poison",
            "minecraft:weakness",
            "minecraft:regeneration",
            "alexscaves:magnetizing",
        ] {
            assert!(effect_allowed(effect));
        }
    }

    #[test]
    fn invisible_target_does_not_queue_and_mints_fire_only_at_tick_eighteen() {
        let mut c = SpellClock::default();
        for _ in 0..40 {
            assert_eq!(c.advance(false, 2., 1, || true), None);
            assert_eq!(c.phase, None);
        }
        assert_eq!(c.advance(true, 10., 1, || true), None);
        assert_eq!(c.advance(true, 10., 1, || true), None);
        assert_eq!(c.phase, Some(Phase::Approaching(Spell::Mints)));
        assert_eq!(c.advance(true, 9.99, 1, || true), None);
        for _ in 0..17 {
            assert_eq!(c.advance(true, 9., 1, || true), None);
        }
        assert_eq!(c.advance(true, 9., 1, || true), Some(Spell::Mints));
        for _ in 0..27 {
            assert_eq!(c.advance(true, 9., 1, || true), None);
        }
        assert_eq!(c.phase, None);
        assert!(c.mint_wait > 0);
    }

    #[test]
    fn hex_follows_failed_mint_roll_and_fires_only_at_tick_thirty_six() {
        let mut c = SpellClock::default();
        let mut rolls = [false, true].into_iter();
        assert_eq!(c.advance(true, 6., 1, || rolls.next().unwrap()), None);
        assert_eq!(c.phase, Some(Phase::Approaching(Spell::Hex)));
        assert_eq!(c.advance(true, 7., 1, || false), None);
        assert_eq!(c.phase, Some(Phase::Approaching(Spell::Hex)));
        assert_eq!(c.advance(true, 6.99, 1, || false), None);
        for _ in 0..35 {
            assert_eq!(c.advance(true, 6., 1, || false), None);
        }
        assert_eq!(c.advance(false, 6., 1, || false), Some(Spell::Hex));
        assert!(c.hex_wait > 100);
    }

    #[test]
    fn native_hunger_is_the_third_choice_and_pays_only_at_frame_six() {
        let mut clock = SpellClock::default();
        assert!(
            clock
                .advance_with_potion(false, 8., 2, true, || false)
                .is_none()
        );
        assert!(
            clock
                .advance_with_potion(true, 10., 2, true, || false)
                .is_none()
        );
        assert!(
            clock
                .advance_with_potion(true, 8., 2, false, || false)
                .is_none()
        );
        assert!(clock.phase.is_none());
        let mut coins = 0;
        assert!(
            clock
                .advance_with_potion(true, 8., 2, true, || {
                    coins += 1;
                    false
                })
                .is_none()
        );
        assert_eq!(coins, 2);
        assert_eq!(clock.potion_wait, 100);
        assert!(matches!(clock.cast_pose(), Some(body::CastPose::Potion)));
        for step in [2, 2, 2, 1] {
            assert!(
                clock
                    .advance_with_potion(true, 8., step, true, || false)
                    .is_none()
            );
            assert!(matches!(clock.cast_pose(), Some(body::CastPose::Potion)));
        }
        assert_eq!(
            clock.advance_with_potion(true, 8., 1, true, || false),
            Some(Spell::Hunger)
        );
        assert!(matches!(clock.cast_pose(), Some(body::CastPose::Unarmed)));
        for _ in 0..94 {
            assert!(
                clock
                    .advance_with_potion(true, 8., 2, true, || false)
                    .is_none()
            );
        }
        assert!(clock.phase.is_none());
        assert!(
            clock
                .advance_with_potion(true, 8., 2, true, || false)
                .is_none()
        );
        assert_eq!(clock.phase, Some(Phase::Approaching(Spell::Hunger)));
    }

    #[test]
    fn relocation_never_pays_a_missed_cast_on_landing() {
        let mut clock = SpellClock {
            mint_wait: 20,
            phase: Some(Phase::Casting {
                spell: Spell::Mints,
                tick: Spell::Mints.fire_tick() - 1,
            }),
            ..Default::default()
        };
        clock.advance_without_release(2);
        assert_eq!(clock.mint_wait, 19);
        assert_eq!(clock.deferred, Some(Spell::Mints));
        assert!(clock.advance(true, 2., 2, || false).is_none());
        clock.advance_without_release(40);
        assert_eq!(clock.phase, Some(Phase::Approaching(Spell::Mints)));
        assert!(clock.advance(true, 2., 1, || false).is_none());
        assert_eq!(
            clock.phase,
            Some(Phase::Casting {
                spell: Spell::Mints,
                tick: 0
            })
        );
    }

    #[test]
    fn queued_spell_survives_reacquisition_and_two_game_ticks_per_selector_update() {
        let mut c = SpellClock::default();
        assert_eq!(c.advance(true, 11., 2, || true), None);
        c.stop();
        assert_eq!(c.phase, Some(Phase::Approaching(Spell::Mints)));
        assert_eq!(c.mint_wait, 0);
        assert_eq!(
            c.advance(true, 9., 2, || panic!("queued cast must not reroll")),
            None
        );
        for _ in 0..8 {
            assert_eq!(c.advance(true, 9., 2, || false), None);
        }
        assert_eq!(c.advance(true, 9., 2, || false), Some(Spell::Mints));
        c.stop();
        assert_eq!(c.phase, None);
    }

    #[test]
    fn all_six_summon_bands_have_the_original_inclusive_lower_bound() {
        for (roll, want) in [
            (0., "alexscaves:candicorn"),
            (0.10, "alexscaves:gummy_bear"),
            (0.20, "alexscaves:gumbeeper"),
            (0.50, "alexscaves:caramel_cube"),
            (0.65, "alexscaves:gingerbread_man"),
            (0.75, "alexscaves:caniac"),
        ] {
            assert_eq!(summon_kind(roll), want);
        }
    }
}
