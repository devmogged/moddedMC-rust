//! Runtime behavior from the 2.0.2 Notor scan and monster-lure goals.
//! There is no live clone. Projection coordinates only guide the two real actors.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_IS_PLAYER, ENTITY_NON_LIVING, ENTITY_PASSENGER, EntityChange,
        MobNavigator, SET_MOTION, vanilla_spawn_reason,
    },
    content::{self, Content, World, WorldExtension},
    effects::{self, SOUND_NEUTRAL},
    entities::{self, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    mob_ai::{self, Goal, MobAi, MobAiExtension, NativeGoal, StatefulGoal, goal_control},
    mobs::{self, MobMoveTarget, MobsExtension},
    tags,
};

use super::ID;

mod flight;

const MIND: &str = "alexscaves:notor_mind";
const BEAM: &str = "alexscaves:notor_scan_beam";
const IGNORE: &str = "alexscaves:notor_ignores";
const BEAM_CUE: &str = "alexscaves:hologram_stop";
const APPROACH_SPEED: f64 = 1.200_000_047_683_715_8;
const PROJECTION_TICKS: u16 = 100;
const CREATIVE: i32 = 1;
const SPECTATOR: i32 = 3;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Mind {
    cooldown: u32,
    projection: Option<[u8; 16]>,
    showing: bool,
}

impl Mind {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let [1, a, b, c, d, flags, rest @ ..] = bytes else {
            return None;
        };
        let projection = if flags & 1 != 0 {
            Some(rest.try_into().ok()?)
        } else {
            if !rest.is_empty() {
                return None;
            }
            None
        };
        Some(Self {
            cooldown: u32::from_le_bytes([*a, *b, *c, *d]),
            projection,
            showing: flags & 2 != 0,
        })
    }

    fn encode(self) -> ([u8; 22], usize) {
        let mut out = [0; 22];
        out[0] = 1;
        out[1..5].copy_from_slice(&self.cooldown.to_le_bytes());
        out[5] = u8::from(self.projection.is_some()) | (u8::from(self.showing) << 1);
        if let Some(uuid) = self.projection {
            out[6..].copy_from_slice(&uuid);
            (out, 22)
        } else {
            (out, 6)
        }
    }

    fn load(mob: Entity<'_>) -> Self {
        mob.opaque_data(MIND)
            .as_deref()
            .and_then(Self::decode)
            .unwrap_or_default()
    }

    fn save(self, mob: Entity<'_>) {
        let (bytes, size) = self.encode();
        mob.set_opaque_data(MIND, &bytes[..size]);
    }
}

pub(super) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for ext in [WorldExtension::ClipColliders, WorldExtension::DescribeState] {
        content.require_extension(ext)?;
    }
    let entity_api = entities::require()?;
    for ext in [
        EntitiesExtension::Carriers,
        EntitiesExtension::PerceptionState,
        EntitiesExtension::CombatRandom,
    ] {
        entity_api.require_extension(ext)?;
    }
    entity_api.require_opaque_data()?;
    let native = mobs::require()?;
    for ext in [MobsExtension::Taming, MobsExtension::SpawnContext] {
        native.require_extension(ext)?;
    }
    let ai = mob_ai::require()?;
    for ext in [
        MobAiExtension::VanillaGoals,
        MobAiExtension::NavigatorSelection,
        MobAiExtension::RandomGroundAway,
    ] {
        ai.require_extension(ext)?;
    }
    mob_ai::require_stateful_goals()?;
    mobs::require_behavior()?;
    mobs::require_lifecycle()?;
    effects::require()?.require_entity_sound()?;
    tags::require()?;
    flight::require(content)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ID)?;
    ai.configure_navigator(reg, ID, MobNavigator::Flying)?;
    mob_ai::require_goals()
        .map_err(missing)?
        .add(reg, ID, 0, NativeGoal::Swim)?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    let controls = goal_control::MOVE | goal_control::LOOK;
    goals.add::<Lure>(
        reg,
        &Goal {
            kind: ID,
            key: 0x5eae_6175_18db_4941,
            priority: 1,
            controls,
        },
    )?;
    goals.add::<Scan>(
        reg,
        &Goal {
            kind: ID,
            key: 0x1478_e411_935e_d664,
            priority: 2,
            // The released Scan inherits Goal's alternating selector ticks.
            controls: controls | goal_control::REDUCED_TICK,
        },
    )?;
    flight::register(reg, goals)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(reg, ID, crate::mob_catalog::move_control)?;
    mobs::require()
        .map_err(missing)?
        .on_spawn_context(reg, ID, spawn)
}

