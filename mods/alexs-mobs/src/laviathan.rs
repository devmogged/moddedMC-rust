//! Laviathan from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:laviathan";
pub const PANIC: u64 = 64681;
pub const TEMPT: u64 = 64682;
pub const FIND_LIQUID: u64 = 64683;
pub const SWIM: u64 = 64684;
const FOOD: &str = "alexsmobs:laviathan_foodstuffs";
const BREED: &str = "alexsmobs:laviathan_breedables";
const HEIGHT: f64 = 2.4_f32 as f64;
const NORMAL_LOOT: &str = "alexsmobs:entities/laviathan";
const OBSIDIAN_LOOT: &str = "alexsmobs:entities/laviathan_obsidian";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    obsidian: bool,
    chill: u16,
    conversion: u16,
    revenge: u16,
    last_hit: Option<i32>,
    attacker: Option<(i32, [u8; 16])>,
    destinations: [Option<[f64; 3]>; 3],
    tempt_cooldown: u8,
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

    fn wet_tick(&mut self, water: bool) {
        if !self.obsidian && water {
            if self.conversion < 300 {
                self.conversion += 1;
            } else {
                self.obsidian = true;
            }
        }
    }

    fn armor(&self) -> f64 {
        if self.obsidian { 30. } else { 10. }
    }

    fn loot(&self) -> &'static str {
        if self.obsidian {
            OBSIDIAN_LOOT
        } else {
            NORMAL_LOOT
        }
    }

    fn chill_tick(&mut self, swimming: bool, roll: u64, duration: u64) {
        if self.chill > 0 {
            self.chill -= 1;
        } else if swimming && self.revenge == 0 && roll == 0 {
            self.chill = 100 + duration as u16;
        }
        self.revenge = self.revenge.saturating_sub(1);
    }
}

fn pos([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}
fn lava(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:lava" | "minecraft:flowing_lava"))
}
fn liquid(world: World<'_>, p: Pos) -> bool {
    world.fluid_id(p).is_some_and(|f| {
        matches!(
            f.as_str(),
            "minecraft:lava"
                | "minecraft:flowing_lava"
                | "minecraft:water"
                | "minecraft:flowing_water"
        )
    })
}
fn air(world: World<'_>, p: Pos) -> bool {
    let mut state = [0];
    world.read(&[p], &mut state)
        && content::require()
            .ok()
            .and_then(|c| c.describe_state(state[0]))
            .is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
                )
            })
}

fn center(p: Pos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}

fn offset(p: Pos, x: i32, y: i32, z: i32) -> Pos {
    Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    }
}

fn rand_offset(range: i32) -> i32 {
    random((2 * range + 1) as u64) as i32 - range
}

fn find_liquid(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    let mut target = None;
    for _ in 0..15 {
        let mut q = offset(p, rand_offset(7), 3, rand_offset(7));
        while q.y > 1 && air(world, q) {
            q.y -= 1;
        }
        if liquid(world, q) {
            target = Some(center(q));
        }
    }
    target
}

fn random_swim(world: World<'_>, p: Pos) -> Option<[f64; 3]> {
    for _ in 0..11 {
        let mut q = offset(p, rand_offset(16), rand_offset(5), rand_offset(16));
        if !liquid(world, q) {
            continue;
        }
        if random(3) == 0 {
            for _ in 0..384 {
                let up = offset(q, 0, 1, 0);
                if !liquid(world, up) {
                    break;
                }
                q = up;
            }
        }
        return Some(center(q));
    }
    None
}

fn fleeing_destination(world: World<'_>, p: Pos, attacker: [f64; 3]) -> Option<[f64; 3]> {
    let original = items::distance(center(p), attacker);
    let mut best = None;
    for _ in 0..10 {
        let q = offset(p, rand_offset(32), rand_offset(16), rand_offset(32));
        let distance = items::distance(center(q), attacker);
        if distance <= original
            || !(liquid(world, q)
                || (air(world, q) && world.block_solid(offset(q, 0, -1, 0)) == Some(true)))
        {
            continue;
        }
        if best.is_none_or(|(_, d)| distance > d) {
            best = Some((center(q), distance));
        }
    }
    best.map(|(at, _)| at)
}

fn panic_source(world: World<'_>, s: &State) -> Option<[f64; 3]> {
    if s.revenge == 0 {
        return None;
    }
    let (id, uuid) = s.attacker?;
    let m = mobs::require().ok()?;
    entities::require()
        .ok()?
        .with_entity(world, id, |e| {
            (m.uuid(e) == Some(uuid) && e.flags() & entities::ENTITY_ALIVE != 0)
                .then(|| e.view().map(|v| v.position))
                .flatten()
        })
        .flatten()
}

