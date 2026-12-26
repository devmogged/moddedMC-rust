//! Shared release movement and surface-spawn height for aquatic species.
use moddedmc_api::{
    Pos,
    abi::{CollisionBox, MobNavigator},
    content::{self, World},
    entities::{self, Entity, EntityChange},
    mob_ai::{self, StatefulGoal},
    mobs,
};

const NAVIGATION: &str = "alexsmobs:aquatic_navigation";

pub(super) fn turn_toward(current: f32, target: f32, limit: f32) -> f32 {
    let delta = (target - current + 180.).rem_euclid(360.) - 180.;
    current + delta.clamp(-limit, limit)
}

pub(super) fn switch_sink(mob: Entity<'_>, wet: bool) {
    let mode = [u8::from(wet)];
    if mob.age() != Some(1) && mob.opaque_data(NAVIGATION).as_deref() == Some(&mode) {
        return;
    }
    let Ok(ai) = mob_ai::require() else { return };
    let profile = if wet {
        MobNavigator::AmphibiousSwimmer
    } else {
        MobNavigator::Ground
    };
    if ai.set_navigator(mob, profile) && (wet || ai.set_aquatic_control(mob, 0., 0., false)) {
        mob.set_opaque_data(NAVIGATION, &mode);
    }
}

// AnimalSwimMoveControllerSink uses the previous speed for lift and the new speed for travel.
pub(super) fn steer_sink(
    _: World<'_>,
    mob: Entity<'_>,
    target: Option<mobs::MobMoveTarget>,
) -> bool {
    let (Ok(steering), Ok(m), Some(view)) =
        (mob_ai::require_steering(), mobs::require(), mob.view())
    else {
        return false;
    };
    if !mob.water_contact().is_some_and(|wet| wet.0) {
        return false;
    }
    let (scale, vertical, stopped) = match m.kind(mob) {
        Some(super::terrapin::KIND) => (2.5_f32, 1.15_f32, super::terrapin::stopped(m, mob)),
        Some(super::pack5::ANACONDA) => (1.3, 1., super::pack5::strangling(m, mob)),
        _ => return false,
    };
    let Some(to) = target.filter(|_| !stopped) else {
        return steering.set_speed(mob, 0.);
    };
    let [dx, dy, dz] = std::array::from_fn(|i| to.position[i] - view.position[i]);
    if dx * dx + dy * dy + dz * dz < f64::from(2.5000003e-7_f32) {
        return steering.set_speed(mob, 0.);
    }
    let yaw = turn_toward(view.yaw, dz.atan2(dx).to_degrees() as f32 - 90., 10.);
    let pitch = turn_toward(
        view.pitch,
        (-dy.atan2(dx.hypot(dz)).to_degrees() as f32).clamp(-85., 85.),
        5.,
    );
    let Some(speed) = mob.attribute_value("minecraft:movement_speed") else {
        return false;
    };
    let mut motion = view.motion;
    motion[1] += if dy > 0. && mob.horizontal_collision() == Some(true) {
        f64::from(0.08_f32)
    } else {
        let Some(state) = mobs::require_physics()
            .ok()
            .and_then(|p| p.travel_state(mob))
        else {
            return false;
        };
        f64::from(state.speed) * dy * 0.6 * f64::from(vertical)
    };
    mob.change(&EntityChange {
        mask: entities::SET_YAW
            | entities::SET_HEAD_YAW
            | entities::SET_BODY_YAW
            | entities::SET_MOTION,
        yaw,
        head_yaw: yaw,
        body_yaw: yaw,
        motion,
        ..Default::default()
    });
    mob.set_pitch(pitch);
    steering.set_speed(
        mob,
        (to.speed * f64::from(scale) * 3. * speed) as f32 * 0.02,
    )
}

// Both bottom walkers move and collide first. Jumping amplifies only lobster velocity;
// unlike swimming fish, they sink even while pursuing a target.
fn bottom_motion(motion: [f64; 3], jumping: bool, jump_scale: f64) -> [f64; 3] {
    let mut motion = motion.map(|v| v * if jumping { jump_scale } else { 0.4 });
    motion[1] += if jumping { 0.72 } else { -0.08 };
    motion
}

pub(super) fn bottom_travel(mob: Entity<'_>, input: [f64; 3], jump_scale: f64) -> bool {
    let (Ok(physics), Ok(lifecycle)) = (mobs::require_physics(), mobs::require_lifecycle()) else {
        return false;
    };
    if lifecycle.no_ai(mob) != Some(false) || !mob.water_contact().is_some_and(|(wet, _, _)| wet) {
        return false;
    }
    let Some(state) = physics.travel_state(mob) else {
        return false;
    };
    if !physics.move_relative(mob, input, f64::from(state.speed)) {
        return false;
    }
    if let Some(view) = mob.view() {
        mob.move_by(view.motion);
    }
    if let Some(view) = mob.view() {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: bottom_motion(view.motion, state.jumping, jump_scale),
            ..Default::default()
        });
    }
    true
}

