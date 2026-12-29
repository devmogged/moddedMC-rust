//! Released logical Gum Worm body: ordered native segments with actual identities.
mod autonomous;
mod riding;

use std::{collections::BTreeMap, sync::Mutex};

use fastnbt::IntArray;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{
        ENTITY_ALIVE, EntityChange, SET_BODY_YAW, SET_HEAD_YAW, SET_MOTION, SET_YAW, SOUND_HOSTILE,
    },
    content::{World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityView},
    mob_ai, mobs,
    native_entity::{self, DamageEvent, Event, Phase},
    projectile_world::{self, ProjectileFactory},
    tags,
};
use serde::{Deserialize, Serialize};

pub(crate) const ID: &str = "alexscaves:gum_worm";
pub(crate) const SEGMENT: &str = "alexscaves:gum_worm_segment";
const HEAD_BODY: &str = "alexscaves:gum_worm_body";
const IMPENETRABLE: &str = "alexscaves:gum_worm_blocks_digging";
const LEAP: &str = "alexscaves:gum_worm_lure_leap";
const CHEW: &str = "alexscaves:gum_worm_attack";
const RIDING_INDEX: usize = 3;
const RIDE_OFFSET: [f64; 3] = [0., 2.25, 0.15000000596046448];
const RETIRE_GRACE: i32 = 3;

type Missing = BTreeMap<(&'static str, [u8; 16]), Vec<u8>>;
static MISSING: Mutex<Missing> = Mutex::new(BTreeMap::new());
static HAS_MISSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Body {
    segments: Vec<[u8; 16]>,
}

#[derive(Deserialize, Serialize)]
struct SavedBody {
    #[serde(rename = "Segments")]
    segments: Vec<IntArray>,
}

#[derive(Deserialize, Serialize)]
struct Segment {
    #[serde(rename = "Kind")]
    kind: String,
    #[serde(rename = "HeadUUID")]
    head: IntArray,
    #[serde(rename = "FrontUUID")]
    front: IntArray,
    #[serde(rename = "BackUUID", skip_serializing_if = "Option::is_none")]
    back: Option<IntArray>,
    #[serde(rename = "Index")]
    index: i32,
}

pub(crate) fn words(uuid: [u8; 16]) -> IntArray {
    IntArray::new(
        uuid.as_chunks::<4>()
            .0
            .iter()
            .map(|part| i32::from_be_bytes(*part))
            .collect(),
    )
}

pub(crate) fn decode(uuid: &IntArray) -> Option<[u8; 16]> {
    let words: [i32; 4] = (**uuid).try_into().ok()?;
    let [a, b, c, d] = words.map(i32::to_be_bytes);
    Some([
        a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3], d[0], d[1], d[2],
        d[3],
    ])
}

impl Body {
    fn load(head: Entity<'_>) -> Option<Self> {
        Self::decode(&head.data(HEAD_BODY)?)
    }

    fn decode(data: &[u8]) -> Option<Self> {
        let saved: SavedBody = fastnbt::from_bytes(data).ok()?;
        if !(15..=19).contains(&saved.segments.len()) {
            return None;
        }
        let segments = saved.segments.iter().map(decode).collect::<Option<_>>()?;
        Some(Self { segments })
    }

    fn encode(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&SavedBody {
            segments: self.segments.iter().copied().map(words).collect(),
        })
        .ok()
    }
}

/// Segments can only be created by an actual loaded head with verified front and back links.
pub(crate) struct SegmentFactory;

impl ProjectileFactory for SegmentFactory {
    fn default_payload(_: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        None
    }
}

