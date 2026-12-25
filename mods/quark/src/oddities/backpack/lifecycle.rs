//! Real held/worn/dropped owner settlement. No UUID archive or copied pouch.
use std::sync::OnceLock;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    content::{World, WorldExtension},
    entities::{self, EntitiesExtension},
    equipment::{self, Equipment},
    mobs::{self, MobsExtension},
    player_transactions::{self, PlayerSlotOutputs, SlotEdit, Transactions},
    stacks::{self, GroundItemOutputs, GroundItemTick, ItemStacks},
};

use super::{Config, ID, storage::Image};
pub(super) const CHEST: u32 = 38;

// The released temporary BackpackContainer invokes nested item ticks without
// explicitly writing the native Container component. Exact copy/alias
// semantics are not available; never synthesize a nested stack replacement.
// The shared typed Host registers real immutable wearer-only observers after
// the actual physical count-one chest stack tick. Known effects are real;
// arbitrary old callbacks/nonplayer wearer and stack-only writeback remain open.
struct Runtime {
    options: Config,
    stacks: ItemStacks,
    transactions: Transactions,
    spill: PlayerSlotOutputs,
    armor: Equipment,
    ground: GroundItemOutputs,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

pub(super) fn require(
    content: moddedmc_api::content::Content,
    items_tick: bool,
) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::RandomDistributions)?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    mobs::require()?.require_extension(MobsExtension::Taming)?;
    carried_item_ticks::require()?;
    if items_tick {
        carried_item_ticks::require_nested_wearer_observers()?;
    }
    player_transactions::require()?.require_equipment()?;
    player_transactions::require_player_slot_outputs()?;
    equipment::require()?.require_armor_change()?;
    stacks::require_ground_entities()?.require_item_tick()?;
    stacks::require_ground_item_outputs()?;
    stacks::require()?;
    Ok(())
}

pub(super) fn register(reg: &mut Registry<'_>, options: Config) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    let runtime = Runtime {
        options,
        stacks: stacks::require().map_err(unavailable)?,
        transactions: player_transactions::require().map_err(unavailable)?,
        spill: player_transactions::require_player_slot_outputs().map_err(unavailable)?,
        armor: equipment::require().map_err(unavailable)?,
        ground: stacks::require_ground_item_outputs().map_err(unavailable)?,
    };
    RUNTIME
        .set(runtime)
        .map_err(|_| RegistrationError::DuplicateId)?;
    carried_item_ticks::require()
        .map_err(unavailable)?
        .register::<BackpackTick>(reg, ID)?;
    if options.items_tick {
        carried_item_ticks::require_nested_wearer_observers()
            .map_err(unavailable)?
            .register_container(reg, ID, 27)?;
    }
    stacks::require_ground_entities()
        .map_err(unavailable)?
        .require_item_tick()
        .map_err(unavailable)?
        .on_item_tick(reg, ID, f64::INFINITY, ground_tick)
}

struct BackpackTick;

impl CarriedItem for BackpackTick {
    fn inventory_tick(event: InventoryTick<'_>) {
        let Some(runtime) = RUNTIME.get() else {
            return;
        };
        let Some(mode) = mobs::require().ok().and_then(|m| m.game_mode(event.player)) else {
            return;
        };
        let Some(before) = event.player.player_inventory_stack(event.slot) else {
            return;
        };
        let Some(mut bag) = Image::read(&before) else {
            return;
        };
        if event.item != ID || event.count != 1 || !bag.validate(runtime.stacks) {
            return;
        }
        let worn = event.slot == CHEST;
        let bypass = runtime.options.super_op || mode == 1 || mode == 3;
        let occupied_before = bag.occupied();
        let Some(prevents) = runtime.armor.stack_prevents_armor_change(&before) else {
            return;
        };
        if occupied_before && !worn && !bypass {
            let Some(plan) = DropPlan::new(event.world, &bag) else {
                return;
            };
            if bag.clear_contents(false).is_none() || bag.warning(false).is_none() {
                return;
            }
            let Some(after) = bag.encode() else {
                return;
            };
            let drops = plan.refs();
            runtime.spill.replace(
                event.world,
                event.player,
                SlotEdit {
                    slot: event.slot,
                    expected: &before,
                    replacement: &after,
                },
                &drops,
            );
            return;
        }

        if occupied_before && worn && !bypass && !prevents {
            if bag.set_binding(true, true).is_none() {
                return;
            }
        } else if !occupied_before
            && prevents
            && bag
                .clear_preventing(|raw| runtime.armor.stack_prevents_armor_change(raw))
                .is_none()
        {
            return;
        }
        let warning = bag.occupied() && !worn && !runtime.options.super_op && bypass;
        if bag.warning(warning).is_none() {
            return;
        }
        let Some(after) = bag.encode() else {
            return;
        };
        if semantically_equal(&before, &after) {
            return;
        }
        runtime.transactions.compare_equipped(
            event.world,
            event.player,
            &[SlotEdit {
                slot: event.slot,
                expected: &before,
                replacement: &after,
            }],
            None,
        );
    }
}

fn ground_tick(event: GroundItemTick<'_>) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    if runtime.options.super_op || event.id != ID {
        return;
    }
    let Some(before) = runtime.stacks.entity_stack(event.item) else {
        return;
    };
    let Some(mut bag) = Image::read(&before) else {
        return;
    };
    if !bag.validate(runtime.stacks) {
        return;
    }
    let Some(outputs) = DropPlan::new(event.world, &bag) else {
        return;
    };
    if bag.clear_contents(true).is_none() || bag.set_binding(false, false).is_none() {
        return;
    }
    let Some(after) = bag.encode() else {
        return;
    };
    if !semantically_equal(&before, &after) {
        let refs = outputs.refs();
        runtime.ground.replace(event.item, &before, &after, &refs);
    }
}

struct DropPlan(Vec<(Vec<u8>, [f64; 3])>);

impl DropPlan {
    fn new(world: World<'_>, bag: &Image) -> Option<Self> {
        // Native journal currently accepts one batch of at most 64 outputs.
        // Preserve every complete saved stack with provisional native Gaussian motion;
        // vanilla Containers' full random breakup, offset and motion are explicitly a
        // remaining release gap (potentially >64 outputs across a full bag).
        let mut drops = Vec::new();
        for raw in bag.slots().iter().flatten() {
            let motion = [
                world.random_gaussian()? * 0.05,
                world.random_gaussian()? * 0.05 + 0.2,
                world.random_gaussian()? * 0.05,
            ];
            drops.push((raw.clone(), motion));
        }
        Some(Self(drops))
    }

    fn refs(&self) -> Vec<(&[u8], [f64; 3])> {
        self.0
            .iter()
            .map(|(s, motion)| (s.as_slice(), *motion))
            .collect()
    }
}

fn semantically_equal(a: &[u8], b: &[u8]) -> bool {
    let Ok(a) = fastnbt::from_bytes::<Value>(a) else {
        return false;
    };
    fastnbt::from_bytes::<Value>(b).is_ok_and(|b| a == b)
}
