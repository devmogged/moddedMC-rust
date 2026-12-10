//! Sea bear from Alex's Mobs 1.22.9. It has no biome spawn or spawn egg.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity},
    equipment,
    mob_ai::{self, Goal, goal_control, goal_phase, native_target_predicate},
    mobs::{self, Mob},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:sea_bear";
pub const WATER: u64 = 651801;
pub const ATTACK: u64 = 651802;
pub const AVOID: u64 = 651803;
pub const BOTTOM: u64 = 651804;
const SOMBRERO: &str = "alexsmobs:sombrero";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Attack,
    Point,
}
impl Animation {
    fn duration(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Attack => 17,
            Self::Point => 25,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    animation: Animation,
    tick: u8,
    cooldown: u16,
    circle: Option<[f64; 3]>,
    destinations: [Option<[f64; 3]>; 3],
}
impl State {
    fn load(e: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(e))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, e: Entity<'_>) {
        if let (Ok(m), Ok(bytes)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(e, &bytes);
        }
    }
    fn start(&mut self, animation: Animation) {
        if self.animation != animation {
            self.animation = animation;
            self.tick = 0;
        }
    }
    fn point(&mut self, circle: [f64; 3], roll: u64) {
        self.start(Animation::Point);
        self.circle = Some(circle);
        self.cooldown = 100 + roll as u16 % 100;
        self.destinations[1] = None;
    }
    fn advance(&mut self) {
        self.cooldown = self.cooldown.saturating_sub(1);
        if self.animation != Animation::None {
            self.tick += 1;
            if self.tick >= self.animation.duration() {
                self.start(Animation::None);
            }
        }
    }
    fn strike(&self) -> bool {
        self.animation == Animation::Attack && self.tick.is_multiple_of(5)
    }
    fn avoiding(&self) -> bool {
        self.cooldown > 0 && self.circle.is_some() && self.animation != Animation::Point
    }
}
fn pos(v: [f64; 3]) -> Pos {
    Pos {
        x: v[0].floor() as i32,
        y: v[1].floor() as i32,
        z: v[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}
fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn water(world: World<'_>, p: Pos) -> bool {
    matches!(
        world.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}
fn wet(world: World<'_>, e: Entity<'_>) -> bool {
    e.water_contact().map_or_else(
        || e.view().is_some_and(|v| water(world, pos(v.position))),
        |v| v.0,
    )
}
fn safe_block(id: &str) -> bool {
    matches!(
        id.split('[').next(),
        Some("alexsmobs:sand_circle" | "alexsmobs:red_sand_circle")
    )
}
fn safe(world: World<'_>, e: Entity<'_>) -> bool {
    if mobs::require().is_ok_and(|m| m.game_mode(e) == Some(1)) {
        return true;
    }
    let Some(v) = e.view() else {
        return false;
    };
    let p = pos(v.position);
    let mut state = [0];
    world.read(&[Pos { y: p.y - 1, ..p }], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|id| safe_block(&id))
}
fn sombrero(e: Entity<'_>) -> bool {
    equipment::require()
        .ok()
        .and_then(|eq| eq.living_armor(e))
        .is_some_and(|a| a[0] == SOMBRERO)
}
fn alive(e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
}
fn target(world: World<'_>, e: Entity<'_>) -> Option<(i32, [f64; 3], bool, bool)> {
    let id = mob_ai::require().ok()?.target(e)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |other| {
            let v = other.view()?;
            alive(other).then_some((id, v.position, wet(world, other), safe(world, other)))
        })
        .flatten()
}
fn choose_target(world: World<'_>, e: Entity<'_>) {
    let (Ok(ai), Ok(es), Ok(g), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mob_ai::require_goal_control(),
        e.view(),
    ) else {
        return;
    };
    if ai.target(e).is_some() {
        if target(world, e).is_some() {
            return;
        }
        ai.set_target(world, e, None);
    }
    if super::random(10) != 0 {
        return;
    }
    // NearestAttackableTargetGoal uses the monster's default 16 block follow range.
    let range = 16.;
    let best = es
        .entities_matching(
            world,
            v.position.map(|x| x - range),
            v.position.map(|x| x + range),
            e.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |other| {
                let d = dist2(v.position, other.view()?.position);
                (alive(other)
                    && sombrero(other)
                    && !safe(world, other)
                    && d <= range * range
                    && g.target_predicates(e, id) & native_target_predicate::CAN_ATTACK != 0)
                    .then_some((id, d))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = best {
        ai.set_target(world, e, Some(id));
    }
}
fn sample(p: Pos, r: i32, h: i32) -> Pos {
    let offset = |r: i32| super::random((2 * r + 1) as u64) as i32 - r;
    Pos {
        x: p.x + offset(r),
        y: p.y + offset(h),
        z: p.z + offset(r),
    }
}
fn bottom(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    let mut q = (0..11)
        .map(|_| sample(p, 10, 7))
        .find(|&q| water(world, q))?;
    while q.y > 1 && water(world, q) && world.block_solid(q) != Some(true) {
        q.y -= 1;
    }
    q.y += 1;
    for _ in 0..(1 + super::random(3)) {
        if !water(world, q) || world.block_solid(q) == Some(true) {
            break;
        }
        q.y += 1;
    }
    Some(center(q))
}
fn avoid_retarget(distance: Option<f64>, water_above: bool) -> bool {
    !water_above || distance.is_none_or(|d| d < 2.)
}
fn escape_circle(world: World<'_>, p: Pos, at: [f64; 3], circle: [f64; 3]) -> Option<[f64; 3]> {
    (0..10)
        .map(|_| sample(p, 20, 7))
        .filter(|q| {
            water(world, Pos { y: q.y + 1, ..*q }) && dist2(center(*q), circle) > dist2(at, circle)
        })
        .max_by(|a, b| dist2(center(*a), circle).total_cmp(&dist2(center(*b), circle)))
        .map(center)
}

pub(super) fn tick(world: World<'_>, e: Entity<'_>) {
    let (Ok(ai), Some(v)) = (mob_ai::require(), e.view()) else {
        return;
    };
    let mut s = State::load(e);
    if v.on_ground && !wet(world, e) {
        let jitter = || super::random(1 << 24) as f64 / (1 << 24) as f64 * 0.4 - 0.2;
        e.change(&abi::EntityChange {
            mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_ON_GROUND,
            motion: [
                v.motion[0] + jitter(),
                v.motion[1] + 0.5,
                v.motion[2] + jitter(),
            ],
            yaw: super::random(36000) as f32 / 100.,
            on_ground: false,
            ..Default::default()
        });
    }
    if s.cooldown > 0 {
        ai.set_target(world, e, None);
    } else {
        choose_target(world, e);
    }
    if s.animation == Animation::Point {
        ai.stop(e);
        e.change(&abi::EntityChange {
            mask: abi::SET_MOTION | abi::SET_BODY_YAW,
            motion: [0., v.motion[1], 0.],
            body_yaw: v.head_yaw,
            ..Default::default()
        });
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            e,
            match s.animation {
                Animation::None => "",
                Animation::Point => "point",
                Animation::Attack => "attack",
            },
            "",
        );
    }
    s.advance();
    s.save(e);
}
pub(super) fn travel(e: Entity<'_>) -> Option<[f64; 3]> {
    (State::load(e).animation == Animation::Point).then_some([0.; 3])
}

pub fn owns(key: u64) -> bool {
    matches!(key, WATER | ATTACK | AVOID | BOTTOM)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, e: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), e.view()) else {
        return false;
    };
    let mut s = State::load(e);
    let p = pos(v.position);
    let enemy = target(world, e);
    let attack = enemy
        .is_some_and(|(_, _, wet, _)| wet && (s.cooldown == 0 || s.animation == Animation::Point));
    if key == ATTACK {
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => attack,
            goal_phase::TICK => {
                if let Some((id, at, _, protected)) = enemy {
                    let d = dist2(v.position, at);
                    if s.animation == Animation::Point {
                        ai.stop(e);
                        ai.look_at(e, at);
                    } else if protected {
                        if d < 36. {
                            s.point(center(pos(at)), super::random(100));
                            ai.look_at(e, at);
                            ai.stop(e);
                        } else {
                            ai.walk_to(e, at, 1.6);
                        }
                    } else {
                        let mut mid = at;
                        if let Ok(es) = entities::require() {
                            es.with_entity(world, id, |other| {
                                mid[1] += other.body().map_or(0., |b| (b.max[1] - b.min[1]) * 0.5);
                            });
                        }
                        ai.walk_to(e, mid, 1.6);
                        if d < 3.5_f64.powi(2)
                            && mob_ai::require_goal_control().is_ok_and(|g| {
                                g.target_predicates(e, id) & native_target_predicate::LINE_OF_SIGHT
                                    != 0
                            })
                        {
                            s.start(Animation::Attack);
                            if s.strike() {
                                ai.attack(world, e, id, 6.);
                            }
                        }
                    }
                    s.save(e);
                }
                false
            }
            goal_phase::STOP => {
                ai.stop(e);
                false
            }
            _ => false,
        };
    }
    if key == AVOID {
        return match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => s.avoiding(),
            goal_phase::TICK => {
                let destination = s.destinations[1];
                if avoid_retarget(
                    destination.map(|at| dist2(v.position, at)),
                    destination.is_some_and(|at| {
                        water(
                            world,
                            Pos {
                                y: pos(at).y + 1,
                                ..pos(at)
                            },
                        )
                    }),
                ) {
                    s.destinations[1] = s
                        .circle
                        .and_then(|circle| escape_circle(world, p, v.position, circle));
                }
                if let Some(at) = s.destinations[1] {
                    ai.walk_to(e, at, 1.);
                }
                s.save(e);
                false
            }
            goal_phase::STOP => {
                s.destinations[1] = None;
                s.save(e);
                ai.stop(e);
                false
            }
            _ => false,
        };
    }
    let (eligible, slot) = match key {
        WATER => (v.on_ground && !wet(world, e), 0),
        BOTTOM => (s.animation == Animation::None, 2),
        _ => return false,
    };
    match phase {
        goal_phase::CAN_START => {
            if !eligible {
                return false;
            }
            s.destinations[slot] = match key {
                WATER => (0..10)
                    .map(|_| sample(p, 2, 2))
                    .find(|&q| water(world, q))
                    .map(center),
                BOTTOM if super::random(7) == 0 => bottom(world, p),
                _ => None,
            };
            s.save(e);
            s.destinations[slot].is_some()
        }
        goal_phase::CONTINUE => eligible && s.destinations[slot].is_some() && ai.navigating(e),
        goal_phase::START | goal_phase::TICK => {
            if let Some(at) = s.destinations[slot] {
                ai.walk_to(e, at, 1.);
            }
            false
        }
        goal_phase::STOP => {
            s.destinations[slot] = None;
            s.save(e);
            ai.stop(e);
            false
        }
        _ => false,
    }
}

