//! Bald eagle from Alex's Mobs 1.22.9 (EntityBaldEagle).
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:bald_eagle";
const TAMED: &str = "alexsmobs:tame_bald_eagle";
const CHALLENGE: &str = "alexsmobs:bald_eagle_challenge";
const BIOMES: &str = "minecraft:grove|minecraft:windswept_forest|terralith:blooming_plateau|terralith:blooming_valley|terralith:bryce_canyon|terralith:skylands_autumn|terralith:skylands_spring|terralith:skylands_winter|terralith:lavender_forest|terralith:lavender_valley|terralith:moonlight_valley|terralith:moonlight_grove|terralith:sakura_grove|terralith:sakura_valley|terralith:haze_mountain|terralith:temperate_highlands|terralith:alpine_grove|biomesoplenty:jade_cliffs";

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world
        .raw_brightness(check.position, 0)
        .is_some_and(|light| light > 8)
}

pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(damage, "minecraft:fall" | "minecraft:in_wall")
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/bald_eagle");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::RawBrightness)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    mobs::require()?.require_native_pet_state()?;
    mobs::require()?.require_extension(MobsExtension::CriterionTriggers)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    content::require()?.require_extension(WorldExtension::Surface)?;
    content::require()?.require_extension(WorldExtension::Raycast)?;
    mobs::require()?.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(MobsExtension::CombatHistory)?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    entities::require()?.require_extension(entities::EntitiesExtension::PlayerInventory)?;
    entities::require()?.require_extension(entities::EntitiesExtension::PlayerFlight)?;
    remote_view::require()?;
    Ok(())
}

use super::{pack2_items as items, random};
use moddedmc_api::{
    abi,
    entities::{EntityChange, EntityView},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    remote_view::{self, Input},
    stacks, tags,
};
use serde::{Deserialize, Serialize};

pub const SIT: u64 = 63151;
pub const FOLLOW: u64 = 63152;
pub const TACKLE: u64 = 63153;
pub const TEMPT: u64 = 63154;
pub const WANDER: u64 = 63155;
const FOOD: &str = "alexsmobs:bald_eagle_foodstuffs";
const TAME: &str = "alexsmobs:bald_eagle_tameables";
const BREED: &str = "alexsmobs:bald_eagle_breedables";
const PREY: &str = "alexsmobs:bald_eagle_targets";
const GLOVE: &str = "alexsmobs:falconry_glove";
const LAUNCH: &str = "alexsmobs:falconry_launch";
const HOOD: &str = "alexsmobs:falconry_hood";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    owner: Option<[u8; 16]>,
    command: u8,
    hood: bool,
    launched: bool,
    controlled: bool,
    control_return: u16,
    control_cooldown: u8,
    return_idle_ticks: u16,
    flying: bool,
    flight_ticks: u16,
    attack_tick: u8,
    attack_progress: u8,
    circle: u16,
    passenger_ticks: u16,
    destination: Option<[f64; 3]>,
    flight_destination: bool,
    last_hit: Option<i32>,
    owner_hit: Option<i64>,
    owner_attack: Option<i64>,
    target: Option<(i32, [u8; 16])>,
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
    fn start_attack(&mut self) {
        if self.attack_tick == 0 && self.attack_progress == 0 {
            self.attack_tick = 5;
        }
    }
    fn attack_step(&mut self) -> bool {
        let strike = self.attack_tick == 2;
        if self.attack_tick > 0 {
            self.attack_tick -= 1;
            self.attack_progress = (self.attack_progress + 1).min(5);
        } else {
            self.attack_progress = self.attack_progress.saturating_sub(1);
        }
        strike
    }
    fn fly(&mut self, m: mobs::Mobs, mob: Entity<'_>, enabled: bool) {
        self.flying = enabled && m.age(mob).unwrap_or(0) >= 0;
        m.set_no_gravity(mob, self.flying);
        if !self.flying {
            self.flight_ticks = 0;
        }
    }
}
fn wet(e: Entity<'_>) -> bool {
    e.water_contact()
        .is_some_and(|(water, _, bubble)| water || bubble)
}
fn carrying_water_lift(mut motion: [f64; 3], in_water: bool, carrying: bool) -> Option<[f64; 3]> {
    if !in_water || !carrying {
        return None;
    }
    motion[1] += f64::from(0.1_f32);
    Some(motion)
}

