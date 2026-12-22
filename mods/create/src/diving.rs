//! Create 6.0.10 worn diving helmets using the native water/air state.
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::ENTITY_ALIVE,
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    effects,
    entities::{self, EntitiesExtension},
    mobs,
    player_transactions::{self, SlotEdit},
};

const COPPER_HELMET: &str = "create:copper_diving_helmet";
const NETHERITE_HELMET: &str = "create:netherite_diving_helmet";
const HEAD: u32 = 39;
const LIVING_MAX_AIR: i32 = 300;
const TICKS_PER_SECOND: i64 = 20;

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    carried_item_ticks::require()?;
    effects::require()?.require_effect_flags()?;
    let entities = entities::require()?;
    entities.require_extension(EntitiesExtension::WaterContact)?;
    entities.require_extension(EntitiesExtension::PlayerInventory)?;
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ticks = carried_item_ticks::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for helmet in [COPPER_HELMET, NETHERITE_HELMET] {
        ticks.register::<DivingHelmet>(registry, helmet)?;
    }
    Ok(())
}

struct DivingHelmet;

impl CarriedItem for DivingHelmet {
    fn inventory_tick(event: InventoryTick<'_>) {
        let InventoryTick {
            world,
            player,
            slot,
            ..
        } = event;
        // Native eyes, not just a wet body. In water, the release gives priority
        // to living entities that can already breathe. Lava is a different branch.
        if slot != HEAD
            || player.flags() & ENTITY_ALIVE == 0
            || !matches!(player.water_contact(), Some((_, true, false)))
        {
            return;
        }
        let (Ok(mobs), Ok(effects), Some(time), Some(air)) = (
            mobs::require(),
            effects::require(),
            world.game_time(),
            player.air_supply(),
        ) else {
            return;
        };
        if !matches!(mobs.game_mode(player), Some(0 | 2))
            || effects.has_effect(player, "minecraft:water_breathing") != Some(false)
        {
            return;
        }
        let Some(source) = crate::backtank::first_air_source(player) else {
            return;
        };
        let paid = time.rem_euclid(TICKS_PER_SECOND) == 0;
        if paid {
            let (Some((slot, before, after)), Ok(transactions)) =
                (source.spend(1), player_transactions::require())
            else {
                return;
            };
            if !transactions.compare_equipped(
                world,
                player,
                &[SlotEdit {
                    slot,
                    expected: &before,
                    replacement: &after,
                }],
                None,
            ) {
                return;
            }
        }
        // The last unit funds this tick; with an empty source on the next
        // tick physical vanilla drowning starts normally, without a timed potion.
        if air != LIVING_MAX_AIR && !player.set_air_supply(LIVING_MAX_AIR) {
            return;
        }
        if paid || air != LIVING_MAX_AIR {
            mobs.award_advancement(player, "create:diving_suit", "0");
        }
    }
}
