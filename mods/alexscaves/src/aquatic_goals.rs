//! Release 2.0.2 movement and retaliation. The generated goal module owns scheduling.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Content, World, WorldExtension},
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    fluid_world,
    mob_ai::{self, MobAiExtension, StatefulGoal},
    mobs::{self, MobMoveTarget},
    tags,
};

use crate::aquatic_life::{RADGILL, SWEETISH};

pub(crate) const TRILOCARIS: &str = "alexscaves:trilocaris";
const ACID: &str = "alexscaves:acid";
const SODA: &str = "alexscaves:purple_soda";

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::DimensionMinimumY)?;
    content.require_extension(WorldExtension::Random)?;
    fluid_world::require_contact()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::WaterContact)?;
    entities.require_extension(EntitiesExtension::CombatEffects)?;
    let ai = mob_ai::require()?;
    mob_ai::require_steering()?;
    ai.require_extension(MobAiExtension::RandomGroundPosition)?;
    ai.require_extension(MobAiExtension::Combat)?;
    ai.require_native_panic_state()?;
    mobs::require_physics()?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    ai.configure_navigator(registry, TRILOCARIS, abi::MobNavigator::Amphibious)?;
    let behavior = mobs::require_behavior().map_err(missing)?;
    for kind in [RADGILL, SWEETISH] {
        ai.configure_navigator(registry, kind, abi::MobNavigator::RegisteredFluidSwimmer)?;
        behavior.configure_move_control(registry, kind, crate::mob_catalog::move_control)?;
    }
    for kind in [crate::sea_pig::ID, TRILOCARIS, RADGILL, SWEETISH] {
        // All four extend WaterAnimal directly. Cod's panic, flee and wander
        // goals would compete with their own movement and retaliation.
        ai.replace_goals(registry, kind)?;
        crate::release_goals::register(registry, kind)?;
    }
    mobs::require_lifecycle().map_err(missing)?.configure(
        registry,
        TRILOCARIS,
        0,
        Some(crate::mob_catalog::tick),
        None,
    )?;
    let physics = mobs::require_physics().map_err(missing)?;
    for kind in [
        crate::sea_pig::ID,
        TRILOCARIS,
        SWEETISH,
        crate::hullbreaker::ID,
        crate::gum_worm::ID,
        crate::corrodent::ID,
    ] {
        physics.configure(registry, kind, travel)?;
    }
    Ok(())
}

fn water(world: World<'_>, pos: Pos) -> bool {
    world.fluid_id(pos).is_some_and(|id| {
        tags::require().is_ok_and(|tags| tags.contains("fluid", crate::WATER, &id))
    })
}

fn in_water(mob: Entity<'_>) -> bool {
    mob.water_contact().is_some_and(|flags| flags.0)
}

fn in_liquid(world: World<'_>, mob: Entity<'_>, fluid: &str) -> bool {
    in_water(mob)
        || mob.body().is_some_and(|body| {
            fluid_world::require_contact().is_ok_and(|contact| {
                contact
                    .volume(world, fluid, body.min, body.max)
                    .is_some_and(|v| v > 0.0)
            })
        })
}

fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn squared(v: [f64; 3]) -> f64 {
    v.into_iter().map(|x| x * x).sum()
}

// AnimalRandomlySwimGoal. The constructor sets per-species chance, spread and
// depth bias; it is not the native carrier's interval-only swimming goal.
#[derive(Default)]
pub(crate) struct AnimalRandomSwim<const CHANCE: i32, const RANGE: i32, const DEPTH: i32> {
    destination: Option<Pos>,
}

