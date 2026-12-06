use moddedmc_api::{
    entities::Entity,
    mobs::MerchantAction,
    player_transactions::{BlockEntityEdit, SlotEdit},
};

use super::{
    EntitySnapshot, Kind, Machine, RUNTIME, UseBlock, from_state, is_adult, plan_receive,
    same_viewer_stack, villager_profession,
};
use crate::trading;

fn discounts(player: Entity<'_>) -> Option<([u8; 16], Option<u8>)> {
    let runtime = RUNTIME.get()?;
    let uuid = runtime.mobs?.uuid(player)?;
    let hero = runtime
        .effects
        .effect_instance(player, "minecraft:hero_of_the_village")
        .map(|effect| effect.amplifier);
    Some((uuid, hero))
}

fn resident(machine: &Machine) -> Option<&[u8]> {
    let villager = machine.villagers[0].as_deref()?;
    let profession = villager_profession(villager)?;
    (is_adult(villager) && !matches!(profession.as_str(), "minecraft:none" | "minecraft:nitwit"))
        .then_some(villager)
}

pub(super) fn open(ctx: &UseBlock<'_>, snapshot: &EntitySnapshot, machine: &Machine) -> bool {
    let (Some(runtime), Some(player), Some(villager)) =
        (RUNTIME.get(), ctx.player, resident(machine))
    else {
        return false;
    };
    let Some((uuid, hero)) = discounts(player) else {
        return false;
    };
    let Some(quotes) = trading::merchant_quotes(villager, uuid, hero) else {
        return false;
    };
    runtime.merchant.open(
        ctx.world,
        player,
        ctx.position,
        snapshot.incarnation,
        "Trader",
        &quotes,
        change,
    )
}

fn change(action: MerchantAction<'_>) -> Option<Vec<u8>> {
    let runtime = RUNTIME.get()?;
    let snapshot = action.world.entity_snapshot(action.position)?;
    if snapshot.incarnation != action.incarnation
        || from_state(snapshot.state) != Some(Kind::Trader)
    {
        return None;
    }
    let mut machine = Machine::read(Kind::Trader, &snapshot.nbt)?;
    let (uuid, hero) = discounts(action.player)?;
    let villager = resident(&machine)?;
    let expected = trading::merchant_revision(villager, hero);
    if !expected
        .iter()
        .map(|byte| *byte as u8)
        .eq(action.revision.iter().copied())
    {
        return trading::merchant_quotes(villager, uuid, hero);
    }
    if let Some(selected) = action.offer {
        let inventory: Vec<_> = (0..36)
            .map(|slot| {
                action
                    .player
                    .player_inventory_stack(slot)
                    .filter(|item| !item.is_empty())
            })
            .collect();
        let Some(mut trade) = trading::trade_from_wallet(
            villager,
            &inventory,
            selected,
            uuid,
            hero,
            action.world,
            action.position,
        ) else {
            return trading::merchant_quotes(villager, uuid, hero);
        };
        let Some(awards) = plan_receive(&trade.remaining, &trade.result, trade.max_count, None)
        else {
            return trading::merchant_quotes(villager, uuid, hero);
        };
        for award in awards {
            trade.remaining[award.slot as usize] = Some(award.after);
        }
        let edits: Vec<_> = inventory
            .iter()
            .zip(&trade.remaining)
            .enumerate()
            .filter(|(_, (before, after))| !same_viewer_stack(before.as_deref(), after.as_deref()))
            .map(|(slot, (before, after))| SlotEdit {
                slot: slot as u32,
                expected: before.as_deref().unwrap_or_default(),
                replacement: after.as_deref().unwrap_or_default(),
            })
            .collect();
        let quotes = trading::merchant_quotes(&trade.villager, uuid, hero)?;
        machine.villagers[0] = Some(trade.villager);
        let replacement = machine.write(action.position)?;
        if !runtime.transactions.compare(
            action.world,
            action.player,
            &edits,
            Some(BlockEntityEdit {
                position: action.position,
                expected: &snapshot,
                replacement: &replacement,
            }),
        ) {
            return None;
        }
        if let Some(mobs) = runtime.mobs {
            let _ = mobs.award_stat(
                action.player,
                "minecraft:custom",
                "minecraft:traded_with_villager",
                1,
            );
            if trade.reward_experience > 0 {
                let pos = action.position;
                let _ = mobs.award_experience(
                    action.world,
                    [
                        f64::from(pos.x) + 0.5,
                        f64::from(pos.y) + 1.5,
                        f64::from(pos.z) + 0.5,
                    ],
                    trade.reward_experience,
                );
            }
        }
        return Some(quotes);
    }
    if !crate::config::get().trade_cycling
        || machine.input.iter().any(Option::is_some)
        || machine.output.iter().any(Option::is_some)
    {
        return None;
    }
    let villager = trading::reroll_native_offers(action.world, action.position, villager)?;
    let quotes = trading::merchant_quotes(&villager, uuid, hero)?;
    machine.villagers[0] = Some(villager);
    machine.selected = 0;
    let replacement = machine.write(action.position)?;
    action
        .world
        .compare_entity(action.position, &snapshot, &replacement)
        .then_some(quotes)
}
