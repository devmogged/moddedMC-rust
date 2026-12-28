use crate::release_triggers::{self, ARMORED_ACID, RUST};
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{World, WorldExtension},
    effects,
    entities::{self, ENTITY_NON_LIVING, EntitiesExtension, Entity},
    equipment::{self, Equipment, Slot},
    fluid_world::{self, ResidentFluid, VaporizeBucket},
    loaded_volume, mobs, stacks, tags,
};

const ACID: &str = "alexscaves:acid";
const ACID_DAMAGE: &str = crate::release_damage_keys::ACID;
const SODA: &str = "alexscaves:purple_soda";
const HAZMAT: [&str; 4] = [
    "alexscaves:hazmat_mask",
    "alexscaves:hazmat_chestplate",
    "alexscaves:hazmat_leggings",
    "alexscaves:hazmat_boots",
];
const HORIZONTAL: [[i32; 3]; 4] = [[0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Movement)?;
    entities.require_extension(EntitiesExtension::Damage)?;
    entities.require_registry_id()?;
    moddedmc_api::content::require()?.require_extension(WorldExtension::FluidId)?;
    fluid_world::require_reactions()?;
    loaded_volume::require_cell_replace()?;
    fluid_world::require_bucket_vaporize()?;
    fluid_world::require_geometry()?;
    let equipment = equipment::require()?;
    equipment.require_living_armor()?;
    if equipment.require_living_slot_wear().is_ok() {
        entities.require_extension(EntitiesExtension::CombatRandom)?;
    }
    mobs::require()?.require_extension(mobs::MobsExtension::CriterionTriggers)?;
    mobs::require()?.require_extension(mobs::MobsExtension::Taming)?;
    stacks::require()?.require_extension(stacks::StacksExtension::Component)?;
    tags::require()?;
    effects::require()?.require_custom_particles()
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let advancement = mobs::require().map_err(missing)?;
    release_triggers::register(registry, &advancement)?;
    let reactions = fluid_world::require_reactions().map_err(missing)?;
    // ACFluidRegistry.postInit in 2.0.2 registers each direction separately.
    // The resident cell alone is replaced; neither source level nor bucket
    // admission changes the constant products in these ten callbacks.
    const WATER: &str = "minecraft:water";
    const LAVA: &str = "minecraft:lava";
    for (a, b, product) in [
        (ACID, WATER, "minecraft:mud"),
        (ACID, LAVA, "alexscaves:radrock"),
        (SODA, WATER, "alexscaves:rock_candy_blue"),
        (SODA, LAVA, "alexscaves:rock_candy_orange"),
        (SODA, ACID, "alexscaves:rock_candy_green"),
    ] {
        reactions.register(registry, a, b, product)?;
        reactions.register(registry, b, a, product)?;
    }
    reactions.after_update::<Acid>(registry, ACID)?;
    if effects::require_world_explosion()
        .and_then(|blast| blast.require_fluid_transparent_terrain())
        .is_ok()
    {
        reactions.after_update::<Soda>(registry, SODA)?;
    }
    let vaporization = fluid_world::require_bucket_vaporize().map_err(missing)?;
    vaporization.register::<Acid>(registry, "alexscaves:acid_bucket")?;
    vaporization.register::<Soda>(registry, "alexscaves:purple_soda_bucket")?;
    entities::require()
        .map_err(missing)?
        .on_entity_inside(registry, fluid_contact)
}

struct Acid;
struct Soda;

impl ResidentFluid for Soda {
    fn after_update(world: World<'_>, pos: Pos) {
        let (Some(content), Ok(cells)) =
            (crate::CONTENT.get(), loaded_volume::require_cell_replace())
        else {
            return;
        };
        let Some(air) = content.state("minecraft:air") else {
            return;
        };
        // PurpleSodaBlock runs this after LiquidBlock.neighborChanged, in the
        // exact NORTH, EAST, SOUTH, WEST source order. Read each neighbor again:
        // an earlier blast can already have removed the next slab.
        for offset in [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]] {
            let neighbor = shift(pos, offset);
            let mut state = [abi::UNLOADED_STATE];
            world.read(&[neighbor], &mut state);
            if crate::frostmint::is_mint(state[0])
                && cells.replace_state(world, neighbor, state[0], air)
            {
                let center = [neighbor.x, neighbor.y, neighbor.z].map(|v| f64::from(v) + 0.5);
                crate::frostmint_spear::soda_burst(world, None, center);
            }
        }
    }
}

