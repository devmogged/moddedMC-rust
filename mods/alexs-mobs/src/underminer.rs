//! Alex's Mobs 1.22.9: EntityUnderminer and its pretend-mining goal.
use super::{config, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, StructureBounds, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    equipment::{self, Slot},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};
use std::collections::HashMap;

pub const KIND: &str = "alexsmobs:underminer";
pub const MINE: u64 = 0x554e_1001;
pub const WANDER: u64 = 0x554e_1002;
const MINESHAFTS: &[&str] = &["minecraft:mineshaft", "minecraft:mineshaft_mesa"];
const PICK: &str = super::ghostly_pickaxe::ID;
const ORES: &str = "alexsmobs:underminer_ores";
const UNDERMINE: &str = "alexsmobs:undermine_underminer";
const BIOMES: &str = "#minecraft:is_overworld&!#minecraft:is_ocean&!#forge:is_mushroom&!minecraft:deep_dark|terralith:cave/andesite_caves|terralith:cave/desert_caves|terralith:cave/diorite_caves|terralith:cave/granite_caves|terralith:cave/ice_caves|terralith:cave/infested_caves|terralith:cave/thermal_caves|terralith:cave/crystal_caves|terralith:cave/frostfire_caves|terralith:cave/mantle_caves|terralith:cave/deep_caves|terralith:cave/tuff_caves";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct State {
    initialized: bool,
    pick_initialized: bool,
    dwarf: bool,
    variant: u8,
    hiding: bool,
    hide_ticks: u8,
    cooldown: u32,
    given: Option<String>,
    reset: u32,
    changed: bool,
    target: Option<([i32; 3], u32)>,
    mining_time: u32,
    mining: bool,
    last_step: Option<[i32; 3]>,
    last_alert: Option<(i32, i32)>,
    wander_destination: Option<[f64; 3]>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            initialized: false,
            pick_initialized: false,
            dwarf: true,
            variant: 0,
            hiding: false,
            hide_ticks: 0,
            cooldown: 100,
            given: None,
            reset: 0,
            changed: false,
            target: None,
            mining_time: 0,
            mining: false,
            last_step: None,
            last_alert: None,
            wander_destination: None,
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
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b)
        } else {
            false
        }
    }
    fn advance(&mut self) {
        self.hide_ticks = if self.hiding {
            (self.hide_ticks + 1).min(10)
        } else {
            self.hide_ticks.saturating_sub(1)
        };
        self.cooldown = self.cooldown.saturating_sub(1);
        if self.reset > 0 {
            self.reset -= 1;
            if self.reset == 0 {
                self.given = None;
            }
        }
    }
    fn fully_hidden(&self) -> bool {
        self.hiding && self.hide_ticks >= 10
    }
    fn can_mine(&self, held: Option<&str>) -> bool {
        !self.hiding && held == Some(PICK)
    }
    fn receive(&mut self, item: String, roll: u64) {
        self.changed = self.given.as_ref() != Some(&item);
        self.given = Some(item);
        self.reset = 2000 + roll as u32;
        self.cooldown = 0;
    }
    fn stop_mining(&mut self, roll: u64) {
        self.target = None;
        self.mining_time = 0;
        self.mining = false;
        self.cooldown = if self.reset > 0 {
            40
        } else {
            200 + roll as u32
        };
    }
    fn variant(&self, spooky: bool) -> &'static str {
        if spooky || (!self.dwarf && self.variant == 1) {
            "herobrine"
        } else if self.dwarf {
            "dwarf"
        } else {
            "miner"
        }
    }
}
fn coords(p: Pos) -> [i32; 3] {
    [p.x, p.y, p.z]
}
fn pos([x, y, z]: [i32; 3]) -> Pos {
    Pos { x, y, z }
}
fn block_pos(p: [f64; 3]) -> Pos {
    pos(p.map(|v| v.floor() as i32))
}
fn center(p: Pos) -> [f64; 3] {
    coords(p).map(|v| v as f64 + 0.5)
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn hall_centers(at: [f64; 3], pieces: &[StructureBounds]) -> Vec<Pos> {
    pieces
        .iter()
        .filter_map(|piece| {
            let p = Pos {
                x: piece.min.x + (piece.max.x - piece.min.x + 1) / 2,
                y: piece.min.y,
                z: piece.min.z + (piece.max.z - piece.min.z + 1) / 2,
            };
            ((p.y - block_pos(at).y).abs() < 3 && distance2(at, center(p)) <= 32. * 32.)
                .then_some(p)
        })
        .collect()
}
fn wander_destination(world: World<'_>, at: [f64; 3]) -> Option<[f64; 3]> {
    let origin = block_pos(at);
    // Only inspect starts referenced by loaded chunks; never generate chunks to wander.
    for (dx, dz) in [
        (0, 0),
        (-16, 0),
        (16, 0),
        (0, -16),
        (0, 16),
        (-16, -16),
        (-16, 16),
        (16, -16),
        (16, 16),
    ] {
        let sample = Pos {
            x: origin.x + dx,
            z: origin.z + dz,
            ..origin
        };
        for name in MINESHAFTS {
            for index in 0..8 {
                let mut start = StructureBounds::default();
                let count = world.structure_bounds_at(sample, name, index, &mut start, &mut []);
                if !(1..=4096).contains(&count) {
                    break;
                }
                let mut pieces = vec![StructureBounds::default(); count as usize];
                if world.structure_bounds_at(sample, name, index, &mut start, &mut pieces) != count
                {
                    continue;
                }
                let candidates = hall_centers(at, &pieces);
                if !candidates.is_empty() {
                    let p = candidates
                        [random(candidates.len().saturating_sub(1).max(1) as u64) as usize];
                    return Some(center(Pos {
                        x: p.x + random(2) as i32 - 1,
                        z: p.z + random(2) as i32 - 1,
                        ..p
                    }));
                }
            }
        }
    }
    for _ in 0..10 {
        let p = Pos {
            x: origin.x + random(21) as i32 - 10,
            y: origin.y + random(15) as i32 - 7,
            z: origin.z + random(21) as i32 - 10,
        };
        if world.block_solid(p) == Some(false) && world.face_sturdy(Pos { y: p.y - 1, ..p }, 1) {
            return Some([f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]);
        }
    }
    None
}
fn raw(world: World<'_>, p: Pos) -> Option<u32> {
    let mut state = [content::UNLOADED_STATE];
    (world.read(&[p], &mut state) && state[0] != content::UNLOADED_STATE).then_some(state[0])
}
fn offsets(range: i32) -> impl Iterator<Item = i32> {
    std::iter::once(0).chain((1..=range).flat_map(|i| [i, -i]))
}
fn obscures(hit: Pos, ore: Pos) -> bool {
    hit != ore && distance2(center(hit), center(ore)) <= 4.
}
fn mining_target(
    world: World<'_>,
    mob: Entity<'_>,
    given: Option<&str>,
) -> Option<([i32; 3], u32)> {
    let at = mob.view()?.position;
    let mut eyes = at;
    eyes[1] += mob.eye_height()?;
    let origin = block_pos(at);
    let t = tags::require().ok()?;
    let c = content::require().ok()?;
    // Cache the ore predicate per block state for this scan, not across reloads.
    let mut valid = HashMap::new();
    let mut candidates = Vec::new();
    'layers: for dy in offsets(8) {
        let positions: Vec<_> = offsets(16)
            .flat_map(|dx| {
                offsets(16).map(move |dz| Pos {
                    x: origin.x + dx,
                    y: origin.y + dy,
                    z: origin.z + dz,
                })
            })
            .collect();
        let mut states = vec![content::UNLOADED_STATE; positions.len()];
        if !world.read(&positions, &mut states) {
            continue;
        }
        for (p, state) in positions.into_iter().zip(states) {
            if state == content::UNLOADED_STATE {
                continue;
            }
            if !*valid.entry(state).or_insert_with(|| {
                if let Some(item) = given {
                    c.block_item(state).as_deref() == Some(item)
                } else {
                    c.describe_state(state).is_some_and(|name| {
                        let id = name.split('[').next().unwrap_or(&name);
                        t.contains("block", "c:ores", id) || t.contains("block", "forge:ores", id)
                    })
                }
            }) {
                continue;
            }
            if let Some((Some(hit), _)) = world.raycast(eyes, center(p), Some(mob.id()))
                && obscures(hit, p)
                && let Some(state) = raw(world, hit)
            {
                candidates.push((coords(hit), state));
                if candidates.len() == 8 {
                    break 'layers;
                }
            }
        }
    }
    candidates
        .into_iter()
        .min_by(|a, b| distance2(at, center(pos(a.0))).total_cmp(&distance2(at, center(pos(b.0)))))
}
fn sound(world: World<'_>, at: [f64; 3], id: &str, volume: f32, pitch: f32) {
    if let Ok(fx) = effects::require() {
        fx.play_sound(world, at, id, 5, volume, pitch);
    }
}
fn is_ore(id: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains("item", ORES, id))
}
fn pick_up(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    #[derive(serde::Deserialize)]
    struct OreStack {
        id: String,
        count: u32,
    }

    let (Ok(es), Ok(stacks), Ok(ground), Some(body)) = (
        entities::require(),
        stacks::require(),
        stacks::require_ground_entities(),
        mob.body(),
    ) else {
        return;
    };
    let min = [body.min[0] - 1., body.min[1], body.min[2] - 1.];
    let max = [body.max[0] + 1., body.max[1], body.max[2] + 1.];
    for id in ground.query(world, min, max, false) {
        es.with_entity(world, id, |item| {
            let Some(bytes) = stacks.entity_stack(item) else {
                return;
            };
            let Ok(stack) = fastnbt::from_bytes::<OreStack>(&bytes) else {
                return;
            };
            if is_ore(&stack.id) && ground.take_items(item, &bytes, stack.count, false) {
                s.receive(stack.id, random(1200));
            }
        });
    }
}
fn floor_distance(world: World<'_>, at: [f64; 3], top: f64) -> f64 {
    let mut p = block_pos([at[0], top, at[2]]);
    while p.y > (at[1] - 2.).floor() as i32 && !world.face_sturdy(p, 1) {
        p.y -= 1;
    }
    (at[1] - f64::from(p.y + 1)).clamp(-1., 1.)
}
fn add_native(mob: Entity<'_>) {
    if let Ok(g) = mob_ai::require_goal_control() {
        for (kind, priority, speed, target) in [
            (native::SWIM, 0, 1., ""),
            (native::MELEE_ATTACK, 1, 1.2_f32 as f64, ""),
            (native::LOOK_AT_ENTITY, 4, 8., "minecraft:player"),
            (native::LOOK_AROUND, 4, 1., ""),
            (native::REVENGE, 1, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
}
fn equip_pick(mob: Entity<'_>) -> bool {
    let Ok(eq) = equipment::require() else {
        return false;
    };
    let stack = super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(PICK.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    let Ok(bytes) = fastnbt::to_bytes(&stack) else {
        return false;
    };
    // The death hook owns the pick's 50% drop roll.
    eq.set_living_equipment(mob, Slot::MainHand, Some(&bytes), true)
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1) {
        add_native(mob);
    }
    if !s.initialized {
        s.initialized = true;
        s.dwarf = random(10) >= 3;
        if !s.dwarf {
            s.variant = random(2) as u8;
        }
    }
    if !s.pick_initialized {
        s.pick_initialized = equip_pick(mob);
    }
    m.set_no_gravity(mob, true);
    mob.reset_fall_distance();
    if m.boolean_gamerule(world, "minecraft:mob_griefing") == Some(true)
        && mob.flags() & entities::ENTITY_ALIVE != 0
    {
        pick_up(world, mob, &mut s);
    }
    let target = ai.target(mob);
    let target_alive = target.is_some_and(|id| {
        es.with_entity(world, id, |e| e.flags() & entities::ENTITY_ALIVE != 0)
            .unwrap_or(false)
    });
    let close_player = if s.given.is_none() && !target_alive {
        super::pack2_items::nearest(world, mob, config::underminer_disappear_distance(), |e| {
            e.view()
                .is_some_and(|v| v.kind & entities::ENTITY_PLAYER != 0)
                && e.flags() & entities::ENTITY_ALIVE != 0
                && !matches!(m.game_mode(e), Some(1 | 3))
        })
    } else {
        None
    };
    s.hiding = close_player.is_some();
    if let Some((_, p)) = close_player {
        ai.look_at(mob, p);
    }
    // Retaliation must also alert nearby Underminers (native REVENGE has no alert flag).
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && target == Some(id)
        && target_alive
        && s.last_alert != Some((id, stamp))
    {
        s.last_alert = Some((id, stamp));
        let [x, y, z] = v.position;
        for other in es.entities_in(
            world,
            [x - 64., y - 10., z - 64.],
            [x + 64., y + 10., z + 64.],
            mob.id(),
        ) {
            es.with_entity(world, other, |ally| {
                if m.kind(ally) == Some(KIND)
                    && ally.flags() & entities::ENTITY_ALIVE != 0
                    && ai.target(ally).is_none()
                {
                    ai.set_target(world, ally, Some(id));
                }
            });
        }
    }
    let dist = floor_distance(
        world,
        v.position,
        mob.body().map_or(v.position[1] + 1.8, |b| b.max[1]),
    );
    let mut motion = v.motion;
    let mut eyes = v.position;
    eyes[1] += mob.eye_height().unwrap_or(1.53);
    if dist.abs() > 0.01
        && motion[0].hypot(motion[2]) < 0.05
        && world.block_solid(block_pos(eyes)) == Some(false)
    {
        motion[1] -= dist * 0.1;
    }
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_BODY_YAW,
        motion,
        body_yaw: v.yaw,
        ..Default::default()
    });
    let now = coords(block_pos(v.position));
    let previous = s.last_step.get_or_insert(now);
    if distance2(previous.map(f64::from), now.map(f64::from)) > 2.5 && dist.abs() < 0.5 {
        sound(
            world,
            v.position,
            "alexsmobs:underminer_step",
            1.,
            0.75 + random(1000) as f32 / 4000.,
        );
        *previous = now;
        if random(1000) < 15 && !world.can_see_sky(block_pos(v.position)) {
            sound(
                world,
                v.position,
                "minecraft:ambient.cave",
                3.,
                0.75 + random(1000) as f32 / 4000.,
            );
        }
    }
    s.advance();
    let seasons = config::seasons();
    let spooky = seasons.halloween
        || seasons.april_fools
        || mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.name(mob))
            .is_some_and(|n| n.to_lowercase().contains("herobrine"));
    if let Ok(p) = mobs::require_presentation() {
        let pose = if s.fully_hidden() {
            "hidden"
        } else if s.hiding {
            "hiding"
        } else if s.mining {
            "mining"
        } else {
            ""
        };
        p.set(world, mob, pose, s.variant(spooky));
    }
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, MINE | WANDER)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if key == WANDER {
        return match phase {
            goal_phase::CAN_START => {
                if mob.vehicle().is_some()
                    || mobs::require().is_ok_and(|m| !m.passengers(mob).is_empty())
                    || random(60) != 0
                {
                    return false;
                }
                s.wander_destination = wander_destination(world, v.position);
                s.wander_destination.is_some() && s.save(mob)
            }
            goal_phase::CONTINUE => ai.navigating(mob),
            goal_phase::START => {
                if let Some(at) = s.wander_destination {
                    ai.walk_to(mob, at, 0.5);
                }
                false
            }
            goal_phase::STOP => {
                ai.stop(mob);
                s.wander_destination = None;
                s.save(mob);
                false
            }
            _ => false,
        };
    }
    let eq = equipment::require().ok();
    match phase {
        goal_phase::CAN_START => {
            let held = eq.and_then(|e| e.living_held_item(mob, true));
            if s.cooldown != 0 || !s.can_mine(held.as_deref()) || random(30) != 0 {
                return false;
            }
            let mut eyes = v.position;
            eyes[1] += mob.eye_height().unwrap_or(1.53);
            if world.block_solid(block_pos(eyes)) != Some(false) {
                return false;
            }
            s.target = mining_target(world, mob, s.given.as_deref());
            s.changed = false;
            return s.target.is_some() && s.save(mob);
        }
        goal_phase::CONTINUE => {
            let held = eq.and_then(|e| e.living_held_item(mob, true));
            return s.target.is_some_and(|(p, state)| {
                s.can_mine(held.as_deref())
                    && !s.changed
                    && s.mining_time < 200
                    && raw(world, pos(p)) == Some(state)
            });
        }
        goal_phase::START => {
            s.mining_time = 0;
        }
        goal_phase::STOP => {
            ai.stop(mob);
            if s.target.is_some_and(|(p, state)| {
                raw(world, pos(p)).is_some_and(|current| current != state)
            }) && let (Some(body), Ok(es), Ok(m)) =
                (mob.body(), entities::require(), mobs::require())
            {
                for id in es.entities_matching(
                    world,
                    body.min.map(|v| v - 12.),
                    body.max.map(|v| v + 12.),
                    mob.id(),
                    moddedmc_api::entities::ENTITY_HANGING
                        | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
                ) {
                    es.with_entity(world, id, |player| {
                        if player.as_player().is_some() {
                            m.fire_criterion_trigger(player, UNDERMINE, "{}");
                        }
                    });
                }
            }
            s.stop_mining(random(200));
        }
        goal_phase::TICK => {
            if let Some((p, state)) = s.target {
                s.mining_time += 1;
                let at = center(pos(p));
                s.mining = distance2(v.position, at) < 6.5;
                if s.mining {
                    ai.stop(mob);
                    let [dx, dy, dz] = std::array::from_fn(|i| at[i] - v.position[i]);
                    let yaw = (-dx.atan2(dz)).to_degrees() as f32;
                    mob.change(&EntityChange {
                        mask: entities::SET_YAW | entities::SET_BODY_YAW,
                        yaw,
                        body_yaw: yaw,
                        ..Default::default()
                    });
                    mob.set_pitch(
                        dy.atan2(dx.hypot(dz)).to_degrees() as f32
                            + (mob.age().unwrap_or(0) as f32 * 0.1).sin(),
                    );
                    // The host sends a swing packet immediately; Java's ordinary
                    // six-tick swing allows another request halfway through.
                    if s.mining_time % 3 == 1
                        && let Some(eq) = eq
                    {
                        eq.swing_living_arm(mob, true);
                    }
                    if s.mining_time.is_multiple_of(10)
                        && let Ok(effects) = effects::require()
                    {
                        effects.play_block_hit_sound(
                            world,
                            v.position,
                            state,
                            abi::SOUND_NEUTRAL,
                            1.,
                            1.,
                        );
                    }
                } else {
                    ai.walk_to(mob, at, 1.);
                }
            }
        }
        _ => {}
    }
    s.save(mob);
    false
}
fn spawn_light(y: i32, light: u8, halloween: bool, coin: bool, roll: u8) -> bool {
    y < 63 && (halloween || !coin) && light <= roll
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let halloween = config::seasons().halloween;
    let Some(light) = world.raw_brightness(check.position, 0) else {
        return false;
    };
    spawn_light(
        check.position.y,
        light,
        halloween,
        random(2) == 0,
        random(if halloween { 7 } else { 3 }) as u8,
    ) && world.face_sturdy(
        Pos {
            y: check.position.y - 1,
            ..check.position
        },
        1,
    )
}
pub fn hurt_allowed(world: World<'_>, mob: Entity<'_>, damage: &str) -> bool {
    let creative = mob_ai::require()
        .ok()
        .and_then(|ai| ai.damage_source())
        .and_then(|(id, _)| {
            entities::require().ok()?.with_entity(world, id, |e| {
                mobs::require().ok().and_then(|m| m.game_mode(e)) == Some(1)
            })
        })
        .unwrap_or(false);
    damage != "minecraft:fall"
        && (damage != "minecraft:out_of_world" || creative)
        && (!State::load(mob).fully_hidden()
            || !matches!(damage, "minecraft:player_attack" | "minecraft:mob_attack"))
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.suppress(mob);
    }
    let (Ok(stacks), Some(v)) = (stacks::require(), mob.view()) else {
        return;
    };
    let Some(stack) = equipment::require().ok().and_then(|eq| {
        if eq.living_held_item(mob, true).as_deref() != Some(PICK) {
            return None;
        }
        eq.living_held_stack(mob, true)
    }) else {
        return;
    };
    if random(2) != 0 {
        return;
    }
    let player_kill = mob_ai::require()
        .ok()
        .and_then(|ai| ai.last_hurt_by(mob))
        .and_then(|(id, _)| {
            entities::require().ok()?.with_entity(world, id, |e| {
                e.view()
                    .is_some_and(|v| v.kind & entities::ENTITY_PLAYER != 0)
            })
        })
        .unwrap_or(false);
    if player_kill {
        stacks.spawn(world, v.position, [0., 0.04, 0.], &stack);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for e in [
        WorldExtension::DescribeState,
        WorldExtension::Survival,
        WorldExtension::Raycast,
        WorldExtension::BlockSolid,
        WorldExtension::FaceSturdy,
        WorldExtension::RawBrightness,
        WorldExtension::Surface,
        WorldExtension::StructureBounds,
    ] {
        c.require_extension(e)?;
    }
    let m = mobs::require()?;
    m.require_extension(MobsExtension::Taming)?;
    m.require_extension(MobsExtension::CriterionTriggers)?;
    entities::require()?.require_extension(entities::EntitiesExtension::Carriers)?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mobs::require_loot()?;
    mob_ai::require_goal_control()?;
    effects::require()?.require_mob_sounds()?;
    equipment::require()?.require_living_hands()?;
    equipment::require()?.require_living_actions()?;
    stacks::require()?;
    stacks::require_ground_entities()?;
    tags::require()?;
    effects::require()?.require_block_hit_sound()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.register_criterion_trigger(reg, UNDERMINE)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:husk",
            attributes: &[
                ("minecraft:max_health", 20.),
                ("minecraft:attack_damage", 3.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 64.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.8, 1.8, 1.53], false, "")?;
    super::register_structure_or_biome_spawn(
        m,
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Ambient,
            weight: 50,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        config::restrict_underminer_spawns().then_some("#alexsmobs:spawns_underminers"),
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.add_goal(
        reg,
        &Goal {
            kind: KIND,
            key: MINE,
            priority: 2,
            controls: goal_control::MOVE | goal_control::LOOK,
        },
    )?;
    ai.add_goal(
        reg,
        &Goal {
            kind: KIND,
            key: WANDER,
            priority: 3,
            controls: goal_control::MOVE,
        },
    )?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:underminer_idle",
        "alexsmobs:underminer_hurt",
        "alexsmobs:underminer_hurt",
        "",
    )?;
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
    fn hall_centers_prefer_nearby_pieces_on_same_level() {
        let piece = |x, y| StructureBounds {
            min: Pos { x, y, z: -2 },
            max: Pos {
                x: x + 4,
                y: y + 3,
                z: 2,
            },
        };
        assert_eq!(
            hall_centers([0., 20., 0.], &[piece(2, 20), piece(2, 23), piece(40, 20)]),
            vec![Pos { x: 4, y: 20, z: 0 }]
        );
    }
    #[test]
    fn pretend_mining_requires_actual_pick_and_visible_miner() {
        let mut s: State = serde_json::from_str(r#"{"initialized":true}"#).unwrap();
        assert!(!s.pick_initialized);
        assert!(s.can_mine(Some(PICK)));
        assert!(!s.can_mine(None));
        assert!(!s.can_mine(Some("minecraft:iron_pickaxe")));
        s.hiding = true;
        assert!(!s.can_mine(Some(PICK)));
    }
    #[test]
    fn hiding_requires_ten_ticks_and_reverses() {
        let mut s = State {
            hiding: true,
            ..Default::default()
        };
        for _ in 0..9 {
            s.advance();
            assert!(!s.fully_hidden());
        }
        s.advance();
        assert!(s.fully_hidden());
        s.hiding = false;
        s.advance();
        assert_eq!(s.hide_ticks, 9);
        assert!(!s.fully_hidden());
    }
    #[test]
    fn ore_request_restarts_only_for_different_item_and_expires() {
        let mut s = State::default();
        s.receive("minecraft:iron_ore".into(), 1199);
        assert_eq!((s.reset, s.cooldown, s.changed), (3199, 0, true));
        s.receive("minecraft:iron_ore".into(), 0);
        assert!(!s.changed);
        s.stop_mining(199);
        assert_eq!(s.cooldown, 40);
        for _ in 0..2000 {
            s.advance();
        }
        assert!(s.given.is_none());
        s.stop_mining(199);
        assert_eq!(s.cooldown, 399);
    }
    #[test]
    fn mining_reveals_only_an_obscured_ore_within_two_blocks() {
        let ore = Pos { x: 0, y: 0, z: 0 };
        assert!(!obscures(ore, ore));
        assert!(obscures(Pos { x: 2, ..ore }, ore));
        assert!(!obscures(Pos { x: 2, y: 1, ..ore }, ore));
        assert_eq!(offsets(3).collect::<Vec<_>>(), [0, 1, -1, 2, -2, 3, -3]);
    }
    #[test]
    fn spawn_and_season_rules() {
        assert!(!spawn_light(63, 0, false, false, 2));
        assert!(!spawn_light(62, 0, false, true, 2));
        assert!(!spawn_light(62, 3, false, false, 2));
        assert!(spawn_light(62, 6, true, true, 6));
        assert_eq!(State::default().variant(false), "dwarf");
        assert_eq!(State::default().variant(true), "herobrine");
    }
}
