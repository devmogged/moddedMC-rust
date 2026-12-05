//! Cosmic cod from Alex's Mobs 1.22.9.
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, ItemUse, ItemUseStagePhase, UseMob, UseOnBlock, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnLocation},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Mutex};

pub const KIND: &str = "alexsmobs:cosmic_cod";
pub const BUCKET: &str = "alexsmobs:cosmic_cod_bucket";
const FISH: &str = "alexsmobs:cosmic_cod";
pub const IDLE: u64 = 0x434f_4401;
pub const FOLLOW: u64 = 0x434f_4402;
const MAX_GROUP: usize = 15;
// Native spawn-group IDs are process-unique. Keep recent groups long enough
// for their synchronous spawn callbacks, even after the leader is repositioned.
static SPAWN_LEADERS: Mutex<BTreeMap<u64, [u8; 16]>> = Mutex::new(BTreeMap::new());
const RECENT_GROUPS: usize = 256;
const ATTRIBUTES: &[(&str, f64)] = &[
    ("minecraft:max_health", 4.),
    ("minecraft:movement_speed", 0.35_f32 as f64),
    ("minecraft:follow_range", 16.),
    ("minecraft:attack_damage", 2.),
];

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Circle {
    center: [f64; 3],
    time: u16,
    duration: u16,
    radius: f64,
    clockwise: bool,
}
impl Circle {
    fn new(center: [f64; 3], time: u16, duration: u16) -> Self {
        Self {
            center,
            time,
            duration,
            radius: 1. + unit(),
            clockwise: random(2) == 0,
        }
    }
    fn target(self, vertical: i32) -> [f64; 3] {
        let progress = 1. - f64::from(self.time) / f64::from(self.duration);
        let angle =
            (10. * f64::from(self.time) * if self.clockwise { -1. } else { 1. }).to_radians();
        let radius = self.radius * progress + 0.75;
        [
            self.center[0] + radius * angle.sin(),
            (self.center[1] + f64::from(vertical)).max(-62.),
            self.center[2] + radius * progress * angle.cos(),
        ]
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct State {
    leader: Option<[u8; 16]>,
    followers: Vec<[u8; 16]>,
    baitball: u16,
    search: u16,
    recalc: u8,
    circle: Option<Circle>,
    target: Option<[f64; 3]>,
    teleport: u8,
    from_bucket: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            leader: None,
            followers: Vec::new(),
            baitball: 100 + random(100) as u16,
            search: 100 + random(20) as u16,
            recalc: 0,
            circle: None,
            target: None,
            teleport: 0,
            from_bucket: false,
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
    fn save(&self, mob: Entity<'_>) {
        if let (Ok(m), Ok(bytes)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &bytes);
        }
    }
    fn join(&mut self, uuid: [u8; 16]) -> bool {
        if self.leader.is_some()
            || self.followers.len() >= MAX_GROUP - 1
            || self.followers.contains(&uuid)
        {
            return false;
        }
        self.followers.push(uuid);
        true
    }
    fn teleport_due(&mut self) -> bool {
        if self.teleport == 0 {
            return false;
        }
        self.teleport -= 1;
        self.teleport == 0
    }

    fn update_follow_target(&mut self, phase: u32, leader: Option<[f64; 3]>) {
        if phase == goal_phase::START {
            self.recalc = 0;
        }
        self.recalc = self.recalc.saturating_sub(1);
        if self.recalc == 0 {
            self.recalc = 10;
            self.target = leader;
        }
    }
}

fn unit() -> f64 {
    random(1 << 24) as f64 / (1 << 24) as f64
}
fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn air(world: World<'_>, p: Pos) -> Option<bool> {
    let mut state = [0];
    if !world.read(&[p], &mut state) {
        return None;
    }
    let name = content::require().ok()?.describe_state(state[0])?;
    Some(matches!(
        name.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ))
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn dist2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn nearby(world: World<'_>, mob: Entity<'_>, radius: f64) -> Vec<i32> {
    let (Ok(es), Some(v)) = (entities::require(), mob.view()) else {
        return Vec::new();
    };
    es.entities_in(
        world,
        v.position.map(|x| x - radius),
        v.position.map(|x| x + radius),
        mob.id(),
    )
}
fn leader(world: World<'_>, s: &State) -> Option<([f64; 3], Option<Circle>)> {
    let (m, es, uuid) = (mobs::require().ok()?, entities::require().ok()?, s.leader?);
    es.with_entity(world, m.by_uuid(world, &uuid)?, |e| {
        if m.kind(e) == Some(KIND) && m.health(e).is_some_and(|(hp, _)| hp > 0.) {
            Some((e.view()?.position, State::load(e).circle))
        } else {
            None
        }
    })
    .flatten()
}
fn leave(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    if let (Some(uuid), Ok(m), Ok(es)) = (s.leader.take(), mobs::require(), entities::require())
        && let (Some(id), Some(own)) = (m.by_uuid(world, &uuid), m.uuid(mob))
    {
        es.with_entity(world, id, |e| {
            let mut other = State::load(e);
            other.followers.retain(|u| *u != own);
            other.save(e);
        });
    }
}
fn school(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return;
    };
    let Some(own) = m.uuid(mob) else { return };
    let ids = nearby(world, mob, 8.);
    // A lone fish prefers an existing school with room.
    for &id in &ids {
        let found = es
            .with_entity(world, id, |e| {
                if m.kind(e) != Some(KIND) || !m.health(e).is_some_and(|(hp, _)| hp > 0.) {
                    return None;
                }
                let mut other = State::load(e);
                if other.followers.is_empty() {
                    return None;
                }
                let uuid = m.uuid(e)?;
                if other.join(own) {
                    other.save(e);
                    Some(uuid)
                } else {
                    None
                }
            })
            .flatten();
        if let Some(uuid) = found {
            s.leader = Some(uuid);
            return;
        }
    }
    // No established leader: recruit ungrouped cod up to the Java school limit.
    for id in ids {
        if s.followers.len() >= MAX_GROUP - 1 {
            break;
        }
        es.with_entity(world, id, |e| {
            if m.kind(e) != Some(KIND) || !m.health(e).is_some_and(|(hp, _)| hp > 0.) {
                return;
            }
            let mut other = State::load(e);
            if other.leader.is_none()
                && other.followers.is_empty()
                && let Some(uuid) = m.uuid(e)
                && s.join(uuid)
            {
                other.leader = Some(own);
                other.save(e);
            }
        });
    }
}

fn steer(mob: Entity<'_>, at: [f64; 3]) {
    let Some(v) = mob.view() else { return };
    let d = dist2(v.position, at).sqrt();
    let motion = if d < (0.85 + 0.4 + 0.85) / 3. {
        v.motion.map(|x| x * 0.5)
    } else {
        std::array::from_fn(|i| {
            v.motion[i]
                + (at[i] - v.position[i]) * 0.05 / d
                + if i == 1 {
                    (at[1] - v.position[1]).clamp(-1., 1.) * 0.35 * 0.6
                } else {
                    0.
                }
        })
    };
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn teleport_to(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> bool {
    if air(world, pos(at)) != Some(true) || water(world, pos(at)) {
        return false;
    }
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(
            world,
            v.position,
            "minecraft:entity.enderman.teleport",
            effects::SOUND_AMBIENT,
            1.,
            1.,
        );
        fx.emit_game_event(world, "minecraft:teleport", v.position, Some(mob.id()));
    }
    mob.set_position(at);
    true
}
fn teleport_target(at: [f64; 3], x: f64, y: u64, z: f64) -> [f64; 3] {
    [
        at[0] + (x - 0.5) * 64.,
        at[1] + y as f64 - 32.,
        at[2] + (z - 0.5) * 64.,
    ]
}
pub fn hurt(mob: Entity<'_>) {
    let mut s = State::load(mob);
    s.teleport = 5;
    s.save(mob);
}
pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(damage, "minecraft:fall" | "minecraft:drown")
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    m.set_no_gravity(mob, true);
    let mut s = State::load(mob);
    s.baitball = s.baitball.saturating_sub(1);
    s.search = s.search.saturating_sub(1);
    if s.leader.is_some() && leader(world, &s).is_none_or(|(at, _)| dist2(v.position, at) > 121.) {
        leave(world, mob, &mut s);
    }
    if s.leader.is_none() && s.followers.is_empty() && s.search == 0 {
        s.search = 100 + random(20) as u16;
        school(world, mob, &mut s);
    }
    if s.teleport_due() && m.health(mob).is_some_and(|(hp, _)| hp > 0.) {
        let ids = nearby(world, mob, 8.);
        let at = teleport_target(v.position, unit(), random(64), unit());
        if teleport_to(world, mob, at) {
            s.baitball = 5;
            s.circle = None;
            s.target = None;
            for id in ids {
                es.with_entity(world, id, |e| {
                    if m.kind(e) == Some(KIND) && teleport_to(world, e, at) {
                        let mut other = State::load(e);
                        other.baitball = 5;
                        other.save(e);
                    }
                });
            }
        }
    }
    // Persist before damage: the accepted-damage callback may schedule a new teleport.
    s.save(mob);
    if water(world, pos(v.position)) {
        mob.hurt("minecraft:generic", 1.);
    }
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let Some(v) = mob.view() else { return false };
    let mut s = State::load(mob);
    let parent = leader(world, &s);
    let idle = s.leader.is_none() || s.circle.is_some() || parent.is_some_and(|(_, c)| c.is_some());
    let allowed = if key == IDLE {
        idle
    } else {
        !idle && parent.is_some()
    };
    match phase {
        goal_phase::CAN_START | goal_phase::CONTINUE => return allowed,
        goal_phase::STOP => return false,
        goal_phase::START | goal_phase::TICK => {}
        _ => return false,
    }
    if !allowed {
        return false;
    }
    if key == FOLLOW {
        s.update_follow_target(phase, parent.map(|(at, _)| at));
    } else {
        if s.circle.is_some_and(|c| c.time > c.duration) {
            s.circle = None;
        }
        if let Some(mut circle) = s.circle {
            circle.time += 1;
            s.target = Some(circle.target(random(4) as i32 - 2));
            s.circle = Some(circle);
        } else if !s.followers.is_empty() {
            if s.baitball == 0 {
                s.baitball = 120 + random(100) as u16;
                let p = pos(v.position);
                s.circle = Some(Circle::new(
                    [p.x as f64 + 0.5, p.y as f64 + 1., p.z as f64 + 0.5],
                    0,
                    360 + random(80) as u16,
                ));
            }
        } else if s.leader.is_none() || random(40) == 0 {
            s.target = Some([
                v.position[0] + random(4) as f64 - 2.,
                v.position[1]
                    + if v.position[1] < 0. {
                        1.
                    } else {
                        random(4) as f64 - 2.
                    },
                v.position[2] + random(4) as f64 - 2.,
            ]);
        } else if let Some((_, Some(c))) = parent {
            s.circle = Some(Circle::new(c.center, c.time, c.duration));
        }
    }
    if let Some(at) = s.target {
        steer(mob, at);
    }
    s.save(mob);
    true
}

fn spawn_leader(
    leaders: &mut BTreeMap<u64, [u8; 16]>,
    group: u64,
    own: [u8; 16],
    claimed: bool,
) -> [u8; 16] {
    if claimed && let Some(&leader) = leaders.get(&group) {
        return leader;
    }
    leaders.insert(group, own);
    while leaders.len() > RECENT_GROUPS {
        leaders.pop_first();
    }
    own
}

fn spawned(world: World<'_>, mob: Entity<'_>, reason: u8, group: u64, claimed: bool) -> bool {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return false;
    };
    m.set_no_gravity(mob, true);
    let Some(v) = mob.view() else { return false };
    let Some(own) = m.uuid(mob) else { return false };
    let mut s = State::load(mob);
    let first = spawn_leader(
        &mut SPAWN_LEADERS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        group,
        own,
        claimed,
    );
    if first != own
        && let Some(id) = m.by_uuid(world, &first)
    {
        es.with_entity(world, id, |e| {
            if m.kind(e) == Some(KIND) {
                let mut parent = State::load(e);
                if parent.join(own) {
                    s.leader = Some(first);
                    parent.save(e);
                }
            }
        });
    }
    if reason != abi::natural_spawn_reason::NATURAL {
        s.save(mob);
        return true;
    }
    let mut p = pos(v.position);
    while p.y > -62 && air(world, p) == Some(true) {
        p.y -= 1;
    }
    let y = if p.y <= -60 {
        if first == own {
            v.position[1] - 1.
        } else {
            leader(world, &s).map_or(p.y as f64 + 90. + random(60) as f64, |(at, _)| at[1] - 1.)
        }
    } else {
        p.y as f64 + 1.
    };
    let at = [p.x as f64 + 0.5, y, p.z as f64 + 0.5];
    if air(world, pos(at)) == Some(true) {
        mob.set_position(at);
    }
    s.save(mob);
    true
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/cosmic_cod");
    }
    leave(world, mob, &mut State::load(mob));
}

