//! Register fixed item offers in native villager profession and career pools.

use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

#[derive(Clone, Copy)]
pub struct VillagerTrades(&'static abi::VillagerTradesV1);

pub fn require() -> Result<VillagerTrades, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:villager_trades v1.
    unsafe { require_interface(abi::VILLAGER_TRADES, 1) }.map(VillagerTrades)
}

pub struct Trade<'a> {
    pub profession: &'a str,
    pub level: u8,
    pub cost: &'a str,
    pub cost_count: u8,
    pub result: &'a str,
    pub result_count: u8,
    pub max_uses: i32,
    pub xp: i32,
    pub price_multiplier: f32,
}

impl VillagerTrades {
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        trade: &Trade<'_>,
    ) -> Result<(), RegistrationError> {
        let def = abi::VillagerTradeDefinition {
            profession: s(trade.profession),
            cost: s(trade.cost),
            result: s(trade.result),
            level: trade.level,
            cost_count: trade.cost_count,
            result_count: trade.result_count,
            max_uses: trade.max_uses,
            xp: trade.xp,
            price_multiplier: trade.price_multiplier,
        };
        // SAFETY: the registrar and definition are borrowed for this call.
        RegistrationError::from_code(unsafe { (self.0.register)(reg.reg, &def) })
    }
}