pub(crate) fn require(content: moddedmc_api::content::Content) -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Carriers)?;
    entities.require_registry_id()?;
    entities.require_extension(EntitiesExtension::CombatRandom)?;
    mobs::require_lookup()?;
    native_entity::require()?.require_damage_details()?;
    projectile_world::require_named()?;
    let native = mobs::require()?;
    native.require_extension(mobs::MobsExtension::DeathTicks)?;
    native.require_extension(mobs::MobsExtension::ControlledProjectiles)?;
    native.require_extension(mobs::MobsExtension::SuccessfulSpawns)?;
    mobs::require_lifecycle()?;
    mobs::require_physics()?;
    mob_ai::require()?;
    riding::require()?;
    content.require_extension(WorldExtension::DimensionMinimumY)?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    mobs::require_lifecycle()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .configure(reg, ID, 0, Some(crate::mob_catalog::tick), None)?;
    let native = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    native.on_death_tick(reg, ID, death_tick)?;
    native.on_spawned(reg, ID, natural_birth)?;
    riding::register(reg)?;
    mob_ai::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_hurt(reg, ID, crate::mob_catalog::before_hurt)
}

fn natural_birth(world: World<'_>, head: Entity<'_>, reason: u8, _: u64, _: bool) -> bool {
    if reason != moddedmc_api::abi::natural_spawn_reason::NATURAL {
        return false;
    }
    let (Some(view), Some(bottom)) = (head.view(), world.min_y()) else {
        return false;
    };
    let mut cell = Pos::from_coords(view.position).offset(0, -1, 0);
    // 2.0.2 finalizes natural births one cell above the first underlying air,
    // scanning at most ten downward steps. Spawn eggs and lures do not do this.
    for _ in 0..10 {
        if cell.y <= bottom {
            break;
        }
        match crate::forlorn_spawns::is_air(world, cell) {
            Some(false) => cell = cell.offset(0, -1, 0),
            Some(true) => break,
            None => return false,
        }
    }
    let [x, _, z] = cell.center();
    head.set_position([x, f64::from(cell.y + 1), z]);
    // Forge m_6518_ forms the physical body immediately after its natural
    // pose, before the body depends on the carrier receiving an AI tick.
    let _ = create_body(world, head);
    false
}

fn play_chew(world: World<'_>, head: Entity<'_>, position: [f64; 3]) {
    // 2.0.2 attemptPlayAttackNoise uses the Worm's 3x mob voice volume and
    // normal voice pitch. The fourth segment can be beyond a 1x cue's radius.
    if let Ok(fx) = effects::require() {
        let pitch = 1.
            + (head.combat_random_float().unwrap_or(0.5)
                - head.combat_random_float().unwrap_or(0.5))
                * 0.2;
        fx.play_sound(world, position, CHEW, SOUND_HOSTILE, 3., pitch);
    }
}

pub(crate) fn vulnerable(source: &str) -> bool {
    !matches!(
        source,
        "minecraft:in_wall" | "minecraft:cactus" | "minecraft:drown" | "minecraft:fall"
    )
}

fn ideal(front: EntityView, head: EntityView, age: i32, index: usize, leaping: bool) -> [f64; 3] {
    let speed = head
        .motion
        .iter()
        .map(|component| component.powi(2))
        .sum::<f64>()
        .sqrt()
        .clamp(0., 1.) as f32;
    let gap = if index == 0 {
        if leaping { -3.2_f32 } else { -3.7_f32 }
    } else {
        -2.5_f32
    } * (1. - speed * 0.3);
    let wave = (0.5 + index as f32 * 0.05) * (age as f32 * 0.2 - index as f32).sin();
    let (sp, cp) = f64::from(front.pitch.to_radians()).sin_cos();
    let (sy, cy) = f64::from(front.yaw.to_radians()).sin_cos();
    let depth = f64::from(gap);
    let sway = f64::from(wave);
    [
        front.position[0] + sway * cy - depth * cp * sy,
        front.position[1] - depth * sp,
        front.position[2] + sway * sy + depth * cp * cy,
    ]
}

