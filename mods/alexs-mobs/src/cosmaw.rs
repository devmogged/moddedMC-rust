//! Cosmaw from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:cosmaw";
const BIOMES: &str = "minecraft:end_highlands|minecraft:end_midlands|minecraft:end_barrens";
const FOOD: &str = "alexsmobs:cosmaw_foodstuffs";
const TAME: &str = "alexsmobs:cosmaw_tameables";
const BREED: &str = "alexsmobs:cosmaw_breedables";
pub const ATTACK: u64 = 64801;
pub const SIT: u64 = 64802;
pub const FOLLOW: u64 = 64803;
pub const RESCUE: u64 = 64804;
pub const TEMPT: u64 = 64805;
pub const WANDER: u64 = 64806;
pub const ITEMS: u64 = 64807;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    owner: Option<[u8; 16]>,
    command: u8,
    held: Vec<u8>,
    thrower: Option<[u8; 16]>,
    held_ticks: u8,
    attack_ticks: u8,
    bite: u8,
    last_hurt: Option<i64>,
    target: Option<(i32, [u8; 16])>,
    destination: Option<[f64; 3]>,
    safe_ground: Option<[f64; 3]>,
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
    fn begin_bite(&mut self) {
        if self.attack_ticks == 0 && self.bite == 0 {
            self.attack_ticks = 5;
        }
    }
    fn bite_step(&mut self) -> bool {
        if self.attack_ticks == 0 {
            self.bite = self.bite.saturating_sub(1);
        } else if self.bite < 5 {
            self.bite = (self.bite + 2).min(5);
        } else {
            self.attack_ticks -= 1;
            return true;
        }
        false
    }
    fn food_ready(&mut self) -> bool {
        if self.held.is_empty() {
            self.held_ticks = 0;
            return false;
        }
        self.held_ticks = self.held_ticks.saturating_add(1);
        self.held_ticks > 30
    }
}

fn food(stack: &[u8]) -> bool {
    items::item(stack).is_some_and(|id| items::tagged(FOOD, &id))
}

fn one(stack: &[u8]) -> Option<Vec<u8>> {
    let mut data: super::MobNbt = fastnbt::from_bytes(stack).ok()?;
    data.insert("count".into(), fastnbt::Value::Int(1));
    fastnbt::to_bytes(&data).ok()
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let mut s = State::load(mob);
    let uuid = m.uuid(player);
    if let Some(raw) = click.stack.read() {
        if s.owner.is_some()
            && items::item(&raw).is_some_and(|id| items::tagged(BREED, &id))
            && m.feed_breeding(mob, player, &mut click.stack)
        {
            return UseResult::Success;
        }
        if s.held.is_empty()
            && food(&raw)
            && let Some(single) = one(&raw)
        {
            s.thrower = items::item(&raw)
                .filter(|id| items::tagged(TAME, id))
                .and(uuid);
            s.held = single;
            s.held_ticks = 0;
            if !s.save(mob) {
                return UseResult::Fail;
            }
            click.stack.shrink(1);
            return UseResult::Success;
        }
    }
    if s.owner.is_some() && s.owner == uuid && m.age(mob).unwrap_or(0) >= 0 {
        s.command = (s.command + 1) % 3;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        m.message(
            player,
            ["Roam", "Follow", "Sit"][usize::from(s.command)],
            true,
        );
        return UseResult::Success;
    }
    UseResult::Pass
}

