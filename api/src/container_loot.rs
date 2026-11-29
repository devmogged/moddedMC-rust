//! Non-destructive generation of loot inventory slots.
use crate::{
    InterfacePrefix, InterfaceUnavailable, Player, Pos, RegistrationError, Registry, abi,
    content::World,
};
use std::ffi::c_void;

#[derive(Clone, Copy)]
pub struct ContainerLoot(InterfacePrefix<abi::ContainerLootV1>);

pub fn require() -> Result<ContainerLoot, InterfaceUnavailable> {
    // SAFETY: this is the published table for container_loot v1.
    unsafe {
        InterfacePrefix::require(
            abi::CONTAINER_LOOT,
            1,
            std::mem::offset_of!(abi::ContainerLootV1, register_pools),
        )
    }
    .map(ContainerLoot)
}

pub struct LootPool {
    pub item: String,
    pub count: u32,
    pub chance: f64,
}
pub type LootPools = fn(&str) -> Vec<LootPool>;
static POOLS: std::sync::OnceLock<LootPools> = std::sync::OnceLock::new();

unsafe extern "C" fn supply_pools(table: abi::Str, out: abi::LootPoolSink) {
    crate::guard("loot pools", (), || {
        if let Some(callback) = POOLS.get() {
            for pool in callback(unsafe { table.str() }) {
                unsafe {
                    (out.put)(
                        out.ctx,
                        abi::Str::new(pool.item.as_bytes()),
                        pool.count,
                        pool.chance,
                    )
                };
            }
        }
    });
}

struct Output {
    slots: Vec<Option<Vec<u8>>>,
    valid: bool,
}

unsafe extern "C" fn collect(ctx: *mut c_void, index: u64, bytes: abi::Str) {
    // SAFETY: the synchronous call borrows this output.
    let out = unsafe { &mut *ctx.cast::<Output>() };
    let Some(slot) = usize::try_from(index)
        .ok()
        .and_then(|i| out.slots.get_mut(i))
    else {
        out.valid = false;
        return;
    };
    if slot.is_some() || bytes.len == 0 || bytes.len > abi::MAX_STACK_BYTES {
        out.valid = false;
        return;
    }
    // SAFETY: host borrows the serialized stack for this callback.
    *slot = Some(unsafe { bytes.bytes() }.to_vec());
}

impl ContainerLoot {
    pub fn require_pools(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, register_pools))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::CONTAINER_LOOT,
                version: 1,
            })
    }

    pub fn register_pools(
        self,
        reg: &mut Registry<'_>,
        callback: LootPools,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ContainerLootV1, register_pools))
            .ok_or(RegistrationError::InvalidDefinition)?;
        if !std::ptr::fn_addr_eq(*POOLS.get_or_init(|| callback), callback) {
            return Err(RegistrationError::InvalidDefinition);
        }
        RegistrationError::from_code(unsafe { ((*table).register_pools)(reg.reg, supply_pools) })
    }

    pub fn generate(
        self,
        world: World<'_>,
        player: &Player<'_>,
        table: &str,
        seed: i64,
        pos: Pos,
        size: usize,
    ) -> Option<Vec<Option<Vec<u8>>>> {
        if !(1..=54).contains(&size) || table.is_empty() || table.len() > 256 {
            return None;
        }
        let mut out = Output {
            slots: vec![None; size],
            valid: true,
        };
        let sink = abi::Sink {
            ctx: std::ptr::from_mut(&mut out).cast(),
            put: collect,
        };
        // SAFETY: all handles and output are live for this synchronous call.
        let ok = unsafe {
            ((*self.0.ptr).generate)(
                world.raw(),
                player.raw,
                abi::Str::from(table),
                seed,
                pos,
                size,
                sink,
            )
        };
        (ok && out.valid).then_some(out.slots)
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn pools_are_appended() {
    assert_eq!(
        std::mem::offset_of!(abi::ContainerLootV1, register_pools),
        16
    );
    assert_eq!(std::mem::size_of::<abi::ContainerLootV1>(), 24);
}