fn stack(id: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(id.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]))
    .ok()
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let Some(mob) = click.mob else {
        return UseResult::Pass;
    };
    if !mobs::require().is_ok_and(|m| m.health(mob).is_some_and(|(hp, _)| hp > 0.))
        || click.stack.count() == 0
        || click
            .stack
            .read()
            .and_then(|b| super::pack2_items::item(&b))
            .as_deref()
            != Some("minecraft:bucket")
    {
        return UseResult::Pass;
    }
    if stack(BUCKET).is_none_or(|b| !click.give(&b)) {
        return UseResult::Fail;
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(
            click.world,
            v.position,
            "minecraft:item.bucket.fill_fish",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
        fx.emit_game_event(
            click.world,
            "minecraft:entity_interact",
            v.position,
            Some(mob.id()),
        );
    }
    leave(click.world, mob, &mut State::load(mob));
    mob.discard();
    UseResult::Success
}
pub fn empty_bucket(click: &mut UseOnBlock<'_>) -> UseResult {
    let (Ok(m), Ok(es)) = (mobs::require(), entities::require()) else {
        return UseResult::Fail;
    };
    let Some(&[dx, dy, dz]) = [
        [0, -1, 0],
        [0, 1, 0],
        [0, 0, -1],
        [0, 0, 1],
        [-1, 0, 0],
        [1, 0, 0],
    ]
    .get(click.face as usize) else {
        return UseResult::Fail;
    };
    let p = Pos {
        x: click.position.x + dx,
        y: click.position.y + dy,
        z: click.position.z + dz,
    };
    if click.stack.count() == 0 || air(click.world, p) != Some(true) {
        return UseResult::Fail;
    }
    let at = [p.x as f64 + 0.5, p.y as f64, p.z as f64 + 0.5];
    let Some(id) = m.spawn(click.world, KIND, at) else {
        return UseResult::Fail;
    };
    es.with_entity(click.world, id, |e| {
        m.make_persistent(e);
        m.set_no_gravity(e, true);
        State {
            from_bucket: true,
            ..Default::default()
        }
        .save(e);
    });
    if !click.creative {
        if stack("minecraft:bucket").is_none_or(|b| !click.give(&b)) {
            es.with_entity(click.world, id, |e| e.discard());
            return UseResult::Fail;
        }
        click.stack.shrink(1);
    }
    UseResult::Success
}
// AMItemRegistry.java:162. Roll only when native consumption completes.
fn flu_duration(item: &str, phase: ItemUseStagePhase, roll: impl FnOnce() -> u64) -> Option<i32> {
    (item == FISH && phase == ItemUseStagePhase::Finish && roll() < 15).then_some(12000)
}