fn steer(mob: Entity<'_>, at: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let d = items::distance(v.position, at);
    let motion = if d < (1.95 + 1.8 + 1.95) / 3. {
        v.motion.map(|x| x * 0.5)
    } else {
        std::array::from_fn(|i| {
            v.motion[i]
                + (at[i] - v.position[i]) * speed * 0.05 / d
                + if i == 1 {
                    (at[1] - v.position[1]).clamp(-1., 1.) * 0.3 * 0.6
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

fn visible(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> bool {
    let Some(v) = mob.view() else { return false };
    let mut eye = v.position;
    eye[1] += mob.eye_height().unwrap_or(1.53);
    world
        .raycast(eye, at, Some(mob.id()))
        .is_some_and(|(b, _)| b.is_none())
}

fn ground(world: World<'_>, at: [f64; 3]) -> Option<[f64; 3]> {
    // The surface is the usual End island top. When under an overhang, search
    // down from the current altitude rather than selecting the roof.
    let x = at[0].floor() as i32;
    let z = at[2].floor() as i32;
    let top = world.surface_height(x, z, abi::heightmap::MOTION_BLOCKING)?;
    let mut y = at[1] as i32;
    if y >= top {
        y = top - 1;
    }
    while y > 1 {
        if !air(world, Pos { x, y, z })? {
            return Some([f64::from(x), f64::from(y), f64::from(z)]);
        }
        y -= 1;
    }
    None
}

fn owner_position(world: World<'_>, s: &State) -> Option<[f64; 3]> {
    let m = mobs::require().ok()?;
    let es = entities::require().ok()?;
    let id = m.by_uuid(world, &s.owner?)?;
    es.with_entity(world, id, |e| {
        if m.game_mode(e) == Some(3) || e.flags() & entities::ENTITY_ALIVE == 0 {
            return None;
        }
        Some(e.view()?.position)
    })
    .flatten()
}

fn valid_target(m: mobs::Mobs, mob: Entity<'_>, e: Entity<'_>, s: &State) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
        && m.health(e).is_some()
        && !matches!(m.game_mode(e), Some(1 | 3))
        && !m.allied(mob, e)
        && !s.owner.is_some_and(|owner| {
            m.uuid(e) == Some(owner)
                || m.pet_owner(e) == Some(owner)
                || (m.kind(e) == Some(KIND) && State::load(e).owner == Some(owner))
        })
}

fn target(world: World<'_>, mob: Entity<'_>, s: &State) -> Option<(i32, [f64; 3])> {
    let (id, uuid) = s.target?;
    let (m, es) = (mobs::require().ok()?, entities::require().ok()?);
    es.with_entity(world, id, |e| {
        let at = e.view()?.position;
        (m.uuid(e) == Some(uuid)
            && valid_target(m, mob, e, s)
            && items::distance(mob.view()?.position, at) <= 32.)
            .then_some((id, at))
    })
    .flatten()
}

fn select_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require()) else {
        return;
    };
    let mut next = target(world, mob, s).map(|(id, _)| id);
    if let Some((id, stamp)) = m.last_hurt_by_mob(mob)
        && s.last_hurt != Some(stamp)
    {
        s.last_hurt = Some(stamp);
        if es.with_entity(world, id, |e| valid_target(m, mob, e, s)) == Some(true) {
            next = Some(id);
        }
    }
    if next.is_none() && random(80) == 0 {
        next = items::nearest(world, mob, 32., |e| {
            m.kind(e) == Some("alexsmobs:cosmic_cod")
                && valid_target(m, mob, e, s)
                && e.view().is_some_and(|v| visible(world, mob, v.position))
        })
        .map(|(id, _)| id);
    }
    s.target = next.and_then(|id| {
        es.with_entity(world, id, |e| m.uuid(e).map(|uuid| (id, uuid)))
            .flatten()
    });
    let next = s.target.map(|(id, _)| id);
    if ai.target(mob) != next {
        ai.set_target(world, mob, next);
    }
}

fn rescue_owner(world: World<'_>, s: &State) -> Option<(i32, [f64; 3])> {
    let (m, es) = (mobs::require().ok()?, entities::require().ok()?);
    let id = m.by_uuid(world, &s.owner?)?;
    es.with_entity(world, id, |e| {
        let v = e.view()?;
        let fall = e.player_fall_state()?;
        (!v.on_ground
            && fall.distance > 4.
            && e.vehicle().is_none()
            && (!e.player_fall_flying().unwrap_or(false) || v.position[1] < -30.)
            && e.flags() & entities::ENTITY_ALIVE != 0)
            .then_some((id, v.position))
    })
    .flatten()
}

#[derive(Debug, PartialEq)]
enum RescueAction {
    Mount,
    Teleport,
    Chase(f64),
}

fn rescue_action(distance: f64, y: f64) -> RescueAction {
    if distance < 3. || y <= -50. {
        RescueAction::Mount
    } else if distance > 100. || y <= -20. {
        RescueAction::Teleport
    } else {
        RescueAction::Chase(1. + (distance * 0.3).min(3.))
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return;
    };
    m.set_no_gravity(mob, true);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native_goal_kind::SWIM, 0, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 8, 10., "minecraft:player"),
            (native_goal_kind::LOOK_AROUND, 9, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    let previous_owner = s.owner;
    select_target(world, mob, &mut s);
    if s.bite_step()
        && let Some((id, at)) = target(world, mob, &s)
        && items::distance(v.position, at) < 3.3
    {
        if s.owner.is_none()
            && let Ok(loot) = mobs::require_loot()
        {
            es.with_entity(world, id, |e| {
                if m.kind(e) == Some("alexsmobs:cosmic_cod") {
                    loot.suppress(e);
                }
            });
        }
        ai.attack(world, mob, id, 1.);
    }
    if s.food_ready() && food(&s.held) {
        m.heal(mob, 4.);
        super::desert::mob_sound(world, mob, "minecraft:entity.dolphin.eat", 1.);
        if let Ok(fx) = effects::require() {
            fx.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
        }
        if s.owner.is_none()
            && s.thrower.is_some()
            && items::item(&s.held).is_some_and(|id| items::tagged(TAME, &id))
        {
            let success = random(10) < 3;
            if success {
                s.owner = s.thrower;
                s.command = 1;
                m.make_persistent(mob);
            }
            m.tame_effect(world, mob, success);
        }
        let mut held = items::Held {
            stack: std::mem::take(&mut s.held),
            ..Default::default()
        };
        items::finish_food(world, mob, &mut held);
        s.held_ticks = 0;
        s.thrower = None;
    }
    if (s.safe_ground.is_none() || mob.age().unwrap_or(0) % 100 == 0)
        && let Some(at) = ground(world, v.position)
    {
        s.safe_ground = Some(at);
    }
    let passengers = m.passengers(mob);
    if !passengers.is_empty() {
        m.set_seat_offset(mob, 0, [0., 0.3, 0.]);
        if let Some(at) = s.safe_ground {
            let dist = items::distance(v.position, at);
            if dist * dist < 7. && ground(world, v.position).is_some() {
                for id in passengers {
                    es.with_entity(world, id, |e| e.stop_riding());
                }
            } else {
                let destination = if at[1] > v.position[1] + 2.3 {
                    [v.position[0], v.position[1] + 2., v.position[2]]
                } else {
                    [at[0], at[1] + 2., at[2]]
                };
                steer(
                    mob,
                    destination,
                    if v.position[1] < -40. { 3. } else { 0.8 },
                );
            }
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.attack_ticks > 0 {
                "attack"
            } else if !s.held.is_empty() {
                "eat"
            } else if s.command == 2 {
                "sit"
            } else {
                "fly"
            },
            "",
        );
    }
    if s.save(mob)
        && previous_owner.is_none()
        && let Some(owner) = s.owner
    {
        super::advancements::award_owner(world, owner, "alexsmobs:alexsmobs/tame_cosmaw");
    }
}

fn dropped(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let st = stacks::require().ok()?;
    items::nearest(world, mob, 9., |e| {
        e.view()
            .is_some_and(|v| v.kind & entities::ENTITY_ITEM != 0)
            && e.age().is_some_and(|a| a > 0)
            && st.entity_stack(e).is_some_and(|raw| food(&raw))
    })
}

pub fn owns(key: u64) -> bool {
    matches!(key, ATTACK | SIT | FOLLOW | RESCUE | TEMPT | WANDER | ITEMS)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(es), Ok(ai), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
    ) else {
        return false;
    };
    let mut s = State::load(mob);
    let checking = matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    if phase == goal_phase::STOP {
        if key == WANDER {
            s.destination = None;
            s.save(mob);
        }
        ai.stop(mob);
        return false;
    }
    if !m.passengers(mob).is_empty() {
        return false;
    }
    if key == SIT {
        if !checking && s.command == 2 {
            mob.change(&EntityChange {
                mask: entities::SET_MOTION,
                motion: [0.; 3],
                ..Default::default()
            });
        }
        return s.command == 2;
    }
    if key == ATTACK {
        let Some((_, at)) = target(world, mob, &s) else {
            return false;
        };
        if checking {
            return true;
        }
        let reach = if m.age(mob).unwrap_or(0) < 0 { 1.5 } else { 3. };
        if items::distance(v.position, at) < reach {
            s.begin_bite();
            s.save(mob);
        } else {
            steer(mob, at, 1.);
        }
        return false;
    }
    if s.command == 2 {
        return false;
    }
    if key == RESCUE {
        let Some((id, at)) = rescue_owner(world, &s) else {
            return false;
        };
        if checking {
            return true;
        }
        match rescue_action(items::distance(v.position, at), at[1]) {
            RescueAction::Mount => {
                es.with_entity(world, id, |e| {
                    e.reset_fall_distance();
                    e.start_riding(mob.id(), true);
                });
            }
            RescueAction::Teleport => mob.set_position([at[0], at[1] - 1., at[2]]),
            RescueAction::Chase(speed) => steer(mob, at, speed),
        }
        return false;
    }
    if key == FOLLOW {
        let Some(at) = owner_position(world, &s) else {
            return false;
        };
        let d = items::distance(v.position, at);
        if s.command != 1
            || (d < 30. && target(world, mob, &s).is_some())
            || rescue_owner(world, &s).is_some()
        {
            return false;
        }
        if checking {
            return if phase == goal_phase::CAN_START {
                d >= 8.
            } else {
                d > 4.
            };
        }
        if d >= 12. && mob.age().unwrap_or(0) % 10 == 0 {
            for _ in 0..10 {
                let p = [
                    at[0].floor() + random(7) as f64 - 2.5,
                    at[1].floor() + random(3) as f64 - 1.,
                    at[2].floor() + random(7) as f64 - 2.5,
                ];
                if ((p[0] - at[0]).abs() >= 2. || (p[2] - at[2]).abs() >= 2.)
                    && es.mob_spawn_clear(world, KIND, p)
                {
                    mob.set_position(p);
                    break;
                }
            }
        }
        steer(mob, at, 1.3);
        return false;
    }
    if key == ITEMS {
        if !s.held.is_empty()
            || (phase == goal_phase::CAN_START
                && random(10) != 0
                && world.game_time().unwrap_or(1) % 10 != 0)
        {
            return false;
        }
        let Some((id, at)) = dropped(world, mob) else {
            return false;
        };
        if checking {
            return true;
        }
        if items::distance(v.position, at).powi(2) < 2.
            && let Ok(st) = stacks::require()
        {
            es.with_entity(world, id, |e| {
                let Some(raw) = st.entity_stack(e).filter(|raw| food(raw)) else {
                    return;
                };
                let thrower = st.thrower(e);
                if let Some(single) = st.take_one(e, &raw) {
                    s.held = single;
                    s.thrower = thrower;
                    s.held_ticks = 0;
                    if !s.save(mob) {
                        st.spawn(world, at, [0.; 3], &s.held);
                    }
                }
            });
        } else {
            steer(mob, at, 1.);
        }
        return false;
    }
    if key == TEMPT {
        if !s.held.is_empty() {
            return false;
        }
        let at = items::nearest(world, mob, 25., |e| {
            e.registry_id() == "minecraft:player"
                && m.game_mode(e) != Some(3)
                && [e.player_selected_slot(), Some(40)]
                    .into_iter()
                    .flatten()
                    .any(|slot| e.player_inventory_stack(slot).is_some_and(|raw| food(&raw)))
        })
        .map(|(_, at)| at);
        if checking {
            return at.is_some();
        }
        if let Some(at) = at {
            ai.look_at(mob, at);
            if items::distance(v.position, at) >= 2.5 {
                steer(mob, at, 1.1);
            }
        }
        return false;
    }
    if key != WANDER
        || target(world, mob, &s).is_some()
        || (s.owner.is_some()
            && s.command != 0
            && !owner_position(world, &s).is_some_and(|at| items::distance(v.position, at) < 10.))
    {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if random(4) != 0 {
            return false;
        }
        let angle = f64::from(v.yaw).to_radians() + 3.15 * (random(2001) as f64 / 1000. - 1.);
        let radius = (5 + random(10)) as f64;
        let radial = [
            v.position[0] - radius * angle.sin(),
            v.position[1],
            v.position[2] + radius * angle.cos(),
        ];
        let at = ground(world, radial)
            .map_or(
                [
                    radial[0].floor(),
                    1. + (70 + random(4)) as f64,
                    radial[2].floor(),
                ],
                |mut at| {
                    at[1] += (2 + random(2)) as f64;
                    at
                },
            )
            .map(|x| x + 0.5);
        s.destination = visible(world, mob, [at[0], at[1] + 1., at[2]]).then_some(at);
        return s.destination.is_some() && s.save(mob);
    }
    let Some(at) = s.destination else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return items::distance(v.position, at) >= 2.;
    }
    steer(mob, at, 1.);
    false
}

fn air(world: World<'_>, pos: Pos) -> Option<bool> {
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    let name = content::require().ok()?.describe_state(state[0])?;
    Some(matches!(
        name.as_str(),
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    ))
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    air(
        world,
        Pos {
            y: check.position.y - 1,
            ..check.position
        },
    ) == Some(false)
}

pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(damage, "minecraft:fall" | "minecraft:out_of_world")
}

fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/cosmaw");
    }
    let s = State::load(mob);
    if !s.held.is_empty()
        && let (Ok(st), Some(v)) = (stacks::require(), mob.view())
    {
        st.spawn(world, v.position, [0.; 3], &s.held);
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    let c = content::require()?;
    c.require_extension(WorldExtension::Surface)?;
    c.require_extension(WorldExtension::Raycast)?;
    let es = entities::require()?;
    es.require_extension(EntitiesExtension::PlayerInventory)?;
    es.require_extension(EntitiesExtension::PlayerFlight)?;
    es.require_extension(EntitiesExtension::Carriers)?;
    mobs::require()?.require_extension(mobs::MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(mobs::MobsExtension::CombatHistory)?;
    stacks::require()?.require_pickup()?;
    Ok(())
}

fn spawned(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, _: bool) -> bool {
    mobs::require().is_ok_and(|m| m.set_no_gravity(mob, true))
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
                ("minecraft:max_health", 20.),
                ("minecraft:follow_range", 32.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.95, 1.8, 1.8 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 9,
            min_count: 1,
            max_count: 2,
            location: SpawnLocation::Unrestricted,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, KIND, super::hurt_veto)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:cosmaw_idle",
        "alexsmobs:cosmaw_hurt",
        "alexsmobs:cosmaw_hurt",
        "",
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (ATTACK, 1, goal_control::MOVE),
        (SIT, 2, goal_control::MOVE | goal_control::JUMP),
        (RESCUE, 3, goal_control::MOVE),
        (FOLLOW, 4, goal_control::MOVE | goal_control::LOOK),
        (ITEMS, 5, goal_control::MOVE),
        (TEMPT, 6, goal_control::MOVE | goal_control::LOOK),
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
    m.add_breeding_goal(reg, KIND, 5, 1.2)?;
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
    fn fall_and_void_are_immune() {
        assert!(!hurt_allowed("minecraft:fall"));
        assert!(!hurt_allowed("minecraft:out_of_world"));
        assert!(hurt_allowed("minecraft:mob_attack"));
    }
    #[test]
    fn bite_has_three_tick_windup_five_hits_and_five_tick_recovery() {
        let mut s = State::default();
        s.begin_bite();
        for _ in 0..3 {
            assert!(!s.bite_step());
        }
        for _ in 0..5 {
            assert!(s.bite_step());
        }
        for _ in 0..5 {
            s.begin_bite();
            assert_eq!(s.attack_ticks, 0);
            assert!(!s.bite_step());
        }
        s.begin_bite();
        assert_eq!(s.attack_ticks, 5);
    }
    #[test]
    fn feeding_requires_thirty_one_ticks_and_state_persists() {
        let mut s = State {
            held: vec![1],
            owner: Some([2; 16]),
            command: 1,
            ..Default::default()
        };
        for _ in 0..30 {
            assert!(!s.food_ready());
        }
        let mut s: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(s.owner, Some([2; 16]));
        assert_eq!(s.command, 1);
        assert!(s.food_ready());
    }
    #[test]
    fn rescue_matches_distance_and_void_thresholds() {
        assert_eq!(rescue_action(2.9, 64.), RescueAction::Mount);
        assert_eq!(rescue_action(100., -50.), RescueAction::Mount);
        assert_eq!(rescue_action(101., 64.), RescueAction::Teleport);
        assert_eq!(rescue_action(5., -20.), RescueAction::Teleport);
        assert_eq!(rescue_action(50., 64.), RescueAction::Chase(4.));
    }
}
