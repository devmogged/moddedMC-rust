//! Tusklin (Alex's Mobs 1.22.9).
use super::random;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:tusklin";
pub const TARGET: u64 = 63781;
pub const MELEE: u64 = 63782;
const WIDTH: f64 = 2.2_f32 as f64;
const FOOD: &str = "alexsmobs:tusklin_foodstuffs";
const BIOMES: &str = "minecraft:ice_spikes|minecraft:snowy_plains|terralith:snowy_badlands|terralith:gravel_desert|biomesoplenty:snowblossom_grove";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Animation {
    #[default]
    None,
    Fling,
    GoreLeft,
    GoreRight,
    Rut,
    Buck,
}
impl Animation {
    fn attack(roll: u64) -> Self {
        match roll {
            0 => Self::Fling,
            1 => Self::GoreLeft,
            _ => Self::GoreRight,
        }
    }
    fn length(self) -> u8 {
        match self {
            Self::None => 0,
            Self::Fling | Self::Buck => 15,
            Self::GoreLeft | Self::GoreRight => 25,
            Self::Rut => 26,
        }
    }
    fn strike(self, tick: u8) -> Option<(f64, f64)> {
        if tick != 6 {
            return None;
        }
        match self {
            Self::Fling => Some((0.9, 0.)),
            Self::GoreLeft => Some((0.5, -90.)),
            Self::GoreRight => Some((0.5, 90.)),
            _ => None,
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    passive: u32,
    saddled: bool,
    shoes: bool,
    animation: Animation,
    tick: u8,
    fight_start: Option<[f64; 3]>,
    last_hit: Option<i32>,
    target: Option<(i32, [u8; 16])>,
    retaliation: bool,
    unseen: u8,
    riding: u16,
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
    fn start(&mut self, animation: Animation) {
        self.animation = animation;
        self.tick = 0;
    }
    fn advance(&mut self) {
        if self.animation != Animation::None {
            self.tick += 1;
            if self.tick >= self.animation.length() {
                self.start(Animation::None);
            }
        }
    }
}
fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum()
}
fn baby(mob: Entity<'_>) -> bool {
    mobs::require()
        .ok()
        .and_then(|m| m.age(mob))
        .is_some_and(|a| a < 0)
}
fn mushroom(player: Entity<'_>) -> bool {
    [Some(40), player.player_selected_slot()]
        .into_iter()
        .flatten()
        .any(|slot| {
            player
                .player_inventory_item(slot)
                .is_some_and(|id| super::pack2_items::tagged(FOOD, &id))
        })
}
fn player_hostile(passive: u32, holding: bool, retaliating: bool) -> bool {
    retaliating || (passive == 0 && !holding)
}
fn visible(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) -> bool {
    let (Some(a), Some(b)) = (mob.view(), target.view()) else {
        return false;
    };
    let mut from = a.position;
    let mut to = b.position;
    from[1] += mob.eye_height().unwrap_or(1.615);
    to[1] += target.eye_height().unwrap_or(1.);
    world
        .raycast(from, to, Some(mob.id()))
        .is_some_and(|(block, _)| block.is_none())
}
fn choose_target(world: World<'_>, mob: Entity<'_>, s: &mut State) {
    let (Ok(m), Ok(es), Ok(ai), Ok(g), Some(v)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        mob_ai::require_goal_control(),
        mob.view(),
    ) else {
        return;
    };
    if !m.passengers(mob).is_empty() {
        s.target = None;
        ai.set_target(world, mob, None);
        return;
    }
    let range = mob.attribute_value("minecraft:follow_range").unwrap_or(16.);
    let valid = |e: Entity<'_>| {
        e.id() != mob.id()
            && e.flags() & entities::ENTITY_ALIVE != 0
            && !m.allied(mob, e)
            && m.kind(e) != Some(KIND)
            && !matches!(m.game_mode(e), Some(1 | 3))
            && g.target_predicates(mob, e.id()) & abi::native_target_predicate::CAN_ATTACK != 0
    };
    let mut selected = None;
    if let Some((id, hit)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(hit)
    {
        s.last_hit = Some(hit);
        if !baby(mob) {
            selected = es
                .with_entity(world, id, |e| {
                    valid(e).then(|| m.uuid(e).map(|u| (id, u))).flatten()
                })
                .flatten();
            if selected.is_some() {
                s.retaliation = true;
            }
        }
    }
    if selected.is_none()
        && let Some((id, uuid)) = s.target
    {
        let keep = es
            .with_entity(world, id, |e| {
                if !valid(e)
                    || m.uuid(e) != Some(uuid)
                    || !e
                        .view()
                        .is_some_and(|t| distance2(v.position, t.position) <= range * range)
                    || (e.type_id() == "minecraft:player"
                        && !player_hostile(s.passive, mushroom(e), s.retaliation))
                {
                    return false;
                }
                if visible(world, mob, e) {
                    s.unseen = 0;
                } else {
                    s.unseen = s.unseen.saturating_add(1);
                }
                s.unseen <= if s.retaliation { 150 } else { 30 }
            })
            .unwrap_or(false);
        if keep {
            ai.set_target(world, mob, Some(id));
            return;
        }
    }
    if selected.is_none() {
        s.retaliation = false;
        if s.passive == 0 && random(100) == 0 {
            let mut best = range * range;
            for id in es.entities_matching(
                world,
                v.position.map(|x| x - range),
                v.position.map(|x| x + range),
                mob.id(),
                0,
            ) {
                if let Some(Some((d, uuid))) = es.with_entity(world, id, |e| {
                    if e.type_id() != "minecraft:player"
                        || !valid(e)
                        || mushroom(e)
                        || !visible(world, mob, e)
                    {
                        return None;
                    }
                    Some((distance2(v.position, e.view()?.position), m.uuid(e)?))
                }) && d <= best
                {
                    best = d;
                    selected = Some((id, uuid));
                }
            }
        }
    }
    s.target = selected;
    s.unseen = 0;
    ai.set_target(world, mob, selected.map(|(id, _)| id));
}
pub fn owns(key: u64) -> bool {
    matches!(key, TARGET | MELEE)
}
pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let mut s = State::load(mob);
    if key == TARGET {
        if phase == goal_phase::TICK {
            choose_target(world, mob, &mut s);
            s.save(mob);
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE);
    }
    let (Ok(ai), Ok(es), Ok(m), Some(v)) = (
        mob_ai::require(),
        entities::require(),
        mobs::require(),
        mob.view(),
    ) else {
        return false;
    };
    if phase == goal_phase::STOP {
        ai.stop(mob);
        s.fight_start = None;
        s.save(mob);
        return false;
    }
    let Some(id) = ai.target(mob) else {
        return false;
    };
    if !m.passengers(mob).is_empty() {
        return false;
    }
    match phase {
        goal_phase::START => {
            s.fight_start = Some(v.position);
            s.save(mob);
        }
        goal_phase::TICK => {
            es.with_entity(world, id, |e| {
                let Some(t) = e.view() else { return };
                let width = e.body().map_or(0.6, |b| b.max[0] - b.min[0]);
                if distance2(v.position, t.position) < (3. + WIDTH + width).powi(2) {
                    if s.animation == Animation::None {
                        s.start(Animation::attack(random(3)));
                    }
                    ai.look_at(mob, t.position);
                } else if let Some(start) = s.fight_start {
                    if distance2(v.position, start) < 225. {
                        ai.walk_to(mob, t.position, 1.25);
                    } else {
                        ai.walk_to(mob, start, 1.65);
                    }
                }
            });
            s.save(mob);
        }
        _ => {}
    }
    es.with_entity(world, id, |e| e.flags() & entities::ENTITY_ALIVE != 0)
        .unwrap_or(false)
}
fn strike(world: World<'_>, mob: Entity<'_>, target: Entity<'_>, strength: f64, angle: f64) {
    let (Some(v), Some(t)) = (mob.view(), target.view()) else {
        return;
    };
    let width = target.body().map_or(0.6, |b| b.max[0] - b.min[0]);
    if distance2(v.position, t.position) >= (WIDTH + width + 1.8).powi(2)
        || !visible(world, mob, target)
    {
        return;
    }
    target.hurt_by(
        mob.id(),
        "minecraft:mob_attack",
        mob.attribute_value("minecraft:attack_damage").unwrap_or(9.) as f32,
    );
    let p = strength
        * (1.
            - target
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.)
                .clamp(0., 1.));
    let yaw = (f64::from(v.yaw) + angle).to_radians();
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
pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let below = Pos {
        y: check.position.y - 1,
        ..check.position
    };
    world
        .raw_brightness(check.position, 0)
        .is_some_and(|l| l > 8)
        && (world.block_solid(below) == Some(true)
            || block_is(world, below, "minecraft:snow_block"))
}
fn block_is(world: World<'_>, p: Pos, id: &str) -> bool {
    let mut state = [0];
    world.read(&[p], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|s| s.split('[').next() == Some(id))
}
fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/tusklin");
    }
}
pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Ok(ai), Ok(es)) = (mobs::require(), mob_ai::require(), entities::require()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        for (kind, priority, speed, target) in [
            (native::SWIM, 1, 1., ""),
            (native::FOLLOW_PARENT, 6, 1.1, ""),
            (native::WANDER, 7, 0.6, ""),
            (native::LOOK_AT_ENTITY, 8, 15., "minecraft:player"),
            (native::LOOK_AROUND, 8, 1., ""),
        ] {
            g.add(mob, kind, priority, speed, target);
        }
        if baby(mob) {
            g.add(mob, native::ESCAPE_DANGER, 4, 1.25, "");
        }
    }
    if !baby(mob)
        && mob.age().is_some_and(|a| a % 20 == 0)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.remove(mob, native::ESCAPE_DANGER, Some(4));
    }
    let mut s = State::load(mob);
    s.advance();
    if let (Some(id), Some((strength, angle))) = (ai.target(mob), s.animation.strike(s.tick)) {
        es.with_entity(world, id, |e| strike(world, mob, e, strength, angle));
    }
    // The release persists PassiveTicks but never decrements it.
    s.save(mob);
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    for ext in [
        WorldExtension::RawBrightness,
        WorldExtension::DescribeState,
        WorldExtension::Surface,
        WorldExtension::Raycast,
    ] {
        c.require_extension(ext)?;
    }
    let e = entities::require()?;
    for ext in [
        EntitiesExtension::PlayerInventory,
        EntitiesExtension::PlayerFlight,
        EntitiesExtension::CombatEffects,
        EntitiesExtension::Carriers,
    ] {
        e.require_extension(ext)?;
    }
    mobs::require()?.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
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
            carrier: "minecraft:pig",
            attributes: &[
                ("minecraft:max_health", 40.),
                ("minecraft:attack_damage", 9.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
                ("minecraft:knockback_resistance", 0.9_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [WIDTH, 1.9, 1.615],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::Creature,
            weight: 18,
            min_count: 3,
            max_count: 5,
            location: SpawnLocation::OnGround,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (TARGET, 1, goal_control::TARGET),
        (MELEE, 2, goal_control::MOVE),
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
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:tusklin_idle",
        "alexsmobs:tusklin_hurt",
        "alexsmobs:tusklin_hurt",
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
    fn source_attack_windows() {
        for (roll, duration, hit) in [
            (0, 15, (0.9, 0.)),
            (1, 25, (0.5, -90.)),
            (2, 25, (0.5, 90.)),
        ] {
            let mut s = State::default();
            s.start(Animation::attack(roll));
            for tick in 1..duration {
                s.advance();
                assert_eq!(s.animation.strike(s.tick), (tick == 6).then_some(hit));
            }
            s.advance();
            assert_eq!(s.animation, Animation::None);
        }
    }
    #[test]
    fn mushrooms_prevent_proactive_attacks_but_not_revenge() {
        assert!(player_hostile(0, false, false));
        assert!(!player_hostile(1200, false, false));
        assert!(!player_hostile(0, true, false));
        assert!(player_hostile(1200, true, true));
    }
}
