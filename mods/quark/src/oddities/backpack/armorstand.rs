//! Original empty-hand, non-crouching ArmorStand chest exchange.
//! The real pair swap primitive must own both native equipment afterimages.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError,
    effects::{self, SOUND_PLAYERS},
    entities::{self, EntitiesExtension},
    equipment::{self, Equipment, Slot},
    interaction::{self, InteractionExtension, UseMob, UseResult},
    player_swing,
};

use super::ID;

// Actual typed Host ArmorStandChestSwap owns both live chest preimages,
// both empty hands, pose, native stand identity, owner namespace and same
// durable player/entity checkpoint. No injected callback or second setter.
static ACTIVE: OnceLock<()> = OnceLock::new();

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    entities::require()?.require_extension(EntitiesExtension::CrouchingPose)?;
    entities::require()?.require_extension(EntitiesExtension::Player)?;
    player_swing::require()?;
    let equipment = equipment::require()?;
    equipment.require_living_armor()?;
    equipment.require_living_slot_wear()?;
    equipment.require_living_hands()?;
    interaction::require()?.require_extension(InteractionExtension::PreLivingUse)?;
    interaction::require_armor_stand_chest_swap()?;
    effects::require()?.require_entity_sound()
}

pub(super) fn configure() -> Result<(), RegistrationError> {
    ACTIVE.set(()).map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn active() -> bool {
    ACTIVE.get().is_some()
}

fn chest(api: Equipment, actor: moddedmc_api::entities::Entity<'_>) -> Option<Vec<u8>> {
    let slots = api.living_armor(actor)?;
    if slots[1] == "minecraft:air" {
        Some(Vec::new())
    } else {
        let raw = api.living_slot_stack(actor, Slot::Chest)?;
        (crate::item_id(&raw)? == slots[1]).then_some(raw)
    }
}

pub(crate) fn interact(ctx: &mut UseMob<'_>) -> UseResult {
    if !active() {
        return UseResult::Pass;
    }
    let (Some(player), Some(stand), Ok(api), Ok(swap)) = (
        ctx.player,
        ctx.mob,
        equipment::require(),
        interaction::require_armor_stand_chest_swap(),
    ) else {
        return UseResult::Pass;
    };
    if !ctx.main_hand
        || player.is_crouching() != Some(false)
        || ctx.stack.count() != 0
        || stand.registry_id() != "minecraft:armor_stand"
        || api.living_held_item(player, false).is_some()
    {
        return UseResult::Pass;
    }
    let (Some(wearer), Some(other)) = (chest(api, player), chest(api, stand)) else {
        return UseResult::Pass;
    };
    if crate::item_id(&wearer).as_deref() != Some(ID)
        && crate::item_id(&other).as_deref() != Some(ID)
    {
        return UseResult::Pass;
    }
    // The original explicit chest exchange bypasses Binding. Native ordinary
    // armor-slot admission must not mistake it for a manual unequip. Both
    // physical chest items, even a non-Backpack control, exchange exactly.
    if !swap.swap(ctx, &wearer, &other) {
        return UseResult::Fail;
    }
    if let (Ok(swing), Some(handle)) = (player_swing::require(), player.as_player()) {
        swing.swing(handle, true);
    }
    if let Ok(fx) = effects::require() {
        fx.play_entity_sound(
            ctx.world,
            player.id(),
            "minecraft:item.armor.equip_leather",
            SOUND_PLAYERS,
            1.,
            1.,
        );
    }
    UseResult::Consume
}
