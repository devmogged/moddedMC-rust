//! The released Gummy Bear's own-color food and native inherited offspring.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry, abi,
    content::World,
    entities::{self, ENTITY_ALIVE, EntitiesExtension, Entity},
    equipment::SpawnRandom,
    interaction::{UseMob, UseResult},
    mobs::{self, MobsExtension},
};
use serde::{Deserialize, Serialize};

use super::ID;
use crate::aquatic_life::SWEETISH_COLOR;

// The released GummyColors order also defines the corresponding Sweetish Fish.
const FOODS: [&str; 5] = [
    "alexscaves:sweetish_fish_red",
    "alexscaves:sweetish_fish_green",
    "alexscaves:sweetish_fish_yellow",
    "alexscaves:sweetish_fish_blue",
    "alexscaves:sweetish_fish_pink",
];

#[derive(Deserialize, Serialize)]
struct SavedColor {
    #[serde(rename = "Variant")]
    variant: i32,
}

fn decode_color(raw: &[u8]) -> Option<u8> {
    let saved: SavedColor = fastnbt::from_bytes(raw).ok()?;
    u8::try_from(saved.variant.clamp(0, 4)).ok()
}

fn saved_color(mob: Entity<'_>) -> Option<u8> {
    decode_color(&mob.data(SWEETISH_COLOR)?)
}

fn color(mob: Entity<'_>) -> u8 {
    // Before this field existed, a Gummy Bear had the released implicit red.
    // Reading an old/cold record never draws another spawn color.
    saved_color(mob).unwrap_or_default()
}

fn write_color(mob: Entity<'_>, variant: u8) {
    if let Ok(data) = fastnbt::to_bytes(&SavedColor {
        variant: i32::from(variant.min(4)),
    }) {
        mob.set_data(SWEETISH_COLOR, &data);
    }
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::Data)?;
    entities.require_extension(EntitiesExtension::Player)?;
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::SpawnContext)?;
    mobs.require_extension(MobsExtension::OffspringInitialization)?;
    mobs.require_extension(MobsExtension::LogicalBreeding)
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = mobs::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    mobs.on_spawn_context(registry, ID, spawn)?;
    mobs.on_bred(registry, ID, bred)
}

fn spawn(_: World<'_>, mob: Entity<'_>, reason: u32, mut random: SpawnRandom<'_>) {
    // Native breeding initializes the actual child from the initiating parent's
    // color. Existing bodies, including legacy red saves, never draw on load
    // or dimension travel either.
    if matches!(
        reason,
        abi::vanilla_spawn_reason::BREEDING
            | abi::vanilla_spawn_reason::LOAD
            | abi::vanilla_spawn_reason::DIMENSION_TRAVEL
    ) || saved_color(mob).is_some()
    {
        return;
    }
    if let Some(variant) = random.below(5).and_then(|value| u8::try_from(value).ok()) {
        write_color(mob, variant);
    }
}

fn bred(_: World<'_>, parent: Entity<'_>, mate: Entity<'_>, child: Entity<'_>) {
    let Ok(mobs) = mobs::require() else { return };
    if [parent, mate, child]
        .into_iter()
        .all(|mob| mobs.kind(mob) == Some(ID))
    {
        // The original child factory copies this parent's color before the
        // native insertion, even when the other parent's color differs.
        write_color(child, color(parent));
    }
}

#[derive(Deserialize)]
struct HeldItem {
    id: String,
}

pub(super) fn interact(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Some(raw)) =
        (ctx.mob, ctx.player, mobs::require(), ctx.stack.read())
    else {
        return UseResult::Pass;
    };
    if mobs.kind(mob) != Some(ID)
        || mob.flags() & ENTITY_ALIVE == 0
        || player.flags() & ENTITY_ALIVE == 0
        || player.as_player().is_none()
        || ctx.stack.count() == 0
    {
        return UseResult::Pass;
    }
    let Ok(held) = fastnbt::from_bytes::<HeldItem>(&raw) else {
        return UseResult::Pass;
    };
    if FOODS.get(usize::from(color(mob))).copied() == Some(held.id.as_str())
        && mobs.feed_breeding(mob, player, &mut ctx.stack)
    {
        // Native breeding owns the exact borrowed stack, creative admission,
        // love/cooldown, breeder attribution and genuine juvenile growth.
        UseResult::Success
    } else {
        UseResult::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_colors_clamp_and_keep_all_five_foods() {
        for (variant, expected) in [(-7, 0), (0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (8, 4)] {
            let encoded = fastnbt::to_bytes(&SavedColor { variant }).ok();
            assert_eq!(encoded.as_deref().and_then(decode_color), Some(expected));
        }
        assert_eq!(decode_color(&[]), None);
        assert_eq!(FOODS[0], "alexscaves:sweetish_fish_red");
        assert_eq!(FOODS[4], "alexscaves:sweetish_fish_pink");
    }
}