fn create_body(world: World<'_>, head: Entity<'_>) -> Option<Body> {
    let mobs = mobs::require().ok()?;
    let api = entities::require().ok()?;
    let actors = projectile_world::require_named().ok()?;
    let head_uuid = mobs.uuid(head)?;
    let view = head.view()?;
    let count = usize::try_from(15 + head.combat_random_int(5)?).ok()?;
    let segments = (0..count)
        .map(|_| crate::abyssal_waves::new_uuid(world))
        .collect::<Option<Vec<_>>>()?;
    let mut front = view;
    let proposals = (0..count)
        .map(|index| {
            let data = fastnbt::to_bytes(&Segment {
                kind: SEGMENT.to_owned(),
                head: words(head_uuid),
                front: words(if index == 0 {
                    head_uuid
                } else {
                    segments[index - 1]
                }),
                back: segments.get(index + 1).copied().map(words),
                index: i32::try_from(index).ok()?,
            })
            .ok()?;
            front.position = ideal(front, view, head.age()?, index, false);
            world.block_state(Pos::from_coords(front.position))?;
            Some((front.position, data))
        })
        .collect::<Option<Vec<_>>>()?;
    // Validate all destinations first. A refused registration leaves no half-body behind.
    let body = Body { segments };
    let record = body.encode()?;
    let spawned = body
        .segments
        .iter()
        .zip(&proposals)
        .take_while(|(uuid, (at, data))| actors.spawn(world, SEGMENT, **uuid, *at, data))
        .count();
    if spawned == proposals.len() && head.set_data(HEAD_BODY, &record) {
        return Some(body);
    }
    for uuid in &body.segments[..spawned] {
        if let Some(id) = mobs.by_uuid(world, uuid) {
            api.with_entity(world, id, |segment| segment.discard());
        }
    }
    None
}

pub(crate) fn tick(world: World<'_>, head: Entity<'_>) {
    if head.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    if head.data(HEAD_BODY).is_none() {
        let _ = create_body(world, head);
    }
}

fn death_tick(world: World<'_>, head: Entity<'_>, age: u8) {
    // Match the living-to-dead boundary while the head is still indexed:
    // native ordinary living ticks stop on death. Do this outside a segment's
    // damage callback so a forwarded lethal wound never re-enters that actor.
    if age == 1 || age == 20 {
        autonomous::forget(head);
        riding::forget(head);
        remove_body(world, head);
    }
}

fn delta(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}

fn squared(v: [f64; 3]) -> f64 {
    v.into_iter().map(|x| x * x).sum()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = squared(v).sqrt();
    if length > f64::EPSILON {
        v.map(|x| x / length)
    } else {
        [0.; 3]
    }
}

fn is_air(world: World<'_>, at: Pos) -> Option<bool> {
    let id = crate::worldgen::block_id(world.block_state(at)?)?;
    Some(matches!(
        id.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ))
}

fn diggable(world: World<'_>, at: Pos) -> bool {
    let Ok(tags) = tags::require() else {
        return false;
    };
    world
        .block_state(at)
        .and_then(crate::worldgen::block_id)
        .is_some_and(|id| !tags.contains("block", IMPENETRABLE, &id))
}

fn underneath(world: World<'_>, target: Pos, y: f64) -> Option<Pos> {
    let mut at = Pos {
        y: (y.floor() as i32).min(target.y - 1),
        ..target
    };
    let bottom = world.min_y()?;
    while at.y > bottom
        && ((is_air(world, at)? && f64::from(at.y) < y) || f64::from(at.y) < y - 10.)
    {
        at.y -= 1;
    }
    Some(at)
}

#[derive(Deserialize, Serialize)]
struct Leap {
    #[serde(rename = "Remaining")]
    remaining: i32,
}

impl Leap {
    fn read(head: Entity<'_>) -> Option<Self> {
        let leap: Self = fastnbt::from_bytes(&head.data(LEAP)?).ok()?;
        (1..=40).contains(&leap.remaining).then_some(leap)
    }

    fn write(&self, head: Entity<'_>) {
        if self.remaining <= 0 {
            head.set_data(LEAP, &[]);
        } else if let Ok(bytes) = fastnbt::to_bytes(self) {
            head.set_data(LEAP, &bytes);
        }
    }
}