impl ResidentFluid for Acid {
    fn after_update(world: World<'_>, pos: Pos) {
        let (Some(content), Ok(cells)) =
            (crate::CONTENT.get(), loaded_volume::require_cell_replace())
        else {
            return;
        };
        // AcidBlock invokes LiquidBlock first, then corrodes horizontal
        // neighbors even if that first action consumed the original acid.
        let neighbors = HORIZONTAL.map(|offset| shift(pos, offset));
        let mut states = [abi::UNLOADED_STATE; HORIZONTAL.len()];
        world.read(&neighbors, &mut states);
        for (position, state) in neighbors.into_iter().zip(states) {
            if let Some(next) = content
                .describe_state(state)
                .and_then(|id| corroded(&id))
                .and_then(|id| content.state(&id))
                && cells.replace_state(world, position, state, next)
            {
                if let Ok(effects) = effects::require() {
                    let center =
                        [position.x, position.y, position.z].map(|axis| f64::from(axis) + 0.5);
                    effects.play_sound(
                        world,
                        center,
                        "alexscaves:acid_corrosion",
                        abi::SOUND_BLOCKS,
                        0.5,
                        0.8 + world.random_float().unwrap_or(0.5) * 0.4,
                    );
                }
                rust_advancement(world, position);
            }
        }
    }
}

fn rust_advancement(world: World<'_>, rust: Pos) {
    let (Ok(entities), Ok(mobs)) = (entities::require(), mobs::require()) else {
        return;
    };
    // AcidBlock.tickCorrosion uses the nearest non-spectating player within
    // eight blocks of the newly corroded block, not the acid cell or its placer.
    let center = [rust.x, rust.y, rust.z].map(|axis| f64::from(axis) + 0.5);
    let mut nearest = None;
    let mut closest_squared = 64.0;
    for id in entities.players(world) {
        entities.with_entity(world, id, |player| {
            if !matches!(mobs.game_mode(player), Some(0..=2)) {
                return;
            }
            let Some(view) = player.view() else { return };
            let distance: f64 = view
                .position
                .into_iter()
                .zip(center)
                .map(|(a, b)| (a - b).powi(2))
                .sum();
            if distance < closest_squared {
                nearest = Some(id);
                closest_squared = distance;
            }
        });
    }
    if let Some(id) = nearest {
        entities.with_entity(world, id, |player| {
            mobs.fire_criterion_trigger(player, RUST, "{}");
        });
    }
}

fn corroded(selector: &str) -> Option<String> {
    let (id, properties) = selector
        .find('[')
        .map_or((selector, ""), |i| selector.split_at(i));
    let target = match id {
        "minecraft:copper_block" => "minecraft:weathered_copper",
        "minecraft:weathered_copper" => "minecraft:exposed_copper",
        "minecraft:exposed_copper" => "minecraft:oxidized_copper",
        "minecraft:cut_copper" => "minecraft:weathered_cut_copper",
        "minecraft:weathered_cut_copper" => "minecraft:exposed_cut_copper",
        "minecraft:exposed_cut_copper" => "minecraft:oxidized_cut_copper",
        "minecraft:cut_copper_slab" => "minecraft:weathered_cut_copper_slab",
        "minecraft:weathered_cut_copper_slab" => "minecraft:exposed_cut_copper_slab",
        "minecraft:exposed_cut_copper_slab" => "minecraft:oxidized_cut_copper_slab",
        "minecraft:cut_copper_stairs" => "minecraft:weathered_cut_copper_stairs",
        "minecraft:weathered_cut_copper_stairs" => "minecraft:exposed_cut_copper_stairs",
        "minecraft:exposed_cut_copper_stairs" => "minecraft:oxidized_cut_copper_stairs",
        "alexscaves:scrap_metal" => "alexscaves:rusty_scrap_metal",
        "alexscaves:scrap_metal_plate" => "alexscaves:rusty_scrap_metal_plate",
        "alexscaves:metal_barrel" => "alexscaves:rusty_barrel",
        "alexscaves:metal_scaffolding" => "alexscaves:rusty_scaffolding",
        "alexscaves:metal_rebar" => "alexscaves:rusty_rebar",
        _ => return None,
    };
    Some(format!("{target}{properties}"))
}

