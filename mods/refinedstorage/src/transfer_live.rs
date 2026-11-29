//! Host adapter; routing and policy are independent of the native transaction ABI.
use crate::transfer::{Endpoint, Slots};
use moddedmc_api::{
    containers::{Containers, Transfers},
    content::World,
};

pub struct Live<'a> {
    pub containers: Containers,
    pub transactions: Transfers,
    pub world: World<'a>,
}
impl Slots for Live<'_> {
    fn size(&mut self, endpoint: Endpoint) -> Option<u32> {
        self.containers
            .at(self.world, endpoint.pos, endpoint.face)?
            .slots()
    }
    fn stack(&mut self, endpoint: Endpoint, slot: u32) -> Option<Vec<u8>> {
        self.containers
            .at(self.world, endpoint.pos, endpoint.face)?
            .stack(slot)
    }
    fn transfer(
        &mut self,
        source: Endpoint,
        slot: u32,
        expected: &[u8],
        target: Endpoint,
        target_slot: u32,
        amount: u32,
    ) -> u32 {
        self.transactions.transfer(
            self.world,
            (source.pos, source.face, slot),
            expected,
            (target.pos, target.face, target_slot),
            amount,
        )
    }
}