fn damage_mouth(
    world: World<'_>,
    head: Entity<'_>,
    view: EntityView,
    rider: Option<i32>,
    focus: Option<i32>,
    leaping: bool,
) -> bool {
    let (Ok(entities), Ok(mobs), Some(body), Some(damage)) = (
        entities::require(),
        mobs::require(),
        head.body(),
        head.attribute_value("minecraft:attack_damage"),
    ) else {
        return false;
    };
    let reach = if leaping { 3. } else { 1. };
    let min = body.min.map(|v| v - reach);
    let max = body.max.map(|v| v + reach);
    let mut reached_focus = false;
    for id in entities.entities_matching(
        world,
        min,
        max,
        head.id(),
        moddedmc_api::abi::ENTITY_NON_LIVING,
    ) {
        if rider == Some(id) {
            continue;
        }
        if entities.with_entity(world, id, |target| {
            if target.flags() & ENTITY_ALIVE == 0
                || mobs.health(target).is_none()
                || mobs.kind(target) == Some(ID)
                || mobs.allied(head, target)
                || mobs.allied(target, head)
            {
                return false;
            }
            if target.hurt_by(head.id(), "minecraft:mob_attack", damage as f32) == Some(true)
                && let Some(pose) = target.view()
            {
                let [x, _, z] = delta(view.position, pose.position);
                mobs.projectile_knockback(target, 2., [x, z], None);
            }
            // The released cooldown observes reaching the chosen quarry,
            // even if an otherwise admitted damage attempt was absorbed.
            focus == Some(id)
        }) == Some(true)
        {
            reached_focus = true;
        }
    }
    reached_focus
}

fn move_worm(
    head: Entity<'_>,
    physics: mobs::MobPhysics,
    world: World<'_>,
    view: EntityView,
    motion: [f64; 3],
) {
    let at = std::array::from_fn(|i| view.position[i] + motion[i]);
    // Burrowing passes loaded terrain, without carving a shortcut or moving
    // into a chunk that was not loaded by ordinary gameplay.
    let allowed = diggable(world, Pos::from_coords(at));
    let velocity = if allowed { motion } else { [0.; 3] };
    physics.set_no_physics(head, allowed);
    head.move_by(velocity);
    physics.set_no_physics(head, false);
    let wish = -motion[0].atan2(motion[2]).to_degrees() as f32;
    let yaw = if motion[0].abs() + motion[2].abs() > f64::EPSILON {
        view.yaw + ((wish - view.yaw + 180.).rem_euclid(360.) - 180.).clamp(-25., 25.)
    } else {
        view.yaw
    };
    head.change(&EntityChange {
        mask: SET_MOTION | SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
        motion: velocity.map(|v| v * 0.8),
        yaw,
        head_yaw: yaw,
        body_yaw: yaw,
        ..Default::default()
    });
    if squared(velocity) > f64::EPSILON {
        let pitch = -velocity[1]
            .atan2(velocity[0].hypot(velocity[2]))
            .to_degrees() as f32;
        head.set_pitch(pitch);
    }
}

fn approach(
    world: World<'_>,
    head: Entity<'_>,
    view: EntityView,
    at: Pos,
    state: u32,
    leap: &mut Option<Leap>,
) -> [f64; 3] {
    let to = delta(view.position, at.center());
    let range = squared(to);
    let mut motion = view.motion;
    if leap.is_none() {
        if let Some(floor) = underneath(world, at, view.position[1]) {
            let to_floor = delta(view.position, floor.center());
            if squared(to_floor).min(range) < 8. {
                *leap = Some(Leap { remaining: 40 });
            } else if [floor, floor.offset(0, -1, 0)]
                .into_iter()
                .all(|cell| is_air(world, cell) == Some(false) && diggable(world, cell))
            {
                if is_air(world, Pos::from_coords(view.position)) == Some(true) {
                    motion[1] -= f64::from(0.3_f32);
                }
                let step = unit(to_floor);
                motion = std::array::from_fn(|i| (motion[i] + step[i] * 0.25) * f64::from(0.9_f32));
            } else {
                motion[1] += 0.1;
                motion = motion.map(|component| component * f64::from(0.7_f32));
            }
        }
    } else if view.position[1] < f64::from(at.y + 2) {
        let eyes = Pos::from_coords([
            view.position[0],
            view.position[1] + head.eye_height().unwrap_or(1.08),
            view.position[2],
        ]);
        if world.block_solid(eyes) == Some(true) {
            let target = if range > 1. { unit(to) } else { to };
            motion[0] += target[0] * f64::from(0.2_f32);
            motion[1] += target[1] * f64::from(0.4_f32);
            motion[2] += target[2] * f64::from(0.2_f32);
        }
    }
    if leap.is_some() && range < 20. && crate::gobthumper::consume(world, at, state) {
        play_chew(world, head, view.position);
        crate::gobthumper::clear_lure(head);
        let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
        motion[0] -= sin;
        motion[1] -= f64::from(0.2_f32);
        motion[2] += cos;
    }
    if range < 200. {
        let pull = unit(to);
        motion = std::array::from_fn(|i| motion[i] + pull[i] * f64::from(0.1_f32));
    }
    motion
}