fn spawn(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    mob.set_opaque_data(BEAM, &[]);
    flight::clear(mob);
    if reason != vanilla_spawn_reason::LOAD
        && let Some(roll) = random.below(220)
    {
        Mind {
            cooldown: 80 + roll,
            ..Mind::default()
        }
        .save(mob);
    }
}

pub(super) fn tick(mob: Entity<'_>) {
    let mut state = Mind::load(mob);
    if state.cooldown != 0 {
        state.cooldown -= 1;
        state.save(mob);
    }
    if let Some(view) = mob.view()
        && !view.on_ground
    {
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: view.motion.map(|value| value * f64::from(0.9_f32)),
            ..EntityChange::default()
        });
    }
}

pub(super) fn move_control(
    world: World<'_>,
    mob: Entity<'_>,
    wanted: Option<MobMoveTarget>,
) -> bool {
    let (Some(view), Ok(native)) = (mob.view(), mobs::require()) else {
        return false;
    };
    let beam_active = mob.opaque_data(BEAM).is_some() || projection(world, mob).is_some();
    if beam_active && let Some(age) = mob.perception_state().map(|state| state.age) {
        let orbit = (f64::from(age) * 0.2).sin() * 0.02;
        let yaw = f64::from(view.body_yaw + 90.).to_radians();
        mob.change(&EntityChange {
            mask: SET_MOTION,
            motion: [
                view.motion[0] + orbit * (std::f64::consts::PI + yaw).sin(),
                view.motion[1],
                view.motion[2] + orbit * yaw.cos(),
            ],
            ..EntityChange::default()
        });
    }
    let moving = flight::direct(mob)
        .or(wanted)
        .is_some_and(|point| !crate::mob_catalog::approach(mob, point, 0.05, 1.));
    native.set_no_gravity(mob, beam_active || moving);
    true
}

type Point = [f64; 3];

#[derive(Clone, Copy)]
struct Target {
    id: i32,
    uuid: [u8; 16],
    feet: Point,
    eyes: Point,
    height: f64,
    player: bool,
    mode: Option<i32>,
}

fn target(entity: Entity<'_>) -> Option<Target> {
    let flags = entity.flags();
    if flags & ENTITY_ALIVE == 0 || flags & ENTITY_NON_LIVING != 0 {
        return None;
    }
    let native = mobs::require().ok()?;
    let position = entity.view()?.position;
    let body = entity.body()?;
    let eyes = [position[0], position[1] + entity.eye_height()?, position[2]];
    let player = flags & ENTITY_IS_PLAYER != 0;
    Some(Target {
        id: entity.id(),
        uuid: native.uuid(entity)?,
        feet: position,
        eyes,
        height: body.max[1] - body.min[1],
        player,
        mode: if player {
            native.game_mode(entity)
        } else {
            None
        },
    })
}

fn projection(world: World<'_>, mob: Entity<'_>) -> Option<Target> {
    let uuid = Mind::load(mob).projection?;
    entities::require()
        .ok()?
        .with_entity_uuid(world, uuid, |_, projected| target(projected))?
}