fn flight_motion(mut motion: [f64; 3], sitting: bool, diving: bool) -> [f64; 3] {
    if diving {
        motion[1] *= 0.9;
    }
    if sitting {
        motion[1] -= f64::from(0.1_f32);
    }
    motion
}
fn body_size(e: Entity<'_>) -> (f64, f64) {
    e.body()
        .map_or((0.6, 1.8), |b| (b.max[0] - b.min[0], b.max[1] - b.min[1]))
}
fn small_prey(kind: &str, width: f64, height: f64) -> bool {
    (kind != KIND && width < 0.7 && height < 1.) || fish(kind)
}
fn fish(kind: &str) -> bool {
    matches!(
        kind,
        "minecraft:cod"
            | "minecraft:salmon"
            | "minecraft:pufferfish"
            | "minecraft:tropical_fish"
            | "alexsmobs:catfish"
            | "alexsmobs:flying_fish"
    )
}
fn steer(mob: Entity<'_>, at: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let d = items::distance(v.position, at);
    let motion = if d < 0.3 {
        v.motion.map(|x| x * 0.5)
    } else {
        std::array::from_fn(|i| v.motion[i] + (at[i] - v.position[i]) * speed * 0.05 / d)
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
fn ground(world: World<'_>, at: [f64; 3]) -> Option<f64> {
    world
        .surface_height(
            at[0].floor() as i32,
            at[2].floor() as i32,
            abi::heightmap::MOTION_BLOCKING,
        )
        .map(f64::from)
}
fn visible(world: World<'_>, mob: Entity<'_>, at: [f64; 3]) -> bool {
    mob.view().is_some_and(|v| {
        let mut from = v.position;
        from[1] += 0.8;
        world
            .raycast(from, at, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
    })
}
fn valid(m: mobs::Mobs, mob: Entity<'_>, e: Entity<'_>, s: &State) -> bool {
    e.id() != mob.id()
        && e.flags() & entities::ENTITY_ALIVE != 0
        && m.health(e).is_some()
        && !matches!(m.game_mode(e), Some(1 | 3))
        && !m.allied(mob, e)
        && !s
            .owner
            .is_some_and(|uuid| m.uuid(e) == Some(uuid) || m.pet_owner(e) == Some(uuid))
        && !(m.kind(e) == Some(KIND) && s.owner.is_some() && State::load(e).owner == s.owner)
}
fn set_target(world: World<'_>, mob: Entity<'_>, s: &mut State, id: Option<i32>) {
    let (Ok(m), Ok(es), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require()) else {
        return;
    };
    s.target = id.and_then(|id| {
        es.with_entity(world, id, |e| {
            valid(m, mob, e, s)
                .then(|| m.uuid(e).map(|uuid| (id, uuid)))
                .flatten()
        })
        .flatten()
    });
    ai.set_target(world, mob, s.target.map(|(id, _)| id));
}
fn target(
    world: World<'_>,
    mob: Entity<'_>,
    s: &State,
) -> Option<(i32, [f64; 3], f64, f64, bool, bool)> {
    let (m, es, v) = (
        mobs::require().ok()?,
        entities::require().ok()?,
        mob.view()?,
    );
    let (id, uuid) = s.target?;
    es.with_entity(world, id, |e| {
        let at = e.view()?.position;
        let range = if s.launched { 128. } else { 32. };
        if m.uuid(e) != Some(uuid)
            || !valid(m, mob, e, s)
            || items::distance(v.position, at) > range
        {
            return None;
        }
        let (w, h) = body_size(e);
        Some((
            id,
            at,
            w,
            h,
            wet(e),
            small_prey(m.kind(e).unwrap_or(e.registry_id()), w, h),
        ))
    })
    .flatten()
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require()) else {
        return;
    };
    if m.age(mob).unwrap_or(0) < 0 || s.command == 2 || s.hood || mob.vehicle().is_some() {
        if s.target.is_some() {
            set_target(world, mob, s, None);
        }
        return;
    }
    if s.launched {
        if s.target.is_some() && target(world, mob, s).is_none() {
            set_target(world, mob, s, None);
        }
        return;
    }
    if let Some(owner) = s.owner.and_then(|uuid| m.by_uuid(world, &uuid)) {
        let history = es.with_entity(world, owner, |e| {
            (m.last_hurt_by_mob(e), m.last_hurt_mob(e))
        });
        if let Some((hit, attack)) = history {
            if let Some((id, stamp)) = hit
                && s.owner_hit != Some(stamp)
            {
                s.owner_hit = Some(stamp);
                set_target(world, mob, s, Some(id));
                if s.target.is_some() {
                    return;
                }
            }
            if let Some((id, stamp)) = attack
                && s.owner_attack != Some(stamp)
            {
                s.owner_attack = Some(stamp);
                set_target(world, mob, s, Some(id));
                if s.target.is_some() {
                    return;
                }
            }
        }
    }
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(stamp)
    {
        s.last_hit = Some(stamp);
        set_target(world, mob, s, Some(id));
        if s.target.is_some() {
            return;
        }
    }
    if target(world, mob, s).is_some() {
        return;
    }
    if s.target.is_some() {
        set_target(world, mob, s, None);
    }
    if s.command == 0
        && random(55) == 0
        && let Some((id, _)) = items::nearest(world, mob, 32., |e| {
            valid(m, mob, e, s)
                && tags::require().is_ok_and(|t| {
                    t.contains("entity_type", PREY, m.kind(e).unwrap_or(e.registry_id()))
                })
                && e.view().is_some_and(|v| visible(world, mob, v.position))
        })
    {
        set_target(world, mob, s, Some(id));
    }
}
fn holding_glove(player: Entity<'_>) -> bool {
    player.player_inventory_item(40).as_deref() == Some(GLOVE)
        || player
            .player_selected_slot()
            .and_then(|slot| player.player_inventory_item(slot))
            .as_deref()
            == Some(GLOVE)
}
fn aimed_target(
    world: World<'_>,
    player: Entity<'_>,
    origin: [f64; 3],
    motion: [f64; 3],
) -> Option<i32> {
    let entities = entities::require().ok()?;
    let end: [f64; 3] = std::array::from_fn(|axis| origin[axis] + motion[axis]);
    entities
        .entities_in(
            world,
            std::array::from_fn(|axis| origin[axis].min(end[axis]) - 1.),
            std::array::from_fn(|axis| origin[axis].max(end[axis]) + 1.),
            player.id(),
        )
        .into_iter()
        .filter_map(|id| {
            entities
                .with_entity(world, id, |other| {
                    if other.is_pickable() != Some(true)
                        || other.flags() & entities::ENTITY_ALIVE == 0
                        || other.vehicle() == Some(player.id())
                        || other.view()?.kind & (entities::ENTITY_LIVING | entities::ENTITY_PLAYER)
                            == 0
                    {
                        return None;
                    }
                    let body = other.body()?;
                    let (mut start, mut finish) = (0_f64, 1_f64);
                    for axis in 0..3 {
                        let low = body.min[axis] - 0.1;
                        let high = body.max[axis] + 0.1;
                        if motion[axis].abs() < 1e-9 {
                            if !(low..=high).contains(&origin[axis]) {
                                return None;
                            }
                        } else {
                            let first = (low - origin[axis]) / motion[axis];
                            let last = (high - origin[axis]) / motion[axis];
                            start = start.max(first.min(last));
                            finish = finish.min(first.max(last));
                        }
                    }
                    (start <= finish).then_some((id, start))
                })
                .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

fn launch(world: World<'_>, player: Entity<'_>, action: &str, phase: u8) {
    use moddedmc_api::player_actions::ACTION_PRESSED;
    if action != LAUNCH
        || phase != ACTION_PRESSED
        || player
            .player_selected_slot()
            .and_then(|slot| player.player_inventory_item(slot))
            .as_deref()
            != Some(GLOVE)
    {
        return;
    }
    let (Ok(m), Ok(es), Ok(ai), Some(view)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        player.view(),
    ) else {
        return;
    };
    let mut origin = view.position;
    origin[1] += player.eye_height().unwrap_or(1.62);
    let (sy, cy) = f64::from(view.yaw).to_radians().sin_cos();
    let (sp, cp) = f64::from(view.pitch).to_radians().sin_cos();
    let motion = [-sy * cp * 128., -sp * 128., cy * cp * 128.];
    for id in m.passengers(player) {
        let sent = es.with_entity(world, id, |eagle| {
            if m.kind(eagle) != Some(KIND) || eagle.vehicle() != Some(player.id()) {
                return false;
            }
            let mut state = State::load(eagle);
            if state.owner.is_none()
                || state.owner != m.uuid(player)
                || m.age(eagle).is_some_and(|age| age < 0)
                || !eagle.stop_riding()
            {
                return false;
            }
            eagle.set_position(origin);
            ai.stop(eagle);
            state.launched = true;
            state.return_idle_ticks = 0;
            state.command = 0;
            state.controlled = state.hood
                && remote_view::require().is_ok_and(|camera| camera.begin(player, eagle));
            state.flight_ticks = 0;
            state.control_return = 0;
            state.control_cooldown = 0;
            let target = (!state.hood)
                .then(|| aimed_target(world, player, origin, motion))
                .flatten();
            set_target(world, eagle, &mut state, target);
            if !state.hood && state.target.is_none() {
                state.command = 2;
            }
            let flying = state.hood || state.target.is_some();
            state.fly(m, eagle, flying);
            if state.save(eagle) {
                true
            } else {
                if state.controlled
                    && let Ok(camera) = remote_view::require()
                {
                    camera.end(player, eagle);
                }
                false
            }
        });
        if sent == Some(true) {
            return;
        }
    }
}

fn return_to_glove(world: World<'_>, mob: Entity<'_>, state: &mut State) {
    let (Ok(m), Ok(es), Ok(ai), Some(view), Some(owner)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob.view(),
        state.owner,
    ) else {
        return;
    };
    let Some(id) = m.by_uuid(world, &owner) else {
        return;
    };
    es.with_entity(world, id, |player| {
        let Some(viewer) = player.view() else { return };
        if player.flags() & entities::ENTITY_ALIVE == 0 {
            return;
        }
        if view.motion.iter().map(|motion| motion.powi(2)).sum::<f64>() < 0.03 {
            state.return_idle_ticks = state.return_idle_ticks.saturating_add(1);
        }
        if state.return_idle_ticks > 200
            && (!state.hood || super::config::falconry_teleports_back())
        {
            mob.set_position(viewer.position);
            state.return_idle_ticks = 0;
        }
        let origin = mob.view().map_or(view.position, |view| view.position);
        if items::distance(origin, viewer.position) < body_size(player).0 + 1.4 {
            state.launched = false;
            state.return_idle_ticks = 0;
            state.fly(m, mob, false);
            let has_falcon = m.passengers(player).into_iter().any(|id| {
                es.with_entity(world, id, |passenger| m.kind(passenger) == Some(KIND)) == Some(true)
            });
            if has_falcon || !mob.start_riding(player.id(), true) {
                state.command = 2;
            }
            return;
        }
        let [x, y, z] = viewer.position;
        let lift = if (origin[0] - x).hypot(origin[2] - z) > 14. {
            5.
        } else {
            0.
        };
        let at = [x, y + lift + player.eye_height().unwrap_or(1.62), z];
        state.fly(m, mob, true);
        ai.stop(mob);
        steer(mob, at, 1.);
    });
}

fn pilot(
    world: World<'_>,
    mob: Entity<'_>,
    owner: Entity<'_>,
    state: &mut State,
    view: EntityView,
) -> Option<()> {
    let (m, es, ai, camera) = (
        mobs::require().ok()?,
        entities::require().ok()?,
        mob_ai::require().ok()?,
        remote_view::require().ok()?,
    );
    let owner_position = owner.view()?.position;
    if owner.flags() & (entities::ENTITY_ALIVE | entities::ENTITY_SNEAKING)
        != entities::ENTITY_ALIVE
        || !state.hood
        || state.flight_ticks >= 12_000
    {
        camera.end(owner, mob);
        return None;
    }
    let input = match camera.input(owner, mob) {
        Input::Waiting => return Some(()),
        Input::Steering(input) => input,
        Input::Closed => return None,
    };
    state.flight_ticks += 1;
    state.control_cooldown = state.control_cooldown.saturating_sub(1);
    let distance = items::distance(owner_position, view.position);
    let teleports = super::config::falconry_teleports_back();
    let previous = mob.previous_position().unwrap_or(view.position);
    if (0..3).any(|axis| (previous[axis] - view.position[axis]).abs() > 0.1) {
        state.return_idle_ticks = 0;
    } else {
        state.return_idle_ticks = state.return_idle_ticks.saturating_add(1);
    }
    state.control_return = if distance > 150. {
        100
    } else {
        state.control_return.saturating_sub(1)
    };
    let timeout = if teleports { 200 } else { 6000 };
    if (teleports && state.control_return > 0)
        || (state.return_idle_ticks > timeout && distance > 30.)
    {
        mob.set_position(owner_position);
        camera.end(owner, mob);
        return None;
    }
    ai.stop(mob);
    ai.set_target(world, mob, None);
    if input.pitch < 10. && view.on_ground {
        state.fly(m, mob, true);
    }
    let (sin, cos) = f64::from(input.yaw).to_radians().sin_cos();
    let pitch = f64::from(input.pitch).to_radians();
    let destination = if state.control_return > 0 {
        [
            owner_position[0],
            owner_position[1] + 10.,
            owner_position[2],
        ]
    } else {
        [
            view.position[0] - 4.5 * sin,
            view.position[1] - 3. * pitch.sin(),
            view.position[2] + 4.5 * cos,
        ]
    };
    steer(mob, destination, 1.2);
    if state.control_return == 0 {
        mob.change(&EntityChange {
            mask: entities::SET_YAW | entities::SET_HEAD_YAW | entities::SET_BODY_YAW,
            yaw: input.yaw,
            head_yaw: input.yaw,
            body_yaw: input.yaw,
            ..Default::default()
        });
        mob.set_pitch(input.pitch);
    }
    let can_tackle = |victim: Entity<'_>| {
        valid(m, mob, victim, state)
            && victim.is_attackable() == Some(true)
            && victim.view().is_some_and(|target| {
                items::distance(view.position, target.position) <= body_size(victim).0 + 2.
                    && visible(world, mob, target.position)
            })
    };
    if state.control_cooldown == 0 {
        let target = es
            .with_entity(world, input.aimed_entity, can_tackle)
            .filter(|&admitted| admitted)
            .map(|_| input.aimed_entity)
            .or_else(|| items::nearest(world, mob, 3., can_tackle).map(|(id, _)| id));
        if let Some(target) = target {
            let speed = view
                .motion
                .iter()
                .map(|axis| axis * axis)
                .sum::<f64>()
                .sqrt();
            let damage = 5. + ((speed + 0.2).min(1.2) * 3.333).ceil() as f32 + random(2) as f32;
            ai.attack(world, mob, target, damage);
            state.control_cooldown = 22;
            let killed = es.with_entity(world, target, |target| {
                m.health(target).is_some_and(|(health, _)| health <= 0.)
            }) == Some(true);
            if distance >= 100. && killed {
                m.fire_criterion_trigger(owner, CHALLENGE, "{}");
            }
        }
    }
    Some(())
}

fn item_stack(id: &str) -> Vec<u8> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), fastnbt::Value::String(id.into())),
        ("count".into(), fastnbt::Value::Int(1)),
    ]))
    .unwrap_or_default()
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m), Ok(ai)) =
        (click.mob, click.player, mobs::require(), mob_ai::require())
    else {
        return UseResult::Pass;
    };
    let Some(uuid) = m.uuid(player) else {
        return UseResult::Fail;
    };
    let item = click
        .stack
        .read()
        .as_deref()
        .and_then(items::item)
        .unwrap_or_default();
    let mut s = State::load(mob);
    if items::tagged(FOOD, &item)
        && m.health(mob).is_some_and(|(h, max)| h < max)
        && m.heal(mob, 10.)
    {
        if !click.creative {
            click.stack.shrink(1);
        }
        m.tame_effect(click.world, mob, true);
        return UseResult::Success;
    }
    if items::tagged(TAME, &item) {
        let success = random(2) == 0;
        let newly_tamed = success && s.owner.is_none();
        if success {
            s.owner = Some(uuid);
            s.command = 1;
            if !s.save(mob) {
                return UseResult::Fail;
            }
            m.make_persistent(mob);
            ai.stop(mob);
        }
        if !click.creative {
            click.stack.shrink(1);
            if item == "alexsmobs:fish_oil" {
                click.give(&item_stack("minecraft:glass_bottle"));
            }
        }
        m.tame_effect(click.world, mob, success);
        if newly_tamed {
            m.fire_criterion_trigger(player, TAMED, "{}");
        }
        return UseResult::Success;
    }
    if items::tagged(BREED, &item) {
        return if m.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Consume
        };
    }
    if s.owner != Some(uuid) {
        return UseResult::Consume;
    }
    if item == HOOD && m.age(mob).unwrap_or(0) >= 0 {
        if s.hood {
            return UseResult::Consume;
        }
        s.hood = true;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        super::desert::mob_sound(click.world, mob, "minecraft:item.armor.equip_leather", 1.);
        return UseResult::Success;
    }
    if item == "minecraft:shears" && s.hood {
        let (Ok(st), Some(v)) = (stacks::require(), mob.view()) else {
            return UseResult::Fail;
        };
        if st
            .spawn(click.world, v.position, [0.; 3], &item_stack(HOOD))
            .is_none()
        {
            return UseResult::Fail;
        }
        s.hood = false;
        s.save(mob);
        if !click.creative
            && let Some(raw) = click.stack.read()
            && let Some(damaged) = st.damage(&raw, 1)
        {
            click.stack.write(&damaged);
        }
        super::desert::mob_sound(click.world, mob, "minecraft:entity.sheep.shear", 1.);
        return UseResult::Success;
    }
    if holding_glove(player) && m.age(mob).unwrap_or(0) >= 0 {
        if let Ok(es) = entities::require() {
            let already = m.passengers(player).into_iter().any(|id| {
                es.with_entity(click.world, id, |e| m.kind(e) == Some(KIND))
                    .unwrap_or(false)
            });
            if !already && mob.start_riding(player.id(), true) {
                for id in m.passengers(mob) {
                    es.with_entity(click.world, id, |e| e.stop_riding());
                }
                s.fly(m, mob, false);
                set_target(click.world, mob, &mut s, None);
                s.save(mob);
                return UseResult::Success;
            }
        }
        return UseResult::Consume;
    }
    s.command = (s.command + 1) % 3;
    if s.command == 2 {
        ai.stop(mob);
        s.fly(m, mob, false);
        set_target(click.world, mob, &mut s, None);
    }
    if !s.save(mob) {
        return UseResult::Fail;
    }
    m.message(
        player,
        ["Roam", "Follow", "Sit"][usize::from(s.command)],
        true,
    );
    UseResult::Success
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), mob.view()) else {
        return;
    };
    if mob.age() == Some(1) {
        install_native_goals(mob);
    }
    let mut s = State::load(mob);
    if s.controlled {
        let active = s
            .owner
            .and_then(|owner| m.by_uuid(world, &owner))
            .is_some_and(|id| {
                es.with_entity(world, id, |owner| {
                    pilot(world, mob, owner, &mut s, v).is_some()
                }) == Some(true)
            });
        if active {
            if let Some(owner) = s.owner {
                m.update_native_pet(mob, owner, false);
            }
            if let Ok(presentation) = mobs::require_presentation() {
                let pose = if s.control_cooldown > 15 {
                    "tackle"
                } else {
                    "flying"
                };
                presentation.set(world, mob, pose, "hooded");
            }
            s.save(mob);
            return;
        }
        s.controlled = false;
        s.return_idle_ticks = 0;
    }
    if let Some(vehicle) = mob.vehicle() {
        if !es
            .with_entity(world, vehicle, |e| {
                m.uuid(e) == s.owner && holding_glove(e) && e.flags() & entities::ENTITY_ALIVE != 0
            })
            .unwrap_or(false)
        {
            mob.stop_riding();
            s.command = 2;
        }
        s.fly(m, mob, false);
    }
    if s.flying {
        s.flight_ticks = s.flight_ticks.saturating_add(1);
        if !s.launched
            && (s.command == 2
                || s.hood
                || mob.vehicle().is_some()
                || m.is_in_love(mob) == Some(true)
                || (v.on_ground && s.flight_ticks > 30 && !wet(mob)))
        {
            s.fly(m, mob, false);
        }
    }
    choose_target(world, mob, &mut s);
    let prey = target(world, mob, &s);
    if prey.is_some() && wet(mob) {
        s.flight_ticks = 0;
        s.fly(m, mob, true);
    }
    if s.attack_step()
        && let Some((id, at, width, _, _, _)) = target(world, mob, &s)
        && items::distance(v.position, at) < width + 2.
    {
        attack(world, mob, &s, id, 2.);
    }
    let passengers = m.passengers(mob);
    let diving =
        s.flying && passengers.is_empty() && prey.is_some_and(|(_, at, ..)| at[1] < v.position[0]);
    let sitting = s.command == 2 && mob.vehicle().is_none();
    let motion =
        carrying_water_lift(v.motion, wet(mob), !passengers.is_empty()).unwrap_or(v.motion);
    let motion = flight_motion(motion, sitting, diving);
    if motion != v.motion {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if !passengers.is_empty() {
        s.passenger_ticks = (s.passenger_ticks + 1) % 40;
        for id in passengers {
            es.with_entity(world, id, |e| {
                let (_, height) = body_size(e);
                let extra = if fish(m.kind(e).unwrap_or(e.registry_id())) && !wet(e) {
                    0.1
                } else {
                    0.
                };
                m.set_seat_offset(mob, 0, [0., -0.3 + extra + height * 0.3, 0.3]);
                if s.passenger_ticks == 0 {
                    attack(world, mob, &s, id, 1.);
                }
            });
        }
    }
    if s.launched && prey.is_none() && mob.vehicle().is_none() && m.passengers(mob).is_empty() {
        return_to_glove(world, mob, &mut s);
    }
    m.set_no_gravity(mob, s.flying);
    if s.save(mob)
        && let Some(owner) = s.owner
    {
        m.update_native_pet(mob, owner, sitting && !s.flying && !s.launched);
    }
}
fn attack(world: World<'_>, eagle: Entity<'_>, state: &State, target: i32, damage: f32) {
    let Ok(ai) = mob_ai::require() else {
        return;
    };
    if !ai.attack(world, eagle, target, damage) || !state.launched || !state.hood {
        return;
    }
    let (Some(owner), Some(eagle), Ok(mobs), Ok(entities)) = (
        state.owner,
        eagle.view(),
        mobs::require(),
        entities::require(),
    ) else {
        return;
    };
    if entities.with_entity(world, target, |victim| {
        mobs.health(victim).is_some_and(|(health, _)| health == 0.)
    }) != Some(true)
    {
        return;
    }
    if let Some(owner) = mobs.by_uuid(world, &owner) {
        entities.with_entity(world, owner, |player| {
            if player
                .view()
                .is_some_and(|view| items::distance(eagle.position, view.position) >= 100.)
            {
                mobs.fire_criterion_trigger(player, CHALLENGE, "{}");
            }
        });
    }
}