pub(super) fn finish_food(ctx: &ItemUse<'_, ItemUseStagePhase>) {
    super::comb_jelly::finish_jelly(ctx);
    if let Some(player) = ctx.player
        && let Some(duration) = flu_duration(ctx.item, ctx.phase, || random(100))
    {
        player.add_effect("alexsmobs:ender_flu", duration, 0, false, true);
    }
}

fn food_defaults() -> super::MobNbt {
    use fastnbt::Value;
    let food = Value::Compound(super::MobNbt::from([
        ("nutrition".into(), Value::Int(6)),
        ("saturation".into(), Value::Float(6. * 0.3 * 2.)),
    ]));
    let consumable = Value::Compound(super::MobNbt::from([
        ("consume_seconds".into(), Value::Float(1.6)),
        ("animation".into(), Value::String("eat".into())),
        ("has_consume_particles".into(), Value::Byte(1)),
    ]));
    super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([
                ("minecraft:food".into(), food),
                ("minecraft:consumable".into(), consumable),
            ])),
        ),
    ])
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:bat",
            attributes: ATTRIBUTES,
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.85, 0.4, 0.34], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "#minecraft:is_end",
            category: SpawnCategory::Ambient,
            weight: 5,
            min_count: 9,
            max_count: 13,
            location: SpawnLocation::Unrestricted,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    for (key, priority) in [(IDLE, 0), (FOLLOW, 1)] {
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
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:cosmic_cod_hurt",
        "alexsmobs:cosmic_cod_hurt",
        "",
    )?;
    let defaults = items::require_defaults().map_err(missing)?;
    let bytes =
        fastnbt::to_bytes(&food_defaults()).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        reg,
        &Item {
            id: FISH,
            display_name: "Cosmic Cod",
            carrier: "minecraft:paper",
            model: "minecraft:item/cod",
        },
        &bytes,
    )?;
    use fastnbt::Value;
    let bucket = super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        ),
    ]);
    let bytes = fastnbt::to_bytes(&bucket).map_err(|_| RegistrationError::InvalidDefinition)?;
    defaults.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Cosmic Cod",
            carrier: "minecraft:paper",
            model: "minecraft:item/cod_bucket",
        },
        &bytes,
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn school_caps_at_fifteen_including_leader() {
        let mut s = State::default();
        for i in 0..14 {
            assert!(s.join([i; 16]));
        }
        assert!(!s.join([15; 16]));
        assert!(!s.join([0; 16]));
        assert_eq!(s.followers.len() + 1, 15);
    }
    #[test]
    fn follow_restart_refreshes_stale_target_immediately() {
        let mut s = State {
            recalc: 7,
            target: Some([1., 2., 3.]),
            ..Default::default()
        };
        let leader = [4., 5., 6.];
        s.update_follow_target(goal_phase::START, Some(leader));
        assert_eq!(s.recalc, 10);
        let target = s.target.unwrap();
        assert!(dist2(target, leader) < 1e-12);

        let moved = [7., 8., 9.];
        for _ in 0..9 {
            s.update_follow_target(goal_phase::TICK, Some(moved));
            assert!(dist2(s.target.unwrap(), leader) < 1e-12);
        }
        s.update_follow_target(goal_phase::TICK, Some(moved));
        assert!(dist2(s.target.unwrap(), moved) < 1e-12);
    }
    #[test]
    fn natural_groups_retain_first_member_without_position_lookup() {
        let mut groups = BTreeMap::new();
        assert_eq!(spawn_leader(&mut groups, 10, [1; 16], false), [1; 16]);
        assert_eq!(spawn_leader(&mut groups, 11, [2; 16], false), [2; 16]);
        assert_eq!(spawn_leader(&mut groups, 10, [3; 16], true), [1; 16]);
        for group in 12..(12 + RECENT_GROUPS as u64) {
            spawn_leader(&mut groups, group, [4; 16], false);
        }
        assert_eq!(groups.len(), RECENT_GROUPS);
        assert!(!groups.contains_key(&10));
    }
    #[test]
    fn hurt_teleport_fires_once_after_five_ticks() {
        let mut s = State {
            teleport: 5,
            ..Default::default()
        };
        for _ in 0..4 {
            assert!(!s.teleport_due());
        }
        assert!(s.teleport_due());
        assert!(!s.teleport_due());
        assert_eq!(teleport_target([0.; 3], 0., 0, 0.), [-32.; 3]);
        assert_eq!(teleport_target([0.; 3], 0.5, 63, 0.5), [0., 31., 0.]);
        assert!(!hurt_allowed("minecraft:fall"));
        assert!(hurt_allowed("minecraft:generic"));
    }
    #[test]
    fn circle_contracts_and_clamps_depth() {
        let c = Circle {
            center: [0., -62., 0.],
            time: 0,
            duration: 360,
            radius: 1.5,
            clockwise: false,
        };
        let start = c.target(-2);
        assert!((start[2] - 2.25).abs() < 1e-6);
        assert_eq!(start[1], -62.);
        let end = Circle { time: 360, ..c }.target(0);
        assert!(end[0].abs() < 1e-6 && end[2].abs() < 1e-6);
    }
    #[test]
    fn cosmic_cod_rolls_ender_flu_only_after_consumption() {
        // AMItemRegistry.java:162: 15% chance of 12,000 ticks at amplifier zero.
        assert_eq!(
            flu_duration(FISH, ItemUseStagePhase::Finish, || 0),
            Some(12000)
        );
        assert_eq!(
            flu_duration(FISH, ItemUseStagePhase::Finish, || 14),
            Some(12000)
        );
        assert_eq!(flu_duration(FISH, ItemUseStagePhase::Finish, || 15), None);
        assert_eq!(flu_duration(FISH, ItemUseStagePhase::Finish, || 99), None);
        for phase in [ItemUseStagePhase::Start, ItemUseStagePhase::Release] {
            assert_eq!(flu_duration(FISH, phase, || panic!("premature roll")), None);
        }
        assert_eq!(
            flu_duration(BUCKET, ItemUseStagePhase::Finish, || panic!(
                "unrelated item"
            )),
            None
        );
    }

    #[test]
    fn source_loot_and_food() {
        let table: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/loot_table/entities/cosmic_cod.json"
        ))
        .unwrap();
        assert_eq!(table["pools"][0]["entries"][0]["name"], FISH);
        assert_eq!(table["pools"][1]["conditions"][0]["chance"], 0.05);
        let fastnbt::Value::Compound(c) = &food_defaults()["components"] else {
            panic!("missing components")
        };
        let fastnbt::Value::Compound(f) = &c["minecraft:food"] else {
            panic!("missing food")
        };
        assert_eq!(f["nutrition"], fastnbt::Value::Int(6));
        let fastnbt::Value::Float(s) = f["saturation"] else {
            panic!("missing saturation")
        };
        assert!((s - 3.6).abs() < 1e-6);
    }
}
