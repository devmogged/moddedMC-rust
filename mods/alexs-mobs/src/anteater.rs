//! Alex's Mobs 1.22.9 anteater (EntityAnteater).
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{
        self, Goal, goal_control, goal_phase, native_goal_kind as native,
        native_target_predicate as predicate,
    },
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    stacks,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:anteater";
const ANT: &str = "alexsmobs:leafcutter_ant";
const FOOD: &str = "alexsmobs:anteater_foodstuffs";
const BREED: &str = "alexsmobs:anteater_breedables";
const INSECTS: &str = "alexsmobs:insect_items";
pub const TARGET: u64 = 66191;
pub const MELEE: u64 = 66192;
pub const ITEMS: u64 = 66193;
const BIOMES: &str = "minecraft:jungle,minecraft:sparse_jungle,terralith:amethyst_canyon,terralith:amethyst_rainforest,terralith:jungle_mountains,terralith:rocky_jungle,terralith:tropical_jungle,terralith:skylands_summer";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    anger: u32,
    attacker: Option<[u8; 16]>,
    last_hit: Option<i32>,
    cooldown: u32,
    eaten: u8,
    ant_ticks: u8,
    tongue: u8,
    progress: u8,
    slash: u8,
    left: bool,
    standing: bool,
    stand_time: u8,
    stand_limit: u8,
    item_target: Option<i32>,
    item_repath: u8,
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
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b);
        }
    }
    fn advance(&mut self, roll: u64) -> bool {
        self.anger = self.anger.saturating_sub(1);
        self.cooldown = self.cooldown.saturating_sub(1);
        if self.standing {
            self.stand_time = self.stand_time.saturating_add(1);
            if self.stand_time > self.stand_limit.max(75) {
                self.standing = false;
                self.stand_time = 0;
                self.stand_limit = 75 + (roll % 50) as u8;
            }
        }
        if self.eaten >= 3 && self.cooldown == 0 {
            self.cooldown = 600 + (roll % 1000) as u32;
            self.eaten = 0;
        }
        self.progress = if self.tongue > 0 {
            (self.progress + 1).min(5)
        } else {
            self.progress.saturating_sub(1)
        };
        self.tongue = self.tongue.saturating_sub(1);
        self.slash = self.slash.saturating_sub(1);
        if self.ant_ticks > 0 {
            self.ant_ticks -= 1;
            return self.ant_ticks == 0;
        }
        false
    }
    fn tongue_out(&self, age: i32) -> f32 {
        -(age as f32 * 0.15).sin().min(0.) * f32::from(self.progress) * 0.2
    }
    fn capture(&mut self) {
        self.ant_ticks = 12;
        self.eaten += 1;
    }
}
fn baby(mob: Entity<'_>) -> bool {
    mobs::require()
        .ok()
        .and_then(|m| m.age(mob))
        .is_some_and(|a| a < 0)
}
fn ant(m: mobs::Mobs, e: Entity<'_>) -> bool {
    m.kind(e) == Some(ANT)
}
fn worker(m: mobs::Mobs, e: Entity<'_>) -> bool {
    ant(m, e)
        && !e
            .data(ANT)
            .and_then(|b| fastnbt::from_bytes::<super::MobNbt>(&b).ok())
            .is_some_and(|nbt| matches!(nbt.get("Queen"), Some(fastnbt::Value::Byte(1))))
}
fn alive(e: Entity<'_>) -> bool {
    e.flags() & entities::ENTITY_ALIVE != 0
}
fn slash_damage(distance: f64, own_width: f64, target_width: f64, attack: f64) -> Option<f32> {
    // EntityAnteater.java:328–339 uses both widths and normal mob attack damage.
    (distance < own_width + target_width + 2.).then_some(attack as f32)
}
fn visible(mob: Entity<'_>, id: i32) -> bool {
    mob_ai::require_goal_control()
        .is_ok_and(|g| g.target_predicates(mob, id) & predicate::LINE_OF_SIGHT != 0)
}
fn dropped_food(st: stacks::ItemStacks, e: Entity<'_>) -> Option<Vec<u8>> {
    if e.age()? <= 25 || e.view()?.kind & entities::ENTITY_ITEM == 0 {
        return None;
    }
    st.entity_stack(e)
        .filter(|b| items::item(b).is_some_and(|id| items::tagged(INSECTS, &id)))
}
fn peter(name: &str) -> bool {
    let name = name.to_lowercase();
    ["peter", "petr", "zot"]
        .iter()
        .any(|&part| name.contains(part))
}
fn eat(world: World<'_>, mob: Entity<'_>, heal: f32) {
    if let Ok(m) = mobs::require() {
        m.heal(mob, heal);
    }
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(
            world,
            v.position,
            "minecraft:entity.generic.eat",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
        fx.emit_game_event(world, "minecraft:eat", v.position, Some(mob.id()));
    }
}
pub fn hurt_allowed(world: World<'_>) -> bool {
    let (Ok(m), Ok(es), Ok(ai)) = (mobs::require(), entities::require(), mob_ai::require()) else {
        return true;
    };
    !ai.damage_source().is_some_and(|(_, direct)| {
        es.with_entity(world, direct, |e| ant(m, e))
            .unwrap_or(false)
    })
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
    if mob.age() == Some(1) {
        mob.set_step_height(1.);
        if let Ok(g) = mob_ai::require_goal_control() {
            for (kind, priority, speed, target) in [
                (native::SWIM, 1, 1., ""),
                (native::WANDER, 7, 1., ""),
                (native::LOOK_AT_ENTITY, 8, 10., "minecraft:player"),
                (native::LOOK_AROUND, 9, 1., ""),
            ] {
                g.add(mob, kind, priority, speed, target);
            }
        }
    }
    if let Some(vehicle) = mob.vehicle() {
        es.with_entity(world, vehicle, |parent| {
            if m.kind(parent) != Some(KIND) {
                return;
            }
            if !baby(mob) {
                mob.stop_riding();
            } else if let Some(p) = parent.view() {
                mob.change(&EntityChange {
                    mask: entities::SET_YAW | entities::SET_BODY_YAW | entities::SET_HEAD_YAW,
                    yaw: p.body_yaw,
                    body_yaw: p.body_yaw,
                    head_yaw: p.body_yaw,
                    ..Default::default()
                });
            }
        });
    }
    let mut s = State::load(mob);
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
        && mob.age().is_some_and(|now| now.saturating_sub(hit) <= 100)
    {
        s.last_hit = Some(hit);
        let attacker = es.with_entity(world, id, |e| m.uuid(e)).flatten();
        if !baby(mob) {
            s.attacker = attacker;
            if attacker.is_some() {
                s.anger = 600 + random(601) as u32;
            }
        } else if let Some(attacker) = attacker {
            // AnimalAIHurtByTargetNotBaby alerts nearby adults instead of attacking.
            for adult in es.entities_in(
                world,
                [
                    v.position[0] - 16.,
                    v.position[1] - 10.,
                    v.position[2] - 16.,
                ],
                [
                    v.position[0] + 16.,
                    v.position[1] + 10.,
                    v.position[2] + 16.,
                ],
                mob.id(),
            ) {
                es.with_entity(world, adult, |other| {
                    if m.kind(other) == Some(KIND)
                        && alive(other)
                        && !baby(other)
                        && ai.target(other).is_none()
                    {
                        let mut state = State::load(other);
                        state.attacker = Some(attacker);
                        state.anger = 600 + random(601) as u32;
                        state.save(other);
                    }
                });
            }
        }
    }
    if s.advance(random(1000)) {
        eat(world, mob, 6.);
    }
    if s.anger == 0 {
        s.attacker = None;
    }
    if s.slash == 13
        && let Some(id) = ai.target(mob)
    {
        es.with_entity(world, id, |target| {
            let Some(t) = target.view() else { return };
            let width = target.body().map_or(0.6, |b| b.max[0] - b.min[0]);
            let own_width = mob.body().map_or(1.3, |b| b.max[0] - b.min[0]);
            if !ant(m, target)
                && alive(target)
                && let Some(damage) = slash_damage(
                    items::distance(v.position, t.position),
                    own_width,
                    width,
                    mob.attribute_value("minecraft:attack_damage").unwrap_or(6.),
                )
            {
                ai.attack(world, mob, id, damage);
                let p = 0.5
                    * (1.
                        - target
                            .attribute_value("minecraft:knockback_resistance")
                            .unwrap_or(0.)
                            .clamp(0., 1.));
                let yaw = (f64::from(v.yaw) + if s.left { 90. } else { -90. }).to_radians();
                if p > 0. {
                    target.change(&EntityChange {
                        mask: entities::SET_MOTION,
                        motion: [
                            t.motion[0] * 0.5 - yaw.sin() * p,
                            if t.on_ground {
                                (t.motion[1] * 0.5 + p).min(0.4)
                            } else {
                                t.motion[1]
                            },
                            t.motion[2] * 0.5 + yaw.cos() * p,
                        ],
                        ..Default::default()
                    });
                }
            }
        });
    }
    if s.ant_ticks == 0
        && s.eaten < 3
        && s.tongue_out(mob.age().unwrap_or_default()) > 0.6
        && let Some((id, _)) = items::nearest(world, mob, 2.6, |e| {
            ant(m, e) && alive(e) && visible(mob, e.id())
        })
        && es.with_entity(world, id, |e| e.discard()).unwrap_or(false)
    {
        s.capture();
        ai.set_target(world, mob, None);
    }
    let mut held = items::Held::load(mob);
    if !held.stack.is_empty() {
        held.ticks += 1;
        if held.ticks > 10 && s.tongue_out(mob.age().unwrap_or_default()) < 0.3 && s.ant_ticks == 0
        {
            held.clear();
            if held.save(mob) {
                eat(world, mob, 4.);
                s.anger = 0;
                s.attacker = None;
                ai.set_target(world, mob, None);
            }
        } else {
            held.save(mob);
        }
    }
    if random(300) == 0 && s.slash == 0 {
        s.tongue = 10;
    }
    if let Ok(p) = mobs::require_presentation() {
        let variant = if mobs::require_lifecycle()
            .ok()
            .and_then(|l| l.name(mob))
            .is_some_and(|name| peter(&name))
        {
            "peter"
        } else {
            ""
        };
        p.set(
            world,
            mob,
            if s.slash > 0 {
                if s.left { "slash_left" } else { "slash_right" }
            } else if s.tongue > 0 || s.ant_ticks > 0 {
                "tongue"
            } else if s.standing {
                "standing"
            } else {
                ""
            },
            variant,
        );
    }
    s.save(mob);
}
pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | MELEE | ITEMS)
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
        if key == TARGET {
            ai.set_target(world, mob, None);
        } else {
            ai.stop(mob);
        }
        if key == MELEE {
            s.standing = false;
            s.save(mob);
        }
        if key == ITEMS {
            s.item_target = None;
            s.item_repath = 0;
            s.save(mob);
        }
        return false;
    }
    let checking = matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    if key == TARGET {
        if baby(mob) {
            return false;
        }
        let target = if s.anger > 0 {
            s.attacker.and_then(|uuid| m.by_uuid(world, &uuid))
        } else if s.ant_ticks == 0 && !s.standing {
            if phase == goal_phase::CAN_START && random(30) != 0 {
                return false;
            }
            items::nearest(world, mob, 16., |e| {
                alive(e) && worker(m, e) && visible(mob, e.id())
            })
            .map(|(id, _)| id)
        } else {
            None
        };
        let target = target.filter(|id| es.with_entity(world, *id, alive).unwrap_or(false));
        if !checking {
            ai.set_target(world, mob, target);
        }
        return target.is_some();
    }
    if key == ITEMS {
        if s.ant_ticks > 0 || mob.vehicle().is_some() || !items::Held::load(mob).stack.is_empty() {
            return false;
        }
        let Ok(st) = stacks::require() else {
            return false;
        };
        if phase == goal_phase::CAN_START {
            if random(10) != 0 && world.game_time().unwrap_or(1) % 10 != 0 {
                return false;
            }
            s.item_target = items::nearest(world, mob, 16., |e| dropped_food(st, e).is_some())
                .map(|(id, _)| id);
            s.save(mob);
            return s.item_target.is_some();
        }
        let Some(id) = s.item_target else {
            return false;
        };
        return es
            .with_entity(world, id, |item| {
                let (Some(raw), Some(at)) =
                    (dropped_food(st, item), item.view().map(|v| v.position))
                else {
                    return false;
                };
                if phase == goal_phase::CONTINUE {
                    return ai.navigating(mob);
                }
                if s.item_repath == 0 {
                    ai.walk_to(mob, at, 1.);
                    s.item_repath = 30 + random(40) as u8;
                } else {
                    s.item_repath -= 1;
                }
                if items::distance(v.position, at).powi(2) < 2.
                    && let Some(single) = st.take_one(item, &raw)
                {
                    let held = items::Held {
                        stack: single,
                        ..Default::default()
                    };
                    if held.save(mob) {
                        s.tongue = 10;
                    } else {
                        st.spawn(world, at, [0.; 3], &held.stack);
                    }
                    s.item_target = None;
                    ai.stop(mob);
                }
                s.save(mob);
                false
            })
            .unwrap_or(false);
    }
    if baby(mob) {
        return false;
    }
    ai.target(mob)
        .and_then(|id| {
            es.with_entity(world, id, |target| {
                if !alive(target) {
                    return false;
                }
                let Some(t) = target.view() else { return false };
                if checking {
                    return true;
                }
                let d = items::distance(v.position, t.position);
                let reach = 2. + target.body().map_or(0.6, |b| b.max[0] - b.min[0]);
                ai.look_at(mob, t.position);
                if ant(m, target) {
                    ai.walk_to(mob, t.position, 1.);
                    if d <= reach + 1.5 && s.tongue == 0 && s.ant_ticks == 0 {
                        s.tongue = 10;
                    }
                } else {
                    s.standing = true;
                    let yaw = ((t.position[2] - v.position[2])
                        .atan2(t.position[0] - v.position[0])
                        .to_degrees()
                        - 90.) as f32;
                    mob.change(&EntityChange {
                        mask: entities::SET_YAW | entities::SET_BODY_YAW,
                        yaw,
                        body_yaw: yaw,
                        ..Default::default()
                    });
                    if d <= reach {
                        ai.walk_to(mob, t.position, 1.);
                        if s.slash == 0 {
                            s.slash = 20;
                            s.left = random(2) == 0;
                        }
                    }
                }
                s.save(mob);
                false
            })
        })
        .unwrap_or(false)
}
pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let Some(raw) = click.stack.read() else {
        return UseResult::Pass;
    };
    let Some(item) = items::item(&raw) else {
        return UseResult::Pass;
    };
    if !items::tagged(FOOD, &item) {
        return UseResult::Pass;
    }
    let breed = items::tagged(BREED, &item);
    let accepted = if breed {
        m.feed_breeding(mob, player, &mut click.stack)
    } else {
        if !click.creative {
            click.stack.shrink(1);
        }
        true
    };
    let mut s = State::load(mob);
    s.anger = 0;
    s.attacker = None;
    s.save(mob);
    if let Ok(ai) = mob_ai::require() {
        ai.set_target(click.world, mob, None);
    }
    m.heal(mob, 4.);
    if accepted && let Ok(mut nbt) = fastnbt::from_bytes::<super::MobNbt>(&raw) {
        nbt.insert("count".into(), fastnbt::Value::Int(1));
        if let Ok(single) = fastnbt::to_bytes(&nbt) {
            let held = items::Held {
                stack: single,
                ..Default::default()
            };
            held.save(mob);
        }
    }
    if accepted {
        UseResult::Success
    } else {
        UseResult::Pass
    }
}
fn valid_brightness(light: u8) -> bool {
    light > 8
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    world
        .raw_brightness(check.position, 0)
        .is_some_and(valid_brightness)
}
fn spawned(_: World<'_>, mob: Entity<'_>, _: u8, _: u64, claimed: bool) -> bool {
    if claimed
        && random(2) == 0
        && let Ok(m) = mobs::require()
    {
        m.set_age(mob, -24000);
    }
    true
}
fn death(world: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/anteater");
    }
    let held = items::Held::load(mob);
    if !held.stack.is_empty()
        && let (Ok(st), Some(v)) = (stacks::require(), mob.view())
    {
        st.spawn(world, v.position, [0.; 3], &held.stack);
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::content::require()?.require_extension(WorldExtension::RawBrightness)?;
    mobs::require()?.require_extension(mobs::MobsExtension::LogicalBreeding)?;
    mobs::require()?.require_extension(mobs::MobsExtension::SuccessfulSpawns)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_game_events()?;
    stacks::require()?.require_pickup()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:pig",
            attributes: &[
                ("minecraft:max_health", 20.),
                ("minecraft:attack_damage", 6.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [1.3, 1.1, 0.935], false, "")?;
    for biome in BIOMES.split(',') {
        m.add_spawn(
            reg,
            &Spawn {
                kind: KIND,
                biomes: biome,
                category: SpawnCategory::Creature,
                weight: 7,
                min_count: 1,
                max_count: 3,
                location: SpawnLocation::OnGround,
                carrier_rules: false,
            },
            super::spawn_rule,
        )?;
    }
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    // shortcut: AnteaterAIRaidNest needs registered anthill/chamber blocks and
    // their colony/fungus state; add priority 3 once that port is available.
    for (key, priority, controls) in [
        (TARGET, 2, goal_control::TARGET),
        (MELEE, 2, goal_control::MOVE | goal_control::LOOK),
        (ITEMS, 1, goal_control::MOVE),
        (super::pack3::RIDE_PARENT, 5, goal_control::MOVE),
        (
            super::food::TEMPT,
            6,
            goal_control::MOVE | goal_control::LOOK,
        ),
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
    m.add_breeding_goal(reg, KIND, 4, 1.)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:anteater_hurt",
        "alexsmobs:anteater_hurt",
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
    fn three_ants_reset_cooldown_and_swallow_after_twelve_ticks() {
        let mut s = State {
            eaten: 2,
            ..Default::default()
        };
        s.capture();
        for _ in 0..11 {
            assert!(!s.advance(999));
        }
        assert!(s.advance(999));
        assert_eq!(s.eaten, 0);
        assert_eq!(s.cooldown, 1588);
    }
    #[test]
    fn slash_hits_only_at_tick_seven_and_tongue_is_periodic() {
        let mut s = State {
            slash: 20,
            tongue: 10,
            ..Default::default()
        };
        for _ in 0..7 {
            s.advance(0);
        }
        assert_eq!(s.slash, 13);
        assert_eq!(s.progress, 5);
        assert!(s.tongue_out(30) > 0.9);
        assert_eq!(s.tongue_out(10), 0.);
    }
    #[test]
    fn slash_respects_current_widths_and_effective_attack_damage() {
        let damage = slash_damage(3.5, 1.3, 0.6, 9.5).unwrap();
        assert!((damage - 9.5).abs() < f32::EPSILON);
        assert!(slash_damage(3.5, 0.65, 0.6, 9.5).is_none());
        assert!(slash_damage(4., 1., 1., 6.).is_none());
        assert!(slash_damage(3.99, 1., 1., 6.).is_some());
    }
    #[test]
    fn standing_expires_after_source_limit_and_peter_names_match() {
        let mut s = State {
            standing: true,
            ..Default::default()
        };
        for _ in 0..75 {
            s.advance(49);
        }
        assert!(s.standing);
        s.advance(49);
        assert!(!s.standing);
        assert_eq!(s.stand_limit, 124);
        assert!(peter("PETR"));
        assert!(peter("Zot the anteater"));
        assert!(!peter("Anteater"));
    }
    #[test]
    fn spawn_requires_brightness_above_eight_and_excludes_bamboo() {
        assert!(!valid_brightness(8));
        assert!(valid_brightness(9));
        assert!(BIOMES.split(',').any(|b| b == "minecraft:jungle"));
        assert!(!BIOMES.split(',').any(|b| b == "minecraft:bamboo_jungle"));
    }
    #[test]
    fn anger_and_ant_cooldown_survive_serialization() {
        let s = State {
            anger: 600,
            attacker: Some([42; 16]),
            cooldown: 1599,
            standing: true,
            ..Default::default()
        };
        let mut restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        restored.advance(0);
        assert_eq!(restored.anger, 599);
        assert_eq!(restored.attacker, s.attacker);
        assert_eq!(restored.cooldown, 1598);
        assert!(restored.standing);
    }
}
