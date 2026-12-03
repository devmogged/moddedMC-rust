//! Save-global, per-world mod data. The host persists this through the normal world-save
//! lifecycle, separate from loaded chunks and block entities.

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, content::World,
};

#[derive(Clone, Copy)]
pub struct SavedData(InterfacePrefix<abi::SavedDataV1Transfer>);

/// Opaque runtime key, obtained during a successful mod registration. Re-register after restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key(pub(crate) u64);

pub fn require() -> Result<SavedData, InterfaceUnavailable> {
    // SAFETY: the extension has the published v1 table at offset zero.
    unsafe { InterfacePrefix::require(abi::SAVED_DATA, 1, size_of::<abi::SavedDataV1>()) }
        .map(SavedData)
}

impl SavedData {
    fn base(self) -> &'static abi::SavedDataV1 {
        // SAFETY: require checked the whole base prefix; it lives for the process.
        unsafe { &*self.0.ptr.cast::<abi::SavedDataV1>() }
    }

    fn commit_callback(self) -> Option<unsafe extern "C" fn(abi::WorldRef, u64, abi::Str) -> bool> {
        let ptr = self
            .0
            .upto(std::mem::offset_of!(abi::SavedDataV1Commit, commit))?;
        // SAFETY: the host's advertised size includes the appended callback.
        Some(unsafe { (&raw const (*ptr).base.commit).read() })
    }

    /// Reserve a mod-local key at registration time, before world ticks.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        name: &str,
    ) -> Result<Key, RegistrationError> {
        let mut key = 0u64;
        // SAFETY: the registration handle, name and output are live for this call.
        let result =
            unsafe { (self.base().register_key)(registry.reg, abi::Str::from(name), &raw mut key) };
        RegistrationError::from_code(result)?;
        if key == 0 {
            return Err(RegistrationError::InvalidDefinition);
        }
        Ok(Key(key))
    }

    /// Read the value from this world's save, or None if it has never been written.
    /// Call only with a borrowed world from an active callback, not during Mod::start.
    pub fn read(self, world: &World<'_>, key: Key) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut bytes).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the world and sink are borrowed for the call.
        unsafe { (self.base().read)(world.raw(), key.0, sink) }.then_some(bytes)
    }

    /// Replace this save's value in memory. The host persists it on save or shutdown.
    /// Empty bytes are a valid (present) value.
    pub fn write(self, world: &World<'_>, key: Key, data: &[u8]) -> bool {
        // SAFETY: world and bytes are borrowed only during this call.
        unsafe { (self.base().write)(world.raw(), key.0, abi::Str::new(data)) }
    }

    /// Exchange two distinct registered records in one durable journal decision.
    /// Both must already be committed and exactly match their expected bytes.
    /// The mod accounts for items in its opaque inventory and archive formats.
    /// Do not separately write either replacement. None means an older host.
    pub fn compare_transfer(
        self,
        world: &World<'_>,
        source: (Key, &[u8], &[u8]),
        destination: (Key, &[u8], &[u8]),
    ) -> Option<bool> {
        let ptr = self.0.upto(std::mem::offset_of!(
            abi::SavedDataV1Transfer,
            compare_transfer
        ))?;
        // SAFETY: the advertised table includes this field; both images and world
        // remain borrowed for the synchronous call.
        Some(unsafe {
            let compare = (&raw const (*ptr).compare_transfer).read();
            compare(
                world.raw(),
                source.0.0,
                abi::Str::new(source.1),
                abi::Str::new(source.2),
                destination.0.0,
                abi::Str::new(destination.1),
                abi::Str::new(destination.2),
            )
        })
    }

    /// Replace the value and synchronously persist the save snapshot.
    /// None on an older host; Some(false) if the replacement could not be committed.
    /// This does not persist chunk entities or player inventories.
    pub fn commit(self, world: &World<'_>, key: Key, data: &[u8]) -> Option<bool> {
        let commit = self.commit_callback()?;
        // SAFETY: the checked extension borrows the world and bytes for this call.
        Some(unsafe { commit(world.raw(), key.0, abi::Str::new(data)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn register(_: abi::Reg, _: abi::Str, _: *mut u64) -> i32 {
        abi::code::OK
    }
    unsafe extern "C" fn read(_: abi::WorldRef, _: u64, _: abi::Sink) -> bool {
        false
    }
    unsafe extern "C" fn write(_: abi::WorldRef, _: u64, _: abi::Str) -> bool {
        false
    }
    unsafe extern "C" fn commit(_: abi::WorldRef, key: u64, _: abi::Str) -> bool {
        key == 42
    }
    static OLD: abi::SavedDataV1 = abi::SavedDataV1 {
        size: size_of::<abi::SavedDataV1>(),
        register_key: register,
        read,
        write,
    };
    static NEW: abi::SavedDataV1Commit = abi::SavedDataV1Commit {
        base: abi::SavedDataV1 {
            size: size_of::<abi::SavedDataV1Commit>(),
            register_key: register,
            read,
            write,
        },
        commit,
    };

    #[test]
    fn old_host_has_no_commit_callback() {
        let saved = SavedData(InterfacePrefix {
            ptr: (&raw const OLD).cast(),
            size: OLD.size,
        });
        assert_eq!(saved.base().size, OLD.size);
        assert!(saved.commit_callback().is_none());
    }

    #[test]
    fn extended_host_exposes_commit_callback() {
        let saved = SavedData(InterfacePrefix {
            ptr: (&raw const NEW).cast(),
            size: NEW.base.size,
        });
        let commit = saved.commit_callback().expect("extended table");
        // SAFETY: the test callback ignores the world and value.
        assert!(unsafe { commit(std::ptr::null(), 42, abi::Str::new(&[])) });
        // SAFETY: the test callback ignores the world and value.
        assert!(!unsafe { commit(std::ptr::null(), 0, abi::Str::new(&[])) });
    }
}
