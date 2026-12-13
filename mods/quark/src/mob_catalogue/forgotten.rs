//! ForgottenModule's underground skeleton replacement and Forgotten's weapon swap.
mod model;

use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    effects::{self, ParticleOption},
    enchantments,
    entities::{self, Entity, EntityChange},
    equipment::{self, Slot, SpawnRandom, vanilla_spawn_reason},
    stacks,
};
use serde_json::Value;

use super::shared::{self, HOST, Host};
use crate::{item_id, module_enabled};

pub(super) use model::{clean_up, remove};
pub(super) const ID: &str = "quark:forgotten";
const BOW: &str = "minecraft:bow";
const SWORD: &str = "minecraft:iron_sword";
const BLINDNESS: &str = "minecraft:blindness";

struct Config {
    rate: f64,
    height: i32,
    runes: bool,
    enchants: enchantments::Enchantments,
    displays: stacks::Displays,
}
static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::items::require_defaults_with_removals()?;
    let equipment = equipment::require()?;
    equipment.require_vanilla_spawn()?;
    equipment.require_spawn_equipment()?;
    equipment.require_living_actions()?;
    stacks::require_displays()?;
    enchantments::require()?;
    effects::require()?.require_particle_options()
}

pub(super) fn register(reg: &mut Registry<'_>, value: &Value) -> Result<(), RegistrationError> {
    let missing = RegistrationError::InvalidDefinition;
    let host = HOST.get().ok_or(missing)?;
    let config = Config {
        rate: value["forgottenSpawnRate"]
            .as_f64()
            .unwrap_or(0.05)
            .clamp(0., 1.),
        height: shared::setting(value, "maxHeightForSpawn", 0),
        runes: module_enabled("color-runes.json"),
        enchants: enchantments::require().map_err(|_| missing)?,
        displays: stacks::require_displays().map_err(|_| missing)?,
    };
    CONFIG
        .set(config)
        .map_err(|_| RegistrationError::DuplicateId)?;
    // The skeleton's own combat goals select the main-hand weapon.
    shared::register_tick(reg, ID)?;
    host.mobs.on_spawn_context(reg, ID, spawned)?;
    host.equipment
        .on_vanilla_spawn(reg, "minecraft:skeleton", replace)
}

fn replace(world: World<'_>, skeleton: Entity<'_>, reason: u32, _: SpawnRandom<'_>) {
    let (Some(host), Some(config), Some(view)) = (HOST.get(), CONFIG.get(), skeleton.view()) else {
        return;
    };
    if reason == vanilla_spawn_reason::SPAWNER
        || skeleton.vehicle().is_some()
        || view.position[1] >= f64::from(config.height)
        || world.random_double().is_none_or(|r| r >= config.rate)
    {
        return;
    }
    // Publication can be denied. Keep the original until a replacement exists.
    if let Some(id) = host
        .mobs
        .spawn_with_reason(world, ID, view.position, reason)
    {
        host.entities.with_entity(world, id, |mob| {
            if !skeleton.discard() {
                mob.discard();
                return;
            }
            mob.change(&EntityChange {
                mask: entities::SET_YAW | entities::SET_HEAD_YAW | entities::SET_BODY_YAW,
                yaw: view.yaw,
                head_yaw: view.yaw,
                body_yaw: view.yaw,
                ..EntityChange::default()
            });
            mob.set_pitch(view.pitch);
        });
    }
}

fn spawned(_: World<'_>, mob: Entity<'_>, _: u32, mut random: SpawnRandom<'_>) {
    if let (Some(host), Some(config)) = (HOST.get(), CONFIG.get()) {
        prepare(host, config, mob, || random.below(32).unwrap_or(0));
    }
}

