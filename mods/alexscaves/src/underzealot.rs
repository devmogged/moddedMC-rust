//! Alex's Caves 2.0.2: collect living prey, march, pray and transform it.

mod ambush;
mod door;
mod light;
mod retaliation;

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, ENTITY_PLAYER, EntityChange, EntityView, MobNavigator, SET_MOTION,
        native_target_predicate,
    },
    content::{Content, World, WorldExtension},
    effects::{self, SOUND_HOSTILE},
    entities::{self, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAiExtension, NativeGoal, StatefulGoal, goal_control},
    mobs,
};

use crate::{CONTENT, mob_catalog::logical_entity_id};

pub(crate) const ID: &str = "alexscaves:underzealot";
pub(crate) const GLOOMOTH: &str = "alexscaves:gloomoth";
pub(crate) const VESPER: &str = "alexscaves:vesper";
const WATCHER: &str = "alexscaves:watcher";
const FORSAKEN: &str = "alexscaves:forsaken";
const CHANT: &str = "alexscaves:underzealot_chant";
const TRANSFORM: &str = "alexscaves:underzealot_transformation";
const SACRIFICE_ADVANCEMENT: &str = "alexscaves:underzealot_sacrifice";
const CONVERSION: &str = "alexscaves:ritual_conversion";
const COOLDOWN: &str = "alexscaves:ritual_cooldown";
const WORSHIP_TICKS: i64 = 200;
const CONVERSION_TICKS: i64 = 300;
const MAX_PACK: usize = 11;
const REQUIRED_FOLLOWERS: usize = 3;
type Member = [u8; 16];

#[derive(Clone, Default)]
struct Node {
    before: Option<Member>,
    after: Option<Member>,
    site: Option<Pos>,
    praying: bool,
}

#[derive(Default)]
struct Packs(HashMap<Member, Node>);

impl Packs {
    fn chain(&self, mut member: Member) -> Vec<Member> {
        for _ in 0..MAX_PACK {
            let Some(parent) = self.0.get(&member).and_then(|node| node.before) else {
                break;
            };
            member = parent;
        }
        let mut chain = Vec::with_capacity(MAX_PACK);
        while chain.len() < MAX_PACK {
            chain.push(member);
            let Some(next) = self.0.get(&member).and_then(|node| node.after) else {
                break;
            };
            member = next;
        }
        chain
    }

    fn join_tail(&mut self, member: Member, tail: Member) -> bool {
        if member == tail
            || !self.0.get(&tail).is_some_and(|node| node.after.is_none())
            || !self
                .0
                .get(&member)
                .is_some_and(|node| node.before.is_none() && node.after.is_none())
            || self.chain(tail).len() >= MAX_PACK
        {
            return false;
        }
        self.0.get_mut(&tail).unwrap().after = Some(member);
        self.0.get_mut(&member).unwrap().before = Some(tail);
        true
    }

    fn leave(&mut self, member: Member) {
        let Some(node) = self.0.remove(&member) else {
            return;
        };
        if let Some(before) = node.before.and_then(|id| self.0.get_mut(&id)) {
            before.after = node.after;
        }
        if let Some(after) = node.after.and_then(|id| self.0.get_mut(&id)) {
            after.before = node.before;
        }
    }

    fn quorum(&self, leader: Member) -> bool {
        self.chain(leader)
            .into_iter()
            .skip(1)
            .filter(|id| self.0.get(id).is_some_and(|node| node.praying))
            .take(REQUIRED_FOLLOWERS)
            .count()
            == REQUIRED_FOLLOWERS
    }
}