pub(crate) fn travel(world: World<'_>, head: Entity<'_>) -> bool {
    let (Ok(physics), Some(view)) = (mobs::require_physics(), head.view()) else {
        return false;
    };
    if let Some(motion) = riding::advance(world, head, view) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(head);
        }
        move_worm(head, physics, world, view, motion);
        return true;
    }
    if let Some(motion) = autonomous::defend(world, head, view) {
        let motion = autonomous::protect_dig(world, view.position, motion);
        move_worm(head, physics, world, view, motion);
        return true;
    }
    let lure = crate::gobthumper::lure(head).and_then(|at| {
        let state = world.block_state(at)?;
        (crate::gobthumper::is_thumper(state)
            && squared(delta(view.position, at.center())) < 50_000.)
            .then_some((at, state))
    });
    let mut leap = Leap::read(head);
    if lure.is_none() && leap.is_none() {
        if let Some(motion) = autonomous::idle(world, head, view) {
            let motion = autonomous::protect_dig(world, view.position, motion);
            move_worm(head, physics, world, view, motion);
            return true;
        }
        return false;
    }
    if let Ok(ai) = mob_ai::require() {
        ai.stop(head);
    }
    let mut motion = view.motion;
    if let Some((at, state)) = lure {
        let was_leaping = leap.is_some();
        motion = approach(world, head, view, at, state, &mut leap);
        if !was_leaping && let Some(leap) = &leap {
            leap.write(head);
        }
    } else if let Some(leap) = &mut leap {
        leap.remaining -= 1;
        let (sin, cos) = f64::from(view.body_yaw).to_radians().sin_cos();
        motion[0] -= sin * f64::from(0.2_f32);
        motion[1] += f64::from(if leap.remaining < 24 {
            -0.3_f32
        } else {
            0.1_f32
        });
        motion[2] += cos * f64::from(0.2_f32);
        leap.write(head);
    }
    move_worm(head, physics, world, view, motion);
    true
}

fn remove_body(world: World<'_>, head: Entity<'_>) {
    if let (Some(body), Ok(mobs), Ok(api)) =
        (Body::load(head), mobs::require(), entities::require())
    {
        for uuid in body.segments {
            if let Some(id) = mobs.by_uuid(world, &uuid) {
                api.with_entity(world, id, |segment| segment.discard());
            }
        }
    }
}

impl Segment {
    fn load(raw: &[u8]) -> Option<Self> {
        let segment: Self = fastnbt::from_bytes(raw).ok()?;
        (segment.kind == SEGMENT).then_some(segment)
    }

    fn valid(&self, head: Entity<'_>, uuid: [u8; 16]) -> bool {
        let Some(body) = Body::load(head) else {
            return false;
        };
        let Ok(index) = usize::try_from(self.index) else {
            return false;
        };
        if body.segments.get(index) != Some(&uuid) {
            return false;
        }
        let prior = index.checked_sub(1).map_or_else(
            || decode(&self.head),
            |prior| body.segments.get(prior).copied(),
        );
        decode(&self.front) == prior
            && self.back.as_ref().and_then(decode) == body.segments.get(index + 1).copied()
    }
}

