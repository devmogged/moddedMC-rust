//! Release 2.0.2 Gossamer Worm: linked server hit regions and aquatic movement.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    mob_ai::{self, Goal, MobAi, MobAiExtension, StatefulGoal, goal_control},
    mobs::{self, MobsExtension},
    tags,
};

pub(crate) const ID: &str = "alexscaves:gossamer_worm";
const PARTS: [(usize, f32, f32); 5] = [
    (5, 1.0, 1.1),
    (10, 0.9, 1.1),
    (15, 0.8, 1.0),
    (20, 0.7, 0.8),
    (25, 0.6, 0.6),
];
const PART_HALF_HEIGHT: f64 = 0.25;
// The release retains 128 samples for rendering; server bounds read only
// complete ticks, from the current slot through the oldest 25-tick offset.
const TRAIL: usize = 26;
const INACTIVE_TICKS: i64 = 200;
const FLEE_SPEED: f64 = 1.6_f32 as f64;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    for ext in [
        WorldExtension::FluidId,
        WorldExtension::ClipColliders,
        WorldExtension::Random,
        WorldExtension::GameTime,
        WorldExtension::Dimension,
        WorldExtension::DimensionMinimumY,
        WorldExtension::MobWorldQueries,
    ] {
        content.require_extension(ext)?;
    }
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::WaterContact)?;
    entities.require_extension(EntitiesExtension::DamageAccepted)?;
    mobs::require()?.require_extension(MobsExtension::MultipartRegions)?;
    mob_ai::require()?.require_extension(MobAiExtension::NavigationQueries)?;
    mob_ai::require_stateful_goals()?;
    mobs::require_lifecycle()?;
    mobs::require_behavior()?;
    tags::require()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, ID)?;
    ai.configure_navigator(reg, ID, abi::MobNavigator::Swimming)?;
    mobs::require_behavior()
        .map_err(missing)?
        .configure_move_control(reg, ID, crate::mob_catalog::move_control)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        ID,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    entities::require().map_err(missing)?.on_damage_accepted(
        reg,
        ID,
        crate::mob_catalog::accepted_hurt,
    )?;
    let goals = mob_ai::require_stateful_goals().map_err(missing)?;
    goals.add::<AvoidHurt>(
        reg,
        &Goal {
            kind: ID,
            key: 0x8794_ac53_0060_01e0,
            priority: 0,
            controls: goal_control::MOVE,
        },
    )?;
    goals.add::<RandomSwim>(
        reg,
        &Goal {
            kind: ID,
            key: 0x8794_ac53_0060_01e1,
            priority: 1,
            controls: goal_control::MOVE,
        },
    )
}