impl<const CHANCE: i32, const RANGE: i32, const DEPTH: i32> AnimalRandomSwim<CHANCE, RANGE, DEPTH> {
    fn find(world: World<'_>, mob: Entity<'_>) -> Option<Pos> {
        let view = mob.view()?;
        let origin = Pos::from_coords(view.position);
        let sea_level = world.sea_level()?;
        let floor = world.min_y()?.saturating_add(1);
        let mut surface = origin;
        while surface.y < sea_level && water(world, surface) {
            surface = surface.offset(0, 5, 0);
        }
        let origin = Pos {
            y: origin.y.min(surface.y.saturating_sub(DEPTH)),
            ..origin
        };
        let mut from = view.position;
        from[1] += mob.eye_height()?;
        for _ in 0..15 {
            let pos = origin.offset(
                world.random_int(RANGE)? - RANGE / 2,
                world.random_int(RANGE)? - RANGE / 2,
                world.random_int(RANGE)? - RANGE / 2,
            );
            if pos.y > floor
                && water(world, pos)
                && world
                    .clip_colliders(from, pos.center())
                    .is_some_and(|hit| !hit.hit)
            {
                return Some(pos);
            }
        }
        None
    }
}

impl<const CHANCE: i32, const RANGE: i32, const DEPTH: i32> StatefulGoal
    for AnimalRandomSwim<CHANCE, RANGE, DEPTH>
{
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !in_water(mob) || (CHANCE != 0 && world.random_int(CHANCE) != Some(0)) {
            return false;
        }
        if mob_ai::require().is_ok_and(|ai| ai.target(mob).is_some()) {
            return false;
        }
        self.destination = Self::find(world, mob);
        self.destination.is_some()
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let (Ok(ai), Some(pos)) = (mob_ai::require(), self.destination) {
            ai.walk_to(
                mob,
                [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)],
                1.0,
            );
        }
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        self.destination.is_some_and(|pos| {
            mob.view()
                .is_some_and(|view| squared(delta(view.position, pos.center())) > 30.0)
        }) && mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
    }

    fn stop(&mut self, _: World<'_>, _: Entity<'_>) {
        self.destination = None;
    }
}

// Both bottom feeders use the last qualifying sample, even when an earlier
// one was closer. A crawling destination is one cell above the lowest water.
fn bottom_destination(world: World<'_>, mob: Entity<'_>, crawl: bool) -> Option<[f64; 3]> {
    let origin = Pos::from_coords(mob.view()?.position);
    let minimum = world.min_y()? + 1;
    let offset = || world.random_int(10).map(|n| n - 5);
    let mut result = None;
    for _ in 0..15 {
        let sample = origin.offset(offset()?, offset()?, offset()?);
        if sample.y > minimum && water(world, sample) {
            result = Some(sample);
        }
    }
    if !in_water(mob) {
        return result.map(Pos::center).or_else(|| {
            mob_ai::require()
                .ok()?
                .random_ground_position(mob, 7, 3, false)
        });
    }
    let mut pos = result?;
    if crawl {
        while pos.y > minimum && water(world, pos.offset(0, -1, 0)) {
            pos.y -= 1;
        }
        pos.y += 1;
    }
    Some(pos.center())
}

fn distant(mob: Entity<'_>, target: [f64; 3]) -> bool {
    mob.view()
        .is_some_and(|view| squared(delta(view.position, target)) > 4.0)
}

fn swim(mob: Entity<'_>, target: [f64; 3]) {
    if let Ok(ai) = mob_ai::require() {
        ai.walk_to(mob, target, 1.0);
    }
}

#[derive(Default)]
pub(crate) struct SeaPig {
    target: [f64; 3],
}

impl StatefulGoal for SeaPig {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if world.random_int(50) != Some(0) {
            return false;
        }
        let Some(target) = bottom_destination(world, mob, true) else {
            return false;
        };
        self.target = target;
        true
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        distant(mob, self.target)
    }

    fn tick(&mut self, _: World<'_>, mob: Entity<'_>) {
        swim(mob, self.target);
    }
}

// The entity tick and travel also read these fields. Goal-local counters stay
// inside the selector and never share this storage with another goal.
#[derive(Clone, Copy, Default, PartialEq)]
struct Trilocaris {
    swimming: u16,
    crawling: bool,
    bite: u8,
}

impl Trilocaris {
    fn read(mob: Entity<'_>) -> Self {
        let Some(bytes) = mobs::require().ok().and_then(|mobs| mobs.state(mob)) else {
            return Self::default();
        };
        match bytes.as_slice() {
            &[lo, hi, crawling, bite] => Self {
                swimming: u16::from_le_bytes([lo, hi]),
                crawling: crawling != 0,
                bite,
            },
            _ => Self::default(),
        }
    }