fn spawn_search_bounds(body: abi::EntityBody) -> ([f64; 3], [f64; 3]) {
    (body.min.map(|x| x - 32.), body.max.map(|x| x + 32.))
}

fn spawn_position(p: Pos) -> [f64; 3] {
    [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]
}

// The release only spawns sea bears through the seasonal sombrero event.
// shortcut: the world tick exposes players but not a global living-entity
// iterator; non-player sombrero wearers can be targeted by existing bears.
pub(super) fn tick_spawner(world: World<'_>) {
    if !super::config::seasons().april_fools {
        return;
    }
    let (Ok(es), Ok(m), Ok(ai)) = (entities::require(), mobs::require(), mob_ai::require()) else {
        return;
    };
    for id in es.players(world) {
        es.with_entity(world, id, |e| {
            if !alive(e)
                || !sombrero(e)
                || !wet(world, e)
                || safe(world, e)
                || super::random(245) != 0
            {
                return;
            }
            let (Some(v), Some(body)) = (e.view(), e.body()) else {
                return;
            };
            let (min, max) = spawn_search_bounds(body);
            let mut found = false;
            for other in es.entities_matching(
                world,
                min,
                max,
                id,
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                es.with_entity(world, other, |bear| {
                    if m.kind(bear) == Some(KIND) && alive(bear) {
                        found = true;
                        ai.set_target(world, bear, Some(id));
                    }
                });
            }
            if found {
                return;
            }
            let p = pos(v.position);
            let offset =
                || (10 + super::random(22) as i32) * if super::random(2) == 0 { -1 } else { 1 };
            let mut site = None;
            for _ in 0..15 {
                let q = Pos {
                    x: p.x + offset(),
                    z: p.z + offset(),
                    ..p
                };
                if water(world, q) {
                    site = Some(spawn_position(q));
                }
            }
            if let Some(at) = site
                && es.mob_spawn_clear(world, KIND, at)
                && let Some(bear) = m.spawn(world, KIND, at)
            {
                es.with_entity(world, bear, |bear| {
                    bear.change(&abi::EntityChange {
                        mask: abi::SET_YAW,
                        yaw: super::random(36000) as f32 / 100.,
                        ..Default::default()
                    });
                    ai.set_target(world, bear, Some(id));
                });
            }
        });
    }
}

