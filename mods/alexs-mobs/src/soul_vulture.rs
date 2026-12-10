//! Soul vulture behaviour from EntitySoulVulture (Alex's Mobs 1.22.9).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityBody, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:soul_vulture";
pub const TARGET: u64 = 63001;
const HEART: &str = "alexsmobs:entities/soul_vulture_heart";
const ATTRIBUTES: &[(&str, f64)] = &[
    ("minecraft:max_health", 12.),
    ("minecraft:follow_range", 18.),
    ("minecraft:attack_damage", 4.),
    ("minecraft:movement_speed", 0.25),
];

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    effects::require()?.require_mob_sounds()?;
    entities::require()?.require_extension(EntitiesExtension::Attackable)?;
    tags::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let mobs = mobs::require().map_err(missing)?;
    // An undead carrier preserves undead combat classification. Its native goals
    // are removed; flight is driven by the released move controller below.
    mobs.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:husk",
            attributes: ATTRIBUTES,
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.9, 1.3, 1.3 * 0.85],
        false,
        "",
    )?;
    let fossil = super::config::soul_vulture_spawn_on_fossil();
    super::register_structure_or_biome_spawn(
        mobs,
        reg,
        &Spawn {
            kind: KIND,
            biomes: "minecraft:soul_sand_valley&!#forge:no_default_monsters|byg:warped_desert|incendium:weeping_valley",
            category: SpawnCategory::Monster,
            weight: 30,
            min_count: if fossil { 1 } else { 2 },
            max_count: if fossil { 1 } else { 3 },
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        fossil.then_some("minecraft:nether_fossil"),
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: KIND,
            key: TARGET,
            priority: 1,
            controls: goal_control::TARGET,
        },
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    mobs.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:soul_vulture_idle",
        "alexsmobs:soul_vulture_hurt",
        "alexsmobs:soul_vulture_hurt",
        "minecraft:entity.skeleton.step",
    )
}

pub fn immune(damage: &str) -> bool {
    matches!(
        damage,
        "minecraft:fall"
            | "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
    )
}

fn block_at(world: World<'_>, pos: Pos) -> Option<String> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    content::require()
        .ok()?
        .describe_state(state[0])
        .map(|s| s.split('[').next().unwrap_or(&s).to_owned())
}

fn tagged(block: &str, tag: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains("block", tag, block))
}

fn empty(world: World<'_>, pos: Pos) -> bool {
    block_at(world, pos).is_some_and(|s| {
        matches!(
            s.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    })
}

fn above(p: Pos, dy: i32) -> Pos {
    Pos { y: p.y + dy, ..p }
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let floor = above(check.position, -1);
    block_at(world, floor).is_some_and(|b| tagged(&b, "alexsmobs:soul_vulture_spawns"))
        && world.face_sturdy(floor, 1)
}

fn perch(world: World<'_>, p: Pos) -> bool {
    block_at(world, p).is_some_and(|b| tagged(&b, "alexsmobs:soul_vulture_perches"))
        && empty(world, above(p, 1))
        && empty(world, above(p, 2))
}

fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}

fn center(p: Pos, y: f64) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + y,
        f64::from(p.z) + 0.5,
    ]
}

fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}

fn offset(p: Pos, dx: i32, dy: i32, dz: i32) -> Pos {
    Pos {
        x: p.x + dx,
        y: p.y + dy,
        z: p.z + dz,
    }
}

fn find_perch(world: World<'_>, at: Pos) -> Option<Pos> {
    let below = above(at, -1);
    if perch(world, below) {
        return Some(below);
    }
    let mut found = None;
    for _ in 0..15 {
        let mut p = offset(
            at,
            super::random(14) as i32 - 7,
            3,
            super::random(14) as i32 - 7,
        );
        while p.y > 1 && empty(world, p) {
            p.y -= 1;
        }
        if perch(world, p) {
            found = Some(p);
        }
    }
    found
}