fn linked_head<R>(
    world: World<'_>,
    spec: &Segment,
    uuid: [u8; 16],
    use_head: impl for<'a> FnOnce(Entity<'a>) -> Option<R>,
) -> Option<R> {
    let api = entities::require().ok()?;
    let mobs = mobs::require().ok()?;
    let head = decode(&spec.head)?;
    api.with_entity(world, mobs.by_uuid(world, &head)?, |head| {
        if mobs.kind(head) != Some(ID) || !spec.valid(head, uuid) {
            return None;
        }
        use_head(head)
    })?
}

/// Resolve a struck physical part to the same loaded native head that owns it.
pub(crate) fn hooked_head(world: World<'_>, hit: Entity<'_>) -> Option<[u8; 16]> {
    let mobs = mobs::require().ok()?;
    if mobs.kind(hit) == Some(ID) && hit.flags() & ENTITY_ALIVE != 0 {
        return mobs.uuid(hit);
    }
    let spec = Segment::load(&native_entity::require().ok()?.data(hit)?)?;
    linked_head(world, &spec, mobs.uuid(hit)?, |head| {
        (head.flags() & ENTITY_ALIVE != 0)
            .then(|| mobs.uuid(head))
            .flatten()
    })
}

/// Borrow the fourth live part only when its saved parent and neighbors still
/// match this generated body's exact UUID sequence.
pub(crate) fn with_riding_segment<T>(
    world: World<'_>,
    head: Entity<'_>,
    use_seat: impl for<'a> FnOnce(Entity<'a>, [f64; 3]) -> Option<T>,
) -> Option<T> {
    let mobs = mobs::require().ok()?;
    let actors = native_entity::require().ok()?;
    let uuid = *Body::load(head)?.segments.get(RIDING_INDEX)?;
    let id = mobs.by_uuid(world, &uuid)?;
    let head_uuid = mobs.uuid(head)?;
    entities::require().ok()?.with_entity(world, id, |part| {
        let spec = Segment::load(&actors.data(part)?)?;
        if decode(&spec.head) != Some(head_uuid) || !spec.valid(head, uuid) {
            return None;
        }
        let pose = part.view()?;
        let (sin, cos) = f64::from(pose.yaw).to_radians().sin_cos();
        let target = [
            pose.position[0] - sin * RIDE_OFFSET[2],
            pose.position[1] + RIDE_OFFSET[1],
            pose.position[2] + cos * RIDE_OFFSET[2],
        ];
        use_seat(part, target)
    })?
}

// A missing local actor is not necessarily gone. Queue only an ordinary
// segment with a real missing link, outside the release's three-tick grace.
fn links_after_grace(
    spec: &Segment,
    own: [u8; 16],
    age: i32,
) -> Option<([u8; 16], [u8; 16])> {
    if age <= RETIRE_GRACE || !(0..19).contains(&spec.index) {
        return None;
    }
    let head = decode(&spec.head)?;
    let front = decode(&spec.front)?;
    if head == [0; 16]
        || front == [0; 16]
        || head == own
        || front == own
        || (spec.index == 0) != (head == front)
    {
        return None;
    }
    Some((head, front))
}

fn missing_links(
    world: World<'_>,
    spec: &Segment,
    own: [u8; 16],
    age: i32,
    native: mobs::Mobs,
) -> Option<([u8; 16], [u8; 16])> {
    let (head, front) = links_after_grace(spec, own, age)?;
    (native.by_uuid(world, &head).is_none() || native.by_uuid(world, &front).is_none())
        .then_some((head, front))
}

