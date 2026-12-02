//! Alex's Mobs 1.22.9: EntityFarseer.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    items::{self, Item},
    mob_ai::{
        self, Goal, MobAiExtension, goal_control, goal_phase, native_goal_kind,
        native_target_predicate,
    },
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:farseer";
pub const ATTACK: u64 = 0x4641_1001;
pub const FLY: u64 = 0x4641_1002;
pub const TARGET: u64 = 0x4641_1003;
const ARM: &str = "alexsmobs:farseer_arm";
const BIOMES: &str = "!#forge:no_default_monsters&!minecraft:mushroom_fields";
const EMERGE: u8 = 50;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct State {
    emerged: bool,
    emerge_ticks: u8,
    laser: bool,
    charge: u8,
    shots: u8,
    cooldown: u8,
    unsuccessful: u8,
    melee_cooldown: u8,
    hands: [u8; 4],
    striking: [bool; 4],
    destination: Option<[f64; 3]>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            emerged: false,
            emerge_ticks: 0,
            laser: true,
            charge: 0,
            shots: 0,
            cooldown: 0,
            unsuccessful: 0,
            melee_cooldown: 0,
            hands: [0; 4],
            striking: [false; 4],
            destination: None,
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
        if let (Ok(m), Ok(b)) = (mobs::require(), serde_json::to_vec(self)) {
            m.set_state(mob, &b);
        }
    }
    fn ready(&self) -> bool {
        self.emerged && self.emerge_ticks == 0
    }
    fn charge(&mut self) -> bool {
        self.charge += 1;
        if self.charge <= 10 {
            return false;
        }
        self.charge = 0;
        self.unsuccessful = 0;
        self.shots += 1;
        if self.shots == 7 {
            self.shots = 0;
            self.cooldown = 80 + super::random(40) as u8;
            self.laser = super::random(2) == 0;
        }
        true
    }
    fn melee(&mut self, active: bool, hand: usize) -> u8 {
        if active && self.melee_cooldown == 0 {
            self.melee_cooldown = 5;
            self.striking[hand] = true;
        }
        self.melee_cooldown = self.melee_cooldown.saturating_sub(1);
        let mut hits = 0;
        for i in 0..4 {
            if active && self.striking[i] {
                self.hands[i] = (self.hands[i] + 1).min(5);
                if self.hands[i] == 5 {
                    self.striking[i] = false;
                    hits += 1;
                }
            } else {
                self.hands[i] = self.hands[i].saturating_sub(1);
            }
        }
        hits
    }
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn laser_damage(max_health: f32, roll: u64) -> f32 {
    (max_health * 0.1).max(6.) + roll as f32
}
fn near_default_border(p: Pos, distance: u32) -> bool {
    // shortcut: the SDK does not expose a world border's center or size;
    // use the default vanilla border until that generic query is available.
    29_999_984. - f64::from(p.x).abs().max(f64::from(p.z).abs()) < f64::from(distance)
}
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let (restrict, distance) = super::config::farseer_border();
    world.monster_spawn_dark(check.position) == Some(true)
        && (!restrict || near_default_border(check.position, distance))
}
fn sound(world: World<'_>, mob: Entity<'_>, id: &str) {
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        fx.play_sound(world, v.position, id, effects::SOUND_NEUTRAL, 1., 1.);
    }
}
fn flight(mob: Entity<'_>, target: [f64; 3], speed: f64) {
    let Some(v) = mob.view() else {
        return;
    };
    let d = distance2(v.position, target).sqrt();
    if d < 0.01 {
        return;
    }
    let motion =
        std::array::from_fn(|i| v.motion[i] + (target[i] - v.position[i]) * speed * 0.05 / d);
    let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
    mob.change(&abi::EntityChange {
        mask: abi::SET_MOTION | abi::SET_YAW | abi::SET_BODY_YAW,
        motion,
        yaw,
        body_yaw: yaw,
        ..Default::default()
    });
}
fn player_target(world: World<'_>, mob: Entity<'_>, range: f64, attackable: bool) -> Option<i32> {
    let (Ok(es), Ok(g), Some(v)) = (
        entities::require(),
        mob_ai::require_goal_control(),
        mob.view(),
    ) else {
        return None;
    };
    es.players(world)
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |p| {
                let d = distance2(v.position, p.view()?.position);
                (p.flags() & entities::ENTITY_ALIVE != 0
                    && d <= range * range
                    && (!attackable
                        || g.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK != 0))
                    .then_some((id, d))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let Ok(m) = mobs::require() else {
        return;
    };
    m.set_no_gravity(mob, true);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native_goal_kind::SWIM, 0, 1., ""),
            (native_goal_kind::LOOK_AT_ENTITY, 4, 10., "minecraft:player"),
            (native_goal_kind::LOOK_AROUND, 5, 1., ""),
            (native_goal_kind::REVENGE, 1, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
    }
    let mut s = State::load(mob);
    if !s.emerged {
        if player_target(world, mob, 9., false).is_some() {
            s.emerged = true;
            s.emerge_ticks = EMERGE;
            sound(world, mob, "alexsmobs:farseer_emerge");
        } else if let Ok(fx) = effects::require() {
            fx.add_effect_with_flags(mob, "minecraft:invisibility", 2, 0, false, false, false);
        }
    } else {
        s.emerge_ticks = s.emerge_ticks.saturating_sub(1);
    }
    if !s.ready() {
        mob.change(&abi::EntityChange {
            mask: abi::SET_MOTION,
            motion: [0.; 3],
            ..Default::default()
        });
    }
    s.save(mob);
}
pub fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    (!State::load(mob).ready()).then_some([0.; 3])
}
pub fn hurt_allowed(mob: Entity<'_>, damage: &str) -> bool {
    State::load(mob).emerge_ticks == 0
        && !matches!(
            damage,
            "minecraft:fall"
                | "minecraft:in_fire"
                | "minecraft:on_fire"
                | "minecraft:lava"
                | "minecraft:hot_floor"
        )
}
pub fn owns(key: u64) -> bool {
    matches!(key, ATTACK | FLY | TARGET)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(es), Some(v)) = (mob_ai::require(), entities::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    if !s.ready() {
        return false;
    }
    let target = ai.target(mob);
    if key == TARGET {
        if phase == goal_phase::TICK {
            let valid = target.is_some_and(|id| {
                mob_ai::require_goal_control().is_ok_and(|g| {
                    g.target_predicates(mob, id) & native_target_predicate::CAN_ATTACK != 0
                }) && es
                    .with_entity(world, id, |e| {
                        e.flags() & entities::ENTITY_ALIVE != 0
                            && e.view()
                                .is_some_and(|t| distance2(v.position, t.position) <= 256.)
                    })
                    .unwrap_or(false)
            });
            if !valid {
                if target.is_some() {
                    ai.set_target(world, mob, None);
                }
                if super::random(3) == 0 {
                    ai.set_target(world, mob, player_target(world, mob, 16., true));
                }
            }
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    if key == FLY {
        match phase {
            goal_phase::CAN_START if target.is_none() && super::random(4) == 0 => {
                let angle = super::random(6283) as f64 / 1000.;
                let radius = 5. + super::random(10) as f64;
                let x = v.position[0] + radius * angle.sin();
                let z = v.position[2] + radius * angle.cos();
                if let Some(y) = world.surface_height(x.floor() as i32, z.floor() as i32, 0) {
                    let dest = [x, f64::from(y) + 2. + super::random(2) as f64, z];
                    if world
                        .raycast(v.position, dest, Some(mob.id()))
                        .is_some_and(|(b, _)| b.is_none())
                    {
                        s.destination = Some(dest);
                        s.save(mob);
                        return true;
                    }
                }
                false
            }
            goal_phase::CONTINUE => {
                target.is_none()
                    && mobs::require().is_ok_and(|m| m.movement_collided(mob) != Some(true))
                    && s.destination
                        .is_some_and(|at| distance2(v.position, at) >= 4.)
            }
            goal_phase::START | goal_phase::TICK => {
                if let Some(at) = s.destination {
                    flight(mob, at, 0.6);
                }
                false
            }
            goal_phase::STOP => {
                s.destination = None;
                s.save(mob);
                false
            }
            _ => false,
        }
    } else {
        let enemy = target.and_then(|id| {
            es.with_entity(world, id, |e| {
                (e.flags() & entities::ENTITY_ALIVE != 0)
                    .then(|| e.view())
                    .flatten()
            })
            .flatten()
            .map(|view| (id, view))
        });
        match phase {
            goal_phase::CAN_START | goal_phase::CONTINUE => enemy.is_some(),
            goal_phase::STOP => {
                s.charge = 0;
                s.cooldown = 0;
                s.shots = 0;
                s.unsuccessful = 0;
                s.laser = super::random(2) == 0;
                s.save(mob);
                false
            }
            goal_phase::TICK => {
                if let Some((id, t)) = enemy {
                    let d = distance2(v.position, t.position).sqrt();
                    s.cooldown = s.cooldown.saturating_sub(1);
                    s.unsuccessful += 1;
                    if s.unsuccessful > 100 {
                        s.unsuccessful = 0;
                        s.laser = !s.laser;
                    }
                    let visible = mob_ai::require_goal_control().is_ok_and(|g| {
                        g.target_predicates(mob, id) & native_target_predicate::LINE_OF_SIGHT != 0
                    }) && effects::require()
                        .is_ok_and(|fx| fx.has_effect(mob, "minecraft:blindness") == Some(false));
                    let beam = s.cooldown == 0 && s.laser && visible && d > 2.;
                    ai.look_at(mob, t.position);
                    if beam {
                        if s.charge == 0 {
                            sound(world, mob, "alexsmobs:farseer_beam");
                        }
                        if s.charge() {
                            es.with_entity(world, id, |e| {
                                let max = mobs::require()
                                    .ok()
                                    .and_then(|m| m.health(e))
                                    .map_or(20., |(_, max)| max);
                                e.hurt_by(
                                    mob.id(),
                                    "alexsmobs:farseer",
                                    laser_damage(max, super::random(2)),
                                );
                            });
                        }
                        if d >= 17. {
                            flight(mob, t.position, 1.);
                        } else {
                            ai.stop(mob);
                        }
                    } else if d >= 4. {
                        flight(mob, t.position, 1.);
                    } else {
                        s.unsuccessful = 0;
                    }
                    for _ in 0..s.melee(!beam && d < 4., super::random(4) as usize) {
                        ai.attack(world, mob, id, 5. + super::random(5) as f32);
                    }
                    s.save(mob);
                }
                false
            }
            _ => false,
        }
    }
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/farseer");
    }
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for e in [
        WorldExtension::MonsterSpawnDark,
        WorldExtension::Surface,
        WorldExtension::Raycast,
    ] {
        c.require_extension(e)?;
    }
    mobs::require_loot()?.require_select_default()?;
    mobs::require_lifecycle()?;
    let m = mobs::require()?;
    m.require_extension(MobsExtension::MovementCollision)?;
    m.require_extension(MobsExtension::Taming)?;
    mob_ai::require()?.require_extension(MobAiExtension::Combat)?;
    mob_ai::require_goal_control()?;
    let fx = effects::require()?;
    fx.require_mob_sounds()?;
    fx.require_effect_flags()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    let defaults = fastnbt::to_bytes(&super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:paper".into()),
        ),
        (
            "components".into(),
            fastnbt::Value::Compound(super::MobNbt::from([(
                "minecraft:rarity".into(),
                fastnbt::Value::String("rare".into()),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: ARM,
            display_name: "Farseer Arm",
            carrier: "minecraft:paper",
            model: "minecraft:item/blaze_rod",
        },
        &defaults,
    )?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:husk",
            attributes: &[
                ("minecraft:max_health", 70.),
                ("minecraft:armor", 6.),
                ("minecraft:flying_speed", 0.5),
                ("minecraft:attack_damage", 4.5),
                ("minecraft:movement_speed", 0.35_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.99, 1.5, 1.05], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Monster,
            weight: 30,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    for (key, priority, controls) in [
        (ATTACK, 1, goal_control::MOVE | goal_control::LOOK),
        (FLY, 3, goal_control::MOVE),
        (TARGET, 2, goal_control::TARGET),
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
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        Some(super::pack5::lifecycle_travel),
    )?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:farseer_idle",
        "alexsmobs:farseer_hurt",
        "alexsmobs:farseer_hurt",
        "",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn beam_fires_after_ten_ticks_and_rests_after_seven_shots() {
        let mut s = State::default();
        for _ in 0..7 {
            for _ in 0..10 {
                assert!(!s.charge());
            }
            assert!(s.charge());
        }
        assert_eq!(s.shots, 0);
        assert!((80..120).contains(&s.cooldown));
        assert!((laser_damage(100., 1) - 11.).abs() < 0.00001);
        assert!((laser_damage(20., 0) - 6.).abs() < 0.00001);
    }
    #[test]
    fn hand_strikes_after_five_ticks() {
        let mut s = State::default();
        for _ in 0..4 {
            assert_eq!(s.melee(true, 0), 0);
        }
        assert_eq!(s.melee(true, 0), 1);
        // A new strike can pick the same still-extended hand.
        assert_eq!(s.melee(true, 0), 1);
        assert_eq!(s.hands[0], 5);
        assert_eq!(s.melee(false, 0), 0);
    }
    #[test]
    fn emergence_state_is_persistent_and_gates_goals() {
        let mut s = State::default();
        assert!(!s.ready());
        s.emerged = true;
        s.emerge_ticks = EMERGE;
        let bytes = serde_json::to_vec(&s).unwrap();
        let mut loaded: State = serde_json::from_slice(&bytes).unwrap();
        assert!(!loaded.ready());
        loaded.emerge_ticks = 0;
        assert!(loaded.ready());
    }
    #[test]
    fn border_distance_is_strict() {
        assert!(!near_default_border(
            Pos {
                x: 29_999_884,
                y: 64,
                z: 0
            },
            100
        ));
        assert!(near_default_border(
            Pos {
                x: 0,
                y: 64,
                z: -29_999_885
            },
            100
        ));
    }
}
