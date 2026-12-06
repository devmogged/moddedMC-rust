//! Sugar glider from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:sugar_glider";
pub const SIT: u64 = 0x5347_4c01;
pub const FOLLOW: u64 = 0x5347_4c02;
pub const TEMPT: u64 = 0x5347_4c03;
pub const GLIDE: u64 = 0x5347_4c04;
pub const WANDER: u64 = 0x5347_4c05;
const BIOMES: &str =
    "minecraft:birch_forest|minecraft:old_growth_birch_forest|terralith:white_cliffs";
const TAME: &str = "alexsmobs:sugar_glider_tameables";
const BREED: &str = "alexsmobs:sugar_glider_breedables";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    owner: Option<[u8; 16]>,
    command: u8,
    ride_until: i64,
    attached: u8,
    gliding: bool,
    forage: u16,
    cooldown: u16,
    climb: Option<[i32; 3]>,
    climb_face: u8,
    leap: Option<[i32; 3]>,
    climb_time: u8,
    timeout: u8,
    airtime: u8,
    search: u8,
    follow_delay: u8,
    tempt_delay: u8,
    wander: Option<[f64; 3]>,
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
    fn sit(&self) -> bool {
        self.command == 2
    }
    fn next_command(&mut self) {
        self.command = (self.command + 1) % 3;
    }
    fn can_tempt(&mut self) -> bool {
        if self.tempt_delay == 0 {
            return true;
        }
        self.tempt_delay -= 1;
        false
    }
    fn forage_tick(&mut self, eligible: bool, roll: u64) -> bool {
        if !eligible || self.cooldown != 0 {
            self.forage = 0;
            return false;
        }
        if self.forage < 100 {
            self.forage += 1;
            return false;
        }
        self.forage = 0;
        self.cooldown = 8000 + 8000 * (roll % 2) as u16;
        true
    }
}
const DIRECTIONS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn coords(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}
fn block_pos(p: [i32; 3]) -> Pos {
    Pos {
        x: p[0],
        y: p[1],
        z: p[2],
    }
}
fn center(p: Pos) -> [f64; 3] {
    coords(p).map(|x| f64::from(x) + 0.5)
}
fn offset(p: Pos, d: [i32; 3]) -> Pos {
    Pos {
        x: p.x + d[0],
        y: p.y + d[1],
        z: p.z + d[2],
    }
}
fn block(world: World<'_>, p: Pos) -> Option<(u32, String)> {
    let mut out = [0];
    if !world.read(&[p], &mut out) {
        return None;
    }
    let desc = content::require().ok()?.describe_state(out[0])?;
    Some((out[0], desc.split('[').next()?.to_owned()))
}
fn tagged_block(id: &str, tag: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains("block", tag, id))
}
fn leaves(world: World<'_>, p: Pos) -> bool {
    block(world, p).is_some_and(|(_, id)| tagged_block(&id, "minecraft:leaves"))
}
fn air(world: World<'_>, p: Pos) -> bool {
    block(world, p).is_some_and(|(_, id)| {
        matches!(
            id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    })
}
fn horizontal_face(at: [f64; 3], block: Pos) -> u8 {
    let c = center(block);
    let x = at[0] - c[0];
    let z = at[2] - c[2];
    if x.abs() > z.abs() {
        if x > 0. { 5 } else { 4 }
    } else if z > 0. {
        3
    } else {
        2
    }
}
fn climb_approach(climb: Pos, face: u8, y: f64) -> [f64; 3] {
    let mut at = center(offset(climb, DIRECTIONS[face as usize]));
    at[1] = y;
    at
}
fn baby(m: mobs::Mobs, mob: Entity<'_>) -> bool {
    m.age(mob).is_some_and(|a| a < 0)
}
fn attachment(world: World<'_>, at: [f64; 3]) -> u8 {
    [0u8, 2, 5, 3, 4]
        .into_iter()
        .filter_map(|d| {
            let p = offset(pos(at), DIRECTIONS[d as usize]);
            let distance = items::distance(at, center(p));
            (distance <= 1.1 && world.face_sturdy(p, d ^ 1)).then_some((d, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |(d, _)| d)
}
fn scaled_toward(from: [f64; 3], to: [f64; 3], speed: f64) -> [f64; 3] {
    let d = items::distance(from, to);
    if d <= f64::EPSILON {
        [0.; 3]
    } else {
        std::array::from_fn(|i| (to[i] - from[i]) * speed / d)
    }
}
fn glide_drag(v: [f64; 3]) -> [f64; 3] {
    [v[0] * 0.99, v[1] * 0.5, v[2] * 0.99]
}
fn fly(mob: Entity<'_>, motion: [f64; 3]) {
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
    mob.set_pitch(-motion[1].atan2(motion[0].hypot(motion[2])).to_degrees() as f32);
}
const REWARDS: &[(&str, u64)] = &[
    ("alexsmobs:maggot", 5),
    ("minecraft:stick", 45),
    ("minecraft:hanging_roots", 10),
    ("minecraft:vine", 3),
    ("minecraft:wheat_seeds", 7),
    ("minecraft:fern", 2),
    ("minecraft:moss_carpet", 4),
    ("minecraft:feather", 10),
    ("minecraft:arrow", 7),
    ("minecraft:sweet_berries", 10),
    ("minecraft:egg", 10),
    ("alexsmobs:bear_fur", 2),
    ("minecraft:glow_berries", 3),
    ("alexsmobs:cockroach_wing", 3),
    ("alexsmobs:moose_antler", 1),
    ("alexsmobs:cockroach_ootheca", 3),
    ("minecraft:cobweb", 9),
    ("minecraft:bamboo", 5),
    ("minecraft:honeycomb", 3),
];
fn forage_reward(leaf: &str, rng: f32, rare: u64, fallback: u64) -> &'static str {
    if rng < 0.1 {
        match leaf {
            "minecraft:oak_leaves" => return "minecraft:apple",
            "minecraft:jungle_leaves" => {
                return [
                    "alexsmobs:banana",
                    "alexsmobs:leafcutter_ant_pupa",
                    "minecraft:cocoa_beans",
                ][(rare % 3) as usize];
            }
            "minecraft:acacia_leaves" => return "alexsmobs:acacia_blossom",
            _ => {}
        }
    }
    if rng < 0.25 {
        match leaf {
            "minecraft:oak_leaves" => return "minecraft:oak_sapling",
            "minecraft:birch_leaves" => return "minecraft:birch_sapling",
            "minecraft:spruce_leaves" => return "minecraft:spruce_sapling",
            "minecraft:jungle_leaves" => return "minecraft:jungle_sapling",
            "minecraft:acacia_leaves" => return "minecraft:acacia_sapling",
            "minecraft:dark_oak_leaves" => return "minecraft:dark_oak_sapling",
            "minecraft:mangrove_leaves" => return "minecraft:mangrove_propagule",
            _ => {}
        }
    }
    let mut roll = fallback % REWARDS.iter().map(|(_, w)| w).sum::<u64>();
    for &(id, w) in REWARDS {
        if roll < w {
            return id;
        }
        roll -= w;
    }
    unreachable!()
}
fn drop_reward(world: World<'_>, at: [f64; 3], leaf: &str) {
    // shortcut: no generic gameplay loot roll ABI; mirror the released weighted table.
    let id = forage_reward(
        leaf,
        random(1 << 24) as f32 / (1 << 24) as f32,
        random(3),
        random(REWARDS.iter().map(|(_, w)| w).sum()),
    );
    let nbt = super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(id.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    if let (Ok(st), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&nbt)) {
        st.spawn(world, at, [0.; 3], &bytes);
    }
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    world.raw_brightness(p, 0).is_some_and(|l| l > 8)
        && world.fluid_id(p).as_deref() == Some("minecraft:empty")
        && block(world, offset(p, DIRECTIONS[0])).is_some_and(|(_, id)| {
            id == "minecraft:grass_block"
                || tagged_block(&id, "minecraft:leaves")
                || tagged_block(&id, "minecraft:logs")
        })
}
pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(damage, "minecraft:fall" | "minecraft:in_wall")
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(mob);
    }
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let mut s = State::load(mob);
    let id = click
        .stack
        .read()
        .and_then(|b| items::item(&b))
        .unwrap_or_default();
    if s.owner.is_none() && items::tagged(TAME, &id) {
        let Some(owner) = m.uuid(player) else {
            return UseResult::Fail;
        };
        let tamed = random(2) == 0;
        if tamed {
            s.owner = Some(owner);
        }
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        m.tame_effect(click.world, mob, tamed);
        super::desert::mob_sound(click.world, mob, "minecraft:entity.fox.eat", 1.);
        return UseResult::Success;
    }
    if s.owner.is_some() && items::tagged("alexsmobs:insect_items", &id) {
        if m.health(mob).is_some_and(|(h, max)| h < max) {
            if !click.creative {
                click.stack.shrink(1);
            }
            m.heal(mob, 5.);
            super::desert::mob_sound(click.world, mob, "minecraft:entity.fox.eat", 1.);
            return UseResult::Success;
        }
        return UseResult::Pass;
    }
    if items::tagged(BREED, &id) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    }
    if s.owner.is_none() || s.owner != m.uuid(player) || id == "minecraft:name_tag" {
        return UseResult::Pass;
    }
    if click.sneaking && m.passengers(player).is_empty() {
        s.ride_until = click.world.game_time().unwrap_or(0).saturating_add(20);
        if !s.save(mob) || !mob.start_riding(player.id(), false) {
            return UseResult::Fail;
        }
    } else {
        s.next_command();
        if !s.save(mob) {
            return UseResult::Fail;
        }
        m.message(
            player,
            [
                "Sugar Glider: wander",
                "Sugar Glider: follow",
                "Sugar Glider: stay",
            ][s.command as usize],
            true,
        );
    }
    UseResult::Success
}
fn ride_tick(world: World<'_>, mob: Entity<'_>, s: &State, m: mobs::Mobs) {
    let (Some(vehicle), Ok(es)) = (mob.vehicle(), entities::require()) else {
        return;
    };
    es.with_entity(world, vehicle, |player| {
        if s.owner.is_none()
            || m.uuid(player) != s.owner
            || player.registry_id() != "minecraft:player"
        {
            return;
        }
        let flags = player.flags();
        if flags & entities::ENTITY_ALIVE == 0
            || (flags & entities::ENTITY_SNEAKING != 0
                && world.game_time().unwrap_or(0) >= s.ride_until)
        {
            mob.stop_riding();
            return;
        }
        player.add_effect("minecraft:slow_falling", 100, 0, true, false);
        if let Some(v) = player.view() {
            mob.change(&EntityChange {
                mask: entities::SET_MOTION
                    | entities::SET_YAW
                    | entities::SET_BODY_YAW
                    | entities::SET_HEAD_YAW,
                yaw: v.yaw,
                body_yaw: v.body_yaw,
                head_yaw: v.head_yaw,
                motion: [0.; 3],
                ..Default::default()
            });
            if let Some(body) = player.body() {
                mob.set_position([v.position[0], body.max[1] + 0.1, v.position[2]]);
            }
        }
    });
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::ESCAPE_DANGER, 6, 1., ""),
            (native::LOOK_AT_ENTITY, 8, 6., "minecraft:player"),
            (native::LOOK_AROUND, 9, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    mob.set_step_height(1.);
    if mob.vehicle().is_some() {
        s.attached = 0;
        s.gliding = false;
        ride_tick(world, mob, &s, m);
    }
    let (water, _, lava) = mob.water_contact().unwrap_or_default();
    if s.gliding && (v.on_ground || s.attached != 0) {
        s.gliding = false;
    }
    s.attached = if v.on_ground || s.sit() || water || lava || s.gliding || mob.vehicle().is_some()
    {
        0
    } else {
        attachment(world, v.position)
    };
    m.set_no_gravity(mob, s.attached != 0 && !s.gliding);
    let motion = if s.attached != 0 {
        // shortcut: host has no wall-climber navigator; use surface attachment motion.
        let dir = DIRECTIONS[s.attached as usize];
        [
            v.motion[0] * 0.6 + f64::from(dir[0]) * 0.1,
            v.motion[1] * 0.4,
            v.motion[2] * 0.6 + f64::from(dir[2]) * 0.1,
        ]
    } else if s.gliding {
        glide_drag(v.motion)
    } else if water && v.motion[1] > 0. {
        [v.motion[0], v.motion[1] * 0.5, v.motion[2]]
    } else {
        v.motion
    };
    if mob.vehicle().is_none() && motion != v.motion {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if s.sit() {
        ai.stop(mob);
    }
    let at = offset(pos(v.position), DIRECTIONS[s.attached as usize]);
    let leaf = block(world, at).filter(|(_, id)| tagged_block(id, "minecraft:leaves"));
    // The Java release sets forageCooldown but never decrements it.
    let eligible = s.owner.is_some() && !baby(m, mob) && leaf.is_some();
    if s.forage_tick(eligible, random(2))
        && let Some((_, id)) = &leaf
    {
        drop_reward(world, v.position, id);
    } else if s.forage > 0
        && random(2) == 0
        && let (Some((state, _)), Ok(fx)) = (&leaf, effects::require())
    {
        fx.particles_with_options(
            world,
            "minecraft:block",
            center(at),
            [0.5; 3],
            0.02,
            4 + random(2) as u32,
            effects::ParticleOption::Block(*state),
            None,
        );
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.gliding {
                "glide"
            } else if s.forage > 0 {
                "forage"
            } else if s.sit() {
                "sitting"
            } else if s.attached != 0 {
                "climb"
            } else {
                ""
            },
            "",
        );
    }
    s.save(mob);
}
pub fn travel(_: World<'_>, mob: Entity<'_>, _: [f64; 3]) -> Option<[f64; 3]> {
    State::load(mob).sit().then_some([0.; 3])
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| {
                    e.player_inventory_item(slot)
                        .is_some_and(|id| items::tagged(TAME, &id) || items::tagged(BREED, &id))
                })
    })
    .map(|(_, p)| p)
}
fn find_tree(
    world: World<'_>,
    mob: Entity<'_>,
    at: [f64; 3],
    leap: bool,
    leaves_only: bool,
) -> Option<[i32; 3]> {
    let p = pos(at);
    let eye = [at[0], at[1] + mob.eye_height().unwrap_or(0.38), at[2]];
    for _ in 0..15 {
        let r = if leap { 32 } else { 16 };
        let q = offset(
            p,
            [
                random(r) as i32 - r as i32 / 2,
                if leap {
                    -1 - random(4) as i32
                } else {
                    1 + random(4) as i32
                },
                random(r) as i32 - r as i32 / 2,
            ],
        );
        let Some((Some(hit), _)) = world.raycast(eye, center(q), Some(mob.id())) else {
            continue;
        };
        if items::distance(center(hit), center(p)) <= 2. || (leaves_only && !leaves(world, hit)) {
            continue;
        }
        if !leap {
            // Require a continuous column from the hit to the glider's height.
            if hit.y <= p.y || (p.y..hit.y).any(|y| air(world, Pos { y, ..hit })) {
                continue;
            }
            let face = horizontal_face(eye, hit);
            let mut side = offset(hit, DIRECTIONS[face as usize]);
            let mut clearance = 0;
            while clearance < 4 && air(world, side) {
                clearance += 1;
                side.y -= 1;
            }
            if clearance < 4 || !world.face_sturdy(hit, face) {
                continue;
            }
        }
        return Some(coords(hit));
    }
    None
}
fn follow(
    phase: u32,
    world: World<'_>,
    mob: Entity<'_>,
    s: &mut State,
    m: mobs::Mobs,
    v: moddedmc_api::abi::EntityView,
) -> bool {
    let (Some(owner), Ok(es), Ok(ai)) = (s.owner, entities::require(), mob_ai::require()) else {
        return false;
    };
    if s.command != 1 || mob.vehicle().is_some() {
        return false;
    }
    let Some(id) = m.by_uuid(world, &owner) else {
        return false;
    };
    es.with_entity(world, id, |player| {
        let Some(t) = player.view() else { return false };
        if m.uuid(player) != Some(owner) || m.game_mode(player) == Some(3) {
            return false;
        }
        let d = items::distance(v.position, t.position);
        match phase {
            goal_phase::CAN_START => d >= 5.,
            goal_phase::CONTINUE => d > 2.,
            goal_phase::START => {
                s.follow_delay = 0;
                true
            }
            goal_phase::TICK => {
                ai.look_at(mob, t.position);
                s.follow_delay = s.follow_delay.saturating_sub(1);
                if s.follow_delay == 0 {
                    s.follow_delay = 10;
                    if d >= 12.
                        && let Some(body) = mob.body()
                    {
                        let p = pos(t.position);
                        for _ in 0..10 {
                            let q = offset(
                                p,
                                [
                                    random(7) as i32 - 3,
                                    random(3) as i32 - 1,
                                    random(7) as i32 - 3,
                                ],
                            );
                            if (f64::from(q.x) - t.position[0]).abs() < 2.
                                && (f64::from(q.z) - t.position[2]).abs() < 2.
                            {
                                continue;
                            }
                            let at = [f64::from(q.x) + 0.5, f64::from(q.y), f64::from(q.z) + 0.5];
                            let min = std::array::from_fn(|i| body.min[i] + at[i] - v.position[i]);
                            let max = std::array::from_fn(|i| body.max[i] + at[i] - v.position[i]);
                            if mob.collision_box_clear(at, min, max) == Some(true) {
                                mob.set_position(at);
                                ai.stop(mob);
                                return true;
                            }
                        }
                    }
                    if d < 5. || baby(m, mob) {
                        s.gliding = !v.on_ground;
                        ai.walk_to(mob, t.position, 1.);
                    } else {
                        ai.stop(mob);
                        let mut motion = scaled_toward(
                            v.position,
                            [
                                t.position[0],
                                t.position[1] + player.eye_height().unwrap_or(1.6),
                                t.position[2],
                            ],
                            if v.on_ground { 0.9 } else { 0.5 },
                        );
                        if v.on_ground {
                            motion[1] += 0.4;
                        }
                        s.gliding = true;
                        s.attached = 0;
                        fly(mob, motion);
                    }
                }
                true
            }
            _ => false,
        }
    })
    .unwrap_or(false)
}
pub fn owns(key: u64) -> bool {
    matches!(key, SIT | FOLLOW | TEMPT | GLIDE | WANDER)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == TEMPT {
            s.tempt_delay = 100;
        }
        if key == GLIDE {
            s.climb = None;
            s.leap = None;
            s.gliding = false;
            s.timeout = 0;
        }
        if key == WANDER {
            s.wander = None;
        }
        s.save(mob);
        return false;
    }
    if mob.vehicle().is_some() {
        return false;
    }
    let result = match key {
        SIT => s.sit(),
        FOLLOW => follow(phase, world, mob, &mut s, m, v),
        TEMPT if !s.sit() => {
            if phase == goal_phase::CAN_START && !s.can_tempt() {
                false
            } else if let Some(at) = tempting(world, mob) {
                if phase == goal_phase::START {
                    s.attached = 0;
                }
                if phase == goal_phase::TICK {
                    ai.look_at(mob, at);
                    if items::distance(v.position, at) < 2.5 {
                        ai.stop(mob);
                    } else {
                        ai.walk_to(mob, at, 1.1);
                    }
                }
                true
            } else {
                false
            }
        }
        GLIDE if !s.sit() && s.forage == 0 && !baby(m, mob) => match phase {
            goal_phase::CAN_START if random(45) == 0 => {
                s.climb = if s.attached != 0 {
                    Some(coords(offset(
                        pos(v.position),
                        DIRECTIONS[s.attached as usize],
                    )))
                } else {
                    find_tree(world, mob, v.position, false, false)
                };
                if let Some(climb) = s.climb {
                    s.climb_face = if s.attached != 0 {
                        s.attached ^ 1
                    } else {
                        horizontal_face(v.position, block_pos(climb))
                    };
                }
                s.climb.is_some()
            }
            goal_phase::CONTINUE => {
                s.climb
                    .is_some_and(|climb| s.leap.is_some() || !air(world, block_pos(climb)))
                    && s.timeout < 30
            }
            goal_phase::START => {
                s.climb_time = 0;
                s.timeout = 0;
                s.search = 0;
                s.airtime = 0;
                s.leap = None;
                ai.stop(mob);
                true
            }
            goal_phase::TICK => {
                if let Some(leap) = s.leap {
                    let target = center(block_pos(leap));
                    if s.airtime > 5
                        && (v.on_ground
                            || m.movement_collided(mob) == Some(true)
                            || items::distance(v.position, target) < 1.1)
                    {
                        s.gliding = false;
                        s.climb = None;
                    } else {
                        s.gliding = true;
                        s.attached = 0;
                        fly(mob, scaled_toward(v.position, target, 0.3));
                        s.airtime = s.airtime.saturating_add(1);
                    }
                } else if let Some(climb) = s.climb {
                    let block = block_pos(climb);
                    let target = center(block);
                    if s.attached == 0 {
                        s.timeout += 1;
                        s.climb_time = 0;
                        let approach = climb_approach(block, s.climb_face, v.position[1]);
                        if items::distance(v.position, approach) < 1.1 {
                            ai.stop(mob);
                            let toward = scaled_toward(
                                v.position,
                                [target[0], v.position[1], target[2]],
                                0.15,
                            );
                            mob.change(&EntityChange {
                                mask: entities::SET_MOTION,
                                motion: [toward[0], 0.25, toward[2]],
                                ..Default::default()
                            });
                        } else {
                            ai.walk_to(mob, approach, 1.);
                        }
                    } else {
                        s.timeout = 0;
                        s.climb_time = s.climb_time.saturating_add(1);
                        let mut motion = v.motion;
                        motion[1] = if v.position[1] < target[1] - 0.3 {
                            0.35
                        } else {
                            0.
                        };
                        mob.change(&EntityChange {
                            mask: entities::SET_MOTION,
                            motion,
                            ..Default::default()
                        });
                        s.search = s.search.saturating_sub(1);
                        if s.climb_time > 40 && s.search == 0 {
                            s.search = 5 + random(10) as u8;
                            s.leap = find_tree(
                                world,
                                mob,
                                v.position,
                                true,
                                s.owner.is_some() && s.cooldown == 0 && random(5) != 0,
                            );
                            if s.leap.is_some() {
                                ai.stop(mob);
                                s.attached = 0;
                                s.gliding = true;
                            }
                        }
                    }
                }
                true
            }
            _ => false,
        },
        WANDER if !s.sit() && s.forage == 0 => match phase {
            goal_phase::CAN_START if random(100) == 0 => {
                s.wander = Some([
                    v.position[0] + random(21) as f64 - 10.,
                    v.position[1] + random(15) as f64 - 7.,
                    v.position[2] + random(21) as f64 - 10.,
                ]);
                true
            }
            goal_phase::START => s.wander.is_some_and(|at| ai.walk_to(mob, at, 1.)),
            goal_phase::CONTINUE => ai.navigating(mob),
            _ => false,
        },
        _ => false,
    };
    s.save(mob);
    result
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for ext in [
        WorldExtension::RawBrightness,
        WorldExtension::DescribeState,
        WorldExtension::FluidId,
        WorldExtension::FaceSturdy,
        WorldExtension::Raycast,
        WorldExtension::GameTime,
    ] {
        c.require_extension(ext)?;
    }
    let m = mobs::require()?;
    for ext in [
        MobsExtension::Taming,
        MobsExtension::LogicalBreeding,
        MobsExtension::MovementCollision,
    ] {
        m.require_extension(ext)?;
    }
    let e = entities::require()?;
    for ext in [
        entities::EntitiesExtension::WaterContact,
        entities::EntitiesExtension::PlayerInventory,
        entities::EntitiesExtension::CollisionBox,
        entities::EntitiesExtension::Carriers,
    ] {
        e.require_extension(ext)?;
    }
    mobs::require_loot()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_particle_options()?;
    stacks::require()?;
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
            carrier: "minecraft:cat",
            attributes: &[
                ("minecraft:max_health", 8.),
                ("minecraft:attack_damage", 2.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.8, 0.45, 0.45 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 15,
            min_count: 2,
            max_count: 4,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (SIT, 1, goal_control::MOVE | goal_control::JUMP),
        (FOLLOW, 2, goal_control::MOVE | goal_control::LOOK),
        (TEMPT, 3, goal_control::MOVE | goal_control::LOOK),
        (GLIDE, 5, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 7, goal_control::MOVE),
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
    m.add_breeding_goal(reg, KIND, 4, 0.8)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:sugar_glider_idle",
        "alexsmobs:sugar_glider_hurt",
        "alexsmobs:sugar_glider_hurt",
        "",
    )?;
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
    fn temptation_cooldown_blocks_one_hundred_admission_checks() {
        let mut s = State {
            tempt_delay: 100,
            ..Default::default()
        };
        for _ in 0..100 {
            assert!(!s.can_tempt());
        }
        assert!(s.can_tempt());
    }
    #[test]
    fn forage_timing_and_reset() {
        let mut s = State::default();
        for _ in 0..50 {
            assert!(!s.forage_tick(true, 0));
        }
        assert!(!s.forage_tick(false, 0));
        assert_eq!(s.forage, 0);
        for _ in 0..100 {
            assert!(!s.forage_tick(true, 0));
        }
        assert!(s.forage_tick(true, 1));
        assert_eq!(s.cooldown, 16000);
        assert!(!s.forage_tick(true, 0));
    }
    #[test]
    fn rare_then_sapling_then_weighted_fallback() {
        assert_eq!(
            forage_reward("minecraft:jungle_leaves", 0.09, 1, 0),
            "alexsmobs:leafcutter_ant_pupa"
        );
        assert_eq!(
            forage_reward("minecraft:birch_leaves", 0.01, 0, 0),
            "minecraft:birch_sapling"
        );
        assert_eq!(
            forage_reward("minecraft:oak_leaves", 0.1, 0, 0),
            "minecraft:oak_sapling"
        );
        assert_eq!(
            forage_reward("minecraft:oak_leaves", 0.25, 0, 5),
            "minecraft:stick"
        );
    }
    #[test]
    fn command_persists_and_gliding_matches_source() {
        let mut s = State::default();
        for expected in [1, 2, 0] {
            s.next_command();
            assert_eq!(s.command, expected);
            assert_eq!(s.sit(), expected == 2);
        }
        s.owner = Some([7; 16]);
        let decoded: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(decoded.owner, s.owner);
        let v = glide_drag([1., -0.8, 2.]);
        assert!(
            (v[0] - 0.99).abs() < 1e-9 && (v[1] + 0.4).abs() < 1e-9 && (v[2] - 1.98).abs() < 1e-9
        );
        assert!(!hurt_allowed("minecraft:fall"));
        assert!(!hurt_allowed("minecraft:in_wall"));
        assert!(hurt_allowed("minecraft:mob_attack"));
    }
}
