//! Frilled shark from Alex's Mobs 1.22.9 (EntityFrilledShark).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::World,
    effects,
    entities::{self, Entity},
    items::{self, Item},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};

pub const KIND: &str = "alexsmobs:frilled_shark";
const BUCKET: &str = "alexsmobs:frilled_shark_bucket";
const BIOMES: &str = "minecraft:deep_ocean|minecraft:deep_cold_ocean|minecraft:deep_lukewarm_ocean|minecraft:deep_frozen_ocean";

fn pos(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}

fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    let p = check.position;
    water(world, p) && water(world, Pos { y: p.y + 1, ..p })
}

fn spawned(world: World<'_>, mob: Entity<'_>, reason: u8, _: u64, _: bool) -> bool {
    if reason == abi::natural_spawn_reason::NATURAL
        && let Some(v) = mob.view()
    {
        let mut p = pos(v.position);
        while p.y > 1 && water(world, p) {
            p.y -= 1;
        }
        let at = [
            f64::from(p.x) + 0.5,
            f64::from(p.y) + 1.,
            f64::from(p.z) + 0.5,
        ];
        if entities::require().is_ok_and(|es| es.mob_spawn_clear(world, KIND, at)) {
            mob.set_position(at);
        }
    }
    false
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/frilled_shark");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_loot()?.require_select_default()?;
    mobs::require_fish_buckets()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cod",
            attributes: &[
                ("minecraft:max_health", 20.),
                ("minecraft:armor", 0.),
                ("minecraft:attack_damage", 3.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:follow_range", 16.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [1.3_f32 as f64, 0.4_f32 as f64, 0.34],
        false,
        "",
    )?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterCreature,
            weight: 11,
            min_count: 1,
            max_count: 1,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_spawned(reg, KIND, spawned)?;
    m.on_death(reg, KIND, death)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "minecraft:entity.cod.hurt",
        "minecraft:entity.cod.death",
        "",
    )?;
    items::require().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Frilled Shark",
            carrier: "minecraft:cod_bucket",
            model: "minecraft:item/cod_bucket",
        },
    )?;
    mobs::require_fish_buckets()
        .map_err(missing)?
        .bind(reg, BUCKET, KIND)?;
    Ok(())
}
