//! Alligator snapping turtle from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:alligator_snapping_turtle";
pub const MELEE: u64 = 63021;
pub const WATER: u64 = 63022;
pub const WANDER: u64 = 63023;
pub const LOOK: u64 = 63024;
const BREED: &str = "alexsmobs:alligator_snapping_turtle_breedables";

#[derive(Debug, Serialize, Deserialize)]
struct State {
    moss: u8,
    moss_time: u32,
    scale: f32,
    waiting: bool,
    wait: u16,
    until_wait: i32,
    mouth: u8,
    attack: u8,
    bite: u8,
    lunge: bool,
    attacking: bool,
    chase: i32,
    last_hit: Option<i32>,
    destination: Option<[f64; 3]>,
    #[serde(default)]
    water_destination: Option<[f64; 3]>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            moss: random(6) as u8,
            moss_time: 0,
            scale: 0.8 + random(10000) as f32 / 50000.,
            waiting: false,
            wait: 0,
            until_wait: 0,
            mouth: 0,
            attack: 0,
            bite: 0,
            lunge: false,
            attacking: false,
            chase: 0,
            last_hit: None,
            destination: None,
            water_destination: None,
        }
    }
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        mobs::require()
            .ok()
            .and_then(|m| m.state(mob))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        mobs::require().is_ok_and(|m| serde_json::to_vec(self).is_ok_and(|b| m.set_state(mob, &b)))
    }
    fn progress(&mut self) -> bool {
        self.attack = progress(self.attack, self.lunge);
        self.mouth = progress(self.mouth, self.waiting || (self.attacking && !self.lunge));
        if self.attack > 4 {
            self.bite = 5;
        }
        self.bite = self.bite.saturating_sub(1);
        if self.chase < 0 {
            self.chase += 1;
        }
        self.attack == 4
    }
    fn ambush(&mut self, wet: bool, target: bool) {
        if self.waiting {
            self.wait += 1;
            self.until_wait = 1500;
            if self.wait > 1500 || target {
                self.waiting = false;
            }
        } else {
            self.until_wait = self.until_wait.saturating_sub(1);
            self.wait = 0;
        }
        if !target && self.until_wait <= 0 && wet {
            self.waiting = true;
        }
        self.moss_time = self.moss_time.saturating_add(1);
        if wet && self.moss_time > 12000 {
            self.moss_time = 0;
            self.moss = (self.moss + 1).min(10);
        }
    }
}
fn progress(value: u8, active: bool) -> u8 {
    if active {
        (value + 1).min(5)
    } else {
        value.saturating_sub(1)
    }
}
fn scute(moss: u8, roll: u64) -> bool {
    roll < u64::from(moss) * 5
}
fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn air(world: World<'_>, p: Pos) -> bool {
    let mut state = [0];
    world.read(&[p], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|id| {
                matches!(
                    id.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
}

fn bottom_destination(
    mut p: Pos,
    air: impl Fn(Pos) -> bool,
    water: impl Fn(Pos) -> bool,
    dry: impl Fn(Pos) -> bool,
    occludes: impl Fn(Pos) -> bool,
) -> Option<[f64; 3]> {
    while p.y > 1 && (air(p) || water(p)) {
        p.y -= 1;
    }
    (water(Pos { y: p.y + 1, ..p }) && dry(p) && occludes(p)).then_some([
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ])
}
fn visible(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(a), Some(b)) = (mob.view(), target.view()) else {
        return false;
    };
    let mut from = a.position;
    from[1] += mob.eye_height().unwrap_or(0.55);
    let mut to = b.position;
    to[1] += target.eye_height().unwrap_or(0.);
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}
fn eligible(target: Entity<'_>) -> bool {
    let Ok(m) = mobs::require() else { return false };
    m.kind(target) != Some(KIND)
        && target.flags() & entities::ENTITY_ALIVE != 0
        && target.registry_id() != "minecraft:armor_stand"
        && !matches!(m.game_mode(target), Some(1 | 3))
        && target.is_attackable() == Some(true)
}
fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let id = mob_ai::require().ok()?.target(mob)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            eligible(e)
                .then(|| e.view().map(|v| (id, v.position)))
                .flatten()
        })
        .flatten()
}
fn acquire(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(ai), Ok(es), Some(body), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mob.body(),
        mob.view(),
    ) else {
        return;
    };
    if s.chase < 0 {
        ai.set_target(world, mob, None);
        return;
    }
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
    {
        s.last_hit = Some(hit);
        if es.with_entity(world, id, eligible).unwrap_or(false) {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if target(world, mob).is_some() || random(2) != 0 {
        return;
    }
    ai.set_target(world, mob, None);
    let inflate = [0.5, 2., 0.5];
    let min = std::array::from_fn(|i| body.min[i] - inflate[i]);
    let max = std::array::from_fn(|i| body.max[i] + inflate[i]);
    let candidate = es
        .entities_in(world, min, max, mob.id())
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                eligible(e)
                    .then(|| {
                        let at = e.view()?.position;
                        (ai.navigation_reaches(mob, at, 1.5) == Some(true))
                            .then(|| (id, items::distance(v.position, at)))
                    })
                    .flatten()
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = candidate {
        ai.set_target(world, mob, Some(id));
    }
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, mob_ai::native_goal_kind::LOOK_AROUND, 5, 1., "");
    }
    mob.set_step_height(1.);
    let wet = mob
        .water_contact()
        .map_or_else(|| water(world, pos(v.position)), |(wet, _, _)| wet);
    // The source clears the attacker during the entire chase cooldown.
    if s.chase < 0
        && let Some((_, stamp)) = ai.last_hurt_by(mob)
    {
        s.last_hit = Some(stamp);
    }
    let hit = s.progress();
    acquire(world, mob, &mut s);
    let target = if s.chase >= 0 {
        target(world, mob)
    } else {
        None
    };
    s.ambush(wet, target.is_some());
    if let Some((id, at)) = target {
        let distance = items::distance(v.position, at);
        let sight = es
            .with_entity(world, id, |e| visible(world, mob, e))
            .unwrap_or(false);
        if hit && distance < 2.3 && sight {
            let damage = if m.age(mob).is_some_and(|age| age < 0) {
                1.
            } else {
                mobs::require_lifecycle()
                    .ok()
                    .and_then(|l| l.attribute_base(mob, "minecraft:attack_damage"))
                    .unwrap_or(4.) as f32
            };
            es.with_entity(world, id, |e| {
                e.hurt_by(mob.id(), "minecraft:mob_attack", damage)
            });
        }
        if s.bite == 0 {
            s.waiting = false;
            s.chase += 1;
            s.attacking = true;
            ai.look_at(mob, at);
            let yaw = (-(at[0] - v.position[0]).atan2(at[2] - v.position[2])).to_degrees() as f32;
            mob.change(&abi::EntityChange {
                mask: abi::SET_BODY_YAW,
                body_yaw: yaw,
                ..Default::default()
            });
            if s.mouth > 4 && sight && distance < 2.3 {
                s.lunge = true;
            }
            let limit = es
                .with_entity(world, id, |e| {
                    if e.registry_id() == "minecraft:player" {
                        5.
                    } else {
                        10.
                    }
                })
                .unwrap_or(10.);
            if s.chase > 40 && distance > limit {
                s.chase = -50;
                if let Some((_, stamp)) = ai.last_hurt_by(mob) {
                    s.last_hit = Some(stamp);
                }
                ai.set_target(world, mob, None);
            }
        } else {
            s.attacking = false;
            s.lunge = false;
        }
    } else {
        s.attacking = false;
        s.lunge = false;
    }
    if s.waiting {
        ai.stop(mob);
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.lunge {
                "snap"
            } else if s.waiting || s.attacking {
                "open_mouth"
            } else {
                ""
            },
            &format!("moss_{}", s.moss),
        );
    }
    s.save(mob);
}
pub(super) fn travel_input(mob: Entity<'_>) -> Option<[f64; 3]> {
    State::load(mob).waiting.then_some([0.; 3])
}
fn destination(world: World<'_>, at: Pos, wet: bool, seek: bool) -> Option<[f64; 3]> {
    let mut found = None;
    for _ in 0..15 {
        let range = if wet || seek { 10 } else { 20 };
        let mut p = Pos {
            x: at.x + random(range) as i32 - range as i32 / 2,
            y: at.y + 3,
            z: at.z + random(range) as i32 - range as i32 / 2,
        };
        if wet {
            if let Some(at) = bottom_destination(
                p,
                |p| air(world, p),
                |p| water(world, p),
                |p| world.fluid_id(p).as_deref() == Some("minecraft:empty"),
                |p| world.block_can_occlude(p) == Some(true),
            ) {
                found = Some(at);
            }
        } else {
            while p.y > 1 && air(world, p) {
                p.y -= 1;
            }
            if seek && water(world, p) {
                found = Some([p.x as f64, p.y as f64, p.z as f64]);
            } else if !seek && world.block_solid(p) == Some(true) {
                found = Some([p.x as f64 + 0.5, p.y as f64 + 1., p.z as f64 + 0.5]);
            }
        }
    }
    found
}
pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | WATER | WANDER | LOOK)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let block_wet = water(world, pos(v.position));
    let wet = mob.water_contact().map_or(block_wet, |(wet, _, _)| wet);
    match key {
        MELEE => {
            let current = target(world, mob).filter(|_| s.chase >= 0);
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => current.is_some(),
                goal_phase::TICK => {
                    if let Some((_, at)) = current {
                        ai.look_at(mob, at);
                        if items::distance(v.position, at) < 2.3 {
                            ai.stop(mob);
                        } else {
                            ai.walk_to(mob, at, 1.3);
                        }
                    }
                    false
                }
                goal_phase::STOP => {
                    ai.stop(mob);
                    false
                }
                _ => false,
            }
        }
        WATER | WANDER => match phase {
            goal_phase::CAN_START => {
                if key == WATER {
                    if block_wet
                        || !v.on_ground
                        || (target(world, mob).is_none() && random(30) != 0)
                    {
                        return false;
                    }
                } else if s.waiting
                    || mobs::require().is_ok_and(|m| !m.passengers(mob).is_empty())
                    || random(if wet { 120 } else { 150 }) != 0
                {
                    return false;
                }
                let at = destination(world, pos(v.position), key != WATER && wet, key == WATER);
                if key == WATER {
                    s.water_destination = at;
                } else {
                    s.destination = at;
                }
                at.is_some() && s.save(mob)
            }
            goal_phase::CONTINUE => {
                (if key == WATER {
                    s.water_destination
                } else {
                    s.destination
                })
                .is_some()
                    && ai.navigating(mob)
                    && if key == WATER { !block_wet } else { !s.waiting }
            }
            goal_phase::START | goal_phase::TICK => {
                if let Some(at) = if key == WATER {
                    s.water_destination
                } else {
                    s.destination
                } {
                    ai.walk_to(mob, at, 1.);
                }
                false
            }
            goal_phase::STOP => {
                if key == WATER {
                    s.water_destination = None;
                } else {
                    s.destination = None;
                }
                s.save(mob);
                ai.stop(mob);
                false
            }
            _ => false,
        },
        LOOK => {
            let player = items::nearest(world, mob, 6., |e| e.registry_id() == "minecraft:player");
            match phase {
                goal_phase::CAN_START | goal_phase::CONTINUE => player.is_some(),
                goal_phase::TICK => {
                    if let Some((_, at)) = player {
                        ai.look_at(mob, at);
                    }
                    false
                }
                _ => false,
            }
        }
        _ => false,
    }
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(raw) = click.stack.read() else {
        return UseResult::Pass;
    };
    let Some(item) = items::item(&raw) else {
        return UseResult::Pass;
    };
    if items::tagged(BREED, &item) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    if item != "minecraft:shears" {
        return if m.is_breeding_food(mob, &item) {
            UseResult::Fail
        } else {
            UseResult::Pass
        };
    }
    let mut s = State::load(mob);
    if s.moss == 0 || mob.flags() & entities::ENTITY_ALIVE == 0 {
        return UseResult::Pass;
    }
    let (Ok(stacks), Some(v)) = (stacks::require(), mob.view()) else {
        return UseResult::Fail;
    };
    let id = if scute(s.moss, random(100)) {
        "alexsmobs:spiked_scute"
    } else {
        "minecraft:seagrass"
    };
    let Ok(bytes) = fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(id.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ])) else {
        return UseResult::Fail;
    };
    let old = s.moss;
    s.moss = 0;
    if !s.save(mob) {
        return UseResult::Fail;
    }
    if stacks
        .spawn(click.world, v.position, [0.; 3], &bytes)
        .is_none()
    {
        s.moss = old;
        s.save(mob);
        return UseResult::Fail;
    }
    if !click.creative
        && let Some(worn) = stacks.damage(&raw, 1)
    {
        if worn.is_empty() {
            click.stack.shrink(1);
        } else {
            click.stack.write(&worn);
        }
    }
    super::desert::mob_sound(click.world, mob, "minecraft:entity.sheep.shear", 1.);
    if let Ok(e) = effects::require() {
        e.emit_game_event(
            click.world,
            "minecraft:entity_interact",
            v.position,
            Some(mob.id()),
        );
    }
    UseResult::Success
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // The SDK has no dimension sea-level accessor; overworld swamp sea level is 63.
    let floor = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut state = [0];
    check.position.y < 67
        && world.read(&[floor], &mut state)
        && c.describe_state(state[0]).is_some_and(|id| {
            t.contains(
                "block",
                "alexsmobs:alligator_snapping_turtle_spawns",
                id.split('[').next().unwrap_or(&id),
            )
        })
}
// EntityAlligatorSnappingTurtle.java:368–382.
fn water_motion(motion: [f64; 3], jumping: bool) -> [f64; 3] {
    let mut motion = motion.map(|v| v * if jumping { 1. } else { 0.4 });
    motion[1] += if jumping { 0.72 } else { -0.08 };
    motion
}

