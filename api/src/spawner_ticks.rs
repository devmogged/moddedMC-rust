//! Observe the server tick of an ordinary block spawner.

use std::sync::OnceLock;

use crate::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World},
    guard, require_interface,
};

type Observer = fn(World<'_>, Pos);
static OBSERVER: OnceLock<Observer> = OnceLock::new();

#[derive(Clone, Copy)]
pub struct SpawnerTicks(&'static abi::SpawnerTicksV1);

pub fn require() -> Result<SpawnerTicks, InterfaceUnavailable> {
    // SAFETY: this is the published spawner tick interface.
    let table = unsafe { require_interface(abi::SPAWNER_TICKS, 1) }?;
    content::require()?;
    Ok(SpawnerTicks(table))
}

unsafe extern "C" fn tick(raw: abi::WorldRef, pos: Pos) {
    guard("spawner tick", (), || {
        if let (Some(world), Some(observer)) = (World::borrowed(raw), OBSERVER.get()) {
            observer(world, pos);
        }
    });
}

impl SpawnerTicks {
    /// Subscribe once per mod. Called synchronously before ordinary spawner
    /// logic; callbacks may run concurrently for different spawners.
    pub fn subscribe(
        self,
        reg: &mut Registry<'_>,
        observer: Observer,
    ) -> Result<(), RegistrationError> {
        OBSERVER
            .set(observer)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration is live for this call; the mod stays loaded.
        RegistrationError::from_code(unsafe { (self.0.subscribe)(reg.reg, tick) })
    }
}