pub(super) fn sink_travel(mob: Entity<'_>) -> bool {
    if !mob.water_contact().is_some_and(|wet| wet.0) {
        return false;
    }
    let (Some(view), Some(state)) = (
        mob.view(),
        mobs::require_physics()
            .ok()
            .and_then(|p| p.travel_state(mob)),
    ) else {
        return false;
    };
    let (sin, cos) = view.pitch.to_radians().sin_cos();
    let thrust = state.speed / 0.02;
    let input = [0., f64::from(-sin * thrust), f64::from(cos * thrust) * 0.98];
    super::release_motion::swim_in_fluid(mob, input, false, [0.9; 3], -0.005)
}

pub(super) fn switch(mob: Entity<'_>, wet: bool, multiplier: f32, lava: bool) {
    if mob.age() != Some(1) && mob.opaque_data(NAVIGATION).as_deref() == Some(&[u8::from(wet)]) {
        return;
    }
    let Ok(ai) = mob_ai::require() else { return };
    let navigator = match (wet, lava) {
        (true, true) => MobNavigator::LiquidBreachingSwimmer,
        (true, false) => MobNavigator::Amphibious,
        (false, true) => MobNavigator::LiquidGround,
        (false, false) => MobNavigator::Ground,
    };
    if ai.set_navigator(mob, navigator)
        && ai.set_aquatic_control(mob, if wet { multiplier } else { 0. }, 3., lava)
    {
        mob.set_opaque_data(NAVIGATION, &[u8::from(wet)]);
    }
}

pub(super) fn travel(
    mob: Entity<'_>,
    input: [f64; 3],
    sitting: bool,
    stopped: bool,
    lava: bool,
) -> bool {
    !sitting && super::release_motion::swim(mob, input, stopped, lava, [0.9; 3], -0.005)
}

pub(super) fn water(world: World<'_>, p: Pos) -> bool {
    world.is_water(p)
}

// AMEntityRegistry uses the 1.20.1 surface-water rule for Flying Fish and Triops.
// Its height band follows the dimension's sea level, not the Overworld constant.
pub(super) fn surface_spawn_height(y: i32, sea_level: Option<i32>) -> bool {
    sea_level.is_some_and(|sea| (sea.saturating_sub(13)..=sea).contains(&y))
}

// Surface spawn checks the water fluid at the candidate and below, but the
// literal WATER block above (not a waterlogged or other water-bearing block).
fn surface_spawn_candidate(
    p: Pos,
    sea_level: Option<i32>,
    mut is_water: impl FnMut(Pos) -> bool,
    mut describe: impl FnMut(Pos) -> Option<String>,
) -> bool {
    surface_spawn_height(p.y, sea_level)
        && is_water(p)
        && is_water(p.offset(0, -1, 0))
        && describe(p.offset(0, 1, 0))
            .is_some_and(|state| state.split('[').next() == Some("minecraft:water"))
}

pub(super) fn surface_spawn(world: World<'_>, p: Pos) -> bool {
    surface_spawn_candidate(
        p,
        world.sea_level(),
        |q| world.is_water(q),
        |q| {
            content::require()
                .ok()?
                .describe_state(world.block_state(q)?)
        },
    )
}

pub(super) fn find_water(
    world: World<'_>,
    origin: Pos,
    range: u64,
    home: Option<Pos>,
) -> Option<Pos> {
    search_water(world, origin, range as i32, home, || {
        Some(super::random(range) as i32)
    })
}