    fn write(self, mob: Entity<'_>) {
        if let Ok(mobs) = mobs::require() {
            let [lo, hi] = self.swimming.to_le_bytes();
            mobs.set_state(mob, &[lo, hi, u8::from(self.crawling), self.bite]);
        }
    }
}

#[derive(Default)]
pub(crate) struct TrilocarisWander {
    target: [f64; 3],
    crawl: bool,
}

impl StatefulGoal for TrilocarisWander {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let state = Trilocaris::read(mob);
        if world.random_int(20) != Some(0) && state.crawling {
            return false;
        }
        self.crawl = if state.crawling {
            world.random_float().is_some_and(|v| v < 0.5)
        } else {
            state.swimming > 300 || world.random_float().is_some_and(|v| v < 0.15)
        };
        let Some(target) = bottom_destination(world, mob, self.crawl) else {
            return false;
        };
        self.target = target;
        true
    }

    fn should_continue(&mut self, _: World<'_>, mob: Entity<'_>) -> bool {
        distant(mob, self.target)
    }

    fn tick(&mut self, _: World<'_>, mob: Entity<'_>) {
        let mut state = Trilocaris::read(mob);
        if state.crawling != self.crawl {
            state.crawling = self.crawl;
            state.write(mob);
        }
        swim(mob, self.target);
    }
}

#[derive(Default)]
pub(crate) struct TrilocarisMelee {
    duration: u16,
    cooldown: u8,
}

fn enemy(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3], bool)> {
    let id = mob_ai::require().ok()?.target(mob)?;
    entities::require().ok()?.with_entity(world, id, |target| {
        if target.flags() & ENTITY_ALIVE == 0 {
            return None;
        }
        Some((id, target.view()?.position, in_water(target)))
    })?
}

fn damage(mob: Entity<'_>) -> Option<f32> {
    mob.attribute_value("minecraft:attack_damage")
        .map(|damage| damage as f32)
}

impl StatefulGoal for TrilocarisMelee {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        self.duration < 300 && enemy(world, mob).is_some()
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.duration += 1;
        if let Some((id, target, wet)) = enemy(world, mob) {
            if wet {
                swim(mob, target);
            }
            if self.cooldown == 0
                && mob.view().is_some_and(|view| {
                    squared(delta(view.position, target)) < f64::from(1.2_f32).powi(2)
                })
                && let (Ok(ai), Some(amount)) = (mob_ai::require(), damage(mob))
            {
                let mut state = Trilocaris::read(mob);
                // Five animation ticks followed by the release's separate bite check.
                state.bite = 6;
                state.write(mob);
                ai.attack_equipped(world, mob, id, amount);
                self.cooldown = 30;
            }
        }
        self.cooldown = self.cooldown.saturating_sub(1);
    }

    fn stop(&mut self, world: World<'_>, mob: Entity<'_>) {
        *self = Self::default();
        if let Ok(ai) = mob_ai::require() {
            ai.clear_retaliation(mob);
            ai.set_target(world, mob, None);
        }
    }
}

pub(crate) fn trilocaris_tick(world: World<'_>, mob: Entity<'_>) {
    let previous = Trilocaris::read(mob);
    let mut state = if mob.age() == Some(1) {
        Trilocaris::default()
    } else {
        previous
    };
    if state.bite > 0 {
        state.bite -= 1;
        // The release checks the current target again on the tick *after*
        // attackTick reaches zero, independently of the selector's cadence.
        if state.bite == 0
            && let Some((id, target, _)) = enemy(world, mob)
            && mob
                .view()
                .is_some_and(|view| squared(delta(view.position, target)) < 1.3_f64.powi(2))
            && let (Ok(ai), Some(amount)) = (mob_ai::require(), damage(mob))
        {
            ai.attack(world, mob, id, amount);
        }
    }
    state.swimming = if !state.crawling && in_water(mob) {
        state.swimming.saturating_add(1).min(301)
    } else {
        0
    };
    if state != previous {
        state.write(mob);
    }
}

