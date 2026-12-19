//! Surface refill of the release's worn Diving Helmet effect for players.
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    abi::{ENTITY_ALIVE, ENTITY_PASSENGER},
    content::{Content, World, WorldExtension},
    effects, entities, equipment, fluid_world, tags,
};

const HELMET: &str = "alexscaves:diving_helmet";
const BREATH: &str = "minecraft:water_breathing";
const REFILL_TICKS: i32 = 810;
const EYE_OFFSET: f64 = 0.111_111_11_f32 as f64;

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::FluidId)?;
    let actors = entities::require()?;
    actors.require_extension(entities::EntitiesExtension::Players)?;
    actors.require_extension(entities::EntitiesExtension::Movement)?;
    actors.require_extension(entities::EntitiesExtension::Carriers)?;
    effects::require()?.require_effect_flags()?;
    equipment::require()?.require_living_armor()?;
    fluid_world::require_geometry()?;
    tags::require()?;
    Ok(())
}

pub(crate) fn tick(world: World<'_>) {
    let (Ok(actors), Ok(armor), Ok(effects), Ok(fluid), Ok(tags)) = (
        entities::require(),
        equipment::require(),
        effects::require(),
        fluid_world::require_geometry(),
        tags::require(),
    ) else {
        return;
    };
    for id in actors.players(world) {
        actors.with_entity(world, id, |player| {
            let flags = player.flags();
            let submarine =
                flags & ENTITY_PASSENGER != 0 && crate::submarine::is_helm_rider(world, player);
            if flags & ENTITY_ALIVE == 0
                || !armor
                    .worn_armor(player)
                    .is_some_and(|slots| slots[0] == HELMET)
            {
                return;
            }
            let (Some(view), Some(eye_height)) = (player.view(), player.eye_height()) else {
                return;
            };
            let mut eye = view.position;
            eye[1] += eye_height - EYE_OFFSET;
            let pos = Pos::from_coords(eye);
            let Some(fluid_id) = world.fluid_id(pos) else {
                return;
            };
            if !submarine
                && tags.contains("fluid", "minecraft:water", &fluid_id)
                && fluid
                    .heights(world, pos)
                    .is_none_or(|water| below_surface(eye[1], pos.y, water.height))
            {
                return;
            }
            effects.add_effect_with_flags(player, BREATH, REFILL_TICKS, 0, false, false, true);
        });
    }
}

fn below_surface(eye_y: f64, block_y: i32, height: f32) -> bool {
    f64::from(block_y) + f64::from(height) > eye_y
}

#[cfg(test)]
#[test]
fn eye_on_surface_is_not_submerged_and_negative_y_preserves_the_boundary() {
    assert!(below_surface(-29.751, -30, 0.25));
    assert!(!below_surface(-29.75, -30, 0.25));
    assert!(!below_surface(-29.749, -30, 0.25));
}
