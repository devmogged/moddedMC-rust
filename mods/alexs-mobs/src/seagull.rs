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
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:seagull";
pub const TEMPT: u64 = 64701;
pub const WANDER: u64 = 64702;
const BREED: &str = "alexsmobs:seagull_breedables";
const OFFER: &str = "alexsmobs:seagull_offerings";
const BIOMES: &str = "#minecraft:is_beach|minecraft:stony_shore|terralith:basalt_cliffs|terralith:granite_cliffs|terralith:gravel_beach|terralith:white_cliffs|terralith:skylands_autumn|terralith:skylands_spring|biomesoplenty:dune_beach";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    flying: bool,
    flight_ticks: u16,
    destination: Option<[f64; 3]>,
    flight_destination: bool,
    steal_cooldown: u32,
    held: Vec<u8>,
    held_ticks: u16,
    peck: u8,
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
        .is_some_and(|id| items::tagged(BREED, &id))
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
    m.set_no_gravity(mob, s.flying);
    s.steal_cooldown = s.steal_cooldown.saturating_sub(1);
    s.peck = s.peck.saturating_sub(1);
    if !s.held.is_empty() {
        s.held_ticks = s.held_ticks.saturating_add(1);
        if s.held_ticks > 200 && edible(&s.held) {
            m.heal(mob, 4.);
            super::desert::mob_sound(world, mob, "minecraft:entity.generic.eat", 1.);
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
fn tempting(world: World<'_>, mob: Entity<'_>) -> Option<[f64; 3]> {
    items::nearest(world, mob, 10., |e| {
        e.type_id() == "minecraft:player"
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
    matches!(key, TEMPT | WANDER)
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
        ai.stop(mob);
        s.save(mob);
        return false;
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
    for (key, priority) in [(TEMPT, 4), (WANDER, 5)] {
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
    m.add_breeding_goal(reg, KIND, 3, 1.)?;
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