fn distance_sq(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn raised(foot: Point, extra: f64) -> Point {
    [foot[0], foot[1] + extra, foot[2]]
}

fn heard(world: World<'_>, mob: Entity<'_>) {
    if let Ok(audio) = effects::require() {
        audio.play_entity_sound(world, mob.id(), BEAM_CUE, SOUND_NEUTRAL, 1., 1.);
    }
}

fn query(world: World<'_>, mob: Entity<'_>, range: Point) -> Vec<i32> {
    let (Ok(api), Some(body)) = (entities::require(), mob.body()) else {
        return Vec::new();
    };
    api.entities_in(
        world,
        std::array::from_fn(|i| body.min[i] - range[i]),
        std::array::from_fn(|i| body.max[i] + range[i]),
        mob.id(),
    )
}

fn scan_time(world: World<'_>) -> u16 {
    if world.difficulty() == Some(content::Difficulty::Peaceful) {
        40
    } else {
        100
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ScanTarget {
    id: i32,
    uuid: [u8; 16],
}

impl ScanTarget {
    fn observed(target: Target) -> Self {
        Self {
            id: target.id,
            uuid: target.uuid,
        }
    }

    fn still(self, target: Target) -> Option<Target> {
        (self == Self::observed(target)).then_some(target)
    }
}

#[derive(Default)]
struct Scan {
    candidate: Option<ScanTarget>,
    elapsed: u16,
    showing: bool,
}

impl Scan {
    fn beam(&mut self, world: World<'_>, mob: Entity<'_>, on: bool) {
        if self.showing == on {
            return;
        }
        if on || self.elapsed >= 5 {
            heard(world, mob);
        }
        self.showing = on;
        mob.set_opaque_data(BEAM, if on { &[1] } else { &[] });
    }
}

impl StatefulGoal for Scan {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(clock), Some(view), Ok(api), Ok(ai), Ok(tags)) = (
            world.game_time(),
            mob.view(),
            entities::require(),
            mob_ai::require(),
            tags::require(),
        ) else {
            return false;
        };
        let state = Mind::load(mob);
        // The Notor draws even at a periodic check or during its cooldown.
        let Some(roll) = mob.combat_random_int(300) else {
            return false;
        };
        if (roll != 0 && clock % 10 != 0)
            || state.cooldown != 0
            || state.projection.is_some()
        {
            return false;
        }
        let mut best: Option<(Target, f64)> = None;
        for id in query(world, mob, [25.; 3]) {
            api.with_entity(world, id, |candidate| {
                let kind = crate::mob_catalog::logical_entity_id(candidate);
                if kind == ID
                    || !candidate
                        .perception_state()
                        .is_some_and(|state| !state.invisible)
                    || tags.contains("entity_type", IGNORE, kind)
                {
                    return;
                }
                let Some(found) = target(candidate) else {
                    return;
                };
                let d = distance_sq(view.position, found.feet);
                if (best.is_none_or(|(_, measured)| d < measured) && ai.can_see(mob, candidate))
                    || (found.player && best.is_some_and(|(last, _)| !last.player))
                {
                    best = Some((found, d));
                }
            });
        }
        self.candidate = best.map(|(target, _)| ScanTarget::observed(target));
        self.candidate.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if self.elapsed >= scan_time(world) || Mind::load(mob).projection.is_some() {
            return false;
        }
        let (Some(identity), Some(view), Ok(api), Ok(ai)) = (
            self.candidate,
            mob.view(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return false;
        };
        api.with_entity(world, identity.id, |candidate| {
            target(candidate)
                .and_then(|found| identity.still(found))
                .is_some_and(|found| distance_sq(view.position, found.feet) <= 1600.)
                && ai.can_see(mob, candidate)
        }) == Some(true)
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        self.beam(world, mob, false);
        self.elapsed = 0;
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if self.elapsed >= scan_time(world)
            && let (Some(identity), Ok(api)) = (self.candidate, entities::require())
            && let Some(Some(scanned)) = api.with_entity(world, identity.id, |candidate| {
                target(candidate).and_then(|found| identity.still(found))
            })
            && let Some(roll) = mob
                .combat_random_int(300)
                .and_then(|roll| u32::try_from(roll).ok())
        {
            Mind {
                cooldown: 300 + roll,
                projection: Some(scanned.uuid),
                showing: false,
            }
            .save(mob);
        }
        self.beam(world, mob, false);
        self.candidate = None;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(identity), Some(view), Ok(api), Ok(ai)) = (
            self.candidate,
            mob.view(),
            entities::require(),
            mob_ai::require(),
        ) else {
            return;
        };
        let Some(Some(found)) = api.with_entity(world, identity.id, |candidate| {
            target(candidate).and_then(|found| identity.still(found))
        }) else {
            return;
        };
        ai.look_at(mob, found.eyes);
        let d = distance_sq(view.position, found.feet);
        if d > 64. {
            ai.walk_to(mob, raised(found.feet, found.height + 1.), APPROACH_SPEED);
            if d > 225. {
                self.beam(world, mob, false);
            }
        } else {
            ai.stop(mob);
            self.beam(world, mob, true);
            self.elapsed += 1;
        }
    }
}

fn is_idle(ai: MobAi, world: World<'_>, enemy: Entity<'_>) -> bool {
    ai.target(enemy).is_none_or(|id| {
        entities::require()
            .ok()
            .and_then(|api| api.with_entity(world, id, |target| target.flags() & ENTITY_ALIVE != 0))
            != Some(true)
    })
}

fn change_showing(world: World<'_>, mob: Entity<'_>, showing: bool) {
    let mut mind = Mind::load(mob);
    if mind.showing != showing {
        mind.showing = showing;
        mind.save(mob);
        if showing || mob.opaque_data(BEAM).is_none() {
            heard(world, mob);
        }
    }
}

fn clear_projection(mob: Entity<'_>) {
    let mut mind = Mind::load(mob);
    mind.projection = None;
    mind.showing = false;
    mind.save(mob);
}

fn center(pos: Pos) -> Point {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ]
}