fn packs<T>(f: impl FnOnce(&mut Packs) -> T) -> T {
    static PACKS: OnceLock<Mutex<Packs>> = OnceLock::new();
    f(&mut PACKS
        .get_or_init(|| Mutex::new(Packs::default()))
        .lock()
        .unwrap_or_else(|error| error.into_inner()))
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::GameTime)?;
    content.require_extension(WorldExtension::Random)?;
    let es = entities::require()?;
    for extension in [
        EntitiesExtension::Data,
        EntitiesExtension::Movement,
        EntitiesExtension::Carriers,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::CombatRandom,
        EntitiesExtension::DamageAccepted,
    ] {
        es.require_extension(extension)?;
    }
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::NavigationQueries)?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_extension(MobAiExtension::VanillaGoals)?;
    mob_ai::require_goal_control()?;
    mob_ai::require_goals()?;
    mob_ai::require_stateful_goals()?;
    mob_ai::require_timed_goals()?;
    mobs::require_behavior()?;
    mobs::require_lifecycle()?;
    let registry = mobs::require()?;
    registry.require_extension(mobs::MobsExtension::CriterionTriggers)?;
    registry.require_extension(mobs::MobsExtension::Taming)?;
    registry.require_extension(mobs::MobsExtension::ProjectileImpactActions)?;
    effects::require()?.require_entity_sound()
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    mobs::require()
        .map_err(missing)?
        .register_criterion_trigger(reg, SACRIFICE_ADVANCEMENT)?;
    ai.replace_goals(reg, ID)?;
    let navigator = if door::supported() {
        door::register(reg)?;
        MobNavigator::GroundWoodenDoors
    } else {
        MobNavigator::Ground
    };
    ai.configure_navigator(reg, ID, navigator)?;
    let native = mob_ai::require_goals().map_err(missing)?;
    native.add(reg, ID, 0, NativeGoal::Swim)?;
    ai.on_hurt(reg, ID, crate::mob_catalog::before_hurt)?;
    entities::require().map_err(missing)?.on_damage_accepted(
        reg,
        ID,
        crate::mob_catalog::accepted_hurt,
    )?;
    retaliation::register(reg)?;
    ambush::register(reg)?;
    if crate::CONTENT.get().is_some_and(|content| {
        [
            WorldExtension::StateLightEmission,
            WorldExtension::ClipColliders,
            WorldExtension::Destroy,
        ]
        .into_iter()
        .all(|extension| content.require_extension(extension).is_ok())
    }) {
        light::register(reg)?;
        crate::gloomoth_light::register(reg)?;
    }
    native.add(
        reg,
        ID,
        9,
        NativeGoal::LookAt {
            target: "minecraft:player",
            range: 15.,
        },
    )?;
    native.add(reg, ID, 10, NativeGoal::LookAround)?;
    mob_ai::require_timed_goals()
        .map_err(missing)?
        .add_stroll(reg, ID, 9, 1., 100)?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    goals.add::<Pack>(
        reg,
        &Goal {
            kind: ID,
            key: 0x756e_6465_7270_616b,
            priority: 1,
            controls: 0,
        },
    )?;
    goals.add::<FindIntruder>(
        reg,
        &Goal {
            kind: ID,
            key: 0x756e_6465_7274_6774,
            priority: 2,
            controls: goal_control::TARGET,
        },
    )?;
    goals.add::<Ritual>(
        reg,
        &Goal {
            kind: ID,
            key: 0x756e_6465_7272_6974,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        moddedmc_api::mobs::carrier_behavior::NON_CONTROLLING_MOB_RIDERS,
        None,
        None,
    )?;
    for kind in [GLOOMOTH, VESPER] {
        let mode = if kind == GLOOMOTH {
            mobs::carrier_behavior::ROOSTING
        } else {
            0
        };
        mobs::require_lifecycle().map_err(missing)?.configure(
            reg,
            kind,
            mode,
            Some(crate::mob_catalog::tick),
            None,
        )?;
    }
    Ok(())
}

// The release keeps moving inward after entering the two-block prayer band.
// Merely stopping at its outer edge clusters followers and lets their normal
// collisions repeatedly break a quorum that ought to settle into the ring.
fn guide_prayer(mob: Entity<'_>, view: EntityView, target: [f64; 3]) {
    let scale = f64::from(0.04_f32) / d2(target, view.position).sqrt().max(1.);
    let motion = std::array::from_fn(|axis| {
        view.motion[axis] + (target[axis] - view.position[axis]) * scale
    });
    mob.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

fn d2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum()
}