pub fn owns(key: u64) -> bool {
    matches!(key, SIT | FOLLOW | TACKLE | TEMPT | WANDER)
}
fn tempting(e: Entity<'_>) -> bool {
    e.registry_id() == "minecraft:player"
        && [
            e.player_selected_slot()
                .and_then(|slot| e.player_inventory_item(slot)),
            e.player_inventory_item(40),
        ]
        .into_iter()
        .flatten()
        .any(|item| items::tagged(TAME, &item) || items::tagged(FOOD, &item))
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
    if s.controlled {
        return false;
    }
    let start = phase == goal_phase::CAN_START;
    let continuing = phase == goal_phase::CONTINUE;
    if phase == goal_phase::STOP {
        ai.stop(mob);
        if key == WANDER {
            s.destination = None;
        }
        if key == TACKLE {
            s.circle = 0;
        }
        s.save(mob);
        return false;
    }
    let adult = m.age(mob).unwrap_or(0) >= 0;
    let riding = mob.vehicle().is_some();
    let seated = !s.launched && (s.command == 2 || s.hood || riding);
    let prey = target(world, mob, &s);
    if key == SIT {
        if phase == goal_phase::TICK {
            ai.stop(mob);
            s.fly(m, mob, false);
            s.save(mob);
        }
        return seated;
    }
    if seated {
        return false;
    }
    if key == FOLLOW {
        if s.command != 1 {
            return false;
        }
        let Some(owner) = s.owner.and_then(|uuid| m.by_uuid(world, &uuid)) else {
            return false;
        };
        let Some((at, height)) = es
            .with_entity(world, owner, |e| {
                if m.game_mode(e) == Some(3) {
                    return None;
                }
                Some((e.view()?.position, body_size(e).1))
            })
            .flatten()
        else {
            return false;
        };
        let d = items::distance(v.position, at);
        if prey.is_some() && d < 30. {
            return false;
        }
        if start {
            return d >= 25.;
        }
        if continuing {
            return d > 2.;
        }
        if phase == goal_phase::TICK {
            ai.look_at(mob, at);
            if d >= 12. {
                for _ in 0..10 {
                    let p = [
                        at[0].floor() + random(7) as f64 - 3. + 0.5,
                        at[1].floor() + random(3) as f64 - 1.,
                        at[2].floor() + random(7) as f64 - 3. + 0.5,
                    ];
                    if ((p[0] - at[0]).abs() >= 2. || (p[2] - at[2]).abs() >= 2.)
                        && es.mob_spawn_clear(world, KIND, p)
                    {
                        mob.set_position(p);
                        ai.stop(mob);
                        break;
                    }
                }
            }
            if adult && d > 15. {
                s.fly(m, mob, true);
                steer(mob, [at[0], at[1] + height, at[2]], 1.);
            } else {
                s.fly(m, mob, false);
                ai.walk_to(mob, at, 1.);
            }
            s.save(mob);
        }
        return false;
    }
    if key == TACKLE {
        let Some((id, at, width, height, water, small)) = prey else {
            return false;
        };
        if !adult || !m.passengers(mob).is_empty() {
            return false;
        }
        if start || continuing {
            return true;
        }
        if phase != goal_phase::TICK {
            return false;
        }
        let d = items::distance(v.position, at);
        if s.circle > 0 {
            s.circle -= 1;
            s.fly(m, mob, true);
            let angle = f64::from(s.circle) * 0.15;
            steer(
                mob,
                [
                    at[0] + angle.cos() * 5.,
                    at[1] + height + 3.,
                    at[2] + angle.sin() * 5.,
                ],
                1.2,
            );
        } else {
            if d > 12. || water || wet(mob) {
                s.fly(m, mob, true);
            }
            if s.flying {
                let horizontal = (v.position[0] - at[0]).hypot(v.position[2] - at[2]);
                steer(
                    mob,
                    [
                        at[0],
                        at[1] + if horizontal > 15. { 3. } else { height },
                        at[2],
                    ],
                    if wet(mob) { 1.3 } else { 1. },
                );
            } else {
                ai.walk_to(mob, at, 1.);
            }
            if d < width + 2.5 {
                if s.flying {
                    if small {
                        let mounted = es
                            .with_entity(world, id, |e| e.start_riding(mob.id(), true))
                            .unwrap_or(false);
                        if mounted {
                            s.flight_ticks = 0;
                            s.passenger_ticks = 0;
                        }
                    } else {
                        attack(world, mob, &s, id, 5.);
                        s.fly(m, mob, false);
                        s.circle = 60 + random(60) as u16;
                    }
                } else {
                    s.start_attack();
                }
            }
        }
        s.save(mob);
        return false;
    }
    if key == TEMPT {
        let Some((_, at)) = items::nearest(world, mob, 10., tempting) else {
            return false;
        };
        if start || continuing {
            return true;
        }
        if phase == goal_phase::TICK {
            ai.look_at(mob, at);
            if items::distance(v.position, at) < 2.5 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, at, 1.1);
            }
        }
        return false;
    }
    if key != WANDER || s.launched || (prey.is_some() && m.passengers(mob).is_empty()) {
        return false;
    }
    if start {
        if !s.flying && random(15) != 0 {
            return false;
        }
        let flight = adult
            && (wet(mob)
                || !m.passengers(mob).is_empty()
                || if v.on_ground {
                    random(2) == 0
                } else {
                    random(7) > 0 && s.flight_ticks < 700
                });
        let angle = (random(6284) as f64) / 1000.;
        let radius = if flight {
            10. + random(24) as f64
        } else {
            1. + random(10) as f64
        };
        let mut at = [
            v.position[0] + radius * angle.cos(),
            v.position[1],
            v.position[2] + radius * angle.sin(),
        ];
        let Some(y) = ground(world, at) else {
            return false;
        };
        at[1] = y + if flight && s.flight_ticks < 500 {
            4. + random(7) as f64
        } else {
            0.
        };
        if flight && !visible(world, mob, at) {
            return false;
        }
        s.destination = Some(at);
        s.flight_destination = flight;
        return s.save(mob);
    }
    let Some(at) = s.destination else {
        return false;
    };
    if continuing {
        return if s.flying {
            items::distance(v.position, at) > 2_f64.sqrt()
        } else {
            ai.navigating(mob)
        };
    }
    if phase == goal_phase::START || phase == goal_phase::TICK {
        if phase == goal_phase::START {
            s.fly(m, mob, s.flight_destination);
            s.save(mob);
        }
        if s.flying {
            steer(mob, at, 1.);
        } else {
            ai.walk_to(mob, at, 1.);
        }
    }
    false
}
fn install_native_goals(mob: Entity<'_>) {
    if let Ok(g) = mob_ai::require_goal_control() {
        for (kind, priority, speed, target) in [
            (native_goal_kind::SWIM, 0, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 8, 6., "minecraft:player"),
            (native_goal_kind::LOOK_AROUND, 9, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
}
fn register_behavior(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let ai = mob_ai::require().map_err(missing)?;
    let m = mobs::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (SIT, 1, goal_control::MOVE | goal_control::JUMP),
        (FOLLOW, 2, goal_control::MOVE | goal_control::LOOK),
        (TACKLE, 3, goal_control::MOVE | goal_control::LOOK),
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
    m.add_breeding_goal(reg, KIND, 5, 1.)?;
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
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.register_criterion_trigger(reg, TAMED)?;
    m.register_criterion_trigger(reg, CHALLENGE)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cat",
            attributes: &[
                ("minecraft:max_health", 16.),
                ("minecraft:follow_range", 32.),
                ("minecraft:attack_damage", 5.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.5, 0.95, 0.95 * 0.85],
        false,
        "",
    )?;
    // shortcut: explicit named biomes; custom Forge/Citadel hill + coniferous tag intersection is not represented in the spawn pool.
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
    moddedmc_api::mob_ai::require()
        .map_err(missing)?
        .on_hurt(reg, KIND, super::hurt_veto)?;
    moddedmc_api::player_actions::require()
        .map_err(missing)?
        .add(
            reg,
            LAUNCH,
            "key.alexsmobs.falconry_launch",
            "moddedmc:item_attack/alexsmobs:falconry_glove/minecraft:cat",
            moddedmc_api::player_actions::ACTION_PRESSED,
            launch,
        )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:bald_eagle_idle",
        "alexsmobs:bald_eagle_hurt",
        "alexsmobs:bald_eagle_hurt",
        "",
    )?;
    register_behavior(reg)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sitting_and_flying_target_damping_follow_release_motion() {
        let motion = [0.25, -0.2, -0.5];
        assert_eq!(flight_motion(motion, false, false), motion);
        assert!((flight_motion(motion, true, false)[1] + 0.3).abs() < 1e-8);
        assert!((flight_motion(motion, false, true)[1] + 0.18).abs() < 1e-8);
    }
    #[test]
    fn water_lift_requires_carried_prey_and_preserves_horizontal_motion() {
        let motion = [0.25, -0.2, -0.5];
        assert!(carrying_water_lift(motion, false, true).is_none());
        assert!(carrying_water_lift(motion, true, false).is_none());
        let lifted = carrying_water_lift(motion, true, true).unwrap();
        assert!((lifted[0] - motion[0]).abs() < 1e-9);
        assert!((lifted[1] - (motion[1] + 0.1)).abs() < 1e-8);
        assert!((lifted[2] - motion[2]).abs() < 1e-9);
    }
    #[test]
    fn ground_attack_hits_only_on_second_remaining_tick_and_recovers() {
        let mut s = State::default();
        s.start_attack();
        for tick in (1..=5).rev() {
            assert_eq!(s.attack_tick, tick);
            assert_eq!(s.attack_step(), tick == 2);
            s.start_attack();
        }
        for _ in 0..5 {
            assert!(!s.attack_step());
        }
        s.start_attack();
        assert_eq!(s.attack_tick, 5);
    }
    #[test]
    fn prey_carrying_uses_strict_size_limits_and_fish_exception() {
        assert!(small_prey("minecraft:rabbit", 0.6, 0.8));
        assert!(!small_prey("minecraft:rabbit", 0.7, 0.8));
        assert!(!small_prey("minecraft:rabbit", 0.6, 1.));
        assert!(!small_prey(KIND, 0.5, 0.95));
        assert!(small_prey("minecraft:salmon", 1., 1.));
    }
    #[test]
    fn fall_and_suffocation_are_immune() {
        assert!(!hurt_allowed("minecraft:fall"));
        assert!(!hurt_allowed("minecraft:in_wall"));
        assert!(hurt_allowed("minecraft:drown"));
    }
    #[test]
    fn state_roundtrips_owner_command_and_hood() {
        let s = State {
            owner: Some([42; 16]),
            command: 2,
            hood: true,
            ..Default::default()
        };
        let loaded: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(loaded.owner, s.owner);
        assert_eq!(loaded.command, 2);
        assert!(loaded.hood);
    }
}