fn containing(point: Point) -> Pos {
    Pos {
        x: point[0].floor() as i32,
        y: point[1].floor() as i32,
        z: point[2].floor() as i32,
    }
}

fn clear_ray(world: World<'_>, feet: Point, target: Point) -> bool {
    world
        .clip_colliders(feet, target)
        .is_some_and(|hit| !hit.hit)
}

fn projection_place(world: World<'_>, own: Target, enemy: Target, height: f64) -> Point {
    let floor = containing(enemy.feet);
    let (Ok(content), Some(min_y)) = (content::require(), world.min_y()) else {
        return center(floor.offset(0, height as i32, 0));
    };
    let air = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .map(|selector| content.state(selector));
    let mut selected = floor;
    'positions: for _ in 0..15 {
        let Some(dx) = world.random_int(10).map(|roll| roll - 5) else {
            break;
        };
        let Some(dz) = world.random_int(10).map(|roll| roll - 5) else {
            break;
        };
        let mut pos = floor.offset(dx, (enemy.height + 3.) as i32, dz);
        while pos.y > min_y {
            let Some(state) = world.block_state(pos) else {
                continue 'positions;
            };
            if !air.contains(&Some(state)) {
                break;
            }
            pos = pos.offset(0, -1, 0);
        }
        let seed = pos.offset(0, 1, 0);
        if clear_ray(world, own.eyes, center(seed)) && clear_ray(world, enemy.eyes, center(seed)) {
            selected = seed;
            break;
        }
    }
    center(selected.offset(0, height as i32, 0))
}

#[derive(Default)]
struct Lure {
    check_enemy: i16,
    enemy: Option<i32>,
    elapsed: u16,
    place: Option<Point>,
    move_away: Option<Point>,
}

impl Lure {
    fn find_enemy(
        world: World<'_>,
        mob: Entity<'_>,
        position: Point,
        projected: Option<Target>,
    ) -> Option<i32> {
        let api = entities::require().ok()?;
        let ai = mob_ai::require().ok()?;
        let mut best: Option<(i32, f64)> = None;
        for id in query(world, mob, [30., 12., 30.]) {
            if projected.is_some_and(|found| id == found.id) {
                continue;
            }
            api.with_entity(world, id, |entity| {
                if entity.flags() & ENTITY_PASSENGER != 0
                    || !crate::mob_catalog::released_enemy(
                        entity,
                        crate::mob_catalog::logical_entity_id(entity),
                    )
                    || !is_idle(ai, world, entity)
                {
                    return;
                }
                let Some(found) = target(entity) else {
                    return;
                };
                let d = distance_sq(position, found.feet);
                if found.mode != Some(SPECTATOR)
                    && d > 25.
                    && best.is_none_or(|(_, prior)| d < prior)
                {
                    best = Some((found.id, d));
                }
            });
        }
        best.map(|(id, _)| id)
    }

    fn seek_elsewhere(
        &mut self,
        ai: MobAi,
        mob: Entity<'_>,
        position: Point,
        projected: Option<Target>,
    ) {
        if let Some(projected) = projected {
            for _ in 0..10 {
                if self
                    .move_away
                    .is_some_and(|point| distance_sq(position, point) >= 16.)
                {
                    break;
                }
                self.move_away = ai.random_ground_away(mob, 40, 15, projected.feet);
            }
        }
        if let Some(to) = self.move_away
            && distance_sq(position, to) >= 16.
        {
            ai.walk_to(mob, to, APPROACH_SPEED);
        }
    }

