//! Laviathan from Alex's Mobs 1.22.9.
use super::{pack2_items as items, random};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, native_goal_kind as native},
    mobs::{self, Mob, MobsExtension, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    tags,
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:laviathan";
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
    if let Some((_, stamp)) = ai.last_hurt_by(mob)
        && s.last_hit != Some(stamp)
    {
        s.last_hit = Some(stamp);
        s.revenge = 100 + random(150) as u16;
        s.chill = 0;
    }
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