pub(super) fn travel(mob: Entity<'_>, input: [f64; 3]) -> bool {
    let Ok(physics) = mobs::require_physics() else {
        return false;
    };
    if !mob.water_contact().is_some_and(|(wet, _, _)| wet) {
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
        mob.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion: water_motion(view.motion, state.jumping),
            ..Default::default()
        });
    }
    true
}

#[test]
fn water_travel_uses_jump_state_instead_of_collision() {
    assert_eq!(water_motion([1., 0., -1.], false), [0.4, -0.08, -0.4]);
    assert_eq!(water_motion([1., 0., -1.], true), [1., 0.72, -1.]);
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    mobs::require_presentation()?;
    mobs::require_lifecycle()?;
    stacks::require()?.require_damage()?;
    tags::require()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:turtle",
            attributes: &[
                ("minecraft:max_health", 18.),
                ("minecraft:knockback_resistance", 0.7),
                ("minecraft:armor", 8.),
                ("minecraft:follow_range", 16.),
                ("minecraft:attack_damage", 4.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
            ],
        },
    )?;
    m.add_spawn(reg, &Spawn {
        kind: KIND, biomes: "minecraft:swamp|biomesoplenty:tundra_bog|terralith:ice_marsh|terralith:orchid_swamp",
        category: SpawnCategory::Creature, weight: 20, min_count: 1, max_count: 2,
        location: SpawnLocation::OnGround, carrier_rules: false,
    }, super::spawn_rule)?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.25, 0.65, 0.5525],
        false,
        "",
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:alligator_snapping_turtle_idle",
        "alexsmobs:alligator_snapping_turtle_hurt",
        "alexsmobs:alligator_snapping_turtle_hurt",
        "",
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (MELEE, 1, goal_control::MOVE | goal_control::LOOK),
        (WATER, 2, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 3, goal_control::MOVE),
        (LOOK, 6, goal_control::LOOK),
    ] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls,
            },
        )?;
    }
    m.add_breeding_goal(reg, KIND, 3, 1.)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bottom_feeder_motion_has_drag_and_climbing_branches() {
        assert_eq!(water_motion([0., 0., 0.], false), [0., -0.08, 0.]);
        assert_eq!(water_motion([0.5, 0., -0.5], false), [0.2, -0.08, -0.2]);
        assert_eq!(water_motion([0.5, 0., -0.5], true), [0.5, 0.72, -0.5]);
    }
    #[test]
    fn bottom_feeder_aims_at_dry_occluding_floor_center() {
        let start = Pos { x: -3, y: 70, z: 4 };
        let air = |p: Pos| p.y >= 68;
        let water = |p: Pos| (64..68).contains(&p.y);
        let dry = |p: Pos| p.y == 63;
        assert_eq!(
            bottom_destination(start, air, water, dry, |p| p.y == 63),
            Some([-2.5, 63.5, 4.5])
        );
        assert_eq!(bottom_destination(start, air, water, dry, |_| false), None);
        assert_eq!(
            bottom_destination(start, air, water, |_| false, |_| true),
            None
        );
        assert_eq!(
            bottom_destination(start, air, water, dry, |p| p.y == 63 && p.x == 0),
            None
        );
    }
    #[test]
    fn ambush_and_moss_use_release_intervals() {
        let mut s = State {
            moss: 9,
            moss_time: 11999,
            ..State::default()
        };
        s.ambush(true, false);
        assert!(s.waiting);
        assert_eq!(s.moss, 9);
        s.ambush(true, false);
        assert_eq!(s.moss, 10);
        assert_eq!(s.moss_time, 0);
        s.wait = 1500;
        s.ambush(true, false);
        assert!(!s.waiting);
        assert_eq!(s.until_wait, 1500);
        s.until_wait = 1;
        s.ambush(true, false);
        assert!(s.waiting);
        s.ambush(true, true);
        assert!(!s.waiting);
    }
    #[test]
    fn snap_progress_and_bite_cooldown() {
        let mut s = State {
            attacking: true,
            ..State::default()
        };
        for _ in 0..5 {
            assert!(!s.progress());
        }
        assert_eq!(s.mouth, 5);
        s.lunge = true;
        for _ in 0..3 {
            assert!(!s.progress());
        }
        assert!(s.progress());
        assert!(!s.progress());
        assert_eq!(s.bite, 4);
        s.lunge = false;
        assert!(s.progress()); // source also tests progress 4 on the retreat
        assert_eq!(s.bite, 3);
        s.chase = -50;
        for _ in 0..50 {
            s.progress();
        }
        assert_eq!(s.chase, 0);
    }
    #[test]
    fn shearing_chance_and_saved_moss() {
        assert!(!scute(0, 0));
        assert!(scute(1, 4));
        assert!(!scute(1, 5));
        assert!(scute(10, 49));
        assert!(!scute(10, 50));
        let s = State {
            moss: 7,
            wait: 25,
            ..State::default()
        };
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.moss, 7);
        assert_eq!(restored.wait, 25);
        assert!((0.8..1.).contains(&restored.scale));
    }
}