impl VaporizeBucket for Acid {
    fn vaporize(world: World<'_>, position: Pos) -> bool {
        vaporize(
            world,
            position,
            "alexscaves:unrefined_waste",
            "alexscaves:radgill_splash",
        )
    }
}

impl VaporizeBucket for Soda {
    fn vaporize(world: World<'_>, position: Pos) -> bool {
        vaporize(
            world,
            position,
            "minecraft:air",
            "alexscaves:purple_soda_fizz",
        )
    }
}

fn vaporize(world: World<'_>, position: Pos, product: &str, particle: &str) -> bool {
    let Some(fluids) = crate::FLUIDS.get() else {
        return false;
    };
    if !fluids.water_evaporates(world, position) {
        return false;
    }
    let (Some(state), Ok(cells)) = (
        crate::CONTENT
            .get()
            .and_then(|content| content.state(product)),
        loaded_volume::require_cell_replace(),
    ) else {
        return false;
    };
    let mut current = [abi::UNLOADED_STATE];
    if !world.read(&[position], &mut current)
        || current[0] == abi::UNLOADED_STATE
        || (current[0] != state && !cells.replace_state(world, position, current[0], state))
    {
        return false;
    }
    if let Ok(effects) = effects::require() {
        let center = [position.x, position.y, position.z].map(|v| f64::from(v) + 0.5);
        let pitch =
            2.6 + (world.random_float().unwrap_or(0.5) - world.random_float().unwrap_or(0.5)) * 0.8;
        effects.play_sound(
            world,
            center,
            "minecraft:block.fire.extinguish",
            abi::SOUND_BLOCKS,
            0.5,
            pitch,
        );
        effects.custom_particles(world, particle, center, [0.5; 3], 0.25, 8, 32.0);
    }
    true
}

fn fluid_contact(world: World<'_>, pos: Pos, state: u32, entity: Entity<'_>) {
    if crate::volcanic_core::inside(state, entity) || crate::muck::inside(world, pos, state, entity)
    {
        return;
    }
    let Some(selector) = crate::CONTENT
        .get()
        .and_then(|content| content.describe_state(state))
    else {
        return;
    };
    match (
        liquid_contact_kind(&selector),
        world.fluid_id(pos).as_deref(),
    ) {
        (Some(ACID), Some(ACID | "alexscaves:acid_flowing")) => acid_contact(world, pos, entity),
        (Some(SODA), Some(SODA | "alexscaves:purple_soda_flowing")) => entity.reset_fall_distance(),
        _ => {}
    }
}

// Forge 2.0.2 defines these reactions on AcidBlock and PurpleSodaBlock,
// not FluidType. Retained fluid in a Gummy Ring or Sulfur Bud still has
// its real fluid for bucket/flow and movement, without borrowing the
// standalone LiquidBlock's entityInside implementation.
fn liquid_contact_kind(selector: &str) -> Option<&'static str> {
    match selector.split_once('[').map_or(selector, |(id, _)| id) {
        ACID => Some(ACID),
        SODA => Some(SODA),
        _ => None,
    }
}