fn unit() -> f64 {
    super::random(1 << 24) as f64 / (1 << 24) as f64
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    soul: u8,
    flying: bool,
    perch: Option<[i32; 3]>,
    landing: u16,
    search: u16,
    tackle: u16,
    circle: u16,
    speed: f64,
    radius: f64,
    y_level: u8,
    clockwise: bool,
    wander: Option<[i32; 3]>,
    target: Option<(i32, [u8; 16])>,
    last_hit: i32,
    unseen: u8,
}

impl Default for State {
    fn default() -> Self {
        Self {
            soul: 0,
            flying: false,
            perch: None,
            landing: 0,
            search: 0,
            tackle: 0,
            circle: 0,
            speed: 1.,
            radius: 5.,
            y_level: 1,
            clockwise: false,
            wander: None,
            target: None,
            last_hit: -1,
            unseen: 0,
        }
    }
}

fn array(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}
fn block([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}

impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) {
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b);
        }
    }

    fn begin_circle(&mut self) {
        self.circle = 0;
        self.speed = 0.8 + unit() * 0.4;
        self.radius = 5. + unit() * 5.;
        self.y_level = super::random(3) as u8;
        self.clockwise = super::random(2) == 0;
    }

    fn steal_soul(&mut self, accepted: bool, health: f32, max: f32, damage: f32) -> bool {
        if accepted && health < max - damage && self.soul < 5 {
            self.soul += 1;
            true
        } else {
            false
        }
    }

    fn has_heart(&self) -> bool {
        self.soul > 2
    }
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if State::load(mob).has_heart()
        && let Ok(loot) = mobs::require_loot()
    {
        loot.select_default(mob, HEART);
    }
}

fn valid(m: mobs::Mobs, hunter: Entity<'_>, target: Entity<'_>) -> bool {
    target.is_attackable() == Some(true)
        && target.id() != hunter.id()
        && target.flags() & entities::ENTITY_ALIVE != 0
        && !matches!(m.game_mode(target), Some(1 | 3))
        && !m.allied(hunter, target)
}

fn priority(kind: &str) -> Option<usize> {
    match kind {
        "minecraft:player" => Some(0),
        "minecraft:piglin" | "minecraft:piglin_brute" => Some(1),
        "minecraft:villager" | "minecraft:wandering_trader" => Some(2),
        _ => None,
    }
}

fn eye(e: Entity<'_>) -> Option<[f64; 3]> {
    let mut p = e.view()?.position;
    p[1] += e.eye_height()?;
    Some(p)
}

fn visible(world: World<'_>, hunter: Entity<'_>, to: [f64; 3]) -> bool {
    eye(hunter)
        .and_then(|from| world.raycast(from, to, Some(hunter.id())))
        .is_some_and(|(block, _)| block.is_none())
}

