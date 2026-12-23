//! Create's held Extendo Grip reach and wear after native player block work.

use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::World,
    entities::Entity,
    mobs::{self, AttributeModifiers, AttributeOperation},
    player_transactions::{self, SlotEdit},
};

use crate::{ENTITIES, STACKS, backtank, server_settings};

pub(crate) const ID: &str = "create:extendo_grip";
const OFFHAND: u32 = 40;
const REACH: &str = "minecraft:block_interaction_range";
const SINGLE: &str = "create:single_range_attribute_modifier";
const DUAL: &str = "create:double_range_attribute_modifier";

static ATTRIBUTES: OnceLock<AttributeModifiers> = OnceLock::new();
type HeldGrips = HashMap<i32, u8>;
static ACTIVE: LazyLock<Mutex<HashMap<usize, HeldGrips>>> = LazyLock::new(Mutex::default);
static HAS_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ATTRIBUTES.set(mobs::require_attribute_modifiers()?);
    Ok(())
}

pub(crate) fn register_mining(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Ok(mining) = moddedmc_api::player_block_mining::require() {
        mining.observe(registry, |world, player, _, _, _| {
            charge_block_action(world, player)
        })?;
    }
    Ok(())
}

/// Main hand wins when both hands hold a Grip. Only worn positive pressure
/// can fund it; a stack in the backpack or hotbar is never an air supplier.
pub(crate) fn charge_block_action(world: World<'_>, player: Entity<'_>) {
    let uses = server_settings::max_extendo_grip_actions();
    if uses == 0 {
        return;
    }
    let slot = player
        .player_selected_slot()
        .filter(|&slot| player.player_inventory_item(slot).as_deref() == Some(ID))
        .or_else(|| {
            (player.player_inventory_item(OFFHAND).as_deref() == Some(ID)).then_some(OFFHAND)
        });
    let Some(slot) = slot else {
        return;
    };
    if !mobs::require().is_ok_and(|mobs| matches!(mobs.game_mode(player), Some(0 | 2))) {
        return;
    }
    let Ok(transactions) = player_transactions::require() else {
        return;
    };
    if let Some(debit) = backtank::spend_tool_air(player, uses) {
        if transactions.compare_equipped(world, player, &[debit.edit()], None) {
            backtank::PaidAir::play(world, player, debit.warnings());
        }
    } else if let Some(expected) = player.player_inventory_stack(slot)
        && let Some(replacement) = STACKS.get().and_then(|stacks| stacks.damage(&expected, 1))
        && replacement != expected
    {
        let edits = [SlotEdit {
            slot,
            expected: &expected,
            replacement: &replacement,
        }];
        transactions.compare_equipped(world, player, &edits, None);
    }
}

pub(crate) fn tick(world: World<'_>) {
    let (Some(entities), Some(attributes)) = (ENTITIES.get(), ATTRIBUTES.get()) else {
        return;
    };
    let players = entities.players(world);
    if players.is_empty() {
        if HAS_ACTIVE.load(Ordering::Acquire) {
            let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
            active.remove(&world.id());
            HAS_ACTIVE.store(!active.is_empty(), Ordering::Release);
        }
        return;
    }
    let mut held = if HAS_ACTIVE.load(Ordering::Acquire) {
        let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = active.remove(&world.id()).unwrap_or_default();
        HAS_ACTIVE.store(!active.is_empty(), Ordering::Release);
        entry
    } else {
        HeldGrips::new()
    };
    let had_any = !held.is_empty();
    let mut seen_any = false;
    for &id in &players {
        entities.with_entity(world, id, |player| {
            let main = player
                .player_selected_slot()
                .and_then(|slot| player.player_inventory_item(slot));
            let off = player.player_inventory_item(OFFHAND);
            let count =
                u8::from(main.as_deref() == Some(ID)) + u8::from(off.as_deref() == Some(ID));
            let prev = if count > 0 {
                seen_any = true;
                held.insert(id, count).unwrap_or(0)
            } else if had_any {
                held.remove(&id).unwrap_or(0)
            } else {
                0
            };
            if prev == count {
                return;
            }
            if count != 1 {
                attributes.remove(player, REACH, SINGLE);
            }
            if count != 2 {
                attributes.remove(player, REACH, DUAL);
            }
            let (modifier, extra, advancement) = match count {
                1 => (SINGLE, 3.0, ID),
                2 => (DUAL, 5.0, "create:extendo_grip_dual"),
                _ => return,
            };
            if attributes.set(
                player,
                REACH,
                modifier,
                extra,
                AttributeOperation::AddValue,
                false,
            ) && let Ok(mobs) = mobs::require()
            {
                mobs.award_advancement(player, advancement, "0");
            }
        });
    }
    if seen_any {
        if had_any {
            held.retain(|id, _| players.contains(id));
        }
        let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        active.insert(world.id(), held);
        HAS_ACTIVE.store(true, Ordering::Release);
    }
}