fn death(_: World<'_>, e: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(e, "alexsmobs:entities/sea_bear");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    equipment::require()?.require_living_armor()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cod",
            attributes: &[
                ("minecraft:max_health", 200.),
                ("minecraft:attack_damage", 8.),
                ("minecraft:movement_speed", 0.325),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    // shortcut: the carrier supports immovable geometry, not conditional collision with safe entities.
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [2.4, 1.99, 1.6915], true, "")?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(WATER, 1), (ATTACK, 2), (AVOID, 3), (BOTTOM, 4)] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::MOVE,
            },
        )?;
    }
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:grizzly_bear_idle",
        "alexsmobs:grizzly_bear_hurt",
        "alexsmobs:grizzly_bear_die",
        "",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn avoidance_retries_missing_reached_or_dry_destinations() {
        assert!(avoid_retarget(None, false));
        assert!(avoid_retarget(Some(1.99), true));
        assert!(avoid_retarget(Some(10.), false));
        assert!(!avoid_retarget(Some(2.), true));
    }
    #[test]
    fn sombrero_search_inflates_wearer_box_and_spawns_at_water_block_base() {
        let body = abi::EntityBody {
            min: [1., 2., 3.],
            max: [2., 4., 4.],
            ..Default::default()
        };
        assert_eq!(
            spawn_search_bounds(body),
            ([-31., -30., -29.], [34., 36., 36.])
        );
        assert_eq!(spawn_position(Pos { x: -3, y: 64, z: 2 }), [-2.5, 64., 2.5]);
    }
    #[test]
    fn strike_cadence_and_duration() {
        let mut s = State::default();
        s.start(Animation::Attack);
        let hits = (0..17)
            .filter(|_| {
                let hit = s.strike();
                s.advance();
                hit
            })
            .count();
        assert_eq!(hits, 4);
        assert_eq!(s.animation, Animation::None);
    }
    #[test]
    fn circle_point_then_avoid_until_cooldown_expires() {
        for roll in [0, 99] {
            let mut s = State::default();
            s.point([1., 2., 3.], roll);
            assert_eq!(s.cooldown, 100 + roll as u16);
            for _ in 0..25 {
                assert!(!s.avoiding());
                s.advance();
            }
            assert!(s.avoiding());
            for _ in 25..100 + roll {
                s.advance();
            }
            assert!(!s.avoiding());
            assert_eq!(s.cooldown, 0);
        }
    }
    #[test]
    fn both_circle_blocks_protect() {
        assert!(safe_block("alexsmobs:sand_circle"));
        assert!(safe_block("alexsmobs:red_sand_circle[waterlogged=true]"));
        assert!(!safe_block("minecraft:sand"));
    }
}