fn search_water(
    world: World<'_>,
    origin: Pos,
    range: i32,
    home: Option<Pos>,
    mut draw: impl FnMut() -> Option<i32>,
) -> Option<Pos> {
    let mut selected = None;
    // The release samples all fifteen columns, retaining the last wet one.
    for _ in 0..15 {
        let mut p = Pos {
            x: origin.x + draw()? - range / 2,
            y: origin.y + 3,
            z: origin.z + draw()? - range / 2,
        };
        while p.y > 1
            && super::pack5::block_at(world, p).is_some_and(|id| {
                matches!(
                    id.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
        {
            p.y -= 1;
        }
        if water(world, p) && super::caiman::inside_home(home, p) {
            selected = Some(p);
        }
    }
    selected
}

pub(super) fn shore(world: World<'_>, mob: Entity<'_>, home: Option<Pos>) -> Option<Pos> {
    search_shore(world, mob, home, false)
}

fn search_shore(
    world: World<'_>,
    mob: Entity<'_>,
    home: Option<Pos>,
    resample: bool,
) -> Option<Pos> {
    let ai = mob_ai::require().ok()?;
    for _ in 0..8 {
        let [x, y, z] = ai
            .sample_land_pos(mob, 23, 7, None)?
            .map(|v| v.floor() as i32);
        let p = Pos { x, y, z };
        if super::caiman::inside_home(home, p)
            && !(x - 2..=x + 2).any(|x| {
                (z - 2..=z + 2).any(|z| (y - 1..=y).any(|y| water(world, Pos { x, y, z })))
            })
        {
            return Some(p);
        }
    }
    if resample {
        // AnimalAILeaveWater samples its next candidate before testing the loop bound.
        let _ = ai.sample_land_pos(mob, 23, 7, None);
    }
    None
}

#[derive(Default)]
pub(crate) struct FindWater(Option<Pos>);

#[derive(Default)]
pub(crate) struct LeaveWater(Option<Pos>);

fn begin(mob: Entity<'_>, destination: Option<Pos>) {
    if let (Some(p), Ok(ai)) = (destination, mob_ai::require()) {
        ai.walk_to(mob, [p.x, p.y, p.z].map(f64::from), 1.);
    }
}

fn active(mob: Entity<'_>, enabled: bool) -> bool {
    mob_ai::require().is_ok_and(|ai| {
        if !enabled {
            ai.stop(mob);
            return false;
        }
        ai.navigating(mob)
    })
}

fn ready(mob: Entity<'_>) -> bool {
    mob_ai::require()
        .is_ok_and(|ai| ai.target(mob).is_some() || mob.combat_random_int(30) == Some(0))
}

// A cod carrier clears on_ground during its pre-AI flop, before the release
// selector can see that the lobster landed. Recover only real floor contact,
// not a ceiling hit or a point in mid-air. Never synthesize or cancel velocity.
fn floor_contact([x, y, z]: [f64; 3], shape: &[CollisionBox]) -> bool {
    shape.iter().any(|b| {
        (y - b.max[1]).abs() < 1e-6
            && (b.min[0]..=b.max[0]).contains(&x)
            && (b.min[2]..=b.max[2]).contains(&z)
    })
}

fn lobster_landed(world: World<'_>, mob: Entity<'_>, [x, y, z]: [f64; 3]) -> bool {
    if mob.vertical_collision() != Some(true) {
        return false;
    }
    let below = Pos::from_coords([x, y - 1e-6, z]);
    let local = [
        x - f64::from(below.x),
        y - f64::from(below.y),
        z - f64::from(below.z),
    ];
    world
        .collision_shape(below)
        .is_some_and(|shape| floor_contact(local, &shape))
}

impl StatefulGoal for FindWater {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let Some(view) = mob.view() else { return false };
        let pos = Pos::from_coords(view.position);
        let Some(kind) = mobs::require().ok().and_then(|m| m.kind(mob)) else {
            return false;
        };
        if !view.on_ground
            && (kind != super::pack6a::LOBSTER || !lobster_landed(world, mob, view.position))
        {
            return false;
        }
        let Some((range, enter)) = Self::release_parameters(kind) else {
            return false;
        };
        if water(world, pos) || !enter(world, mob) || !ready(mob) {
            return false;
        }
        self.0 = search_water(world, pos, range, None, || mob.combat_random_int(range));
        self.0.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        let Some((_, enter)) = mobs::require()
            .ok()
            .and_then(|m| Self::release_parameters(m.kind(mob)?))
        else {
            return false;
        };
        active(mob, enter(world, mob))
            && self.0.is_some()
            && mob
                .view()
                .is_some_and(|view| !water(world, Pos::from_coords(view.position)))
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        begin(mob, self.0);
    }

    fn tick(&mut self, _: World<'_>, mob: Entity<'_>) {
        begin(mob, self.0);
    }
}

impl LeaveWater {
    fn eligible(world: World<'_>, mob: Entity<'_>) -> bool {
        mobs::require()
            .ok()
            .and_then(|m| Self::release_parameters(m.kind(mob)?))
            .is_some_and(|(leave,)| leave(world, mob))
    }
}

impl StatefulGoal for LeaveWater {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        // Unlike FindWater, the random draw precedes the species decision.
        if !mob
            .view()
            .is_some_and(|view| water(world, Pos::from_coords(view.position)))
            || !ready(mob)
            || !Self::eligible(world, mob)
        {
            return false;
        }
        self.0 = search_shore(world, mob, None, true);
        self.0.is_some()
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        active(mob, Self::eligible(world, mob)) && self.0.is_some_and(|p| !water(world, p))
    }

    fn start(&mut self, _: World<'_>, mob: Entity<'_>) {
        begin(mob, self.0);
    }

    fn tick(&mut self, _: World<'_>, mob: Entity<'_>) {
        begin(mob, self.0);
        if mob.horizontal_collision() == Some(true)
            && mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0
            && let Some(v) = mob.view()
        {
            // The 1.20.1 Mth lookup rounds the sine and cosine indices separately.
            let index = (v.yaw * (std::f32::consts::PI / 180.)) * 10_430.378;
            let sine = |i: f32| {
                (f64::from(i as i32 & 0xffff) * std::f64::consts::TAU / 65_536.).sin() as f32
            };
            mob.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion: [
                    v.motion[0] - f64::from(sine(index) * 0.2),
                    v.motion[1] + 0.1,
                    v.motion[2] + f64::from(sine(index + 16_384.) * 0.2),
                ],
                ..Default::default()
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CollisionBox, Pos, bottom_motion, floor_contact, surface_spawn_candidate,
        surface_spawn_height,
    };

    #[test]
    fn lobster_floor_contact_distinguishes_landing_from_ceiling_and_air() {
        let step = [CollisionBox {
            min: [0.; 3],
            max: [0.75, 0.5, 1.],
        }];
        assert!(floor_contact([0.5, 0.5, 0.5], &step));
        assert!(!floor_contact([0.5, 0., 0.5], &step));
        assert!(!floor_contact([0.5, 0.51, 0.5], &step));
        assert!(!floor_contact([0.8, 0.5, 0.5], &step));
        assert!(!floor_contact([0.5, 0.5, 0.5], &[]));
    }

    #[test]
    fn bottom_walkers_sink_but_lobsters_jump_harder() {
        let start = [1., 0., -1.];
        for jump_scale in [1., 1.4] {
            assert_eq!(bottom_motion(start, false, jump_scale), [0.4, -0.08, -0.4]);
        }
        assert_eq!(bottom_motion(start, true, 1.), [1., 0.72, -1.]);
        assert_eq!(bottom_motion(start, true, 1.4), [1.4, 0.72, -1.4]);
    }

    #[test]
    fn surface_height_follows_the_actual_sea_level() {
        for sea in [-10, 63, 96] {
            for y in [sea - 13, sea - 6, sea] {
                assert!(surface_spawn_height(y, Some(sea)));
            }
            assert!(!surface_spawn_height(sea - 14, Some(sea)));
            assert!(!surface_spawn_height(sea + 1, Some(sea)));
        }
        assert!(!surface_spawn_height(55, None));
        // An otherwise valid Overworld height is outside both custom bands.
        assert!(!surface_spawn_height(55, Some(-10)));
        assert!(!surface_spawn_height(55, Some(96)));
    }

    #[test]
    fn surface_spawn_uses_literal_upper_block_not_its_fluid() {
        let p = Pos {
            x: 1024,
            y: 57,
            z: 1032,
        };
        for (state, accepted) in [
            (Some("minecraft:water[level=0]"), true),
            (Some("minecraft:water[level=7]"), true),
            (Some("minecraft:water"), true),
            (
                Some("minecraft:oak_slab[type=bottom,waterlogged=true]"),
                false,
            ),
            (Some("minecraft:kelp[age=0]"), false),
            (Some("minecraft:air"), false),
            (Some("example:water[level=0]"), false),
            (None, false),
        ] {
            let mut fluid_reads = Vec::new();
            let mut block_reads = Vec::new();
            assert_eq!(
                surface_spawn_candidate(
                    p,
                    Some(63),
                    |q| {
                        fluid_reads.push(q);
                        true
                    },
                    |q| {
                        block_reads.push(q);
                        state.map(str::to_owned)
                    }
                ),
                accepted,
                "{state:?}"
            );
            assert_eq!(fluid_reads, [p, p.offset(0, -1, 0)]);
            assert_eq!(block_reads, [p.offset(0, 1, 0)]);
        }
    }

    #[test]
    fn surface_spawn_refuses_unavailable_height_or_missing_lower_water_first() {
        let p = Pos {
            x: 1024,
            y: 57,
            z: 1032,
        };
        for sea in [None, Some(-10), Some(96)] {
            assert!(!surface_spawn_candidate(
                p,
                sea,
                |_| panic!("out-of-band fluid read"),
                |_| panic!("out-of-band block read")
            ));
        }

        let mut fluid_reads = Vec::new();
        assert!(!surface_spawn_candidate(
            p,
            Some(63),
            |q| {
                fluid_reads.push(q);
                false
            },
            |_| panic!("dry candidate")
        ));
        assert_eq!(fluid_reads, [p]);

        fluid_reads.clear();
        assert!(!surface_spawn_candidate(
            p,
            Some(63),
            |q| {
                fluid_reads.push(q);
                q == p
            },
            |_| panic!("dry lower block")
        ));
        assert_eq!(fluid_reads, [p, p.offset(0, -1, 0)]);
    }
}
