//! Cosmaw from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity},
    mob_ai,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:cosmaw";
const BIOMES: &str = "minecraft:end_highlands|minecraft:end_midlands|minecraft:end_barrens";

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

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/cosmaw");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    mobs::require_loot()?.require_select_default()?;
    effects::require()?.require_mob_sounds()?;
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
}