fn acid_contact(world: World<'_>, pos: Pos, entity: Entity<'_>) {
    let (Some(body), Ok(geometry), Ok(tags), Ok(equipment)) = (
        entity.body(),
        fluid_world::require_geometry(),
        tags::require(),
        equipment::require(),
    ) else {
        return;
    };
    let id = crate::mob_catalog::logical_entity_id(entity);
    if tags.contains("entity_type", "alexscaves:resists_acid", id)
        || geometry
            .heights(world, pos)
            .is_none_or(|h| f64::from(pos.y) + f64::from(h.height) <= body.min[1] + 0.1)
    {
        return;
    }
    let protected = entity.flags() & ENTITY_NON_LIVING == 0 && corrode_armor(equipment, entity);
    let armor = equipment.living_armor(entity);
    let hazmat = armor.as_ref().map_or(0, |armor| {
        armor
            .iter()
            .zip(HAZMAT)
            .filter(|(worn, expected)| worn.as_str() == *expected)
            .count()
    });
    let scale = 1.0 - 0.25 * hazmat as f32;
    // In 2.0.2 the criterion observes immersion with eligible armor, not a
    // successful damage or durability roll. Acid immunity/depth are above it.
    if protected && let Ok(mobs) = mobs::require() {
        mobs.fire_criterion_trigger(entity, ARMORED_ACID, "{}");
    }
    if world.random_float().is_some_and(|roll| roll < scale) {
        let extra = if tags.contains("entity_type", "alexscaves:weak_to_acid", id) {
            10.0
        } else {
            0.0
        };
        if entity.hurt(ACID_DAMAGE, acid_damage(scale, extra, protected))
            && let (Ok(effects), Some(view)) = (effects::require(), entity.view())
        {
            effects.play_sound(
                world,
                view.position,
                "alexscaves:acid_burn",
                abi::SOUND_NEUTRAL,
                1.0,
                1.0,
            );
        }
    }
}

fn corrode_armor(equipment: Equipment, entity: Entity<'_>) -> bool {
    #[derive(serde::Deserialize)]
    struct EquippedId<'a> {
        id: &'a str,
    }
    let (Ok(stacks), Ok(mobs)) = (stacks::require(), mobs::require()) else {
        return false;
    };
    let native_wear = equipment.require_living_slot_wear().is_ok();
    // The original samples each populated damageable non-Hazmat slot using
    // the wearer's random stream, irrespective of the later acid damage roll.
    // No re-roll when Unbreaking or a stale slot vetoes the native attempt.
    let mut protected = false;
    for (slot, player_slot) in [
        (Slot::Head, 39),
        (Slot::Chest, 38),
        (Slot::Legs, 37),
        (Slot::Feet, 36),
    ] {
        let stack = if native_wear {
            equipment.living_slot_stack(entity, slot)
        } else {
            // Earlier hosts retain the shipped exact player-slot attenuation
            // and criterion, but cannot debit chemical armor durability.
            entity.player_inventory_stack(player_slot)
        };
        let Some(stack) = stack else { continue };
        let Ok(item) = fastnbt::from_bytes::<EquippedId<'_>>(&stack) else {
            continue;
        };
        if HAZMAT.contains(&item.id)
            || stacks.component(&stack, "minecraft:max_damage").is_none()
            || stacks.component(&stack, "minecraft:unbreakable").is_some()
        {
            continue;
        }
        protected = true;
        if native_wear
            && entity.combat_random_float().is_some_and(|roll| roll < 0.05)
            && mobs.game_mode(entity) != Some(1)
        {
            equipment.wear_armor_slot(entity, slot, &stack, 1);
        }
    }
    protected
}

fn acid_damage(scale: f32, weak_bonus: f32, protected: bool) -> f32 {
    scale * if protected { 0.01 } else { 1.0 } + weak_bonus
}

fn shift(pos: Pos, [x, y, z]: [i32; 3]) -> Pos {
    Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    }
}

#[cfg(test)]
mod acid_tests {
    use super::{ACID, SODA, acid_damage, liquid_contact_kind};

    #[test]
    fn retained_fluid_does_not_become_a_liquid_block_contact_callback() {
        for level in [0, 1, 7, 15] {
            assert_eq!(
                liquid_contact_kind(&format!("{ACID}[level={level}]")),
                Some(ACID)
            );
            assert_eq!(
                liquid_contact_kind(&format!("{SODA}[level={level}]")),
                Some(SODA)
            );
        }
        assert_eq!(
            liquid_contact_kind("alexscaves:sulfur_cluster[facing=up,liquid_logged=2]"),
            None
        );
        assert_eq!(
            liquid_contact_kind(
                "alexscaves:gummy_ring_red[facing=up,floating=false,liquid_logged=2]"
            ),
            None
        );
        assert_eq!(liquid_contact_kind("minecraft:air"), None);
    }

    #[test]
    fn ordinary_armor_attenuates_only_the_base_damage() {
        assert_eq!(acid_damage(1.0, 0.0, false), 1.0);
        assert_eq!(acid_damage(1.0, 0.0, true), 0.01);
        assert_eq!(acid_damage(0.5, 10.0, true), 10.005);
    }
}
