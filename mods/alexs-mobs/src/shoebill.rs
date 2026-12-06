//! Shoebill fishing, feeding, hunting and flight (Alex's Mobs 1.22.9).
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi, container_loot,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnLocation},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:shoebill";
pub const FISH: u64 = 6301;
pub const MELEE: u64 = 6302;
pub const FLEE: u64 = 6303;
pub const ITEMS: u64 = 6304;
pub const IDLE: u64 = 6305;
pub const WADE: u64 = 6306;
pub const LOOK: u64 = 6307;
pub const TEMPT: u64 = 6308;
const SOUND: &str = "alexsmobs:shoebill_hurt";
const FOOD: &str = "alexsmobs:shoebill_foodstuffs";
const LUCK: &str = "alexsmobs:shoebill_luck_foods";
const LURE: &str = "alexsmobs:shoebill_lure_foods";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct State {
    cooldown: u16,
    luck: u8,
    lure: u8,
    revenge: u16,
    flying: bool,
    animation: u8,
    animation_tick: u8,
    water: Option<[i32; 3]>,
    idle: u16,
    navigate: u16,
    flight_ticks: u16,
    flight_target: Option<[f64; 3]>,
    #[serde(default)]
    tempt_delay: u8,
}
impl Default for State {
    fn default() -> Self {
        Self {
            cooldown: cooldown(0, random(1200) as u16),
            luck: 0,
            lure: 0,
            revenge: 0,
            flying: false,
            animation: 0,
            animation_tick: 0,
            water: None,
            idle: 0,
            navigate: 0,
            flight_ticks: 0,
            flight_target: None,
            tempt_delay: 0,
        }
    }
}
impl State {
    fn can_tempt(&mut self) -> bool {
        if self.tempt_delay == 0 {
            return true;
        }
        self.tempt_delay -= 1;
        false
    }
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
    fn animate(&mut self, animation: u8) {
        if self.animation != animation {
            self.animation = animation;
            self.animation_tick = 0;
        }
    }
    fn upgrade(&mut self, food: Upgrade, hand: bool) -> bool {
        match food {
            Upgrade::Luck if self.luck < 10 => self.luck += 1,
            Upgrade::Lure if self.lure < 10 => {
                self.lure += 1;
                if hand {
                    self.cooldown = self.cooldown.saturating_sub(200).clamp(200, 2400);
                }
            }
            _ => return false,
        }
        true
    }
    fn stop_fishing(&mut self) {
        self.water = None;
        self.idle = 0;
        self.navigate = 0;
    }
}
fn cooldown(lure: u8, roll: u16) -> u16 {
    (1200 + roll).saturating_sub(u16::from(lure) * 120).max(200)
}
#[derive(Clone, Copy)]
enum Upgrade {
    Luck,
    Lure,
}
fn upgrade(id: &str) -> Option<Upgrade> {
    if items::tagged(LUCK, id) {
        Some(Upgrade::Luck)
    } else if items::tagged(LURE, id) {
        Some(Upgrade::Lure)
    } else {
        None
    }
}
fn accepts(s: &State, id: &str) -> bool {
    items::tagged(FOOD, id)
        || match upgrade(id) {
            Some(Upgrade::Luck) => s.luck < 10,
            Some(Upgrade::Lure) => s.lure < 10,
            None => false,
        }
}
fn eat(world: World<'_>, mob: Entity<'_>) {
    if let (Ok(e), Some(v)) = (effects::require(), mob.view()) {
        e.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
    }
    super::desert::mob_sound(world, mob, "minecraft:entity.cat.eat", 1.);
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let Some(mob) = click.mob else {
        return UseResult::Pass;
    };
    if mob.flags() & entities::ENTITY_ALIVE == 0 {
        return UseResult::Pass;
    }
    let Some(id) = click.stack.read().and_then(|b| items::item(&b)) else {
        return UseResult::Pass;
    };
    let Some(food) = upgrade(&id) else {
        return UseResult::Pass;
    };
    let mut s = State::load(mob);
    if s.upgrade(food, true) {
        if !s.save(mob) {
            return UseResult::Fail;
        }
        click.stack.shrink(1);
        eat(click.world, mob);
        if let (Ok(e), Some(v)) = (effects::require(), mob.view()) {
            e.particles_with_options(
                click.world,
                "minecraft:item",
                [v.position[0], v.position[1] + 1.125, v.position[2]],
                [0.4, 0.375, 0.4],
                0.02,
                6 + random(3) as u32,
                effects::ParticleOption::Item(&id),
                None,
            );
        }
    } else if s.animation == 0 {
        s.animate(2);
        s.save(mob);
    }
    UseResult::Success
}
fn fish_type(id: &str) -> bool {
    matches!(
        id,
        "minecraft:cod" | "minecraft:salmon" | "minecraft:pufferfish" | "minecraft:tropical_fish"
    )
}
fn prey(mob: Entity<'_>) -> bool {
    let Ok(m) = mobs::require() else { return false };
    match m.kind(mob).unwrap_or_else(|| mob.registry_id()) {
        "alexsmobs:terrapin" => true,
        "minecraft:turtle"
        | "alexsmobs:alligator_snapping_turtle"
        | "alexsmobs:crocodile"
        | "alexsmobs:caiman" => m.age(mob).is_some_and(|age| age < 0),
        id => fish_type(id),
    }
}
fn visible(world: World<'_>, mob: Entity<'_>, target: [f64; 3]) -> bool {
    mob.view().is_some_and(|v| {
        let mut eye = v.position;
        eye[1] += mob.eye_height().unwrap_or(1.275);
        world
            .raycast(eye, target, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
    })
}
fn target(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let ai = mob_ai::require().ok()?;
    let id = ai.target(mob)?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            if e.is_attackable() == Some(true) {
                Some((id, e.view()?.position))
            } else {
                None
            }
        })
        .flatten()
}
fn select_prey(world: World<'_>, mob: Entity<'_>) {
    let Ok(ai) = mob_ai::require() else { return };
    if target(world, mob).is_some() {
        return;
    }
    ai.set_target(world, mob, None);
    for (chance, kind) in [(30, 0), (40, 1), (40, 2), (40, 3), (40, 4), (100, 5)] {
        if random(chance) != 0 {
            continue;
        }
        let found = items::nearest(world, mob, 32., |e| {
            if e.is_attackable() != Some(true) || !prey(e) {
                return false;
            }
            let id = mobs::require()
                .ok()
                .and_then(|m| m.kind(e))
                .unwrap_or_else(|| e.registry_id());
            // All six released prey goals disable the sight requirement.
            // The animation's actual strike still requires line of sight.
            match kind {
                0 => fish_type(id),
                1 => id == "alexsmobs:alligator_snapping_turtle",
                2 => id == "minecraft:turtle",
                3 => id == "alexsmobs:crocodile",
                4 => id == "alexsmobs:caiman",
                _ => id == "alexsmobs:terrapin",
            }
        });
        if let Some((id, position)) = found {
            // Only the fish and terrapin selectors set TargetGoal.mustReach.
            if matches!(kind, 0 | 5) && ai.navigation_reaches(mob, position, 1.5) != Some(true) {
                continue;
            }
            ai.set_target(world, mob, Some(id));
            break;
        }
    }
}
pub fn hurt(world: World<'_>, mob: Entity<'_>, _: &str, _: f32, _: f32, _: f32) {
    let (Ok(ai), Ok(api), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return;
    };
    let Some((attacker, hit)) = ai.last_hurt_by(mob) else {
        return;
    };
    if mob.age().is_none_or(|age| age.saturating_sub(hit) > 1) {
        return;
    }
    if !api
        .with_entity(world, attacker, |e| !fish_type(e.registry_id()))
        .unwrap_or(false)
    {
        return;
    }
    let flee = 100 + random(150) as u16;
    let mark = |e: Entity<'_>| {
        if m.kind(e) == Some(KIND) {
            let mut s = State::load(e);
            s.revenge = flee;
            s.save(e);
        }
    };
    mark(mob);
    let [x, y, z] = v.position;
    for id in api.entities_in(
        world,
        [x - 15., y - 7.5, z - 15.],
        [x + 15., y + 7.5, z + 15.],
        mob.id(),
    ) {
        api.with_entity(world, id, mark);
    }
    // HurtByTargetGoal excludes players. Other attackers may be fought before flight.
    if api
        .with_entity(world, attacker, |e| {
            e.registry_id() != "minecraft:player" && e.is_attackable() == Some(true)
        })
        .unwrap_or(false)
    {
        ai.set_target(world, mob, Some(attacker));
    }
}
fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn dry(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:empty" | ""))
}
fn empty(world: World<'_>, p: Pos) -> bool {
    let mut states = [0];
    world.read(&[p], &mut states)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(states[0]))
            .is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
}
fn should_wade(world: World<'_>, position: [f64; 3]) -> bool {
    let p = pos(position);
    world
        .fluid_id(p)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:lava" | "minecraft:flowing_lava"))
        || (water(world, p) && water(world, Pos { y: p.y + 1, ..p }))
}
fn fishing_site(world: World<'_>, mob: Entity<'_>) -> Option<Pos> {
    let p = pos(mob.view()?.position);
    if mob.flags() & abi::ENTITY_IN_WATER != 0 {
        return Some(p);
    }
    let mut result = None;
    for _ in 0..15 {
        let mut q = Pos {
            x: p.x + random(32) as i32 - 16,
            y: p.y + 3,
            z: p.z + random(32) as i32 - 16,
        };
        while q.y > 1 && empty(world, q) {
            q.y -= 1;
        }
        if water(world, q)
            && [(0, -1), (0, 1), (-1, 0), (1, 0)]
                .into_iter()
                .any(|(x, z)| {
                    let adjacent = Pos {
                        x: q.x + x,
                        z: q.z + z,
                        ..q
                    };
                    dry(world, adjacent)
                        && dry(
                            world,
                            Pos {
                                y: q.y + 1,
                                ..adjacent
                            },
                        )
                })
        {
            result = Some(q);
        }
    }
    result
}
// The Java fishing context has luck but no fishing-hook entity, so open-water treasure
// is excluded. Choose the two eligible pools with the original quality-adjusted weights.
// shortcut: native explicit rolls use an entity context, not a fishing context; use
// the vanilla fish/junk subtables and select their outer weights here until fishing rolls exist.
fn fishing_table(luck: u8, roll: u64) -> &'static str {
    let fish = 85 - u64::from(luck).div_ceil(2);
    if roll < fish {
        "minecraft:gameplay/fishing/fish"
    } else {
        "minecraft:gameplay/fishing/junk"
    }
}
fn fishing_weight(luck: u8) -> u64 {
    85 - u64::from(luck).div_ceil(2) + 10_u64.saturating_sub(u64::from(luck))
}
fn catch(world: World<'_>, mob: Entity<'_>, luck: u8) {
    let (Ok(loot), Ok(stacks), Ok(effects), Some(v)) = (
        container_loot::require(),
        stacks::require(),
        effects::require(),
        mob.view(),
    ) else {
        return;
    };
    effects.emit_game_event(
        world,
        "minecraft:item_interact_start",
        v.position,
        Some(mob.id()),
    );
    effects.play_sound(
        world,
        v.position,
        "minecraft:entity.generic.splash",
        abi::SOUND_NEUTRAL,
        0.7,
        0.5 + random(1000) as f32 / 1000.,
    );
    let table = fishing_table(luck, random(fishing_weight(luck)));
    if let Some(items) = loot.roll_entity(
        world,
        pos(v.position),
        table,
        "minecraft:chicken",
        "minecraft:generic",
        random(i64::MAX as u64) as i64,
    ) {
        for item in items {
            let mut at = v.position;
            at[0] += 0.5;
            stacks.spawn(world, at, [0.; 3], &item);
        }
    }
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    s.cooldown = s.cooldown.saturating_sub(1);
    s.revenge = s.revenge.saturating_sub(1);
    mob.set_step_height(if mob.flags() & abi::ENTITY_IN_WATER != 0 {
        1.2
    } else {
        0.6
    });
    m.set_no_gravity(mob, s.flying);
    if s.animation == 0 && random(700) == 0 {
        s.animate(2);
    }
    if s.animation != 0 {
        if s.animation == 3
            && s.animation_tick == 9
            && let Some((id, at)) = target(world, mob)
            && visible(world, mob, at)
        {
            if let Ok(api) = entities::require() {
                api.with_entity(world, id, |e| {
                    if let Some(t) = e.view() {
                        let dx = t.position[0] - v.position[0];
                        let dz = t.position[2] - v.position[2];
                        let norm = dx.hypot(dz);
                        if norm > 0.001 {
                            let resistance = mobs::require_lifecycle()
                                .ok()
                                .and_then(|m| m.attribute_base(e, "minecraft:knockback_resistance"))
                                .unwrap_or(0.)
                                .clamp(0., 1.);
                            let strength = 0.3 * (1. - resistance);
                            if strength == 0. {
                                return;
                            }
                            e.change(&abi::EntityChange {
                                mask: abi::SET_MOTION,
                                motion: [
                                    t.motion[0] * 0.5 - dx / norm * strength,
                                    if t.on_ground {
                                        (t.motion[1] * 0.5 + strength).min(0.4)
                                    } else {
                                        t.motion[1]
                                    },
                                    t.motion[2] * 0.5 - dz / norm * strength,
                                ],
                                ..Default::default()
                            });
                        }
                    }
                });
            }
            let damage = mobs::require_lifecycle()
                .ok()
                .and_then(|m| m.attribute_base(mob, "minecraft:attack_damage"))
                .unwrap_or(4.);
            ai.attack(world, mob, id, damage as f32);
        }
        s.animation_tick += 1;
        if s.animation_tick >= if s.animation == 1 { 40 } else { 20 } {
            s.animate(0);
        }
    }
    if s.revenge == 0
        && let Some((id, _)) = target(world, mob)
        && let Ok(api) = entities::require()
        && api.with_entity(world, id, |e| !prey(e)).unwrap_or(true)
    {
        ai.set_target(world, mob, None);
    }
    if !s.flying {
        select_prey(world, mob);
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.flying { "flying" } else { "" },
            match s.animation {
                1 => "fish",
                2 => "beakshake",
                3 => "attack",
                _ => "",
            },
        );
    }
    s.save(mob);
}
fn flee_target(world: World<'_>, mob: Entity<'_>, s: &State) -> Option<[f64; 3]> {
    let v = mob.view()?;
    let angle = f64::from(v.body_yaw).to_radians() + 3.15 + random(2001) as f64 / 1000. - 1.;
    let radius = -0.75 * (0.7 * 6.) * 3. - random(24) as f64;
    let mut p = pos([
        v.position[0] + radius * (std::f64::consts::PI + angle).sin(),
        0.,
        v.position[2] + radius * angle.cos(),
    ]);
    let ground = world.surface_height(p.x, p.z, abi::heightmap::MOTION_BLOCKING_NO_LEAVES)?;
    p.y = if s.revenge == 0 {
        ground
    } else if v.position[1] as i32 - ground > 8 {
        4 + random(10) as i32
    } else {
        v.position[1] as i32 + 1 + random(6) as i32
    };
    let at = center(p);
    (visible(world, mob, at) && (s.revenge == 0 || items::distance(v.position, at).powi(2) > 6.))
        .then_some(at)
}
pub fn owns(key: u64) -> bool {
    matches!(
        key,
        FISH | MELEE | FLEE | ITEMS | IDLE | WADE | LOOK | TEMPT
    )
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| {
                    e.player_inventory_item(slot)
                        .is_some_and(|id| items::tagged(FOOD, &id))
                })
    })
    .map(|(_, at)| at)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(m), Some(v)) = (mob_ai::require(), mobs::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    match (key, phase) {
        (TEMPT, goal_phase::CAN_START) => {
            if !s.can_tempt() {
                s.save(mob);
                return false;
            }
            return tempting(world, mob).is_some();
        }
        (TEMPT, goal_phase::CONTINUE) => return tempting(world, mob).is_some(),
        (TEMPT, goal_phase::TICK) => {
            if let Some(at) = tempting(world, mob) {
                ai.look_at(mob, at);
                if items::distance(v.position, at) < 2.5 {
                    ai.stop(mob);
                } else {
                    ai.walk_to(mob, at, 1.1);
                }
            }
        }
        (TEMPT, goal_phase::STOP) => {
            s.tempt_delay = 100;
            ai.stop(mob);
        }
        (WADE, goal_phase::CAN_START | goal_phase::CONTINUE) => {
            return should_wade(world, v.position);
        }
        (WADE, goal_phase::TICK) => {
            if random(5) != 0 {
                // The SDK exposes velocity, not the native jump controller.
                mob.change(&abi::EntityChange {
                    mask: abi::SET_MOTION,
                    motion: [v.motion[0], v.motion[1] + 0.04, v.motion[2]],
                    ..Default::default()
                });
            }
            return false;
        }
        (LOOK, goal_phase::CAN_START | goal_phase::CONTINUE) => return !s.flying,
        (LOOK, goal_phase::TICK) => {
            if let Some((_, at)) =
                items::nearest(world, mob, 6., |e| e.registry_id() == "minecraft:player")
            {
                ai.look_at(mob, at);
            } else if random(40) == 0 {
                ai.look_at(
                    mob,
                    [
                        v.position[0] + random(7) as f64 - 3.,
                        v.position[1] + 1.275,
                        v.position[2] + random(7) as f64 - 3.,
                    ],
                );
            }
            return false;
        }
        (FISH, goal_phase::CAN_START) => {
            if s.cooldown != 0 || s.flying || s.revenge != 0 || random(30) != 0 {
                return false;
            }
            let Some(p) = fishing_site(world, mob) else {
                return false;
            };
            s.water = Some([p.x, p.y, p.z]);
            return s.save(mob);
        }
        (FISH, goal_phase::CONTINUE) => {
            return s.water.is_some() && s.cooldown == 0 && s.revenge == 0 && !s.flying;
        }
        (FISH, goal_phase::TICK) => {
            if let Some([x, y, z]) = s.water {
                let at = center(Pos { x, y, z });
                if items::distance(v.position, at) <= 1. {
                    s.navigate = 0;
                    s.idle += 1;
                    ai.stop(mob);
                    ai.look_at(mob, at);
                    if s.idle > 25 {
                        s.animate(1);
                    }
                    if s.idle > 45 && s.animation == 1 {
                        catch(world, mob, s.luck);
                        s.cooldown = cooldown(s.lure, random(1200) as u16);
                        s.stop_fishing();
                    }
                } else {
                    s.navigate += 1;
                    ai.walk_to(mob, [x as f64, y as f64, z as f64], 1.2);
                }
                if s.navigate > 3600 {
                    s.stop_fishing();
                    ai.stop(mob);
                }
            }
        }
        (FISH, goal_phase::STOP) => {
            s.stop_fishing();
            ai.stop(mob);
        }
        (MELEE, goal_phase::CAN_START | goal_phase::CONTINUE) => {
            return !s.flying && target(world, mob).is_some();
        }
        (MELEE, goal_phase::TICK) => {
            if let Some((id, at)) = target(world, mob) {
                ai.look_at(mob, at);
                let reach = mob_ai::require_goal_control().is_ok_and(|g| {
                    g.target_predicates(mob, id) & mob_ai::native_target_predicate::IN_MELEE_RANGE
                        != 0
                });
                if reach && visible(world, mob, at) {
                    ai.stop(mob);
                    if s.animation == 0 {
                        s.animate(3);
                    }
                } else {
                    ai.walk_to(mob, at, 1.2);
                }
            }
        }
        (MELEE, goal_phase::STOP) => ai.stop(mob),
        (FLEE, goal_phase::CAN_START) => return s.flying || (s.revenge > 0 && v.on_ground),
        (FLEE, goal_phase::CONTINUE) => return s.flying && (s.flight_ticks < 15 || !v.on_ground),
        (FLEE, goal_phase::START) => {
            s.flying = true;
            s.flight_ticks = 0;
            m.set_no_gravity(mob, true);
        }
        (FLEE, goal_phase::TICK) => {
            s.flight_ticks = s.flight_ticks.saturating_add(1);
            if s.revenge == 0
                && (mob.flags() & abi::ENTITY_IN_WATER != 0
                    || !empty(
                        world,
                        Pos {
                            y: pos(v.position).y - 1,
                            ..pos(v.position)
                        },
                    ))
            {
                s.flying = false;
                s.flight_target = None;
                m.set_no_gravity(mob, false);
            } else {
                if s.flight_target
                    .is_none_or(|at| items::distance(v.position, at) < 2.)
                {
                    s.flight_target = flee_target(world, mob, &s);
                }
                if let Some(at) = s.flight_target {
                    let delta = std::array::from_fn::<_, 3, _>(|i| at[i] - v.position[i]);
                    let norm = items::distance(v.position, at).max(0.001);
                    // shortcut: direct flight controller via velocity; native flying navigation isn't exposed.
                    mob.change(&abi::EntityChange {
                        mask: abi::SET_MOTION,
                        motion: std::array::from_fn(|i| v.motion[i] * 0.8 + delta[i] / norm * 0.14),
                        ..Default::default()
                    });
                    ai.look_at(mob, at);
                }
            }
        }
        (FLEE, goal_phase::STOP) => {
            s.flying = false;
            s.flight_target = None;
            s.flight_ticks = 0;
            m.set_no_gravity(mob, false);
        }
        (ITEMS, goal_phase::CAN_START | goal_phase::CONTINUE) => {
            return !s.flying && target(world, mob).is_none() && dropped(world, mob, &s).is_some();
        }
        (ITEMS, goal_phase::TICK) => {
            if let (Some((id, at)), Ok(api), Ok(stacks)) = (
                dropped(world, mob, &s),
                entities::require(),
                stacks::require(),
            ) {
                if items::distance(v.position, at).powi(2) >= 2. {
                    ai.walk_to(mob, at, 1.);
                } else {
                    api.with_entity(world, id, |e| {
                        if let Some(b) = stacks.entity_stack(e)
                            && let Some(id) = items::item(&b)
                            && accepts(&s, &id)
                            && stacks.take_one(e, &b).is_some()
                        {
                            if let Some(up) = upgrade(&id) {
                                s.upgrade(up, false);
                            }
                            m.heal(mob, 5.);
                            eat(world, mob);
                            ai.stop(mob);
                        }
                    });
                }
            }
        }
        (ITEMS, goal_phase::STOP) => ai.stop(mob),
        (IDLE, goal_phase::CAN_START) => return !s.flying && random(1400) == 0,
        (IDLE, goal_phase::CONTINUE) => return ai.navigating(mob),
        (IDLE, goal_phase::START) => {
            ai.walk_to(
                mob,
                [
                    v.position[0] + random(21) as f64 - 10.,
                    v.position[1],
                    v.position[2] + random(21) as f64 - 10.,
                ],
                1.,
            );
        }
        (IDLE, goal_phase::STOP) => ai.stop(mob),
        _ => {}
    }
    s.save(mob);
    false
}
fn dropped(world: World<'_>, mob: Entity<'_>, s: &State) -> Option<(i32, [f64; 3])> {
    let stacks = stacks::require().ok()?;
    items::nearest(world, mob, 9., |e| {
        e.view()
            .is_some_and(|v| v.kind & entities::ENTITY_ITEM != 0)
            && e.age().is_some_and(|age| age > 10)
            && stacks
                .entity_stack(e)
                .and_then(|b| items::item(&b))
                .is_some_and(|id| accepts(s, &id))
    })
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    effects::require()?.require_particle_options()?;
    content::require()?.require_extension(WorldExtension::Surface)?;
    container_loot::require()?.require_explicit_rolls()
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:chicken",
            attributes: &[
                ("minecraft:max_health", 10.),
                ("minecraft:attack_damage", 4.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 32.),
            ],
        },
    )?;
    for biome in [
        "minecraft:swamp",
        "terralith:orchid_swamp",
        "terralith:red_oasis",
    ] {
        m.add_spawn(
            reg,
            &Spawn {
                kind: KIND,
                biomes: biome,
                category: SpawnCategory::Creature,
                weight: 10,
                min_count: 1,
                max_count: 2,
                location: SpawnLocation::OnGround,
                carrier_rules: true,
            },
            super::spawn_rule,
        )?;
    }
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.8, 1.5, 1.275], false, "")?;
    effects::require()
        .map_err(missing)?
        .mob_sounds(reg, KIND, SOUND, SOUND, SOUND, "")?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    entities::require()
        .map_err(missing)?
        .on_damage_accepted(reg, KIND, super::hurt)?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        mobs::carrier_behavior::EGG_LAYING | mobs::carrier_behavior::FLUTTER,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    for (key, priority, controls) in [
        (WADE, 0, goal_control::JUMP),
        (FISH, 1, goal_control::MOVE | goal_control::LOOK),
        (MELEE, 3, goal_control::MOVE | goal_control::LOOK),
        (FLEE, 4, goal_control::MOVE),
        (TEMPT, 5, goal_control::MOVE | goal_control::LOOK),
        (ITEMS, 5, goal_control::MOVE),
        (IDLE, 6, goal_control::MOVE),
        (LOOK, 7, goal_control::LOOK),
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
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temptation_owns_goal_and_delays_restart() {
        assert!(owns(TEMPT));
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
    fn source_cooldown_and_upgrade_caps() {
        assert_eq!(cooldown(0, 0), 1200);
        assert_eq!(cooldown(0, 1199), 2399);
        assert_eq!(cooldown(10, 0), 200);
        assert_eq!(cooldown(10, 1199), 1199);
        let mut s = State {
            cooldown: 250,
            ..State::default()
        };
        for _ in 0..10 {
            assert!(s.upgrade(Upgrade::Lure, true));
        }
        assert_eq!(s.cooldown, 200);
        assert!(!s.upgrade(Upgrade::Lure, true));
        for _ in 0..10 {
            assert!(s.upgrade(Upgrade::Luck, false));
        }
        assert!(!s.upgrade(Upgrade::Luck, false));
        s.lure = 0;
        s.cooldown = 900;
        s.upgrade(Upgrade::Lure, false);
        assert_eq!(s.cooldown, 900);
    }
    #[test]
    fn fishing_weights_and_persistence() {
        assert_eq!(fishing_weight(0), 95);
        assert!(fishing_table(0, 85).ends_with("junk"));
        assert_eq!(fishing_weight(10), 80);
        assert!(fishing_table(10, 79).ends_with("fish"));
        let s = State {
            luck: 10,
            lure: 8,
            revenge: 249,
            flying: true,
            ..State::default()
        };
        let decoded: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(
            (decoded.luck, decoded.lure, decoded.revenge, decoded.flying),
            (10, 8, 249, true)
        );
    }
}