fn panic_herd(world: World<'_>, mob: Entity<'_>, s: &State, at: [f64; 3]) {
    let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
        return;
    };
    for id in es.entities_in(world, at.map(|v| v - 15.), at.map(|v| v + 15.), mob.id()) {
        es.with_entity(world, id, |other| {
            if m.kind(other) == Some(KIND) && other.flags() & entities::ENTITY_ALIVE != 0 {
                let mut herd = State::load(other);
                herd.attacker = s.attacker;
                herd.revenge = s.revenge;
                herd.chill = 0;
                herd.save(other);
            }
        });
    }
}

pub fn owns(key: u64) -> bool {
    matches!(key, PANIC | TEMPT | FIND_LIQUID | SWIM)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Ok(m), Some(v)) = (mob_ai::require(), mobs::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let p = pos(v.position);
    let wet = liquid(world, p);
    let ridden = !m.passengers(mob).is_empty();
    if key == TEMPT {
        if phase == goal_phase::STOP {
            ai.stop(mob);
            s.tempt_cooldown = 100;
            s.save(mob);
            return false;
        }
        if ridden || s.tempt_cooldown > 0 {
            return false;
        }
        let nearest = items::nearest(world, mob, 10., |player| {
            player.type_id() == "minecraft:player"
                && m.game_mode(player) != Some(3)
                && [player.player_selected_slot(), Some(40)]
                    .into_iter()
                    .flatten()
                    .any(|slot| {
                        player
                            .player_inventory_item(slot)
                            .is_some_and(|id| items::tagged(FOOD, &id) || items::tagged(BREED, &id))
                    })
        });
        if phase == goal_phase::TICK
            && let Some((_, at)) = nearest
        {
            ai.look_at(mob, at);
            if items::distance(v.position, at) < 2.5 {
                ai.stop(mob);
            } else {
                ai.walk_to(mob, at, 1.1);
            }
        }
        return matches!(phase, goal_phase::CAN_START | goal_phase::CONTINUE) && nearest.is_some();
    }
    let index = match key {
        PANIC => 0,
        FIND_LIQUID => 1,
        SWIM => 2,
        _ => return false,
    };
    match phase {
        goal_phase::CAN_START => {
            let at = match key {
                PANIC => {
                    panic_source(world, &s).and_then(|from| fleeing_destination(world, p, from))
                }
                FIND_LIQUID if !ridden && v.on_ground && !wet && random(30) == 0 => {
                    find_liquid(world, p)
                }
                SWIM if !ridden && random(if wet { 22 } else { 44 }) == 0 => random_swim(world, p),
                _ => None,
            };
            if let Some(at) = at {
                s.destinations[index] = Some(at);
                s.save(mob);
                return true;
            }
        }
        goal_phase::CONTINUE => {
            return (key == PANIC || !ridden)
                && (key != FIND_LIQUID || !wet)
                && s.destinations[index].is_some()
                && ai.navigating(mob);
        }
        goal_phase::START | goal_phase::TICK => {
            if (phase == goal_phase::START || key == FIND_LIQUID)
                && let Some(at) = s.destinations[index]
            {
                ai.walk_to(mob, at, 1.);
            }
        }
        goal_phase::STOP => {
            s.destinations[index] = None;
            s.save(mob);
            ai.stop(mob);
        }
        _ => {}
    }
    false
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let mut p = check.position;
    if !lava(world, p) {
        return false;
    }
    // IN_LAVA placement; the release requires air above the lava column.
    for _ in 0..384 {
        p.y += 1;
        if !lava(world, p) {
            return air(world, p);
        }
    }
    false
}

pub fn hurt_allowed(damage: &str) -> bool {
    !matches!(
        damage,
        "minecraft:in_fire"
            | "minecraft:on_fire"
            | "minecraft:lava"
            | "minecraft:hot_floor"
            | "minecraft:fall"
            | "minecraft:drown"
    )
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, State::load(mob).loot());
    }
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(m)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let item = click
        .stack
        .read()
        .as_deref()
        .and_then(items::item)
        .unwrap_or_default();
    if items::tagged(FOOD, &item) && m.health(mob).is_some_and(|(hp, max)| hp < max) {
        if !m.heal(mob, 10.) {
            return UseResult::Fail;
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        return UseResult::Success;
    }
    if items::tagged(BREED, &item) && m.feed_breeding(mob, player, &mut click.stack) {
        return UseResult::Success;
    }
    UseResult::Pass
}

