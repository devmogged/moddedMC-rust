//! Electrum amulet: an independent one-in-300 server tick chance in either hand.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    content::World,
    effects::{self, Effects, SOUND_PLAYERS},
    entities::{self, Entities, EntitiesExtension},
    player_transactions::{self, SlotEdit, Transactions},
};
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::BuildHasher,
    sync::OnceLock,
};

pub const ID: &str = "createaddition:electrum_amulet";
const CHANCE: u64 = 300;
static ENTITIES: OnceLock<Entities> = OnceLock::new();
static TRANSACTIONS: OnceLock<Transactions> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static RANDOM: OnceLock<RandomState> = OnceLock::new();

pub fn require() -> Result<(), InterfaceUnavailable> {
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    entities.require_extension(EntitiesExtension::PlayerFlight)?;
    let _ = ENTITIES.set(entities);
    let _ = TRANSACTIONS.set(player_transactions::require()?);
    let _ = EFFECTS.set(effects::require()?);
    Ok(())
}

fn charge(bytes: &[u8]) -> Option<Vec<u8>> {
    crate::item_charge::charge(
        bytes,
        crate::config::get()
            .amulet_rate
            .saturating_mul(CHANCE as i32),
    )
    .map(|(_, replacement)| replacement)
}

pub fn tick(world: World<'_>, tick: u64) {
    if !crate::config::get().amulet_effect_enabled {
        return;
    }
    let (Some(api), Some(transactions), Some(effects)) =
        (ENTITIES.get(), TRANSACTIONS.get(), EFFECTS.get())
    else {
        return;
    };
    let random = RANDOM.get_or_init(RandomState::new);
    for id in api.players(world) {
        // Independent uniformly distributed opportunities; no stack writes on misses.
        if random.hash_one((world.id(), id, tick)) % CHANCE != 0 {
            continue;
        }
        api.with_entity(world, id, |player| {
            let Some(main) = player.player_selected_slot().filter(|slot| *slot < 9) else {
                return;
            };
            let off = 40;
            let (amulet, target) = match (
                player.player_inventory_item(main).as_deref(),
                player.player_inventory_item(off).as_deref(),
            ) {
                (Some(ID), Some(_)) => (main, off),
                (Some(_), Some(ID)) => (off, main),
                _ => return,
            };
            let (Some(held), Some(before)) = (
                player.player_inventory_stack(amulet),
                player.player_inventory_stack(target),
            ) else {
                return;
            };
            let Ok(held_tag) = fastnbt::from_bytes::<HashMap<String, Value>>(&held) else {
                return;
            };
            if !matches!(held_tag.get("id"), Some(Value::String(id)) if id == ID) {
                return;
            }
            let Some(after) = charge(&before) else { return };
            if player.player_selected_slot() != Some(main) {
                return;
            }
            if transactions.compare(
                world,
                player,
                &[
                    SlotEdit {
                        slot: amulet,
                        expected: &held,
                        replacement: &held,
                    },
                    SlotEdit {
                        slot: target,
                        expected: &before,
                        replacement: &after,
                    },
                ],
                None,
            ) {
                effects.add_effect_with_flags(
                    player,
                    crate::shocking::ID,
                    40,
                    0,
                    false,
                    true,
                    true,
                );
                if crate::config::get().audio_enabled
                    && let Some(view) = player.view()
                {
                    effects.play_sound(
                        world,
                        view.position.map(|n| n.floor() + 0.5),
                        "createaddition:little_zap",
                        SOUND_PLAYERS,
                        0.4,
                        1.0,
                    );
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capacitor;
    #[test]
    fn amulet_requests_six_hundred_but_capacitor_accepts_five_hundred() {
        let mut stack = HashMap::from([
            ("id".to_owned(), Value::String(capacitor::ID.into())),
            ("count".to_owned(), Value::Int(1)),
        ]);
        let before = fastnbt::to_bytes(&stack).unwrap();
        stack = fastnbt::from_bytes(&charge(&before).unwrap()).unwrap();
        assert_eq!(capacitor::energy(&stack), Some(500));
        capacitor::set_energy(&mut stack, 4950).unwrap();
        stack = fastnbt::from_bytes(&charge(&fastnbt::to_bytes(&stack).unwrap()).unwrap()).unwrap();
        assert_eq!(capacitor::energy(&stack), Some(5000));
        assert!(charge(&fastnbt::to_bytes(&stack).unwrap()).is_none());
        stack.insert("id".into(), Value::String("minecraft:stick".into()));
        assert!(charge(&fastnbt::to_bytes(&stack).unwrap()).is_none());
    }
}
