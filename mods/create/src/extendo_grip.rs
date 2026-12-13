//! Create's held Extendo Grip block interaction range.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    mobs::{self, AttributeModifiers, AttributeOperation},
};

use crate::ENTITIES;

pub(crate) const ID: &str = "create:extendo_grip";
const OFFHAND: u32 = 40;
const REACH: &str = "minecraft:block_interaction_range";
const SINGLE: &str = "create:single_range_attribute_modifier";
const DUAL: &str = "create:double_range_attribute_modifier";

static ATTRIBUTES: OnceLock<AttributeModifiers> = OnceLock::new();
type HeldGrips = HashMap<i32, u8>;
static ACTIVE: LazyLock<Mutex<HashMap<usize, HeldGrips>>> = LazyLock::new(Mutex::default);
static HAS_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ATTRIBUTES.set(mobs::require_attribute_modifiers()?);
    Ok(())
}

pub(crate) fn tick(world: World<'_>) {
    let (Some(entities), Some(attributes)) = (ENTITIES.get(), ATTRIBUTES.get()) else {
        return;
    };
    let players = entities.players(world);
    if players.is_empty() {
        if HAS_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
            let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
            active.remove(&world.id());
            HAS_ACTIVE.store(!active.is_empty(), std::sync::atomic::Ordering::Relaxed);
        }
        return;
    }
    let mut held = if HAS_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let removed = active.remove(&world.id()).unwrap_or_default();
        HAS_ACTIVE.store(!active.is_empty(), std::sync::atomic::Ordering::Relaxed);
        removed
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
        ACTIVE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(world.id(), held);
        HAS_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
