//! Alex's Mobs 1.22.9: blue jay.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    equipment,
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks, tags,
};

pub const KIND: &str = "alexsmobs:blue_jay";
pub const MELEE: u64 = 0x424a_1001;
pub const TEMPT: u64 = 0x424a_1002;
pub const FOLLOW: u64 = 0x424a_1003;
pub const WANDER: u64 = 0x424a_1004;
pub const SCATTER: u64 = 0x424a_1005;
pub const ITEMS: u64 = 0x424a_1006;
const BREED: &str = "alexsmobs:blue_jay_breedables";
const TEAM: &str = "alexsmobs:blue_jay_teaming_foods";
const ALERT: &str = "alexsmobs:blue_jay_alert_foods";
const FOOD: &str = "alexsmobs:blue_jay_foodstuffs";
const BIOMES: &str = "#minecraft:is_overworld&#minecraft:is_forest&!minecraft:sparse_jungle|#minecraft:is_overworld&#minecraft:is_taiga|terralith:alpine_grove|terralith:blooming_valley|terralith:lavender_forest|terralith:lavender_valley|terralith:moonlight_grove|terralith:moonlight_valley|terralith:sakura_grove|terralith:sakura_valley|terralith:highlands|terralith:shield_clearing|terralith:valley_clearing|terralith:alpine_highlands|terralith:cloud_forest|terralith:forested_highlands|terralith:lush_valley|terralith:shield|terralith:snowy_maple_forest|terralith:snowy_shield|terralith:temperate_highlands|terralith:wintry_forest|terralith:yosemite_lowlands|terralith:bryce_canyon|terralith:skylands_autumn|biomesoplenty:redwood_forest|minecraft:cherry_grove|biomesoplenty:snowblossom_grove";

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct State {
    flying: bool,
    flight_ticks: u32,
    feeder: Option<[u8; 16]>,
    raccoon: Option<[u8; 16]>,
    feed: u32,
    sing: u32,
    prev_sing: u32,
    blue: u32,
    peck: u8,
    destination: Option<[f64; 3]>,
    flight_destination: bool,
    scare: Option<i32>,
    scatter_destination: Option<[f64; 3]>,
    scatter_cooldown: u8,
    item_target_uuid: Option<[u8; 16]>,
    tempt_cooldown: u8,
    circle: u32,
    circle_limit: u32,
    circle_radius: f64,
    circle_height: f64,
    clockwise: bool,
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
    fn trust(&self) -> bool {
        self.feed > 0 || self.sing > 0 || self.raccoon.is_some() || self.item_target_uuid.is_some()
    }
    fn feed(&mut self, uuid: [u8; 16], direct: bool) {
        self.feeder = Some(uuid);
        self.feed = 1200;
        if direct {
            self.raccoon = None;
        }
    }
    fn timers(&mut self) -> (bool, bool) {
        self.feed = self.feed.saturating_sub(1);
        if self.feed == 0 {
            self.feeder = None;
        }
        let sound = self.sing > 0 && self.prev_sing.is_multiple_of(15);
        self.sing = self.sing.saturating_sub(1);
        let highlight = self.prev_sing < self.sing;
        if highlight {
            self.blue = 1200;
        }
        self.blue = self.blue.saturating_sub(1);
        self.prev_sing = self.sing;
        self.peck = self.peck.saturating_sub(1);
        self.tempt_cooldown = self.tempt_cooldown.saturating_sub(1);
        (sound, highlight)
    }
    fn fly(&mut self, mob: Entity<'_>, enabled: bool) {
        if let Ok(m) = mobs::require() {
            self.flying = enabled && m.age(mob).unwrap_or(0) >= 0;
            m.set_no_gravity(mob, self.flying);
        }
        if !self.flying {
            self.flight_ticks = 0;
        }
    }
    fn circle_start(&mut self) {
        self.circle = 0;
        self.circle_limit = 20 + random(20) as u32;
        self.circle_radius = 0.5 + random(10000) as f64 / 5000.;
        self.circle_height = random(2) as f64;
        self.clockwise = random(2) == 0;
    }
}

fn pos(at: [f64; 3]) -> Pos {
    let [x, y, z] = at.map(|v| v.floor() as i32);
    Pos { x, y, z }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}