fn float_speed(depth: f64, height: f64) -> f64 {
    if depth >= height {
        0.12
    } else if depth >= height * 0.5 {
        0.08
    } else {
        0.
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = State::load(mob);
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native::LOOK_AROUND, 6, 1., "");
        g.add(mob, native::LOOK_AT_ENTITY, 7, 6., "minecraft:player");
    }
    mob.set_step_height(1.3);
    if let Some((id, stamp)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(stamp)
    {
        s.last_hit = Some(stamp);
        s.revenge = 100 + random(150) as u16;
        s.chill = 0;
        s.attacker = entities::require().ok().and_then(|es| {
            es.with_entity(world, id, |attacker| {
                mobs::require().ok()?.uuid(attacker).map(|uuid| (id, uuid))
            })
            .flatten()
        });
        if s.attacker.is_some() {
            panic_herd(world, mob, &s, v.position);
        }
    }
    s.tempt_cooldown = s.tempt_cooldown.saturating_sub(1);
    let (water, _, in_lava) = mob.water_contact().unwrap_or_default();
    s.wet_tick(water);
    if let Ok(h) = mobs::require_health() {
        h.set_attribute(mob, "minecraft:armor", s.armor());
    }
    let p = pos(v.position);
    let swimming = water || in_lava || liquid(world, p);
    s.chill_tick(swimming, random(2000), random(500));
    if swimming {
        // shortcut: the ABI exposes fluid cells, not the actual fluid surface height.
        // Approximate depth using the contiguous column until a height query is available.
        let mut top = p.y;
        while top < p.y + 4 && liquid(world, Pos { y: top, ..p }) {
            top += 1;
        }
        let depth = (f64::from(top) - v.position[1]).max(0.);
        let height = mob.body().map_or(HEIGHT, |b| b.max[1] - b.min[1]);
        let mut motion = v.motion.map(|d| d * 0.9);
        if s.chill > 0 {
            motion[1] = float_speed(depth, height);
        } else {
            motion[1] -= 0.01;
        }
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        });
    }
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(
            world,
            mob,
            if swimming { "swim" } else { "" },
            if s.obsidian { "obsidian" } else { "" },
        );
    }
    s.save(mob);
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_extension(WorldExtension::FluidId)?;
    content::require()?.require_extension(WorldExtension::DescribeState)?;
    entities::require()?.require_extension(EntitiesExtension::WaterContact)?;
    mobs::require()?.require_extension(MobsExtension::LogicalBreeding)?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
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
            carrier: "minecraft:strider",
            attributes: &[
                ("minecraft:max_health", 60.),
                ("minecraft:attack_damage", 1.),
                ("minecraft:armor", 10.),
                ("minecraft:movement_speed", 0.3_f32 as f64),
                ("minecraft:knockback_resistance", 1.),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [3.3, 2.4, 2.04], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "#minecraft:is_nether",
            category: SpawnCategory::Creature,
            weight: 15,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::InLava,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority, controls) in [
        (PANIC, 0, goal_control::MOVE),
        (TEMPT, 3, goal_control::MOVE | goal_control::LOOK),
        (FIND_LIQUID, 4, goal_control::MOVE | goal_control::LOOK),
        (SWIM, 5, goal_control::MOVE),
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
    ai.on_hurt(reg, KIND, super::hurt_veto)?;
    m.add_breeding_goal(reg, KIND, 1, 1.)?;
    m.on_death(reg, KIND, death)?;
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "alexsmobs:laviathan_idle",
        "alexsmobs:laviathan_hurt",
        "alexsmobs:laviathan_hurt",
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
    fn obsidian_conversion_accumulates_water_exposure_and_persists() {
        let mut state = State::default();
        for _ in 0..300 {
            state.wet_tick(true);
        }
        assert!(!state.obsidian);
        state.wet_tick(false);
        assert_eq!((state.armor(), state.loot()), (10., NORMAL_LOOT));
        state.wet_tick(true);
        assert_eq!((state.armor(), state.loot()), (30., OBSIDIAN_LOOT));
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(restored.obsidian);
    }
    #[test]
    fn chill_and_floating_boundaries() {
        let mut state = State::default();
        state.chill_tick(true, 0, 499);
        assert_eq!(state.chill, 599);
        state.chill_tick(true, 0, 0);
        assert_eq!(state.chill, 598);
        state.chill = 0;
        state.revenge = 1;
        state.chill_tick(true, 0, 0);
        assert_eq!(state.chill, 0);
        assert_eq!(state.revenge, 0);
        assert_eq!(float_speed(0.9, 2.4), 0.);
        assert_eq!(float_speed(1.2, 2.4), 0.08);
        assert_eq!(float_speed(2.4, 2.4), 0.12);
    }
}