fn prepare(
    host: &Host,
    config: &Config,
    mob: Entity<'_>,
    roll: impl FnOnce() -> u32,
) -> Option<()> {
    const DYES: [&str; 16] = [
        "white",
        "orange",
        "magenta",
        "light_blue",
        "yellow",
        "lime",
        "pink",
        "gray",
        "light_gray",
        "cyan",
        "purple",
        "blue",
        "brown",
        "green",
        "red",
        "black",
    ];
    let rune = config.runes.then(roll).and_then(|n| DYES.get(n as usize));
    let difficulty = host.equipment.regional_difficulty(mob)?;
    let cost = 5 + (17. * ((difficulty - 2.) * 0.5).clamp(0., 1.)).round() as i32;
    let weapon = |id: &str| {
        let stack = if let Some(color) = rune {
            fastnbt::nbt!({"id": id, "count": 1i32,
                "components": {"minecraft:custom_data": {"quark:rune_color": *color}}})
        } else {
            fastnbt::nbt!({"id": id, "count": 1i32})
        };
        let raw = fastnbt::to_bytes(&stack).ok()?;
        Some(
            config
                .enchants
                .apply_tagged(&raw, "minecraft:on_mob_spawn_equipment", cost)
                .unwrap_or(raw),
        )
    };
    let bow = weapon(BOW)?;
    let sword = weapon(SWORD)?;
    let hat =
        fastnbt::to_bytes(&fastnbt::nbt!({"id": "quark:forgotten_hat", "count": 1i32})).ok()?;
    // The native bow copies its offhand arrow. Its post-hurt path handles misses,
    // shields, effect immunity and owner attribution before applying blindness.
    let arrow = fastnbt::to_bytes(&fastnbt::nbt!({
        "id": "minecraft:arrow", "count": 1i32, "components": {
            "minecraft:potion_contents": {"custom_effects": [{"id": BLINDNESS, "duration": 100i32}]}
        }
    }))
    .ok()?;
    for (slot, stack) in [
        (Slot::Head, hat),
        (Slot::OffHand, arrow),
        (Slot::MainHand, bow),
    ] {
        if !host
            .equipment
            .set_living_equipment(mob, slot, Some(&stack), true)
        {
            return None;
        }
    }
    host.mobs.set_state(mob, &sword).then_some(())
}

fn wants_bow(host: &Host, world: World<'_>, mob: Entity<'_>) -> bool {
    host.ai
        .target(mob)
        .and_then(|id| {
            host.entities.with_entity(world, id, |target| {
                host.effects.effect_instance(target, BLINDNESS)
            })
        })
        .flatten()
        .is_none_or(|effect| effect.duration < 20)
}

fn swap(host: &Host, mob: Entity<'_>, bow: bool) -> bool {
    // The entire sheathed stack is the saved state, including enchantments and rune.
    let (Some(sheathed), Some(active)) = (
        host.mobs.state(mob),
        host.equipment.living_held_stack(mob, true),
    ) else {
        return false;
    };
    if item_id(&sheathed).as_deref() != Some(if bow { BOW } else { SWORD })
        || item_id(&active).as_deref() != Some(if bow { SWORD } else { BOW })
        || !host
            .equipment
            .set_living_equipment(mob, Slot::MainHand, Some(&sheathed), true)
    {
        return false;
    }
    if !host.mobs.set_state(mob, &active) {
        host.equipment
            .set_living_equipment(mob, Slot::MainHand, Some(&active), true);
        return false;
    }
    true
}

pub(super) fn tick(host: &Host, world: World<'_>, mob: Entity<'_>) {
    let (Some(config), Some(view)) = (CONFIG.get(), mob.view()) else {
        return;
    };
    let Some(mut visual) = model::take(host, config, world, mob, &view) else {
        return;
    };
    let bow = wants_bow(host, world, mob);
    if bow != visual.bow && swap(host, mob, bow) {
        visual.switch();
    }
    visual.animate(host, config, world, mob, &view);
    let [x, y, z] = view.position;
    let unit = || world.random_double().unwrap_or(0.5);
    host.effects.particles_with_options(
        world,
        "minecraft:entity_effect",
        [
            x + (unit() - 0.5) * 1.4,
            y + unit() * 2.4,
            z + (unit() - 0.5) * 1.4,
        ],
        [0.; 3],
        0.,
        1,
        ParticleOption::EntityEffect { argb: [255; 4] },
        None,
    );
}