fn block(world: World<'_>, p: Pos) -> Option<String> {
    let mut raw = [content::UNLOADED_STATE];
    if !world.read(&[p], &mut raw) || raw[0] == content::UNLOADED_STATE {
        return None;
    }
    Some(
        content::require()
            .ok()?
            .describe_state(raw[0])?
            .split('[')
            .next()?
            .to_owned(),
    )
}
fn tagged_block(id: &str, tag: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains("block", tag, id))
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    world.raw_brightness(p, 0).is_some_and(|l| l > 8)
        && world.fluid_id(p).as_deref() == Some("minecraft:empty")
        && block(world, Pos { y: p.y - 1, ..p }).is_some_and(|id| {
            id == "minecraft:grass_block"
                || tagged_block(&id, "minecraft:leaves")
                || tagged_block(&id, "minecraft:logs")
        })
}
fn living(e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
}
// EntityBlueJay.java:735-748 bypasses the random gate every tenth world tick.
fn scatter_scan_due(game_time: Option<i64>, chance_passed: bool) -> bool {
    chance_passed || game_time.is_some_and(|time| time % 10 == 0)
}
fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3], f64)> {
    let id = mob_ai::require().ok()?.target(mob)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            if living(e) {
                Some((id, e.view()?.position, e.eye_height().unwrap_or(1.)))
            } else {
                None
            }
        })
        .flatten()
}
fn visible(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> bool {
    let Some(v) = mob.view() else { return false };
    let mut eye = v.position;
    eye[1] += mob.eye_height().unwrap_or(0.51);
    world
        .raycast(eye, at, Some(mob.id()))
        .is_some_and(|(b, _)| b.is_none())
}
fn ground(world: World<'_>, mut p: Pos) -> Option<Pos> {
    while p.y > -64 {
        if world.block_solid(p)? || world.fluid_id(p)?.as_str() != "minecraft:empty" {
            return Some(p);
        }
        p.y -= 1;
    }
    None
}
fn over_water(world: World<'_>, p: Pos) -> bool {
    over_water_column(
        p,
        |p| block(world, p),
        |p| world.fluid_id(p).as_deref() != Some("minecraft:empty"),
    )
}
// EntityBlueJay.java:544-549 stops at the first non-air block, not the first solid block.
fn over_water_column(
    mut p: Pos,
    mut block_at: impl FnMut(Pos) -> Option<String>,
    mut has_fluid: impl FnMut(Pos) -> bool,
) -> bool {
    while p.y > -65 {
        let Some(id) = block_at(p) else {
            return true;
        };
        if !matches!(
            id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        ) {
            return id == "minecraft:vine" || has_fluid(p);
        }
        p.y -= 1;
    }
    true
}
fn flight_destination(world: World<'_>, mob: Entity<'_>, from: [f64; 3]) -> Option<[f64; 3]> {
    let v = mob.view()?;
    let radius = (5 + random(5)) as f64;
    let angle = f64::from(v.body_yaw).to_radians() + 3.15 + random(2001) as f64 / 1000. - 1.;
    let g = ground(
        world,
        pos([
            from[0] - radius * angle.sin(),
            v.position[1],
            from[2] + radius * angle.cos(),
        ]),
    )?;
    let height = if block(world, g).is_some_and(|id| tagged_block(&id, "minecraft:leaves")) {
        1 + random(3)
    } else {
        5 + random(5)
    };
    let at = center(Pos {
        y: g.y + height as i32,
        ..g
    });
    (items::distance(v.position, at) > 1. && visible(world, mob, at)).then_some(at)
}
fn land_destination(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    let p = pos(mob.view()?.position);
    for _ in 0..10 {
        let x = p.x + random(21) as i32 - 10;
        let z = p.z + random(21) as i32 - 10;
        let Some(y) = world.surface_height(x, z, abi::heightmap::MOTION_BLOCKING) else {
            continue;
        };
        if (y - p.y).abs() <= 7
            && world.fluid_id(Pos { x, y, z }).as_deref() == Some("minecraft:empty")
        {
            return Some(center(Pos { x, y, z }));
        }
    }
    None
}
fn steer(mob: Entity<'_>, at: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let size = mob.body().map_or(0.5333333333, |b| {
        (0..3).map(|i| b.max[i] - b.min[i]).sum::<f64>() / 3.
    });
    let motion = flight_motion(v.position, v.motion, at, speed, size);
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&EntityChange {
        mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn flight_motion(
    position: [f64; 3],
    motion: [f64; 3],
    at: [f64; 3],
    speed: f64,
    size: f64,
) -> [f64; 3] {
    let d = items::distance(position, at);
    if d < size || d == 0. {
        motion.map(|x| x * 0.5)
    } else {
        std::array::from_fn(|i| motion[i] + (at[i] - position[i]) * speed * 0.05 / d)
    }
}
fn move_to(mob: Entity<'_>, s: &State, at: [f64; 3], speed: f64) {
    if let Ok(ai) = mob_ai::require() {
        if s.flying {
            ai.stop(mob);
            steer(mob, at, speed);
        } else {
            ai.walk_to(mob, at, speed);
        }
    }
}
fn follow_id(world: World<'_>, s: &State) -> Option<i32> {
    let m = mobs::require().ok()?;
    s.raccoon.and_then(|u| m.by_uuid(world, &u)).or_else(|| {
        if s.feed > 0 {
            s.feeder.and_then(|u| m.by_uuid(world, &u))
        } else {
            None
        }
    })
}
fn dropped_food(raw: &[u8]) -> bool {
    items::item(raw).is_some_and(|id| items::tagged(FOOD, &id))
        || stacks::require_inspection().is_ok_and(|i| i.food(raw).is_some())
}
fn item_bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    (at.map(|v| v - 15.5), at.map(|v| v + 16.5))
}
fn item_ready(age: Option<i32>) -> bool {
    age.is_some_and(|age| age > 40)
}
fn empty_main_hand(mob: Entity<'_>) -> bool {
    equipment::require().is_ok_and(|eq| eq.living_held_item(mob, true).is_none())
}
fn dropped(world: World<'_>, mob: Entity<'_>) -> Option<[u8; 16]> {
    let st = stacks::require().ok()?;
    let es = entities::require().ok()?;
    let m = mobs::require().ok()?;
    let at = mob.view()?.position;
    let (min, max) = item_bounds(at);
    es.entities_in(world, min, max, mob.id())
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                if !item_ready(e.age()) || !st.entity_stack(e).is_some_and(|raw| dropped_food(&raw))
                {
                    return None;
                }
                Some((m.uuid(e)?, items::distance(at, e.view()?.position)))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(uuid, _)| uuid)
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    let m = mobs::require().ok()?;
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && living(e)
            && m.game_mode(e) != Some(3)
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| {
                    e.player_inventory_item(slot)
                        .is_some_and(|id| items::tagged(FOOD, &id))
                })
    })
    .map(|(_, p)| p)
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(id) = click.stack.read().and_then(|b| items::item(&b)) else {
        return UseResult::Pass;
    };
    if items::tagged(BREED, &id) && m.feed_breeding(mob, player, &mut click.stack) {
        return UseResult::Success;
    }
    let mut s = State::load(mob);
    if s.feed == 0 && items::tagged(TEAM, &id) {
        let Some(uuid) = m.uuid(player) else {
            return UseResult::Fail;
        };
        s.feed(uuid, true);
        mob.stop_riding();
    } else if s.sing == 0 && items::tagged(ALERT, &id) {
        s.sing = 40;
    } else {
        return UseResult::Pass;
    }
    if !s.save(mob) {
        return UseResult::Fail;
    }
    m.heal(mob, 3.);
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}
pub(super) fn bond(world: World<'_>, raccoon: Entity<'_>, feeder: [u8; 16]) -> bool {
    let (Ok(es), Ok(m), Some(body), Some(uuid)) = (
        entities::require(),
        mobs::require(),
        raccoon.body(),
        mobs::require().ok().and_then(|m| m.uuid(raccoon)),
    ) else {
        return false;
    };
    let mut any = false;
    for id in es.entities_in(
        world,
        body.min.map(|v| v - 48.),
        body.max.map(|v| v + 48.),
        raccoon.id(),
    ) {
        es.with_entity(world, id, |jay| {
            if m.kind(jay) == Some(KIND) {
                let mut s = State::load(jay);
                if s.feed > 0 && s.feeder == Some(feeder) {
                    s.raccoon = Some(uuid);
                    s.feed = 0;
                    any |= s.save(jay);
                }
            }
        });
    }
    any
}
pub(super) fn interact_raccoon(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    if !click
        .stack
        .read()
        .and_then(|b| items::item(&b))
        .is_some_and(|id| items::tagged("alexsmobs:raccoon_teaming_foods", &id))
    {
        return UseResult::Pass;
    }
    if m.uuid(player)
        .is_some_and(|uuid| bond(click.world, mob, uuid))
    {
        if !click.creative {
            click.stack.shrink(1);
        }
        UseResult::Success
    } else {
        UseResult::Pass
    }
}
fn highlight(world: World<'_>, mob: Entity<'_>) {
    let (Ok(es), Ok(fx), Some(b)) = (entities::require(), effects::require(), mob.body()) else {
        return;
    };
    for id in es.entities_in(
        world,
        [b.min[0] - 64., -64., b.min[2] - 64.],
        [b.max[0] + 64., 320., b.max[2] + 64.],
        mob.id(),
    ) {
        es.with_entity(world, id, |e| {
            // shortcut: SDK has no Enemy classification, use shared vanilla monster list.
            if super::tasmanian_devil::monster(e.registry_id()) {
                fx.add_effect_with_flags(e, "minecraft:glowing", 1200, 0, true, false, true);
            }
        });
    }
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
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, ty) in [
            (native::SWIM, 0, 1., ""),
            (native::FOLLOW_PARENT, 3, 1., ""),
            (native::LOOK_AT_ENTITY, 8, 6., "minecraft:player"),
            (native::LOOK_AROUND, 10, 1., ""),
            (native::REVENGE, 4, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, ty);
        }
    }
    let mut s = State::load(mob);
    if s.flying {
        s.flight_ticks = s.flight_ticks.saturating_add(1);
        if mob.vehicle().is_some()
            || m.is_in_love(mob) == Some(true)
            || (v.on_ground && s.flight_ticks > 10)
        {
            s.fly(mob, false);
        } else {
            s.fly(mob, true);
        }
    } else {
        s.fly(mob, false);
    }
    if let Some(id) = s.raccoon.and_then(|u| m.by_uuid(world, &u)) {
        if target(world, mob).is_some() {
            if mob.vehicle().is_some() {
                mob.stop_riding();
            }
        } else if let Some(Some(enemy)) = es.with_entity(world, id, |r| ai.target(r))
            && es
                .with_entity(world, enemy, |e| living(e) && !m.allied(mob, e))
                .unwrap_or(false)
        {
            ai.set_target(world, mob, Some(enemy));
        }
    }
    if mob.water_contact().is_some_and(|(water, _, _)| water) && v.motion[1] > 0. {
        let mut motion = v.motion;
        motion[1] *= 0.5;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    let (sound, glow) = s.timers();
    if glow {
        highlight(world, mob);
    }
    if sound && let Ok(fx) = effects::require() {
        fx.play_sound(world, v.position, "alexsmobs:blue_jay_song", 5, 1., 1.);
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.peck > 0 {
                "attack"
            } else if s.sing > 0 {
                "sing"
            } else if s.flying {
                "fly"
            } else {
                ""
            },
            if s.blue > 0 { "blue" } else { "" },
        );
    }
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, MELEE | TEMPT | FOLLOW | WANDER | SCATTER | ITEMS)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Ok(es), Some(v)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        match key {
            WANDER => s.destination = None,
            SCATTER => {
                s.scare = None;
                s.scatter_destination = None;
            }
            ITEMS => s.item_target_uuid = None,
            TEMPT => s.tempt_cooldown = 100,
            MELEE => {
                s.circle_start();
                if v.on_ground {
                    s.fly(mob, false);
                }
            }
            _ => {}
        }
        ai.stop(mob);
        s.save(mob);
        return false;
    }
    let enemy = target(world, mob);
    let checking = matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    match key {
        MELEE => {
            let Some((id, at, eye)) = enemy else {
                return false;
            };
            if checking {
                return true;
            }
            if phase == goal_phase::START {
                s.circle_start();
            }
            if phase == goal_phase::TICK {
                if s.flying {
                    s.circle += 1;
                }
                if items::distance(v.position, at) < 3. {
                    s.peck = 7;
                    es.with_entity(world, id, |e| e.hurt_by(mob.id(), "minecraft:generic", 1.));
                    s.circle_start();
                    if v.on_ground {
                        s.fly(mob, false);
                    }
                }
                let mut dest = at;
                if s.circle > s.circle_limit {
                    dest[1] += eye / 2.;
                } else {
                    let angle = (13. * f64::from(s.circle)).to_radians()
                        * if s.clockwise { -1. } else { 1. };
                    let candidate = [
                        at[0] + s.circle_radius * angle.sin(),
                        at[1] + s.circle_height,
                        at[2] + s.circle_radius * angle.cos(),
                    ];
                    if block(world, pos(candidate)).as_deref() == Some("minecraft:air") {
                        dest = candidate;
                    }
                    dest[1] += eye + 0.2;
                }
                s.fly(mob, true);
                move_to(mob, &s, dest, 1.6);
            }
        }
        TEMPT => {
            if phase == goal_phase::CAN_START && s.tempt_cooldown > 0 {
                return false;
            }
            let at = tempting(world, mob);
            if checking {
                return at.is_some();
            }
            if let Some(at) = at {
                if v.on_ground {
                    s.fly(mob, false);
                }
                ai.look_at(mob, at);
                if items::distance(v.position, at) < 2.5 {
                    ai.stop(mob);
                } else {
                    move_to(mob, &s, at, 1.);
                }
            }
        }
        FOLLOW => {
            if enemy.is_some() || mob.vehicle().is_some() {
                return false;
            }
            let Some(id) = follow_id(world, &s) else {
                return false;
            };
            let Some(Some((at, is_raccoon, empty))) = es.with_entity(world, id, |e| {
                living(e).then_some((
                    e.view()?.position,
                    m.kind(e) == Some(super::pack2::RACCOON),
                    m.passengers(e).is_empty(),
                ))
            }) else {
                return false;
            };
            if checking {
                return true;
            }
            let d = items::distance(v.position, at);
            if is_raccoon && d > 40. {
                mob.set_position(at);
            }
            if is_raccoon && d < 1. && empty {
                mob.start_riding(id, false);
                s.fly(mob, false);
            } else {
                if d > 6. {
                    s.fly(mob, true);
                }
                if s.flying && v.on_ground && d < 3. {
                    s.fly(mob, false);
                }
                move_to(mob, &s, at, 1.);
            }
        }
        ITEMS => {
            if enemy.is_some() || mob.vehicle().is_some() {
                return false;
            }
            if phase == goal_phase::CAN_START {
                if !empty_main_hand(mob) {
                    return false;
                }
                s.item_target_uuid = dropped(world, mob);
                return s.save(mob) && s.item_target_uuid.is_some();
            }
            let candidate = s
                .item_target_uuid
                .and_then(|uuid| m.by_uuid(world, &uuid))
                .and_then(|id| {
                    es.with_entity(world, id, |e| {
                        stacks::require().ok()?.entity_stack(e)?;
                        Some((id, e.view()?.position))
                    })
                    .flatten()
                });
            if phase == goal_phase::CONTINUE {
                return candidate.is_some() && (s.flying || ai.navigating(mob));
            }
            if let Some((id, mut at)) = candidate {
                let d = items::distance(v.position, at);
                if d < 2. {
                    s.peck = 7;
                }
                if d < 1. && empty_main_hand(mob) {
                    if phase == goal_phase::TICK
                        && let Ok(st) = stacks::require()
                    {
                        es.with_entity(world, id, |e| {
                            let Some(raw) = st.entity_stack(e) else {
                                return;
                            };
                            if !dropped_food(&raw) {
                                return;
                            }
                            let thrower = st.thrower(e);
                            if st.take_one(e, &raw).is_some() {
                                m.heal(mob, 3.);
                                if let (Some(uuid), Some(item)) = (thrower, items::item(&raw)) {
                                    if items::tagged(TEAM, &item) {
                                        s.feed(uuid, false);
                                        mob.stop_riding();
                                    }
                                    if items::tagged(ALERT, &item) {
                                        s.sing = 40;
                                    }
                                }
                                s.item_target_uuid = None;
                            }
                        });
                    }
                } else {
                    if d > 8. || s.flying {
                        s.fly(mob, true);
                        if !visible(world, mob, at) {
                            at[1] = v.position[1] + 1.;
                        } else if (v.position[0] - at[0]).hypot(v.position[2] - at[2]) >= 5. {
                            at[1] += 1.8;
                        }
                    }
                    move_to(mob, &s, at, 1.);
                }
            }
        }
        WANDER => {
            if phase == goal_phase::CAN_START {
                if enemy.is_some()
                    || mob.vehicle().is_some()
                    || s.item_target_uuid.is_some()
                    || s.sing > 0
                    || (!s.flying && random(45) != 0)
                {
                    return false;
                }
                let water = over_water(world, pos(v.position));
                s.flight_destination = m.age(mob).unwrap_or(0) >= 0
                    && (water
                        || if v.on_ground {
                            random(2) == 0
                        } else {
                            random(5) > 0 && s.flight_ticks < 200
                        });
                s.destination = if s.flight_destination {
                    flight_destination(world, mob, v.position)
                } else {
                    land_destination(world, mob)
                };
                return s.save(mob) && s.destination.is_some();
            }
            let Some(at) = s.destination else {
                return false;
            };
            if phase == goal_phase::CONTINUE {
                return if s.flight_destination {
                    s.flying && items::distance(v.position, at).powi(2) > 5.
                } else {
                    ai.navigating(mob)
                };
            }
            if phase == goal_phase::START && s.flight_destination {
                s.fly(mob, true);
            }
            if !s.flight_destination && v.on_ground {
                s.fly(mob, false);
            }
            move_to(mob, &s, at, 1.);
        }
        SCATTER => {
            if phase == goal_phase::CAN_START {
                if enemy.is_some()
                    || mob.vehicle().is_some()
                    || s.trust()
                    || !scatter_scan_due(world.game_time(), random(8) == 0)
                {
                    return false;
                }
                s.scare = items::nearest(world, mob, 4., |e| {
                    living(e)
                        && ((e.registry_id() == "minecraft:player" && m.game_mode(e) != Some(1))
                            || tags::require().is_ok_and(|t| {
                                t.contains(
                                    "entity_type",
                                    "alexsmobs:scatters_crows",
                                    m.kind(e).unwrap_or(e.registry_id()),
                                )
                            }))
                })
                .map(|(id, _)| id);
                return s.save(mob) && s.scare.is_some();
            }
            let Some(id) = s.scare else { return false };
            let Some(Some(at)) = es.with_entity(world, id, |e| e.view().map(|v| v.position)) else {
                return false;
            };
            if items::distance(v.position, at) > 20. {
                return false;
            }
            if phase == goal_phase::CONTINUE {
                return true;
            }
            s.scatter_cooldown = s.scatter_cooldown.saturating_sub(1);
            if s.scatter_destination
                .is_some_and(|p| !visible(world, mob, p))
                && s.scatter_cooldown == 0
            {
                s.scatter_destination = None;
                s.scatter_cooldown = 30;
            }
            if v.on_ground
                || s.scatter_destination
                    .is_none_or(|p| items::distance(v.position, p).powi(2) < 3.)
            {
                s.scatter_destination =
                    flight_destination(world, mob, at).filter(|p| p[1] > v.position[1]);
            }
            if let Some(p) = s.scatter_destination {
                s.fly(mob, true);
                move_to(mob, &s, p, 1.);
            }
        }
        _ => return false,
    }
    s.save(mob);
    false
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/blue_jay");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for ext in [
        WorldExtension::DescribeState,
        WorldExtension::FluidId,
        WorldExtension::Surface,
        WorldExtension::Raycast,
        WorldExtension::BlockSolid,
        WorldExtension::RawBrightness,
    ] {
        c.require_extension(ext)?;
    }
    let m = mobs::require()?;
    m.require_extension(MobsExtension::Taming)?;
    m.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_lifecycle()?;
    mobs::require_presentation()?;
    mob_ai::require_goal_control()?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_effect_flags()?;
    let e = entities::require()?;
    e.require_extension(entities::EntitiesExtension::WaterContact)?;
    e.require_extension(entities::EntitiesExtension::PlayerInventory)?;
    stacks::require()?.require_pickup()?;
    equipment::require()?.require_living_hands()?;
    stacks::require_inspection()?;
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
                ("minecraft:max_health", 10.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.5, 0.6, 0.6 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 16,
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
        (ITEMS, 1, goal_control::MOVE | goal_control::LOOK),
        (MELEE, 2, goal_control::MOVE),
        (TEMPT, 4, goal_control::MOVE | goal_control::LOOK),
        (FOLLOW, 5, goal_control::MOVE | goal_control::LOOK),
        (WANDER, 6, goal_control::MOVE),
        (SCATTER, 7, goal_control::MOVE),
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
    m.add_breeding_goal(reg, KIND, 1, 1.)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:blue_jay_idle",
        "alexsmobs:blue_jay_hurt",
        "alexsmobs:blue_jay_hurt",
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
    fn dropped_food_admission_uses_offset_cube_and_strict_age() {
        let (min, max) = item_bounds([0., 64., 0.]);
        for i in 0..3 {
            assert!((max[i] - min[i] - 32.).abs() < 1e-9);
        }
        assert!((min[1] - 48.5).abs() < 1e-9);
        assert!(!item_ready(Some(40)));
        assert!(item_ready(Some(41)));
        assert!(!item_ready(None));
        let mut s = State {
            tempt_cooldown: 100,
            ..Default::default()
        };
        for _ in 0..100 {
            s.timers();
        }
        assert_eq!(s.tempt_cooldown, 0);
    }
    #[test]
    fn idle_flight_checks_first_non_air_block_and_void_boundary() {
        let start = Pos { x: 0, y: 70, z: 0 };
        let above = |id: &str, fluid: bool| {
            over_water_column(
                start,
                |p| {
                    Some(
                        if p.y > 68 {
                            "minecraft:cave_air"
                        } else if p.y == 68 {
                            id
                        } else {
                            "minecraft:water"
                        }
                        .to_owned(),
                    )
                },
                |p| p.y < 68 || (p.y == 68 && fluid),
            )
        };
        assert!(above("minecraft:vine", false));
        assert!(above("minecraft:water", true));
        assert!(!above("minecraft:short_grass", false));
        assert!(!above("minecraft:stone", false));
        assert!(!over_water_column(
            Pos { y: -64, ..start },
            |_| Some("minecraft:stone".to_owned()),
            |_| false,
        ));
        assert!(over_water_column(
            Pos { y: -64, ..start },
            |_| Some("minecraft:void_air".to_owned()),
            |_| false,
        ));
    }
    #[test]
    fn scatter_scans_every_tenth_world_tick_even_when_chance_fails() {
        for time in 0..30 {
            assert_eq!(scatter_scan_due(Some(time), false), time % 10 == 0);
            assert!(scatter_scan_due(Some(time), true));
        }
        assert!(!scatter_scan_due(None, false));
    }
    #[test]
    fn flight_controller_accelerates_and_brakes_at_body_size() {
        let velocity = flight_motion([0.; 3], [0.; 3], [3., 4., 0.], 1.6, 0.53);
        assert!((velocity[0] - 0.048).abs() < 1e-9);
        assert!((velocity[1] - 0.064).abs() < 1e-9);
        assert_eq!(
            flight_motion([0.; 3], [0.2, 0.4, 0.], [0.2, 0., 0.], 1., 0.53),
            [0.1, 0.2, 0.]
        );
    }
    #[test]
    fn feed_and_song_timers() {
        let mut s = State::default();
        s.feed([1; 16], true);
        assert_eq!(s.feed, 1200);
        assert!(s.trust());
        s.sing = 40;
        let mut sounds = 0;
        for i in 0..40 {
            let (sound, glow) = s.timers();
            sounds += u32::from(sound);
            assert_eq!(glow, i == 0);
        }
        assert_eq!(sounds, 3);
        assert_eq!(s.blue, 1160);
        assert_eq!(s.sing, 0);
        for _ in 40..1200 {
            s.timers();
        }
        assert_eq!(s.feeder, None);
        assert!(!s.trust());
        assert_eq!(s.blue, 0);
    }
    #[test]
    fn direct_feeding_breaks_bond_but_dropped_food_does_not() {
        let mut s = State {
            raccoon: Some([2; 16]),
            ..Default::default()
        };
        s.feed([3; 16], false);
        assert_eq!(s.raccoon, Some([2; 16]));
        s.feed([3; 16], true);
        assert_eq!(s.raccoon, None);
        let decoded: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(decoded.feeder, Some([3; 16]));
        assert_eq!(decoded.feed, 1200);
    }
}
