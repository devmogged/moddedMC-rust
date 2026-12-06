//! Energy stored in an inventory item whose authoritative balance lives in
//! a world archive. Providers publish `<package ID>:carried_energy` v1.
use crate::{
    InterfaceUnavailable, Pos, abi,
    content::World,
    entities::Entity,
    services::{energy_world, item_energy::Energy},
};

pub const VERSION: u32 = 1;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Slot {
    pub index: u32,
    pub expected: abi::Str,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Cell {
    pub position: Pos,
    pub face: u8,
    pub state: u32,
    pub incarnation: u64,
    pub entity: abi::Str,
}

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub inspect: unsafe extern "C" fn(abi::WorldRef, i32, Slot, *mut Energy) -> bool,
    pub exchange_item: unsafe extern "C" fn(abi::WorldRef, i32, Slot, Slot, i64, bool) -> i64,
    pub exchange_block: unsafe extern "C" fn(abi::WorldRef, i32, Slot, Cell, i64, bool) -> i64,
}

#[derive(Clone, Copy)]
pub struct CarriedEnergy(&'static Table);

pub fn require(name: &'static str) -> Result<CarriedEnergy, InterfaceUnavailable> {
    if !name
        .strip_suffix(":carried_energy")
        .is_some_and(|owner| !owner.is_empty() && !owner.contains(':'))
    {
        return Err(InterfaceUnavailable {
            name,
            version: VERSION,
        });
    }
    // SAFETY: providers publishing this service name/version use the full immutable table.
    unsafe { super::require(name, VERSION) }.map(CarriedEnergy)
}

fn slot(index: u32, expected: &[u8]) -> Option<Slot> {
    (index <= 40 && !expected.is_empty() && expected.len() <= abi::MAX_STACK_BYTES).then_some(
        Slot {
            index,
            expected: abi::Str::new(expected),
        },
    )
}

impl CarriedEnergy {
    pub fn inspect(
        self,
        world: World<'_>,
        player: Entity<'_>,
        index: u32,
        expected: &[u8],
    ) -> Option<Energy> {
        let slot = slot(index, expected)?;
        let mut energy = Energy::default();
        // SAFETY: all descriptions and the output are borrowed during the call.
        (unsafe { (self.0.inspect)(world.raw(), player.id(), slot, &raw mut energy) }
            && (0..=energy.capacity).contains(&energy.stored))
        .then_some(energy)
    }

    /// Compare and settle the carrier, portable energy item and archive.
    /// Receive moves energy into the carried provider. Returns accepted FE.
    pub fn exchange_item(
        self,
        world: World<'_>,
        player: Entity<'_>,
        carrier: (u32, &[u8]),
        other: (u32, &[u8]),
        amount: i64,
        receive: bool,
    ) -> i64 {
        let (Some(carrier), Some(other)) = (slot(carrier.0, carrier.1), slot(other.0, other.1))
        else {
            return 0;
        };
        if carrier.index == other.index || amount <= 0 {
            return 0;
        }
        // SAFETY: both preimages and the world are borrowed during the call.
        super::stationary_energy::checked_amount(amount, unsafe {
            (self.0.exchange_item)(world.raw(), player.id(), carrier, other, amount, receive)
        })
    }

    /// Compare and settle the carrier, archive and an opted-in world provider.
    /// Moves the exact amount or returns zero.
    pub fn exchange_block(
        self,
        world: World<'_>,
        player: Entity<'_>,
        carrier: (u32, &[u8]),
        endpoint: energy_world::Endpoint<'_>,
        amount: i64,
        receive: bool,
    ) -> i64 {
        let Some(carrier) = slot(carrier.0, carrier.1) else {
            return 0;
        };
        if amount <= 0 || endpoint.face >= 6 {
            return 0;
        }
        let cell = Cell {
            position: endpoint.position,
            face: endpoint.face,
            state: endpoint.expected.state,
            incarnation: endpoint.expected.incarnation,
            entity: abi::Str::new(&endpoint.expected.nbt),
        };
        // SAFETY: the complete cell, carrier image and world are borrowed during the call.
        let moved = unsafe {
            (self.0.exchange_block)(world.raw(), player.id(), carrier, cell, amount, receive)
        };
        if moved == amount { moved } else { 0 }
    }
}
