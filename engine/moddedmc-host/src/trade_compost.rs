//! Native merchant trade pools and custom item compost chances.

use moddedmc_api::abi::{self, Reg, Str, code};
use pumpkin_core::{
    block::blocks::composter::register_compostability,
    entity::passive::villager::{
        RegisteredVillagerTrade, VillagerProfession, register_villager_trades,
    },
    entity::passive::wandering_trader::{RegisteredWanderingTrade, register_wandering_trades},
};
use pumpkin_data::{
    item::Item,
    item_stack::{VanillaItemOverride, register_vanilla_item_override},
};

use crate::{content, native::staging};

#[derive(Default)]
pub struct Registration {
    compost: Vec<(String, f32)>,
    vanilla_overrides: Vec<(&'static Item, VanillaItemOverride)>,
    trades: Vec<RegisteredWanderingTrade>,
    villager_trades: Vec<RegisteredVillagerTrade>,
}

pub static COMPOSTABILITY: abi::CompostabilityV1 = abi::CompostabilityV1 {
    size: size_of::<abi::CompostabilityV1>(),
    register: stage_compost,
};

pub static VANILLA_ITEM_OVERRIDES: abi::VanillaItemOverridesV1 = abi::VanillaItemOverridesV1 {
    size: size_of::<abi::VanillaItemOverridesV1>(),
    compost: stage_vanilla_compost,
    fuel: stage_vanilla_fuel,
    remainder: stage_vanilla_remainder,
};

fn vanilla_item(id: &str) -> Option<&'static Item> {
    if !id.starts_with("minecraft:") {
        return None;
    }
    Item::from_registry_key(id)
        .filter(|item| item.id < Item::VANILLA_COUNT && item.id != Item::AIR.id)
}

fn stage_override(reg: &mut Registration, item: &str, value: VanillaItemOverride) -> i32 {
    let Some(item) = vanilla_item(item) else {
        return code::INVALID_DEFINITION;
    };
    reg.vanilla_overrides.push((item, value));
    code::OK
}

unsafe extern "C" fn stage_vanilla_compost(reg: Reg, item: Str, chance: f32) -> i32 {
    if !(0.0..=1.0).contains(&chance) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the ABI borrows the registrar and identifier for registration.
    let (stage, item) = unsafe { (staging(reg), item.str()) };
    stage_override(
        &mut stage.trade_compost,
        item,
        VanillaItemOverride::Compost(chance),
    )
}

unsafe extern "C" fn stage_vanilla_fuel(reg: Reg, item: Str, ticks: u16) -> i32 {
    // SAFETY: the ABI borrows the registrar and identifier for registration.
    let (stage, item) = unsafe { (staging(reg), item.str()) };
    stage_override(
        &mut stage.trade_compost,
        item,
        VanillaItemOverride::Fuel(ticks),
    )
}

unsafe extern "C" fn stage_vanilla_remainder(reg: Reg, item: Str, remainder: Str) -> i32 {
    // SAFETY: the ABI borrows the registrar and identifiers for registration.
    let (stage, item, remainder) = unsafe { (staging(reg), item.str(), remainder.str()) };
    let remainder = if remainder.is_empty() {
        None
    } else if let Some(item) = vanilla_item(remainder) {
        Some(item)
    } else {
        return code::INVALID_DEFINITION;
    };
    stage_override(
        &mut stage.trade_compost,
        item,
        VanillaItemOverride::Remainder(remainder),
    )
}

pub static WANDERING_TRADES: abi::WanderingTradesV1 = abi::WanderingTradesV1 {
    size: size_of::<abi::WanderingTradesV1>(),
    register: stage_trade,
};

pub static VILLAGER_TRADES: abi::VillagerTradesV1 = abi::VillagerTradesV1 {
    size: size_of::<abi::VillagerTradesV1>(),
    register: stage_villager_trade,
};

unsafe extern "C" fn stage_compost(reg: Reg, item: Str, chance: f32) -> i32 {
    // SAFETY: the ABI borrows the registrar and item ID for registration.
    let (stage, item) = unsafe { (staging(reg), item.str()) };
    if !chance.is_finite() || !(0.0..=1.0).contains(&chance) || !content::staged_item(stage, item) {
        return code::INVALID_DEFINITION;
    }
    if stage.trade_compost.compost.iter().any(|(id, _)| id == item) {
        return code::DUPLICATE_ID;
    }
    stage.trade_compost.compost.push((item.to_owned(), chance));
    code::OK
}

unsafe extern "C" fn stage_trade(reg: Reg, def: *const abi::WanderingTradeDefinition) -> i32 {
    // SAFETY: the definition is borrowed from the mod for this call.
    let Some(def) = (unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: registrar and strings remain live for the registration call.
    let (stage, cost, result) = unsafe { (staging(reg), def.cost.str(), def.result.str()) };
    if def.pool > 1
        || def.cost_count == 0
        || def.result_count == 0
        || def.max_uses <= 0
        || def.xp < 0
        || !def.price_multiplier.is_finite()
        || def.price_multiplier < 0.0
        || !content::known_item(stage, cost)
        || !content::known_item(stage, result)
    {
        return code::INVALID_DEFINITION;
    }
    stage.trade_compost.trades.push(RegisteredWanderingTrade {
        uncommon: def.pool == 1,
        cost: cost.to_owned(),
        result: result.to_owned(),
        cost_count: def.cost_count,
        result_count: def.result_count,
        max_uses: def.max_uses,
        xp: def.xp,
        price_multiplier: def.price_multiplier,
    });
    code::OK
}

unsafe extern "C" fn stage_villager_trade(
    reg: Reg,
    def: *const abi::VillagerTradeDefinition,
) -> i32 {
    // SAFETY: the definition is borrowed for this registration call.
    let Some(def) = (unsafe { def.as_ref() }) else {
        return code::INVALID_DEFINITION;
    };
    // SAFETY: registrar and strings remain live for the registration call.
    let (stage, profession, cost, result) = unsafe {
        (
            staging(reg),
            def.profession.str(),
            def.cost.str(),
            def.result.str(),
        )
    };
    let Some(profession) = VillagerProfession::from_name(profession) else {
        return code::INVALID_DEFINITION;
    };
    if matches!(
        profession,
        VillagerProfession::None | VillagerProfession::Nitwit
    ) || !(1..=5).contains(&def.level)
        || def.cost_count == 0
        || def.result_count == 0
        || def.max_uses <= 0
        || def.xp < 0
        || !def.price_multiplier.is_finite()
        || def.price_multiplier < 0.0
        || !content::known_item(stage, cost)
        || !content::known_item(stage, result)
    {
        return code::INVALID_DEFINITION;
    }
    let trade = RegisteredVillagerTrade {
        profession,
        level: i32::from(def.level),
        cost: cost.to_owned(),
        result: result.to_owned(),
        cost_count: def.cost_count,
        result_count: def.result_count,
        max_uses: def.max_uses,
        xp: def.xp,
        price_multiplier: def.price_multiplier,
    };
    if stage.trade_compost.villager_trades.contains(&trade) {
        return code::DUPLICATE_ID;
    }
    stage.trade_compost.villager_trades.push(trade);
    code::OK
}

pub fn commit(reg: Registration) {
    for (item, value) in reg.vanilla_overrides {
        register_vanilla_item_override(item, value);
    }
    for (item, chance) in reg.compost {
        register_compostability(item, chance);
    }
    register_wandering_trades(reg.trades);
    register_villager_trades(reg.villager_trades);
}
