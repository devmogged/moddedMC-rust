//! Create's held Extendo Grip reach, native work wear and damage-linked knockback.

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
    entities::{self, Entity},
    living_knockback,
    mob_ai::{self, MobAi, MobAiExtension},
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
static DAMAGE_SOURCE: OnceLock<MobAi> = OnceLock::new();
type HeldGrips = HashMap<i32, u8>;
static ACTIVE: LazyLock<Mutex<HashMap<usize, HeldGrips>>> = LazyLock::new(Mutex::default);
static HAS_ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = ATTRIBUTES.set(mobs::require_attribute_modifiers()?);
    let ai = mob_ai::require()?;
    ai.require_extension(MobAiExtension::DamageSource)?;
    let _ = DAMAGE_SOURCE.set(ai);
    entities::require()?.require_incoming_damage()?;
    living_knockback::require()?.require_source()?;
    moddedmc_api::interaction::require()?.require_entity_reach_from_blocks()?;
    Ok(())
}

pub(crate) fn register_mining(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if let Ok(mining) = moddedmc_api::player_block_mining::require() {
        mining.observe(registry, |world, player, _, _, _| {
            charge_block_action(world, player)
        })?;
    }
    entities::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_incoming_damage(registry, incoming_damage)?;
    living_knockback::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_strength_with_source(registry, direct_knockback)?;
    moddedmc_api::interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_entity_reach_from_blocks(registry, ID)?;
    Ok(())
}

fn incoming_damage(world: World<'_>, _victim: Entity<'_>, _kind: &str, _amount: f32) {
    // The release pays the causing player's Grip once per actual admitted incoming hurt event,
    // not on a swing or a deflected projectile. Indirect player damage pays too.
    let Some((causing, _)) = DAMAGE_SOURCE.get().and_then(|ai| ai.damage_source()) else {
        return;
    };
    if causing < 0 {
        return;
    }
    if let Some(entities) = ENTITIES.get() {
        entities.with_entity(world, causing, |attacker| {
            if attacker.as_player().is_some() {
                charge_block_action(world, attacker);
            }
        });
    }
}

fn held_grip(player: Entity<'_>) -> Option<u32> {
    player
        .player_selected_slot()
        .filter(|&slot| player.player_inventory_item(slot).as_deref() == Some(ID))
        .or_else(|| {
            (player.player_inventory_item(OFFHAND).as_deref() == Some(ID)).then_some(OFFHAND)
        })
}

fn direct_knockback(
    _world: World<'_>,
    _victim: Entity<'_>,
    direct: Option<Entity<'_>>,
    _causing: Option<Entity<'_>>,
    _original: f64,
    current: f64,
) -> f64 {
    // The source is the actual directly hitting entity, not the shooter or old kill credit.
    // This runs on the first native living knockback, before ordinary resistance.
    if direct.is_some_and(|player| player.as_player().is_some() && held_grip(player).is_some()) {
        f64::from(current as f32 + 2.0)
    } else {
        current
    }
}

/// Main hand wins when both hands hold a Grip. Only worn positive pressure
/// can fund it; a stack in the backpack or hotbar is never an air supplier.
pub(crate) fn charge_block_action(world: World<'_>, player: Entity<'_>) {
    let uses = server_settings::max_extendo_grip_actions();
    if uses == 0 {
        return;
    }
    let Some(slot) = held_grip(player) else {
        return;
    };
    let Some(expected) = player.player_inventory_stack(slot) else {
        return;
    };
    if !fastnbt::from_bytes::<fastnbt::Value>(&expected)
        .is_ok_and(|item| crate::processing_recipes::item_id(&item) == Some(ID))
    {
        return;
    }
    if !mobs::require().is_ok_and(|mobs| matches!(mobs.game_mode(player), Some(0 | 2))) {
        return;
    }
    let Ok(transactions) = player_transactions::require() else {
        return;
    };
    if let Some(debit) = backtank::spend_tool_air(player, uses) {
        let grip = SlotEdit {
            slot,
            expected: &expected,
            replacement: &expected,
        };
        if transactions.compare_equipped(world, player, &[grip, debit.edit()], None) {
            backtank::PaidAir::play(world, player, debit.warnings());
        }
    } else if let Some(replacement) = STACKS.get().and_then(|stacks| stacks.damage(&expected, 1))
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
