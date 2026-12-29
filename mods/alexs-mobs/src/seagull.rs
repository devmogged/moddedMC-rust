//! Seagull from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    player_transactions::{self, SlotEdit},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:seagull";
const STOLEN_FROM: &str = "alexsmobs:seagull_steal";
pub const TEMPT: u64 = 64701;
pub const WANDER: u64 = 64702;
pub const ITEMS: u64 = 64703;
pub const STEAL: u64 = 64704;
const BREED: &str = "alexsmobs:seagull_breedables";
const OFFER: &str = "alexsmobs:seagull_offerings";
const BIOMES: &str = "#minecraft:is_beach|minecraft:stony_shore|terralith:basalt_cliffs|terralith:granite_cliffs|terralith:gravel_beach|terralith:white_cliffs|terralith:skylands_autumn|terralith:skylands_spring|biomesoplenty:dune_beach";

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct State {
    initialized: bool,
    flying: bool,
    flight_ticks: u16,
    destination: Option<[f64; 3]>,
    flight_destination: bool,
    steal_cooldown: u32,
    held: Vec<u8>,
    held_ticks: u16,
    peck: u8,
    target: Option<(i32, [u8; 16])>,
    flee_ticks: u8,
    flee_to: Option<[f64; 3]>,
}
impl State {
    fn load(mob: Entity<'_>) -> Self {
        crate::load_mob_state_cached(mob)
    }
    fn save(&self, mob: Entity<'_>) -> bool {
        crate::save_mob_state_cached(mob, self)
    }
    fn fly(&mut self, m: mobs::Mobs, mob: Entity<'_>, enabled: bool) {
        self.flying = enabled && m.age(mob).unwrap_or(0) >= 0;
        m.set_no_gravity(mob, self.flying);
        if !self.flying {
            self.flight_ticks = 0;
        }
    }
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world
        .raw_brightness(check.position, 0)
        .is_some_and(|light| light > 8)
        && world
            .fluid_id(Pos {
                y: check.position.y - 1,
                ..check.position
            })
            .as_deref()
            == Some("minecraft:empty")
}
fn spawned(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, _: bool) -> bool {
    State {
        initialized: true,
        steal_cooldown: random(2500) as u32,
        ..Default::default()
    }
    .save(mob)
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(l) = mobs::require_loot() {
        l.select_default(mob, "alexsmobs:entities/seagull");
    }
    let mut s = State::load(mob);
    drop_held(world, mob, &mut s);
    s.save(mob);
}
fn wet(mob: Entity<'_>) -> bool {
    mob.water_contact()
        .is_some_and(|(water, _, bubble)| water || bubble)
}
fn steer(mob: Entity<'_>, at: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else { return };
    let d = items::distance(v.position, at);
    let motion = if d < 0.3 {
        v.motion.map(|x| x * 0.5)
    } else {
        std::array::from_fn(|i| v.motion[i] + (at[i] - v.position[i]) * speed * 0.03 / d)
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
fn destination(world: World<'_>, mob: Entity<'_>, flying: bool, landing: bool) -> Option<[f64; 3]> {
    let v = mob.view()?;
    let radius = if flying {
        5 + random(5)
    } else {
        1 + random(10)
    } as f64;
    let angle = random(360) as f64 * std::f64::consts::PI / 180.;
    let mut at = [
        v.position[0] + radius * angle.sin(),
        v.position[1],
        v.position[2] + radius * angle.cos(),
    ];
    if landing {
        at = v.position;
    }
    at[1] = ground(world, at)?
        + if flying && !landing {
            (8 + random(4)) as f64
        } else {
            0.
        };
    if flying {
        let mut from = v.position;
        from[1] += mob.eye_height().unwrap_or(0.38);
        if !world
            .raycast(from, at, Some(mob.id()))
            .is_some_and(|(block, _)| block.is_none())
        {
            return None;
        }
    }
    Some(at)
}
fn drop_held(world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    if s.held.is_empty() {
        return false;
    }
    if let (Ok(st), Some(v)) = (stacks::require(), mob.view())
        && st.spawn(world, v.position, [0.; 3], &s.held).is_some()
    {
        s.held.clear();
        s.held_ticks = 0;
        s.steal_cooldown = 1500 + random(1500) as u32;
        return true;
    }
    false
}
pub fn hurt(world: World<'_>, mob: Entity<'_>, damage: &str, amount: f32) -> bool {
    if damage == "minecraft:fall" {
        return false;
    }
    if amount > 0. {
        let mut s = State::load(mob);
        if drop_held(world, mob, &mut s) {
            s.save(mob);
        }
    }
    true
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    if click
        .stack
        .read()
        .and_then(|b| items::item(&b))
        .is_some_and(|id| items::tagged(crate::release_diets::food::SEAGULL, &id))
        && m.feed_breeding(mob, player, &mut click.stack)
    {
        return UseResult::Success;
    }
    let mut s = State::load(mob);
    if drop_held(click.world, mob, &mut s) {
        s.save(mob);
        UseResult::Success
    } else {
        UseResult::Pass
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native_goal_kind::SWIM, 0, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 6, 6., "minecraft:player"),
            (native_goal_kind::LOOK_AROUND, 8, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    if s.flying {
        s.flight_ticks = s.flight_ticks.saturating_add(1);
        if (v.on_ground && !wet(mob) && s.flight_ticks > 30)
            || mob.vehicle().is_some()
            || m.is_in_love(mob) == Some(true)
        {
            s.fly(m, mob, false);
        }
    }
    if !s.initialized {
        s.initialized = true;
        s.steal_cooldown = random(2500) as u32;
    }
    m.set_no_gravity(mob, s.flying);
    s.steal_cooldown = s.steal_cooldown.saturating_sub(1);
    s.peck = s.peck.saturating_sub(1);
    if !s.held.is_empty() {
        s.held_ticks = s.held_ticks.saturating_add(1);
        if ready_to_eat(s.held_ticks) && edible(&s.held) {
            m.heal(mob, 4.);
            super::desert::mob_sound(world, mob, "minecraft:entity.generic.eat", 1.);
            if let Ok(fx) = effects::require() {
                fx.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
            }
            let mut held = items::Held {
                stack: std::mem::take(&mut s.held),
                ..Default::default()
            };
            items::finish_food(world, mob, &mut held);
            s.held_ticks = 0;
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        let named = mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.name(mob))
            .is_some_and(|name| name.eq_ignore_ascii_case("wingull"));
        p.set(
            world,
            mob,
            if s.peck > 0 {
                "attack"
            } else if s.flying {
                "fly"
            } else {
                ""
            },
            if named { "wingull" } else { "" },
        );
    }
    s.save(mob);
}
fn edible(stack: &[u8]) -> bool {
    stacks::require_inspection().is_ok_and(|i| i.food(stack).is_some())
}
fn ready_to_eat(ticks: u16) -> bool {
    ticks > 200
}
fn split_one(bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut nbt: super::MobNbt = fastnbt::from_bytes(bytes).ok()?;
    let fastnbt::Value::Int(count) = nbt.get_mut("count")? else {
        return None;
    };
    let total = *count;
    if total <= 0 {
        return None;
    }
    *count = 1;
    let single = fastnbt::to_bytes(&nbt).ok()?;
    let rest = if total == 1 {
        Vec::new()
    } else {
        nbt.insert("count".into(), fastnbt::Value::Int(total - 1));
        fastnbt::to_bytes(&nbt).ok()?
    };
    Some((single, rest))
}
fn hotbar(player: Entity<'_>) -> Vec<(u32, Vec<u8>)> {
    (0..9)
        .filter_map(|slot| {
            let bytes = player.player_inventory_stack(slot)?;
            (edible(&bytes)
                && items::item(&bytes).is_none_or(|id| super::config::seagull_can_steal_item(&id)))
            .then_some((slot, bytes))
        })
        .collect()
}
fn food_index(count: usize, roll: u64) -> usize {
    // Java excludes the last eligible slot when more than one is available.
    (roll as usize) % count.saturating_sub(1).max(1)
}
fn valid_player(m: mobs::Mobs, e: Entity<'_>) -> bool {
    e.registry_id() == "minecraft:player"
        && e.flags() & entities::ENTITY_ALIVE != 0
        && !matches!(m.game_mode(e), Some(1 | 3))
}
// Preserve the strict native entity-box intersection within the original
// point-centered search envelope, even when the player's feet lie outside it.
fn player_body_intersects(min: [f64; 3], max: [f64; 3], body: abi::EntityBody) -> bool {
    (0..3).all(|axis| {
        min[axis].is_finite()
            && max[axis].is_finite()
            && body.min[axis] < max[axis]
            && body.max[axis] > min[axis]
    })
}

fn closest_player(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [u8; 16])> {
    let (m, es, v) = (
        mobs::require().ok()?,
        entities::require().ok()?,
        mob.view()?,
    );
    let radius = [10., 25., 10.];
    let min = std::array::from_fn(|i| v.position[i] - radius[i]);
    let max = std::array::from_fn(|i| v.position[i] + radius[i]);
    let self_id = mob.id();
    es.players(world)
        .into_iter()
        .filter(|&id| id != self_id)
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                let p = e.view()?.position;
                if !player_body_intersects(min, max, e.body()?) {
                    return None;
                }
                if !valid_player(m, e) || hotbar(e).is_empty() {
                    return None;
                }
                Some((id, m.uuid(e)?, items::distance(v.position, p)))
            })
            .flatten()
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(id, uuid, _)| (id, uuid))
}
fn steal(world: World<'_>, mob: Entity<'_>, player: Entity<'_>, s: &mut State) -> bool {
    let Ok(tx) = player_transactions::require() else {
        return false;
    };
    let food = hotbar(player);
    if food.is_empty() || !s.held.is_empty() {
        return false;
    }
    let (slot, before) = &food[food_index(
        food.len(),
        random(food.len().saturating_sub(1).max(1) as u64),
    )];
    let Some((single, rest)) = split_one(before) else {
        return false;
    };
    if !tx.compare(
        world,
        player,
        &[SlotEdit {
            slot: *slot,
            expected: before,
            replacement: &rest,
        }],
        None,
    ) {
        return false;
    }
    s.held = single;
    s.held_ticks = 0;
    s.peck = 7;
    s.flee_ticks = 60;
    s.steal_cooldown = 1500 + random(1500) as u32;
    if !s.save(mob) {
        // Restore the exact original slot if state persistence failed.
        if !tx.compare(
            world,
            player,
            &[SlotEdit {
                slot: *slot,
                expected: &rest,
                replacement: before,
            }],
            None,
        ) && let (Ok(st), Some(v)) = (stacks::require(), player.view())
        {
            st.spawn(world, v.position, [0.; 3], &s.held);
        }
        s.held.clear();
        return false;
    }
    if let Ok(mobs) = mobs::require() {
        mobs.fire_criterion_trigger(player, STOLEN_FROM, "{}");
    }
    true
}
fn flee_position(
    world: World<'_>,
    mob: Entity<'_>,
    from: [f64; 3],
    extra: f64,
) -> Option<[f64; 3]> {
    let v = mob.view()?;
    let yaw = f64::from(v.body_yaw).to_radians() + 3.15 + (random(2001) as f64 / 1000. - 1.);
    let radius = 5. + extra + random(5) as f64;
    let mut at = [
        from[0] - radius * yaw.sin(),
        from[1],
        from[2] + radius * yaw.cos(),
    ];
    at[1] = ground(world, at)? + (8 + random(4)) as f64;
    let mut eye = v.position;
    eye[1] += mob.eye_height().unwrap_or(0.38);
    world
        .raycast(eye, at, Some(mob.id()))
        .is_some_and(|(b, _)| b.is_none())
        .then_some(at)
}
fn dropped(world: World<'_>, mob: Entity<'_>) -> Option<(i32, [f64; 3])> {
    let st = stacks::require().ok()?;
    items::nearest(world, mob, 16., |e| {
        e.view()
            .is_some_and(|v| v.kind & entities::ENTITY_ITEM != 0)
            && e.age().is_some_and(|age| age > 15)
            && st.entity_stack(e).is_some_and(|b| edible(&b))
    })
}
fn item_flight_height(bird: [f64; 3], item: [f64; 3], visible: bool) -> f64 {
    if !visible {
        bird[1] + 1.
    } else if (bird[0] - item[0]).hypot(bird[2] - item[2]) >= 5. {
        item[1] + 1.8
    } else {
        item[1]
    }
}
fn item_goal(phase: u32, world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    if !s.held.is_empty() {
        return false;
    }
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return false;
    };
    let selected = dropped(world, mob);
    if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
        return selected.is_some();
    }
    if let Some((id, mut at)) = selected {
        let dist = items::distance(v.position, at);
        if dist < 2. {
            s.peck = 7;
        }
        if dist < 1.4
            && let (Ok(es), Ok(st)) = (entities::require(), stacks::require())
        {
            es.with_entity(world, id, |e| {
                let Some(raw) = st.entity_stack(e) else {
                    return;
                };
                if !edible(&raw) {
                    return;
                }
                if let Some(one) = st.take_one(e, &raw) {
                    s.held = one;
                    s.held_ticks = 0;
                    s.steal_cooldown = s.steal_cooldown.saturating_add(600 + random(1200) as u32);
                    if !s.save(mob) {
                        st.spawn(world, at, [0.; 3], &s.held);
                        s.held.clear();
                        return;
                    }
                    s.fly(m, mob, true);
                }
            });
        } else if dist > 8. || s.flying {
            s.fly(m, mob, true);
            let mut eye = v.position;
            eye[1] += mob.eye_height().unwrap_or(0.38);
            let visible = world
                .raycast(eye, at, Some(mob.id()))
                .is_some_and(|(block, hit)| block.is_none() || hit == Some(id));
            at[1] = item_flight_height(v.position, at, visible);
            if s.flying {
                steer(mob, at, 1.5);
            } else {
                ai.walk_to(mob, at, 1.5);
            }
        } else {
            ai.walk_to(mob, at, 1.5);
        }
    }
    s.save(mob);
    false
}
fn steal_goal(phase: u32, world: World<'_>, mob: Entity<'_>, s: &mut State) -> bool {
    let (Ok(m), Ok(es), Some(v)) = (mobs::require(), entities::require(), mob.view()) else {
        return false;
    };
    if phase == goal_phase::CAN_START {
        if !s.initialized
            || !super::config::seagull_stealing()
            || s.steal_cooldown > 0
            || !s.held.is_empty()
            || (random(12) != 0 && world.game_time().unwrap_or(1) % 10 != 0)
        {
            return false;
        }
        s.target = closest_player(world, mob);
        return s.target.is_some() && s.save(mob);
    }
    let Some((id, uuid)) = s.target else {
        return false;
    };
    let at = es
        .with_entity(world, id, |e| {
            if !valid_player(m, e) || m.uuid(e) != Some(uuid) {
                return None;
            }
            let p = e.view()?.position;
            Some((p, e.eye_height().unwrap_or(1.62)))
        })
        .flatten();
    let Some((at, eye)) = at else { return false };
    if phase == goal_phase::CONTINUE {
        return s.held.is_empty() || s.flee_ticks > 0;
    }
    s.fly(m, mob, true);
    if s.flee_ticks > 0 {
        if s.flee_to
            .is_none_or(|p| items::distance(v.position, p) < 5_f64.sqrt())
        {
            s.flee_to = flee_position(world, mob, s.flee_to.unwrap_or(at), 4.);
        }
        if let Some(p) = s.flee_to {
            steer(mob, p, 1.2);
        }
        s.flee_ticks -= 1;
    } else {
        steer(mob, [at[0], at[1] + eye, at[2]], 1.2);
        if items::distance(v.position, at) < 2.
            && es.with_entity(world, id, |e| steal(world, mob, e, s)) != Some(true)
        {
            s.target = None;
        }
    }
    s.save(mob);
    false
}
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    items::nearest(world, mob, 10., |e| {
        e.registry_id() == "minecraft:player"
            && [e.player_selected_slot(), Some(40)]
                .into_iter()
                .flatten()
                .any(|slot| {
                    e.player_inventory_item(slot)
                        .is_some_and(|id| items::tagged(BREED, &id) || items::tagged(OFFER, &id))
                })
    })
    .map(|(_, at)| at)
}
pub fn owns(key: u64) -> bool {
    matches!(key, TEMPT | WANDER | ITEMS | STEAL)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(m), Ok(ai), Some(v)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if phase == goal_phase::STOP {
        if key == WANDER {
            s.destination = None;
        }
        if key == STEAL {
            s.target = None;
            s.flee_ticks = 0;
            s.flee_to = None;
        }
        ai.stop(mob);
        s.save(mob);
        return false;
    }
    if key == ITEMS {
        return item_goal(phase, world, mob, &mut s);
    }
    if key == STEAL {
        return steal_goal(phase, world, mob, &mut s);
    }
    if key == TEMPT {
        let at = tempting(world, mob);
        if matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) {
            return at.is_some();
        }
        if let Some(at) = at {
            ai.look_at(mob, at);
            if items::distance(v.position, at) < 2.5 {
                ai.stop(mob);
            } else if s.flying {
                steer(mob, at, 1.);
            } else {
                ai.walk_to(mob, at, 1.);
            }
        }
        return false;
    }
    if key != WANDER {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if mob.vehicle().is_some() || (!s.flying && random(20) != 0) {
            return false;
        }
        let flight = m.age(mob).unwrap_or(0) >= 0
            && (wet(mob)
                || if v.on_ground {
                    random(10) == 0
                } else {
                    random(5) != 0 && s.flight_ticks < 400
                });
        s.flight_destination = flight;
        s.destination = destination(
            world,
            mob,
            flight || s.flying,
            s.flight_ticks >= 340 || (!flight && s.flying),
        );
        return s.destination.is_some() && s.save(mob);
    }
    let Some(at) = s.destination else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        return if s.flying {
            items::distance(v.position, at) > 5_f64.sqrt()
        } else {
            ai.navigating(mob)
        };
    }
    if phase == goal_phase::START && s.flight_destination {
        s.fly(m, mob, true);
        s.save(mob);
    }
    if matches!(phase, goal_phase::START | goal_phase::TICK) {
        if s.flying {
            steer(mob, at, 1.);
        } else {
            ai.walk_to(mob, at, 1.);
        }
    }
    false
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for ext in [
        WorldExtension::RawBrightness,
        WorldExtension::FluidId,
        WorldExtension::Surface,
        WorldExtension::Raycast,
    ] {
        c.require_extension(ext)?;
    }
    mobs::require()?.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    entities::require()?.require_extension(entities::EntitiesExtension::PlayerInventory)?;
    stacks::require_inspection()?;
    stacks::require()?.require_pickup()?;
    player_transactions::require()?;
    effects::require()?.require_game_events()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.register_criterion_trigger(reg, STOLEN_FROM)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cat",
            attributes: &[
                ("minecraft:max_health", 8.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.45, 0.45, 0.45 * 0.85],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 21,
            min_count: 3,
            max_count: 6,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(ITEMS, 1), (STEAL, 2), (TEMPT, 4), (WANDER, 5)] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::MOVE | goal_control::LOOK,
            },
        )?;
    }
    super::release_goals::register(reg, KIND)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:seagull_idle",
        "alexsmobs:seagull_hurt",
        "alexsmobs:seagull_hurt",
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
    fn player_body_admission_matches_strict_original_box_intersection() {
        let min = [-10., -25., -10.];
        let max = [10., 25., 10.];
        let body = |min, max| abi::EntityBody {
            min,
            max,
            ..Default::default()
        };
        assert!(player_body_intersects(
            min,
            max,
            body([-0.3, 0., -0.3], [0.3, 1.8, 0.3])
        ));
        // Feet at x=10.1 lie outside, but the player's body crosses the edge.
        assert!(player_body_intersects(
            min,
            max,
            body([9.8, 0., -0.3], [10.4, 1.8, 0.3])
        ));
        // Feet below the vertical envelope can still intersect with the head.
        assert!(player_body_intersects(
            min,
            max,
            body([-0.3, -26., -0.3], [0.3, -24.2, 0.3])
        ));
        assert!(!player_body_intersects(
            min,
            max,
            body([10., 0., -0.3], [10.6, 1.8, 0.3])
        ));
        assert!(!player_body_intersects(
            min,
            max,
            body([-0.3, -26.8, -0.3], [0.3, -25., 0.3])
        ));
        assert!(!player_body_intersects(
            min,
            max,
            body([11., 0., -0.3], [11.6, 1.8, 0.3])
        ));
        assert!(!player_body_intersects(
            [f64::NAN, -25., -10.],
            max,
            body([-0.3, 0., -0.3], [0.3, 1.8, 0.3])
        ));
    }
}