fn choose_target(world: World<'_>, mob: Entity<'_>, state: &mut State) {
    let (Ok(m), Ok(e), Ok(ai), Some(view)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(18.);
    let mut selected = None;
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && hit != state.last_hit
        && mob.age().is_some_and(|age| age.saturating_sub(hit) <= 100)
    {
        state.last_hit = hit;
        selected = e
            .with_entity(world, id, |target| {
                (valid(m, mob, target) && m.kind(target) != Some(KIND))
                    .then(|| m.uuid(target).map(|uuid| (id, uuid)))
                    .flatten()
            })
            .flatten();
    }
    if selected.is_none()
        && let Some((id, uuid)) = state.target
    {
        let retained = e
            .with_entity(world, id, |target| {
                if !valid(m, mob, target) || m.uuid(target) != Some(uuid) {
                    return false;
                }
                let Some(p) = target.view().map(|v| v.position) else {
                    return false;
                };
                if dist2(p, view.position) > range * range {
                    return false;
                }
                if eye(target).is_some_and(|p| visible(world, mob, p)) {
                    state.unseen = 0;
                } else {
                    state.unseen = state.unseen.saturating_add(1);
                }
                state.unseen <= 60
            })
            .unwrap_or(false);
        if retained {
            return;
        }
    }
    if selected.is_none() {
        let rolls = [
            super::random(10) == 0,
            super::random(10) == 0,
            super::random(10) == 0,
        ];
        if rolls.into_iter().any(|r| r) {
            let [x, y, z] = view.position;
            let mut best = (usize::MAX, range * range);
            for id in e.entities_matching(
                world,
                [x - range, y - range, z - range],
                [x + range, y + range, z + range],
                mob.id(),
                moddedmc_api::entities::ENTITY_HANGING
                    | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
            ) {
                let Some(Some((p, d, uuid))) = e.with_entity(world, id, |target| {
                    let p = priority(target.registry_id())?;
                    if !rolls[p] || !valid(m, mob, target) || !visible(world, mob, eye(target)?) {
                        return None;
                    }
                    Some((
                        p,
                        dist2(view.position, target.view()?.position),
                        m.uuid(target)?,
                    ))
                }) else {
                    continue;
                };
                if d <= range * range && (p < best.0 || p == best.0 && d < best.1) {
                    best = (p, d);
                    selected = Some((id, uuid));
                }
            }
        }
    }
    state.target = selected;
    state.unseen = 0;
    ai.set_target(world, mob, selected.map(|(id, _)| id));
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    if phase == goal_phase::TICK {
        let mut s = State::load(mob);
        choose_target(world, mob, &mut s);
        s.save(mob);
    }
    matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE)
}

fn intersects(a: EntityBody, b: EntityBody) -> bool {
    (0..3).all(|i| a.max[i] + 0.3_f32 as f64 > b.min[i] && a.min[i] - (0.3_f32 as f64) < b.max[i])
}

fn flight_change(
    position: [f64; 3],
    motion: [f64; 3],
    target: [f64; 3],
    speed: f64,
) -> EntityChange {
    let length = dist2(target, position).sqrt();
    // EntitySoulVulture.java:433–445: arriving halves motion without turning.
    if length < 0.3 {
        return EntityChange {
            mask: entities::SET_MOTION,
            motion: motion.map(|v| v * 0.5),
            ..Default::default()
        };
    }
    let next_motion =
        std::array::from_fn(|i| motion[i] + (target[i] - position[i]) * speed * 0.05 / length);
    let yaw = -next_motion[0].atan2(next_motion[2]).to_degrees() as f32;
    EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion: next_motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    }
}

fn steer(mob: Entity<'_>, target: [f64; 3], speed: f64) {
    if let Some(view) = mob.view() {
        mob.change(&flight_change(view.position, view.motion, target, speed));
    }
}

fn wander(world: World<'_>, mob: Entity<'_>, view: entities::EntityView) -> Option<Pos> {
    let radius = -0.75 * (0.7 * 6.) * 3. - super::random(10) as f64;
    let angle = f64::from(view.body_yaw).to_radians()
        + f64::from(3.15_f32)
        + unit() * if super::random(2) == 0 { 1. } else { -1. };
    let mut p = Pos {
        x: (view.position[0] + radius * (std::f64::consts::PI + angle).sin()) as i32,
        y: view.position[1] as i32,
        z: (view.position[2] + radius * angle.cos()) as i32,
    };
    while p.y > 2 && empty(world, p) {
        p.y -= 1;
    }
    p.y += if view.position[1] - f64::from(p.y) > 16. {
        4
    } else {
        5 + super::random(5) as i32
    };
    let target = center(p, 0.5);
    (dist2(view.position, target) > 6. && visible(world, mob, target)).then_some(p)
}