    fn draw(
        &mut self,
        world: World<'_>,
        mob: Entity<'_>,
        enemy: Entity<'_>,
        stage: (Target, Target, Option<Target>),
        ai: MobAi,
    ) {
        let (own, found, projected) = stage;
        let d = distance_sq(own.feet, found.feet).sqrt();
        if self.elapsed < PROJECTION_TICKS {
            if d < 8. && ai.can_see(mob, enemy) {
                ai.stop(mob);
                let shown = *self.place.get_or_insert_with(|| {
                    projection_place(
                        world,
                        own,
                        found,
                        projected.map_or(1., |target| target.height),
                    )
                });
                ai.look_at(enemy, shown);
                ai.look_at(mob, shown);
                ai.stop(enemy);
                change_showing(world, mob, true);
                self.elapsed += 1;
            } else {
                ai.walk_to(mob, raised(found.feet, found.height + 1.), APPROACH_SPEED);
            }
        } else {
            change_showing(world, mob, false);
            if let Some(assigned) =
                projected.filter(|target| target.player && target.mode != Some(CREATIVE))
            {
                ai.walk_to(enemy, own.feet, APPROACH_SPEED);
                ai.walk_to(
                    mob,
                    raised(assigned.feet, assigned.height + 2.),
                    APPROACH_SPEED,
                );
                ai.set_target(world, enemy, Some(assigned.id));
                // The released goal compares the enemy/Notor distance again here.
                let clear_range = (enemy
                    .attribute_value("minecraft:follow_range")
                    .unwrap_or(0.)
                    - 15.)
                    .min(10.);
                if d < clear_range {
                    clear_projection(mob);
                }
            } else {
                clear_projection(mob);
            }
        }
    }
}

impl StatefulGoal for Lure {
    fn can_start(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        Mind::load(mob).projection.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !self.can_start(world, mob) {
            return false;
        }
        let Some(id) = self.enemy else {
            return true;
        };
        let (Some(view), Ok(api)) = (mob.view(), entities::require()) else {
            return false;
        };
        api.with_entity(world, id, |enemy| {
            target(enemy).is_some_and(|found| distance_sq(view.position, found.feet) < 1600.)
        }) == Some(true)
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        self.check_enemy = 0;
        self.elapsed = 0;
        self.enemy = None;
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        mob.set_opaque_data(BEAM, &[]);
        change_showing(world, mob, false);
        self.place = None;
        let mut state = Mind::load(mob);
        if let Some(extra) = world
            .random_int(100)
            .and_then(|roll| u32::try_from(roll).ok())
        {
            state.cooldown = state.cooldown.saturating_add(100 + extra);
        }
        state.save(mob);
        self.enemy = None;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(own), Ok(api), Ok(ai)) = (target(mob), entities::require(), mob_ai::require())
        else {
            return;
        };
        let projected = projection(world, mob);
        if self.check_enemy < 0 {
            self.check_enemy = world
                .random_int(10)
                .and_then(|roll| i16::try_from(roll).ok())
                .map_or(20, |roll| 20 + roll);
            if self.enemy.is_none_or(|id| {
                api.with_entity(world, id, |enemy| target(enemy).is_some()) != Some(true)
            }) {
                self.enemy = Self::find_enemy(world, mob, own.feet, projected);
            }
        } else {
            self.check_enemy -= 1;
        }
        let acted = self.enemy.is_some_and(|id| {
            api.with_entity(world, id, |enemy| {
                let Some(found) = target(enemy).filter(|_| is_idle(ai, world, enemy)) else {
                    return false;
                };
                self.draw(world, mob, enemy, (own, found, projected), ai);
                true
            }) == Some(true)
        });
        if !acted {
            self.seek_elsewhere(ai, mob, own.feet, projected);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_identity_rejects_a_recycled_runtime_id_or_new_actor() {
        let found = Target {
            id: 41,
            uuid: [7; 16],
            feet: [0.; 3],
            eyes: [0.; 3],
            height: 1.,
            player: true,
            mode: Some(0),
        };
        let retained = ScanTarget::observed(found);
        assert!(retained.still(found).is_some());
        assert!(retained.still(Target { uuid: [8; 16], ..found }).is_none());
        assert!(retained.still(Target { id: 42, ..found }).is_none());
    }

    #[test]
    fn cold_mind_keeps_the_scanned_owner_and_loaded_cooldown() {
        let mind = Mind {
            cooldown: 527,
            projection: Some([19; 16]),
            showing: true,
        };
        let (bytes, count) = mind.encode();
        assert_eq!(Mind::decode(&bytes[..count]), Some(mind));
        assert_eq!(Mind::decode(&bytes[..count - 1]), None);
        let clear = Mind::default();
        let (bytes, count) = clear.encode();
        assert_eq!(Mind::decode(&bytes[..count]), Some(clear));
    }
}