fn travel(world: World<'_>, mob: Entity<'_>, input: [f64; 3]) -> bool {
    let kind = crate::mob_catalog::logical_entity_id(mob);
    if kind == crate::gum_worm::ID {
        return crate::gum_worm::travel(world, mob);
    }
    if kind == crate::corrodent::ID {
        return crate::corrodent::travel(world, mob);
    }
    let wet = if kind == SWEETISH {
        in_liquid(world, mob, SODA)
    } else {
        in_water(mob)
    };
    if !wet {
        return false;
    }
    let Ok(physics) = mobs::require_physics() else {
        return false;
    };
    let Some(state) = physics.travel_state(mob) else {
        return false;
    };
    if !physics.move_relative(mob, input, f64::from(state.speed)) {
        return false;
    }
    let Some(view) = mob.view() else { return true };
    mob.move_by(view.motion);
    let mut motion = view.motion;
    if matches!(kind, SWEETISH | crate::hullbreaker::ID) {
        if kind == SWEETISH && mob.view().is_some_and(|v| !v.on_ground) {
            motion[1] -= 0.009;
        }
        motion = motion.map(|v| v * 0.9);
    } else {
        let pig = kind == crate::sea_pig::ID;
        if pig || Trilocaris::read(mob).crawling {
            let upward = state.jumping
                || (mob.horizontal_collision() == Some(true)
                    && (!pig
                        || mob.view().is_some_and(|v| {
                            water(world, Pos::from_coords(v.position).offset(0, 1, 0))
                        })));
            motion = motion.map(|v| v * 0.8);
            motion[1] += f64::from(match (pig, upward) {
                (true, true) => 0.03_f32,
                (true, false) => -0.03,
                (false, true) => 0.1,
                (false, false) => -0.05,
            });
        }
        motion = motion.map(|v| v * 0.8);
    }
    mob.change(&abi::EntityChange {
        mask: abi::SET_MOTION,
        motion,
        ..Default::default()
    });
    true
}

fn surface_destination(world: World<'_>, mob: Entity<'_>, fluid: &str, jump: bool) -> Option<Pos> {
    let origin = Pos::from_coords(mob.view()?.position);
    let range = if fluid == ACID { 16 } else { 10 };
    let offset = || world.random_int(range).map(|n| n - range / 2);
    let liquid = |pos| {
        world.fluid_id(pos).is_some_and(|id| {
            id == fluid
                || id.strip_suffix("_flowing") == Some(fluid)
                || tags::require().is_ok_and(|tags| tags.contains("fluid", crate::WATER, &id))
        })
    };
    for _ in 0..15 {
        let mut pos = origin.offset(offset()?, 0, offset()?);
        while liquid(pos) {
            pos.y += 1;
        }
        let surface = pos.offset(0, -1, 0);
        if liquid(surface) {
            if jump {
                return Some(surface.offset(0, 2 + world.random_int(2)?, 0));
            }
            let depth = world.random_int(4)? + i32::from(fluid == ACID);
            let target = surface.offset(0, -depth, 0);
            return liquid(target).then_some(target);
        }
    }
    None
}

fn swim_to_cell(mob: Entity<'_>, cell: Pos) {
    let mut destination = cell.center();
    destination[1] -= 0.25;
    swim(mob, destination);
}

#[derive(Default)]
pub(crate) struct SweetishFish {
    target: Pos,
    timeout: u8,
}

impl StatefulGoal for SweetishFish {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !in_liquid(world, mob, SODA) || world.random_int(4) != Some(0) {
            return false;
        }
        let Some(target) = surface_destination(world, mob, SODA, false) else {
            return false;
        };
        self.target = target;
        true
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        in_liquid(world, mob, SODA)
            && mob_ai::require().is_ok_and(|ai| ai.navigating(mob))
            && self.timeout < 40
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        self.timeout = 0;
        swim_to_cell(mob, self.target);
    }

    fn tick(&mut self, _: World<'_>, _: Entity<'_>) {
        self.timeout += 1;
    }

    fn stop(&mut self, _: World<'_>, _: Entity<'_>) {
        self.timeout = 0;
    }
}

