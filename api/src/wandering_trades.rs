//! Add fixed item offers to the native wandering trader's sampled pools.

use crate::{InterfaceUnavailable, RegistrationError, Registry, abi, require_interface, s};

#[derive(Clone, Copy)]
pub struct WanderingTrades(&'static abi::WanderingTradesV1);

pub fn require() -> Result<WanderingTrades, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:wandering_trades v1.
    unsafe { require_interface(abi::WANDERING_TRADES, 1) }.map(WanderingTrades)
}

#[derive(Clone, Copy)]
pub enum Pool {
    Common,
    Uncommon,
}

pub struct Trade<'a> {
    pub pool: Pool,
    pub cost: &'a str,
    pub cost_count: u8,
    pub result: &'a str,
    pub result_count: u8,
    pub max_uses: i32,
    pub xp: i32,
    pub price_multiplier: f32,
}

impl WanderingTrades {
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        trade: &Trade<'_>,
    ) -> Result<(), RegistrationError> {
        let def = abi::WanderingTradeDefinition {
            cost: s(trade.cost),
            result: s(trade.result),
            cost_count: trade.cost_count,
            result_count: trade.result_count,
            pool: match trade.pool {
                Pool::Common => 0,
                Pool::Uncommon => 1,
            },
            max_uses: trade.max_uses,
            xp: trade.xp,
            price_multiplier: trade.price_multiplier,
        };
        // SAFETY: the registrar and definition are borrowed for this call.
        RegistrationError::from_code(unsafe { (self.0.register)(reg.reg, &def) })
    }
}