fn queue_missing(event: &Event<'_>, spec: &Segment, raw: Vec<u8>) {
    let (Some(dimension), Some(age), Ok(native)) = (
        event.world.dimension_id(),
        event.actor.entity.age(),
        mobs::require(),
    ) else {
        return;
    };
    if event.actor.entity.registry_id() != "minecraft:interaction"
        || missing_links(event.world, spec, event.actor.uuid, age, native).is_none()
    {
        return;
    }
    let mut missing = MISSING.lock().unwrap_or_else(|lock| lock.into_inner());
    if missing.len() < 512 {
        missing.insert((dimension, event.actor.uuid), raw);
        HAS_MISSING.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn absent(
    world: World<'_>,
    native: mobs::Mobs,
    lookup: mobs::MobLookup,
    link: [u8; 16],
) -> bool {
    native.by_uuid(world, &link).is_none()
        && lookup.lookup(world, link) == mobs::MobIdentity::Absent
        && native.by_uuid(world, &link).is_none()
}

fn same_segment_missing_links(
    world: World<'_>,
    actor: Entity<'_>,
    own: [u8; 16],
    expected: &[u8],
    native: mobs::Mobs,
    actors: native_entity::Actors,
) -> Option<([u8; 16], [u8; 16])> {
    if actor.registry_id() != "minecraft:interaction"
        || actor.flags() & ENTITY_ALIVE == 0
        || native.uuid(actor) != Some(own)
    {
        return None;
    }
    let current = actors.data(actor)?;
    if current != expected {
        return None;
    }
    let spec = Segment::load(&current)?;
    missing_links(world, &spec, own, actor.age()?, native)
}

pub(crate) fn retire_absent_links(world: World<'_>) {
    if !HAS_MISSING.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let pending = {
        let mut missing = MISSING.lock().unwrap_or_else(|lock| lock.into_inner());
        let mut pending = Vec::new();
        missing.retain(|(owner, id), raw| {
            if *owner == dimension {
                pending.push((*id, std::mem::take(raw)));
                false
            } else {
                true
            }
        });
        if missing.is_empty() {
            HAS_MISSING.store(false, std::sync::atomic::Ordering::Release);
        }
        pending
    };
    if pending.is_empty() {
        return;
    }
    let (Ok(entities), Ok(native), Ok(lookup), Ok(actors)) = (
        entities::require(),
        mobs::require(),
        mobs::require_lookup(),
        native_entity::require(),
    ) else {
        return;
    };
    // The goal/actor callbacks may be running under their own mutation fence.
    // Use the existing module's world tick boundary for the global read-only
    // live/dormant/absent observation and ordinary native discard.
    for (id, raw) in pending {
        let Some(runtime) = native.by_uuid(world, &id) else {
            continue;
        };
        let Some((head, front)) = entities
            .with_entity(world, runtime, |actor| {
                same_segment_missing_links(world, actor, id, &raw, native, actors)
            })
            .flatten()
        else {
            continue;
        };
        // The global checkpoint observation runs after the actor borrow ends.
        // A confirmed dormant or unknown identity is not absent. If both links
        // coincide (segment zero), query that exact UUID only once.
        let head_absent = absent(world, native, lookup, head);
        let front_absent = if front == head {
            head_absent
        } else {
            absent(world, native, lookup, front)
        };
        if !head_absent && !front_absent {
            continue;
        }
        let Some(runtime) = native.by_uuid(world, &id) else {
            continue;
        };
        entities.with_entity(world, runtime, |actor| {
            if same_segment_missing_links(world, actor, id, &raw, native, actors)
                != Some((head, front))
            {
                return;
            }
            if head_absent && native.by_uuid(world, &head).is_none()
                || front_absent && native.by_uuid(world, &front).is_none()
            {
                actor.discard();
            }
        });
    }
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let Some(raw) = event.actor.data() else {
        return false;
    };
    let Some(spec) = Segment::load(&raw) else {
        return false;
    };
    if event.phase == Phase::Loaded && usize::try_from(spec.index) == Ok(RIDING_INDEX) {
        event.actor.configure_seats(&[RIDE_OFFSET], &[]);
    }
    if event.phase == Phase::Tick
        && let Ok(index) = usize::try_from(spec.index)
        && index < 19
        && let Ok(mobs) = mobs::require()
        && let Some((head, age, leaping)) =
            linked_head(event.world, &spec, event.actor.uuid, |head| {
                (head.flags() & ENTITY_ALIVE != 0)
                    .then(|| {
                        Some((
                            head.view()?,
                            head.age()?,
                            head.data(LEAP).is_some()
                                || riding::leaping(head)
                                || autonomous::jumping(event.world, head),
                        ))
                    })
                    .flatten()
            })
        && let Ok(api) = entities::require()
        && let Some(front) = decode(&spec.front)
        && let Some(front_id) = mobs.by_uuid(event.world, &front)
        && let Some(Some(front)) = api.with_entity(event.world, front_id, |front| front.view())
    {
        let entity = event.actor.entity;
        let at = ideal(front, head, age, index, leaping);
        if event.world.block_state(Pos::from_coords(at)).is_some() {
            let old = entity.view().map_or(front.position, |view| view.position);
            let yaw = (front.position[2] - old[2])
                .atan2(front.position[0] - old[0])
                .to_degrees() as f32
                - 90.;
            entity.set_position(at);
            entity.change(&EntityChange {
                mask: SET_YAW | SET_HEAD_YAW | SET_BODY_YAW,
                yaw,
                head_yaw: yaw,
                body_yaw: yaw,
                ..Default::default()
            });
        }
    } else if event.phase == Phase::Tick {
        queue_missing(event, &spec, raw);
    }
    true
}

pub(crate) fn hurt(event: &DamageEvent<'_>) -> Option<bool> {
    let actors = native_entity::require().ok()?;
    let spec = Segment::load(&actors.data(event.actor)?)?;
    let forward = || {
        let mobs = mobs::require().ok()?;
        let uuid = mobs.uuid(event.actor)?;
        let damage = event.registry_key?;
        let valid_source = |source: &Entity<'_>| source.id() != event.actor.id();
        let direct = event.source.filter(valid_source);
        let causing = event.cause.filter(valid_source);
        linked_head(event.world, &spec, uuid, |head| {
            if head.flags() & ENTITY_ALIVE == 0
                || direct.into_iter().chain(causing).any(|source| {
                    source.id() == head.id()
                        || actors
                            .data(source)
                            .and_then(|raw| Segment::load(&raw))
                            .is_some()
                })
            {
                return None;
            }
            match (direct, causing) {
                // A paid arrow contacting the body still remembers its shooter.
                (Some(direct), Some(causing)) => {
                    mobs.hurt_from(head, direct, causing, damage, event.amount)
                }
                (Some(attacker), None) | (None, Some(attacker)) => {
                    head.hurt_by(attacker.id(), damage, event.amount)
                }
                (None, None) => Some(head.hurt(damage, event.amount)),
            }
        })
    };
    let _ = forward();
    // 2.0.2 delivers the original wound to the head, then returns false for the struck segment.
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::Body;

    #[test]
    fn orphan_eligibility_distinguishes_release_grace_and_link_identity() {
        let own = [3; 16];
        let head = [1; 16];
        let front = [2; 16];
        let mut spec = Segment {
            kind: SEGMENT.to_owned(),
            head: words(head),
            front: words(head),
            back: Some(words(front)),
            index: 0,
        };
        assert_eq!(links_after_grace(&spec, own, 3), None);
        assert_eq!(links_after_grace(&spec, own, 4), Some((head, head)));
        spec.index = 1;
        assert_eq!(links_after_grace(&spec, own, 4), None);
        spec.front = words(front);
        assert_eq!(links_after_grace(&spec, own, 4), Some((head, front)));
        spec.front = words(own);
        assert_eq!(links_after_grace(&spec, own, 4), None);
    }

    #[test]
    fn native_segment_ids_round_trip_with_all_uuid_byte_values() {
        // An NBT list of u8 stores signed TAG_Byte entries. Runtime UUIDs use
        // every bit, so use vanilla's four signed words for each exact link.
        let body = Body {
            segments: (0..16u8)
                .map(|index| std::array::from_fn(|byte| index * 16 + byte as u8))
                .collect(),
        };
        let encoded = body.encode().expect("encode exact segment UUIDs");
        let restored = Body::decode(&encoded).expect("decode exact segment UUIDs");
        assert_eq!(body.segments, restored.segments);
    }
}