fn box_near(world: World<'_>, mob: Entity<'_>, range: f64) -> Vec<i32> {
    let (Ok(es), Some(body)) = (entities::require(), mob.body()) else {
        return Vec::new();
    };
    es.entities_matching(
        world,
        body.min.map(|v| v - range),
        body.max.map(|v| v + range),
        mob.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING | moddedmc_api::abi::ENTITY_IS_PLAYER,
    )
}

fn by_member<T>(
    world: World<'_>,
    member: Member,
    f: impl FnOnce(Entity<'_>) -> Option<T>,
) -> Option<T> {
    let id = mobs::require().ok()?.by_uuid(world, &member)?;
    entities::require()
        .ok()?
        .with_entity(world, id, f)
        .flatten()
}

fn sound(world: World<'_>, mob: Entity<'_>, id: &str, volume: f32) {
    if let Ok(fx) = effects::require() {
        fx.play_entity_sound(world, mob.id(), id, SOUND_HOSTILE, volume, 1.);
    }
}

#[derive(Default)]
struct Pack {
    own: Option<Member>,
    separated: u8,
}

impl Pack {
    fn leave_live(&mut self, own: Member) {
        packs(|packs| {
            packs.leave(own);
            packs.0.insert(own, Node::default());
        });
        self.separated = 0;
    }
}

impl Drop for Pack {
    fn drop(&mut self) {
        if let Some(own) = self.own.take() {
            packs(|packs| packs.leave(own));
        }
    }
}

impl StatefulGoal for Pack {
    fn can_start(&mut self, _world: World<'_>, mob: Entity<'_>) -> bool {
        mob.flags() & ENTITY_ALIVE != 0
    }

    fn start(&mut self, _world: World<'_>, mob: Entity<'_>) {
        self.own = mobs::require().ok().and_then(|mobs| mobs.uuid(mob));
        if let Some(own) = self.own {
            packs(|packs| {
                packs.0.entry(own).or_default();
            });
        }
        self.separated = 0;
    }

    fn stop(&mut self, _world: World<'_>, _mob: Entity<'_>) {
        if let Some(own) = self.own.take() {
            packs(|packs| packs.leave(own));
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(own), Some(here), Ok(mobs), Ok(es)) =
            (self.own, mob.view(), mobs::require(), entities::require())
        else {
            return;
        };
        let Some((node, leader)) = packs(|packs| {
            let node = packs.0.get(&own)?.clone();
            let leader = node.before.map(|_| packs.chain(own)[0]);
            Some((node, leader))
        }) else {
            return;
        };
        if let Some(before) = node.before {
            // AnimalJoinPackGoal checks the current top leader's validity.
            // Underzealot leaders are valid only while alive and carrying.
            if !leader.is_some_and(|head| {
                by_member(world, head, |lead| {
                    (lead.flags() & ENTITY_ALIVE != 0)
                        .then(|| carried(world, lead))
                        .flatten()
                })
                .is_some()
            }) {
                self.leave_live(own);
                return;
            }
            let near = by_member(world, before, |prior| {
                Some(
                    prior.flags() & ENTITY_ALIVE != 0
                        && prior
                            .view()
                            .is_some_and(|v| d2(here.position, v.position) < 26. * 26.),
                )
            }) == Some(true);
            self.separated = if near {
                0
            } else {
                self.separated.saturating_add(1)
            };
            if self.separated >= 60 {
                self.leave_live(own);
            }
            return;
        }
        if node.after.is_some()
            || world.random_int(60) != Some(0)
            || !mobs.passengers(mob).is_empty()
        {
            return;
        }
        let tail = box_near(world, mob, 30.)
            .into_iter()
            .filter_map(|id| {
                es.with_entity(world, id, |other| {
                    if logical_entity_id(other) != ID || other.flags() & ENTITY_ALIVE == 0 {
                        return None;
                    }
                    let uuid = mobs.uuid(other)?;
                    let leader = packs(|packs| {
                        if !packs.0.get(&uuid).is_some_and(|node| node.after.is_none()) {
                            return None;
                        }
                        let chain = packs.chain(uuid);
                        (chain.len() < MAX_PACK).then(|| chain[0])
                    })?;
                    let bearing_prey = if leader == uuid {
                        carried(world, other).is_some()
                    } else {
                        by_member(world, leader, |lead| carried(world, lead)).is_some()
                    };
                    bearing_prey.then_some((uuid, d2(here.position, other.view()?.position)))
                })
                .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        if let Some((tail, _)) = tail {
            packs(|packs| packs.join_tail(own, tail));
        }
    }
}

fn cell([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y),
        f64::from(pos.z) + 0.5,
    ]
}

fn air(world: World<'_>, pos: Pos) -> Option<bool> {
    let state = world.block_state(pos)?;
    let desc = CONTENT.get()?.describe_state(state)?;
    Some(matches!(
        desc.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ))
}

// Only these two released living prey qualify, and an already mounted one is
// never stolen. The scan stops at an unloaded cell rather than pretending it is air.
fn prey_height_ok(kind: &str, distance: u8, hanging: bool) -> bool {
    match kind {
        GLOOMOTH => distance < 4,
        VESPER if hanging => distance < 3,
        VESPER => distance < 9,
        _ => false,
    }
}

fn prey_kind(entity: Entity<'_>) -> Option<&'static str> {
    let kind = logical_entity_id(entity);
    (entity.flags() & ENTITY_ALIVE != 0 && matches!(kind, GLOOMOTH | VESPER)).then_some(kind)
}

fn valid_prey(world: World<'_>, prey: Entity<'_>) -> Option<[f64; 3]> {
    let kind = prey_kind(prey)?;
    if prey.vehicle().is_some() {
        return None;
    }
    let p = prey.view()?.position;
    let mut ground = cell(p);
    // The native Phantom carrier has no Alex's Vesper metadata. A Vesper in
    // contact with its solid ceiling uses the released hanging height bound.
    let hanging = kind == VESPER
        && prey.body().is_some_and(|body| {
            world.block_solid(cell([p[0], body.max[1] + 0.08, p[2]])) == Some(true)
        });
    for gap in 0..9 {
        if !air(world, ground)? {
            return prey_height_ok(kind, gap, hanging).then_some(p);
        }
        ground.y -= 1;
    }
    None
}

// Released targeting veto is not simply the presence of an edible captive:
// a follower checks its living leader, while a solo member checks own
// native passengers and actual prayer pose.
fn targeting_blocked(world: World<'_>, mob: Entity<'_>) -> bool {
    let Ok(registry) = mobs::require() else {
        return true;
    };
    let Some(own) = registry.uuid(mob) else {
        return true;
    };
    let (leader, praying) = packs(|packs| {
        let node = packs.0.get(&own);
        (
            node.filter(|node| node.before.is_some())
                .and_then(|_| packs.chain(own).first().copied()),
            node.is_some_and(|node| node.praying),
        )
    });
    if let Some(head) = leader.filter(|head| *head != own)
        && let Some(carrying) = by_member(world, head, |lead| {
            (lead.flags() & ENTITY_ALIVE != 0).then(|| !registry.passengers(lead).is_empty())
        })
    {
        return carrying;
    }
    praying || !registry.passengers(mob).is_empty()
}

pub(crate) fn accepted_hit(world: World<'_>, mob: Entity<'_>) {
    let (Ok(registry), Ok(es)) = (mobs::require(), entities::require()) else {
        return;
    };
    let passengers = registry.passengers(mob);
    if passengers.is_empty() || !mob.combat_random_float().is_some_and(|roll| roll < 0.65) {
        return;
    }
    // This is the released accepted-hurt branch: actual riders dismount,
    // not a duplicated prey spawn or a pre-mitigation damage notification.
    for id in passengers {
        es.with_entity(world, id, |prey| {
            if prey.vehicle() == Some(mob.id()) {
                prey.stop_riding();
            }
        });
    }
}

fn in_ritual(world: World<'_>, mob: Entity<'_>) -> bool {
    if carried(world, mob).is_some() {
        return true;
    }
    let Some(own) = mobs::require().ok().and_then(|mobs| mobs.uuid(mob)) else {
        return false;
    };
    let head = packs(|packs| packs.chain(own).first().copied());
    head.filter(|id| *id != own)
        .is_some_and(|leader| by_member(world, leader, |lead| carried(world, lead)).is_some())
}

// Preserve ordinary close-range combat outside the released procession veto.
// Door manipulation and light breaking are not part of ordinary target admission.
#[derive(Default)]
struct FindIntruder {
    target: Option<i32>,
    next_scan: i64,
}

impl StatefulGoal for FindIntruder {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(es), Ok(ai), Ok(goals), Some(at), Some(now)) = (
            entities::require(),
            mob_ai::require(),
            mob_ai::require_goal_control(),
            mob.view(),
            world.game_time(),
        ) else {
            return false;
        };
        if !due(&mut self.next_scan, now, 40)
            || targeting_blocked(world, mob)
            || goals.target(mob).is_some_and(|target| {
                goals.target_predicates(mob, target) & native_target_predicate::CAN_ATTACK != 0
            })
        {
            return false;
        }
        let Some(body) = mob.body() else {
            return false;
        };
        let min = body.min.map(|v| v - 12.);
        let max = body.max.map(|v| v + 12.);
        self.target = es
            .players(world)
            .into_iter()
            .filter(|&id| id != mob.id())
            .filter_map(|id| {
                es.with_entity(world, id, |player| {
                    let other_body = player.body()?;
                    if (0..3).any(|i| other_body.max[i] <= min[i] || other_body.min[i] >= max[i]) {
                        return None;
                    }
                    let view = player.view()?;
                    if view.kind & ENTITY_PLAYER == 0
                        || player.flags() & ENTITY_ALIVE == 0
                        || goals.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK
                            == 0
                        || !ai.can_see(mob, player)
                    {
                        return None;
                    }
                    let distance = d2(at.position, view.position);
                    (distance < 12. * 12.).then_some((id, distance))
                })
                .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
            .map(|(id, _)| id);
        self.target.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(id), Ok(es), Ok(goals), Some(at)) = (
            self.target,
            entities::require(),
            mob_ai::require_goal_control(),
            mob.view(),
        ) else {
            return false;
        };
        !targeting_blocked(world, mob)
            && goals.target(mob) == Some(id)
            && goals.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK != 0
            && es.with_entity(world, id, |target| {
                target
                    .view()
                    .is_some_and(|v| d2(at.position, v.position) < 12. * 12.)
            }) == Some(true)
    }

    fn start(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let (Ok(ai), Some(id)) = (mob_ai::require_goal_control(), self.target) {
            ai.set_target(world, mob, Some(id));
        }
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        if let (Ok(ai), Some(id)) = (mob_ai::require_goal_control(), self.target.take())
            && ai.target(mob) == Some(id)
        {
            ai.set_target(world, mob, None);
        }
    }
}

fn carried(world: World<'_>, mob: Entity<'_>) -> Option<i32> {
    let es = entities::require().ok()?;
    mobs::require()
        .ok()?
        .passengers(mob)
        .into_iter()
        .find(|&id| es.with_entity(world, id, |entity| prey_kind(entity).is_some()) == Some(true))
}

fn safe_site(world: World<'_>, ground: Pos) -> bool {
    if world.block_solid(ground) != Some(true)
        || air(
            world,
            Pos {
                y: ground.y + 1,
                ..ground
            },
        ) != Some(true)
        || air(
            world,
            Pos {
                y: ground.y + 2,
                ..ground
            },
        ) != Some(true)
    {
        return false;
    }
    let mut holes = 0;
    for dx in -2..=2 {
        for dz in -2..=2 {
            let p = Pos {
                x: ground.x + dx,
                z: ground.z + dz,
                ..ground
            };
            match air(world, p) {
                Some(true) => holes += 1,
                Some(false) => {}
                None => return false,
            }
        }
    }
    holes <= 5
}

fn ground_below(world: World<'_>, mut probe: Pos, limit: u8) -> Option<Pos> {
    for _ in 0..=limit {
        if !air(world, probe)? {
            return Some(probe);
        }
        probe.y -= 1;
    }
    None
}

fn find_site(world: World<'_>, mob: Entity<'_>, here: [f64; 3]) -> Option<Pos> {
    let mut own = cell(here);
    own.y -= 1;
    if safe_site(world, own) {
        return Some(own);
    }
    let ai = mob_ai::require().ok()?;
    for _ in 0..20 {
        let start = Pos {
            x: own.x + world.random_int(20)? - 10,
            y: own.y + 5,
            z: own.z + world.random_int(20)? - 10,
        };
        if let Some(site) = ground_below(world, start, 16)
            && safe_site(world, site)
            && ai.navigation_reaches(
                mob,
                center(Pos {
                    y: site.y + 1,
                    ..site
                }),
                3.,
            ) == Some(true)
        {
            return Some(site);
        }
    }
    None
}

// Full goal selection runs on alternating ticks keyed by entity id. A
// modulo gate on absolute world time can starve every odd-phase selector.
fn due(next: &mut i64, now: i64, period: i64) -> bool {
    if now < *next {
        return false;
    }
    *next = now + period;
    true
}

fn at_tick(mob: Entity<'_>, key: &str) -> Option<i64> {
    Some(i64::from_le_bytes(mob.opaque_data(key)?.try_into().ok()?))
}

#[derive(Default)]
struct Ritual {
    prey: Option<i32>,
    site: Option<Pos>,
    worship_since: Option<i64>,
    next_route: i64,
    next_scan: i64,
    next_site: i64,
}

impl Ritual {
    fn seek_prey(&mut self, world: World<'_>, mob: Entity<'_>, here: [f64; 3], now: i64) -> bool {
        if !due(&mut self.next_scan, now, 10) {
            return false;
        }
        let threatened = mob_ai::require_goal_control()
            .ok()
            .and_then(|ai| ai.target(mob))
            .is_some();
        if !threatened && world.random_int(3) != Some(0) {
            return false;
        }
        let Ok(es) = entities::require() else {
            return false;
        };
        self.prey = box_near(world, mob, 20.)
            .into_iter()
            .filter_map(|id| {
                es.with_entity(world, id, |moth| {
                    let at = valid_prey(world, moth)?;
                    if logical_entity_id(moth) == GLOOMOTH && world.random_int(4) != Some(0) {
                        return None;
                    }
                    Some((id, d2(here, at)))
                })
                .flatten()
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
            .map(|(id, _)| id);
        self.prey.is_some()
    }

    fn move_to(&mut self, mob: Entity<'_>, position: [f64; 3], now: i64, speed: f64) {
        if now >= self.next_route
            && let Ok(ai) = mob_ai::require()
        {
            ai.walk_to(mob, position, speed);
            self.next_route = now + 6;
        }
    }
}

impl StatefulGoal for Ritual {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if ambush::digging(world, mob) {
            return false;
        }
        let (Ok(mobs), Some(now), Some(here)) = (mobs::require(), world.game_time(), mob.view())
        else {
            return false;
        };
        let Some(own) = mobs.uuid(mob) else {
            return false;
        };
        let Some(node) = packs(|packs| packs.0.get(&own).cloned()) else {
            return false;
        };
        if node.before.is_some() || carried(world, mob).is_some() {
            return true;
        }
        at_tick(mob, COOLDOWN).is_none_or(|until| now >= until)
            && self.seek_prey(world, mob, here.position, now)
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let (Ok(mobs), Ok(es), Some(here)) = (mobs::require(), entities::require(), mob.view())
        else {
            return false;
        };
        mobs.uuid(mob).is_some_and(|own| {
            packs(|packs| packs.0.get(&own).is_some_and(|node| node.before.is_some()))
        }) || carried(world, mob).is_some()
            || self.prey.is_some_and(|id| {
                es.with_entity(world, id, |prey| {
                    valid_prey(world, prey).is_some_and(|at| d2(here.position, at) < 32. * 32.)
                }) == Some(true)
            })
    }

    fn stop(&mut self, _world: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
        if let Some(own) = mobs::require().ok().and_then(|mobs| mobs.uuid(mob)) {
            packs(|packs| {
                if let Some(node) = packs.0.get_mut(&own) {
                    node.site = None;
                    node.praying = false;
                }
            });
        }
        self.prey = None;
        self.site = None;
        self.worship_since = None;
        self.next_route = 0;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(mobs), Ok(es), Ok(ai), Some(now), Some(here)) = (
            mobs::require(),
            entities::require(),
            mob_ai::require(),
            world.game_time(),
            mob.view(),
        ) else {
            return;
        };
        let Some(own) = mobs.uuid(mob) else {
            return;
        };
        let (node, group, shared) = packs(|packs| {
            let Some(node) = packs.0.get(&own).cloned() else {
                return (None, Vec::new(), None);
            };
            let group = packs.chain(own);
            let shared = group
                .first()
                .and_then(|id| packs.0.get(id))
                .and_then(|node| node.site);
            (Some(node), group, shared)
        });
        let Some(node) = node else {
            return;
        };
        if let Some(before) = node.before {
            if let Some(site) = shared
                && let Some(index) = group.iter().position(|&member| member == own)
            {
                let center = center(Pos {
                    y: site.y + 1,
                    ..site
                });
                let phase = ((index - 1) as f32 / (group.len() - 1) as f32) * std::f32::consts::TAU;
                let mut ring = [
                    center[0] + 2. * f64::from(phase.cos()),
                    center[1],
                    center[2] - 2. * f64::from(phase.sin()),
                ];
                if let Some(ground) = ground_below(world, cell(ring), 4) {
                    ring[1] = f64::from(ground.y + 1);
                    let praying = d2(here.position, ring) < 4.;
                    packs(|packs| {
                        if let Some(node) = packs.0.get_mut(&own) {
                            node.praying = praying;
                        }
                    });
                    self.move_to(mob, ring, now, 1.);
                    if praying {
                        guide_prayer(mob, here, ring);
                        ai.look_at(mob, center);
                        if !node.praying {
                            sound(world, mob, CHANT, 1.);
                        }
                    }
                    return;
                }
            }
            packs(|packs| {
                if let Some(node) = packs.0.get_mut(&own) {
                    node.praying = false;
                }
            });
            if let Some(prior) = by_member(world, before, |prior| prior.view()) {
                if d2(here.position, prior.position) > 2. {
                    self.move_to(mob, prior.position, now, 1.1);
                } else {
                    ai.stop(mob);
                }
            }
            return;
        }
        if let Some(rider) = carried(world, mob) {
            if due(&mut self.next_site, now, 10)
                && self.site.is_none_or(|site| !safe_site(world, site))
            {
                self.site = find_site(world, mob, here.position);
                packs(|packs| {
                    if let Some(node) = packs.0.get_mut(&own) {
                        node.site = self.site;
                    }
                });
            }
            if let Some(site) = self.site {
                let target = center(Pos {
                    y: site.y + 1,
                    ..site
                });
                if d2(here.position, target) >= 4. {
                    self.worship_since = None;
                    self.move_to(mob, target, now, 1.);
                    return;
                }
                guide_prayer(mob, here, target);
                let started = *self.worship_since.get_or_insert(now);
                if now - started > WORSHIP_TICKS && packs(|packs| packs.quorum(own)) {
                    es.with_entity(world, rider, |prey| {
                        if prey.vehicle() == Some(mob.id()) && at_tick(prey, CONVERSION).is_none() {
                            prey.set_opaque_data(
                                CONVERSION,
                                &(now + CONVERSION_TICKS).to_le_bytes(),
                            );
                        }
                    });
                }
            }
            return;
        }
        if let Some(id) = self.prey {
            es.with_entity(world, id, |prey| {
                if let Some(at) = valid_prey(world, prey) {
                    if d2(here.position, at) < f64::from(1.4_f32).powi(2)
                        && mobs.passengers(mob).is_empty()
                        && prey.start_riding(mob.id(), true)
                    {
                        ai.stop(mob);
                        self.prey = None;
                    } else {
                        self.move_to(mob, at, now, 1.);
                        ai.look_at(mob, at);
                    }
                }
            });
        }
    }
}

pub(crate) fn tick_prey(world: World<'_>, prey: Entity<'_>) {
    let Some(due) = at_tick(prey, CONVERSION) else {
        return;
    };
    let (Some(now), Some(at), Some(kind), Ok(mobs), Ok(es)) = (
        world.game_time(),
        prey.view(),
        prey_kind(prey),
        mobs::require(),
        entities::require(),
    ) else {
        return;
    };
    if now <= due {
        return;
    }
    let (replacement, spawn_sound) = if kind == GLOOMOTH {
        (WATCHER, "alexscaves:watcher_spawn")
    } else {
        (FORSAKEN, "alexscaves:forsaken_spawn")
    };
    let Some(converted) = mobs.spawn(world, replacement, at.position) else {
        return;
    };
    let keeper = prey.vehicle();
    // Spawn and retire are ordinary native entity operations. Do not consume
    // the prey on a failed spawn, or leave two living entities on refusal.
    if !prey.discard() {
        es.with_entity(world, converted, |new| new.discard());
        return;
    }
    es.with_entity(world, converted, |new| sound(world, new, spawn_sound, 1.));
    if let Some(keeper) = keeper {
        es.with_entity(world, keeper, |leader| {
            if logical_entity_id(leader) == ID {
                let cooldown = 6000 + i64::from(world.random_int(6000).unwrap_or(0));
                leader.set_opaque_data(COOLDOWN, &(now + cooldown).to_le_bytes());
                sound(world, leader, TRANSFORM, 8.);
                if let Some(origin) = leader.view().map(|view| view.position) {
                    for player in es.players(world) {
                        es.with_entity(world, player, |witness| {
                            // postSacrifice measures actual 3D distance from the
                            // leader, strictly below 64; no sight or mode filter.
                            if witness
                                .view()
                                .is_some_and(|view| (d2(view.position, origin).sqrt() as f32) < 64.)
                            {
                                mobs.fire_criterion_trigger(witness, SACRIFICE_ADVANCEMENT, "{}");
                            }
                        });
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_deadline_admits_both_native_selector_tick_phases() {
        for phase in [0, 1] {
            let mut next = 0;
            let checks: Vec<_> = (phase..32)
                .step_by(2)
                .filter(|&now| due(&mut next, now, 10))
                .collect();
            assert_eq!(checks, [phase, phase + 10, phase + 20, phase + 30]);
        }
    }

    #[test]
    fn prey_height_matches_release_strict_bounds() {
        assert!(prey_height_ok(GLOOMOTH, 3, false));
        assert!(!prey_height_ok(GLOOMOTH, 4, false));
        assert!(prey_height_ok(VESPER, 8, false));
        assert!(!prey_height_ok(VESPER, 9, false));
        assert!(prey_height_ok(VESPER, 2, true));
        assert!(!prey_height_ok(VESPER, 3, true));
        assert!(!prey_height_ok("minecraft:cow", 0, false));
    }

    #[test]
    fn only_actual_followers_praying_in_the_same_live_pack_form_a_quorum() {
        let mut packs = Packs::default();
        for i in 1..=5 {
            packs.0.insert(
                [i; 16],
                Node {
                    praying: i != 3,
                    ..Node::default()
                },
            );
        }
        assert!(packs.join_tail([2; 16], [1; 16]));
        assert!(packs.join_tail([3; 16], [2; 16]));
        assert!(packs.join_tail([4; 16], [3; 16]));
        assert!(!packs.quorum([1; 16]));
        assert!(!packs.join_tail([1; 16], [4; 16]));
        assert!(packs.join_tail([5; 16], [4; 16]));
        assert!(packs.quorum([1; 16]));
        packs.leave([4; 16]);
        assert_eq!(
            packs.chain([5; 16]),
            vec![[1; 16], [2; 16], [3; 16], [5; 16]]
        );
        assert!(!packs.quorum([1; 16]));
    }
}