fn squared(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn water(world: World<'_>, at: Pos) -> bool {
    world.fluid_id(at).is_some_and(|id| {
        tags::require().is_ok_and(|api| api.contains("fluid", "minecraft:water", &id))
    })
}

fn wet(mob: Entity<'_>) -> bool {
    mob.water_contact().is_some_and(|flags| flags.0)
}

#[derive(Clone, Copy)]
struct Rotation {
    yaw: f32,
    pitch: f32,
}

struct BodyTrail {
    samples: [Rotation; TRAIL],
    cursor: usize,
    yaw: f32,
    pitch: f32,
}

impl BodyTrail {
    fn new(yaw: f32) -> Self {
        Self {
            samples: [Rotation { yaw, pitch: 0.0 }; TRAIL],
            cursor: TRAIL - 1,
            yaw,
            pitch: 0.0,
        }
    }

    fn push(&mut self, body_yaw: f32, velocity_y: f64, in_water: bool) {
        self.yaw = crate::mob_catalog::turn(self.yaw, body_yaw, 10.0);
        self.cursor = (self.cursor + 1) % TRAIL;
        self.samples[self.cursor] = Rotation {
            yaw: self.yaw,
            pitch: self.pitch,
        };
        // tickMultipart runs before the release's vertical speed updates fishPitch.
        let pitch = if in_water {
            (velocity_y as f32 * 25.0).clamp(-1.4, 1.4) * -57.295_776
        } else {
            0.0
        };
        self.pitch = crate::mob_catalog::turn(self.pitch, pitch, 1.0);
    }

    fn rotation(&self, delay: usize) -> Rotation {
        self.samples[(self.cursor + TRAIL - delay) % TRAIL]
    }

    fn regions(&self, view: abi::EntityView, body: abi::EntityBody) -> [abi::MultipartRegion; 6] {
        let mut bounds = [abi::MultipartRegion {
            min: std::array::from_fn(|axis| body.min[axis] - view.position[axis]),
            max: std::array::from_fn(|axis| body.max[axis] - view.position[axis]),
            damage_multiplier: 1.0,
        }; 6];
        let mut center = [0.0, (body.max[1] - body.min[1]) * 0.5, 0.0];
        for (bound, (delay, length, width)) in bounds[1..].iter_mut().zip(PARTS) {
            let rotation = self.rotation(delay);
            let (py, pz) = f64::from(rotation.pitch).to_radians().sin_cos();
            let (sx, cz) = f64::from(rotation.yaw).to_radians().sin_cos();
            // Apply the two negative-angle Minecraft rotations to (0, 0, -length).
            let length = f64::from(length);
            center[0] += sx * pz * length;
            center[1] += py * length;
            center[2] -= cz * pz * length;
            let half = f64::from(width) * 0.5;
            let half_size = [half, PART_HALF_HEIGHT, half];
            *bound = abi::MultipartRegion {
                min: std::array::from_fn(|axis| center[axis] - half_size[axis]),
                max: std::array::from_fn(|axis| center[axis] + half_size[axis]),
                damage_multiplier: 1.0,
            };
        }
        bounds
    }
}

#[derive(Clone, Copy)]
struct Alarm {
    location: [f64; 3],
    until: i64,
}

struct Active {
    seen: i64,
    trail: BodyTrail,
    alarm: Option<Alarm>,
}

#[derive(Default)]
struct Loaded {
    worms: HashMap<(&'static str, i32), Active>,
    swept: HashMap<&'static str, i64>,
}

static LOADED: LazyLock<Mutex<Loaded>> = LazyLock::new(Mutex::default);

impl Loaded {
    fn entry(&mut self, dim: &'static str, id: i32, now: i64, yaw: f32) -> &mut Active {
        let swept = self.swept.entry(dim).or_insert(now);
        if now < *swept || now.saturating_sub(*swept) >= INACTIVE_TICKS {
            self.worms.retain(|(world, _), worm| {
                *world != dim
                    || (worm.seen <= now && now.saturating_sub(worm.seen) < INACTIVE_TICKS)
            });
            *swept = now;
        }
        let active = self.worms.entry((dim, id)).or_insert_with(|| Active {
            seen: now,
            trail: BodyTrail::new(yaw),
            alarm: None,
        });
        if now < active.seen || now.saturating_sub(active.seen) >= INACTIVE_TICKS {
            active.trail = BodyTrail::new(yaw);
            active.alarm = None;
        }
        active.seen = now;
        active
    }
}

pub(crate) fn accepted_hit(world: World<'_>, mob: Entity<'_>) {
    let (Some(dim), Some(now), Some(view)) = (world.dimension_id(), world.game_time(), mob.view())
    else {
        return;
    };
    let alarm = (mob.flags() & ENTITY_ALIVE != 0)
        .then(|| world.random_int(40))
        .flatten()
        .map(|roll| Alarm {
            location: Pos::from_coords(view.position).center(),
            until: now.saturating_add(40 + i64::from(roll)),
        });
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(alarm) = alarm {
        loaded.entry(dim, mob.id(), now, view.body_yaw).alarm = Some(alarm);
    } else {
        loaded.worms.remove(&(dim, mob.id()));
    }
}

fn alarm(world: World<'_>, mob: Entity<'_>) -> Option<Alarm> {
    let (dim, now) = (world.dimension_id()?, world.game_time()?);
    LOADED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .worms
        .get(&(dim, mob.id()))?
        .alarm
        .filter(|alarm| alarm.until > now)
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Some(dim), Some(now), Some(view), Some(body), Ok(mobs)) = (
        world.dimension_id(),
        world.game_time(),
        mob.view(),
        mob.body(),
        mobs::require(),
    ) else {
        return;
    };
    if mob.flags() & ENTITY_ALIVE == 0 {
        LOADED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .worms
            .remove(&(dim, mob.id()));
        mobs.set_multipart_regions(mob, &[]);
        return;
    }
    let in_water = wet(mob);
    let regions = {
        let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        let trail = &mut loaded.entry(dim, mob.id(), now, view.body_yaw).trail;
        trail.push(view.body_yaw, view.motion[1], in_water);
        trail.regions(view, body)
    };
    mobs.set_multipart_regions(mob, &regions);

    if !in_water
        && view.on_ground
        && let (Some(x), Some(z)) = (world.random_float(), world.random_float())
    {
        let mut motion = view.motion;
        motion[0] += f64::from((x * 2.0 - 1.0) * 0.2);
        motion[1] += 0.25;
        motion[2] += f64::from((z * 2.0 - 1.0) * 0.2);
        mob.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
}

fn away_target(
    ai: MobAi,
    world: World<'_>,
    mob: Entity<'_>,
    start: [f64; 3],
    danger: [f64; 3],
) -> Option<[f64; 3]> {
    let heading = (start[2] - danger[2]).atan2(start[0] - danger[0]) - std::f64::consts::FRAC_PI_2;
    let origin = Pos::from_coords(start);
    let mut best = None;
    let mut preference = f32::NEG_INFINITY;
    for _ in 0..10 {
        let angle =
            heading + (2.0 * f64::from(world.random_float()?) - 1.0) * std::f64::consts::FRAC_PI_2;
        let radius = f64::from(world.random_float()?).sqrt() * std::f64::consts::SQRT_2 * 16.0;
        let (sin, cos) = angle.sin_cos();
        let (dx, dz) = (-radius * sin, radius * cos);
        if dx.abs() > 16.0 || dz.abs() > 16.0 {
            continue;
        }
        let pos = origin.offset(
            dx.floor() as i32,
            world.random_int(15)? - 7,
            dz.floor() as i32,
        );
        if water(world, pos)
            && let Some(score) = ai.navigation_score(mob, pos)
            && score.malus == 0.0
            && score.preference > preference
        {
            best = Some([
                f64::from(pos.x) + 0.5,
                f64::from(pos.y),
                f64::from(pos.z) + 0.5,
            ]);
            preference = score.preference;
        }
    }
    best
}

#[derive(Default)]
struct AvoidHurt {
    target: Option<[f64; 3]>,
    alarm_until: Option<i64>,
}

impl StatefulGoal for AvoidHurt {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        alarm(world, mob).is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.can_start(world, mob)
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        self.alarm_until = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Some(alarm), Some(view), Ok(ai)) = (alarm(world, mob), mob.view(), mob_ai::require())
        else {
            return;
        };
        if self.alarm_until != Some(alarm.until)
            || self
                .target
                .is_none_or(|target| squared(view.position, target) < 6.0)
            || !ai.navigating(mob)
        {
            self.target = away_target(ai, world, mob, view.position, alarm.location);
            self.alarm_until = Some(alarm.until);
            if let Some(target) = self.target {
                ai.walk_to(mob, target, FLEE_SPEED);
            }
        }
    }
}

