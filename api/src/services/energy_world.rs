//! Exact energy plans for loaded content block entities.
use crate::{
    InterfaceUnavailable, Pos, abi,
    content::{EntitySnapshot, World},
};

pub use abi::ENERGY_WORLD as NAME;
pub const VERSION: u32 = 1;

/// A block owner publishes `<package ID>:energy_transfer_plan` v1.
/// A pure planner emits one complete replacement entity at key zero when
/// the exact requested FE can move. It must respect the face, capacity and
/// policy encoded in the preimage, and must never call the host or mutate.
#[repr(C)]
pub struct Provider {
    pub size: usize,
    pub plan: unsafe extern "C" fn(u32, u8, abi::Str, i64, bool, abi::Sink) -> bool,
}

#[derive(Clone, Copy)]
pub struct EnergyWorld(&'static abi::EnergyWorldV1);

#[derive(Clone, Copy)]
pub struct Endpoint<'a> {
    pub position: Pos,
    pub face: u8,
    pub expected: &'a EntitySnapshot,
}

pub fn require() -> Result<EnergyWorld, InterfaceUnavailable> {
    // SAFETY: name and version identify the complete immutable table.
    unsafe { super::require(NAME, VERSION) }.map(EnergyWorld)
}

impl EnergyWorld {
    /// Plan a replacement for an exact loaded cell version. The caller must
    /// settle the returned image and its counterparty in the same transaction.
    pub fn plan(
        self,
        world: World<'_>,
        endpoint: Endpoint<'_>,
        amount: i64,
        insert: bool,
    ) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        // SAFETY: the complete snapshot and sink remain borrowed during dispatch.
        let ok = unsafe {
            (self.0.plan)(
                world.raw(),
                endpoint.position,
                endpoint.face,
                endpoint.expected.state,
                endpoint.expected.incarnation,
                abi::Str::new(&endpoint.expected.nbt),
                amount,
                insert,
                crate::content::sink(&mut out),
            )
        };
        ok.then_some(out)
    }

    /// Transfer an exact FE quantity between two independently owned cells.
    pub fn move_exact(
        self,
        world: World<'_>,
        source: Endpoint<'_>,
        target: Endpoint<'_>,
        amount: i64,
    ) -> bool {
        if source.position == target.position {
            return false;
        }
        let (Some(debited), Some(credited), Ok(tx)) = (
            self.plan(world, source, amount, false),
            self.plan(world, target, amount, true),
            crate::multi_entity_cas::require(),
        ) else {
            return false;
        };
        tx.compare(
            world,
            &[
                crate::multi_entity_cas::Participant {
                    position: source.position,
                    expected: source.expected,
                    replacement: &debited,
                },
                crate::multi_entity_cas::Participant {
                    position: target.position,
                    expected: target.expected,
                    replacement: &credited,
                },
            ],
        )
    }
}