#[derive(Default)]
pub(crate) struct Radgill {
    target: Pos,
    jump: bool,
    jumped: bool,
    timeout: u16,
}

impl StatefulGoal for Radgill {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        if !in_liquid(world, mob, ACID) || world.random_int(10) != Some(0) {
            return false;
        }
        let jump = world.random_float().is_some_and(|v| v <= 0.4);
        let Some(target) = surface_destination(world, mob, ACID, jump) else {
            return false;
        };
        self.jump = jump;
        self.target = target;
        true
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        // The release tests squared distance *below* three, including during a jump.
        (self.jump || (!self.jumped && in_liquid(world, mob, ACID)))
            && mob
                .view()
                .is_some_and(|v| squared(delta(v.position, self.target.center())) < 3.0)
            && self.timeout < 200
    }

    fn stop(&mut self, _: World<'_>, _: Entity<'_>) {
        self.timeout = 0;
        self.jumped = false;
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        self.timeout += 1;
        swim_to_cell(mob, self.target);
        if !self.jump || self.jumped {
            return;
        }
        let Some(view) = mob.view() else { return };
        let target = self.target.center();
        let diff = delta(target, view.position);
        if diff[0] * diff[0] + diff[2] * diff[2] >= 16.0 {
            return;
        }
        let distance = squared(diff).sqrt();
        let scale = if distance < 1.0 {
            0.0
        } else {
            f64::from(0.8_f32) / distance
        };
        let Some(roll) = world.random_float() else {
            return;
        };
        mob.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion: [
                diff[0] * scale,
                f64::from(0.75 + roll * 0.3),
                diff[2] * scale,
            ],
            ..Default::default()
        });
        if view.position[1] > f64::from(self.target.y) {
            self.jumped = true;
        } else if let Ok(ai) = mob_ai::require() {
            ai.look_at(mob, target);
        }
    }
}

// VerticalSwimmingMoveControl uses the full speed for vertical acceleration
// before reducing forward speed on the final approach.
pub(crate) fn vertical_move(
    mob: Entity<'_>,
    wanted: Option<MobMoveTarget>,
    multiplier: f32,
    max_turn: f32,
) -> bool {
    let Ok(steering) = mob_ai::require_steering() else {
        return false;
    };
    let Some(wanted) = wanted.filter(|_| mob_ai::require().is_ok_and(|ai| ai.navigating(mob)))
    else {
        return steering.set_speed(mob, 0.);
    };
    let (Some(view), Some(body), Some(base)) = (
        mob.view(),
        mob.body(),
        mob.attribute_value("minecraft:movement_speed"),
    ) else {
        return false;
    };
    let [x, y, z] = delta(wanted.position, view.position);
    let distance = f64::from((squared([x, y, z]) as f32).sqrt());
    if distance == 0. {
        return steering.set_speed(mob, 0.);
    }
    let horizontal = ((x * x + z * z) as f32).sqrt();
    let mut speed = (wanted.speed * base * f64::from(multiplier)) as f32;
    let mut motion = view.motion;
    motion[1] += f64::from(speed) * (y / distance) * 0.4;
    let mut limit = max_turn;
    if horizontal < (body.max[0] - body.min[0]) as f32 + 1.4 {
        speed *= 0.7;
        limit = if horizontal < 0.3 {
            0.
        } else {
            max_turn.max(40.)
        };
    }
    let target = z.atan2(x).to_degrees() as f32 - 90.;
    mob.change(&abi::EntityChange {
        mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW,
        motion,
        yaw: crate::mob_catalog::turn(view.yaw, target, limit).rem_euclid(360.),
        body_yaw: view.yaw,
        ..Default::default()
    });
    steering.set_speed(mob, if distance > 0.3 { speed } else { 0. })
}

pub(crate) fn acid_move(world: World<'_>, mob: Entity<'_>, wanted: Option<MobMoveTarget>) -> bool {
    if let Some(target) = wanted
        && in_liquid(world, mob, ACID)
    {
        crate::mob_catalog::approach(mob, target, 0.06, 1.);
    }
    true
}