fn idle_target(world: World<'_>, start: [f64; 3]) -> Option<Pos> {
    let sea_level = world.sea_level()?;
    let minimum = world.min_y()?.saturating_add(1);
    let origin = Pos::from_coords(start);
    let mut surface = origin;
    while surface.y < sea_level && water(world, surface) {
        surface = surface.offset(0, 5, 0);
    }
    let base = Pos {
        y: origin.y.min(surface.y.saturating_sub(20)),
        ..origin
    };
    for _ in 0..15 {
        let at = base.offset(
            world.random_int(12)? - 6,
            world.random_int(12)? - 6,
            world.random_int(12)? - 6,
        );
        if at.y > minimum
            && water(world, at)
            && world
                .clip_colliders(start, at.center())
                .is_some_and(|hit| !hit.hit)
        {
            return Some(at);
        }
    }
    None
}

#[derive(Default)]
struct RandomSwim {
    target: Option<Pos>,
}

impl StatefulGoal for RandomSwim {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !wet(mob) || world.random_int(3) != Some(0) {
            return false;
        }
        self.target = mob
            .view()
            .and_then(|view| idle_target(world, view.position));
        self.target.is_some()
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        self.target.is_some_and(|at| {
            mob.view()
                .is_some_and(|view| squared(view.position, at.center()) > 30.0)
        }) && mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let (Ok(ai), Some(pos)) = (mob_ai::require(), self.target) {
            ai.walk_to(
                mob,
                [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)],
                1.0,
            );
        }
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.target = None;
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_bounds_keep_the_head_and_all_five_released_part_sizes() {
        let trail = BodyTrail::new(0.0);
        let view = abi::EntityView {
            position: [32.0, 64.0, -48.0],
            ..Default::default()
        };
        let body = abi::EntityBody {
            min: [31.425, 64.0, -48.575],
            max: [32.575, 64.5, -47.425],
            ..Default::default()
        };
        let regions = trail.regions(view, body);
        assert!((regions[0].max[0] - 0.575).abs() < 1e-9);
        for (region, (center, width)) in regions[1..].iter().zip(
            [-1.0, -1.9, -2.7, -3.4, -4.0]
                .into_iter()
                .zip([1.1, 1.1, 1.0, 0.8, 0.6]),
        ) {
            assert!(((region.min[2] + region.max[2]) * 0.5 - center).abs() < 1e-6);
            assert!((region.max[0] - region.min[0] - width).abs() < 1e-6);
            assert_eq!([region.min[1], region.max[1]], [0.0, 0.5]);
            assert!((region.damage_multiplier - 1.0).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn trail_holds_each_turn_and_pitch_until_that_link_reaches_it() {
        let mut trail = BodyTrail::new(0.0);
        for _ in 0..7 {
            trail.push(90.0, 0.06, true);
        }
        let front = trail.rotation(5);
        let back = trail.rotation(10);
        assert_eq!((front.yaw as i32, front.pitch as i32), (20, -1));
        assert_eq!((back.yaw as i32, back.pitch as i32), (0, 0));
        for _ in 0..27 {
            trail.push(90.0, 0.06, true);
        }
        assert_eq!(
            PARTS.map(|(delay, _, _)| trail.rotation(delay).yaw as i32),
            [90; 5],
        );
    }

    #[test]
    fn inactive_and_rolled_back_worm_state_does_not_leak_fear_or_geometry() {
        let mut loaded = Loaded::default();
        let active = loaded.entry("minecraft:overworld", 1, 100, 0.0);
        active.trail.push(90.0, 0.0, true);
        active.alarm = Some(Alarm {
            location: [1.0, 2.0, 3.0],
            until: 179,
        });
        let reset = loaded.entry("minecraft:overworld", 1, 300, 90.0);
        assert!(reset.alarm.is_none());
        assert_eq!(reset.trail.rotation(25).yaw as i32, 90);
        let reset = loaded.entry("minecraft:overworld", 1, 20, -90.0);
        assert_eq!(reset.trail.rotation(25).yaw as i32, -90);
    }
}