fn circle_position(p: Pos, s: &State) -> Pos {
    let angle = (f64::from(s.circle) * if s.clockwise { -3. } else { 3. }).to_radians();
    Pos {
        x: (f64::from(p.x) + s.radius * angle.sin()) as i32,
        y: p.y + 1 + i32::from(s.y_level),
        z: (f64::from(p.z) + s.radius * angle.cos()) as i32,
    }
}
fn needs_wander_target(distance: Option<f64>, horizontal_collision: bool) -> bool {
    horizontal_collision || distance.is_none_or(|d| d < 2.5)
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(e), Ok(ai), Some(view)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    let target = s.target.and_then(|(id, uuid)| {
        e.with_entity(world, id, |target| {
            if !valid(m, mob, target) || m.uuid(target) != Some(uuid) {
                return None;
            }
            Some((id, target.view()?.position, eye(target)?, target.body()?))
        })
        .flatten()
    });
    s.search = s.search.saturating_sub(1);
    if let Some((_, p, _, _)) = target {
        s.perch = Some(array(above(pos(p), 7)));
    } else if s.perch.is_some_and(|p| !perch(world, block(p))) {
        s.perch = None;
    }
    if s.perch.is_none() && s.search == 0 {
        s.search = 20 + super::random(20) as u16;
        s.perch = find_perch(world, pos(view.position)).map(array);
    }
    if !s.flying && (s.landing == 0 || target.is_some()) {
        s.flying = true;
        s.begin_circle();
    }
    if s.landing > 0 && s.flying && view.on_ground && target.is_none() {
        s.flying = false;
    }
    s.landing = s.landing.saturating_sub(1);
    s.tackle = s.tackle.saturating_sub(1);

    let mut tackling = false;
    if let Some((id, _, eyes, body)) = target
        && s.tackle == 0
    {
        tackling = true;
        s.flying = true;
        s.circle = 0;
        s.wander = None;
        steer(mob, eyes, 2.);
        if mob.body().is_some_and(|b| intersects(b, body)) {
            s.tackle = 100 + super::random(200) as u16;
            let damage = mob.attribute_value("minecraft:attack_damage").unwrap_or(4.) as f32;
            let accepted = ai.attack(world, mob, id, damage);
            if let Some((h, max)) = m.health(mob)
                && s.steal_soul(accepted, h, max, damage)
            {
                m.heal(mob, damage);
                if let Ok(fx) = effects::require() {
                    fx.particles(
                        world,
                        "minecraft:soul",
                        view.position,
                        [0.45, 0.65, 0.45],
                        0.02,
                        6 + super::random(3) as u32,
                    );
                }
            }
            s.begin_circle();
            tackling = false;
        }
    } else if s.flying {
        if let Some(p) = s.perch.map(block) {
            s.wander = None;
            s.circle = s.circle.saturating_add(1);
            let speed = s.speed * if target.is_some() { 1.55 } else { 1. };
            if s.circle > 360 {
                let at = center(p, 1.1);
                steer(mob, at, speed);
                if view.on_ground || dist2(view.position, at) < 1. {
                    s.flying = false;
                    s.landing = 400 + super::random(1200) as u16;
                    s.tackle = 0;
                    s.circle = 0;
                    mob.change(&EntityChange {
                        mask: entities::SET_MOTION,
                        motion: [0.; 3],
                        ..Default::default()
                    });
                }
            } else {
                let at = circle_position(p, &s);
                if empty(world, at) {
                    steer(mob, center(at, 0.5), speed);
                }
            }
        } else {
            if s.circle > 0 {
                s.circle = 0;
                s.tackle = 0;
            }
            if needs_wander_target(
                s.wander
                    .map(|p| dist2(view.position, center(block(p), 0.5))),
                mob.horizontal_collision() == Some(true),
            ) {
                s.wander = wander(world, mob, view).map(array);
            }
            if let Some(p) = s.wander {
                steer(mob, center(block(p), 0.5), 1.);
            }
        }
    } else if super::random(40) == 0 {
        // LookAtPlayerGoal and RandomLookAroundGoal on the ground.
        let [x, y, z] = view.position;
        let mut nearest = None;
        for id in e.entities_matching(
            world,
            [x - 20., y - 20., z - 20.],
            [x + 20., y + 20., z + 20.],
            mob.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        ) {
            if let Some(Some(p)) = e.with_entity(world, id, |t| {
                (t.registry_id() == "minecraft:player")
                    .then(|| eye(t))
                    .flatten()
            }) && dist2(view.position, p) < nearest.map_or(400., |n| dist2(view.position, n))
            {
                nearest = Some(p);
            }
        }
        ai.look_at(
            mob,
            nearest.unwrap_or([x + unit() * 2. - 1., y + 1., z + unit() * 2. - 1.]),
        );
    }
    m.set_no_gravity(mob, s.flying);
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if tackling {
                "tackling"
            } else if s.flying {
                "flying"
            } else {
                ""
            },
            if s.has_heart() { "soul_heart" } else { "" },
        );
    }
    if s.has_heart()
        && let Ok(fx) = effects::require()
    {
        fx.particles(
            world,
            "minecraft:soul_fire_flame",
            [view.position[0], view.position[1] + 0.35, view.position[2]],
            [0.75, 0.15, 0.75],
            0.05,
            1,
        );
    }
    s.save(mob);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wandering_retargets_after_horizontal_collision() {
        assert!(needs_wander_target(None, false));
        assert!(needs_wander_target(Some(2.4), false));
        assert!(!needs_wander_target(Some(9.), false));
        assert!(needs_wander_target(Some(9.), true));
    }

    #[test]
    fn flight_arrival_brakes_without_overwriting_facing() {
        let arriving = flight_change([0.; 3], [0.4, 0.2, -0.6], [0.25, 0., 0.], 1.);
        assert_eq!(arriving.mask, entities::SET_MOTION);
        for (actual, expected) in arriving.motion.into_iter().zip([0.2, 0.1, -0.3]) {
            assert!((actual - expected).abs() < 1e-9);
        }

        let approaching = flight_change([0.; 3], [0.; 3], [1., 0., 0.], 2.);
        assert_eq!(
            approaching.mask,
            entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW
        );
        assert!((approaching.motion[0] - 0.1).abs() < 1e-9);
        assert!((approaching.yaw + 90.).abs() < 1e-5);
        assert!((approaching.body_yaw + 90.).abs() < 1e-5);
    }

    #[test]
    fn soul_requires_success_and_strict_health_deficit_and_caps_at_five() {
        let mut s = State::default();
        assert!(!s.steal_soul(false, 1., 12., 4.));
        assert!(!s.steal_soul(true, 8., 12., 4.));
        for i in 1..=5 {
            assert!(s.steal_soul(true, 7.9, 12., 4.));
            assert_eq!(s.soul, i);
            assert_eq!(s.has_heart(), i >= 3);
        }
        assert!(!s.steal_soul(true, 0., 12., 4.));
    }

    #[test]
    fn circle_and_contact_use_source_geometry() {
        let s = State {
            circle: 30,
            radius: 5.,
            ..State::default()
        };
        let p = circle_position(Pos { x: 0, y: 10, z: 0 }, &s);
        assert_eq!((p.x, p.y, p.z), (5, 12, 0));
        let a = EntityBody {
            min: [0.; 3],
            max: [1.; 3],
            ..Default::default()
        };
        let b = EntityBody {
            min: [1.29, 0., 0.],
            max: [2., 1., 1.],
            ..Default::default()
        };
        assert!(intersects(a, b));
        assert!(!intersects(
            a,
            EntityBody {
                min: [1.31, 0., 0.],
                ..b
            }
        ));
    }

    #[test]
    fn state_roundtrip_retains_soul_and_landing() {
        let s = State {
            soul: 3,
            flying: true,
            perch: Some([1, 2, 3]),
            landing: 1599,
            ..State::default()
        };
        assert_eq!(
            serde_json::from_slice::<State>(&serde_json::to_vec(&s).unwrap()).unwrap(),
            s
        );
    }
}
