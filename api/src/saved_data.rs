//! Save-global, per-world mod data. The host persists this through the normal world-save
//! lifecycle, separate from loaded chunks and block entities.

use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi, content::World,
};

#[derive(Clone, Copy)]
pub struct SavedData(InterfacePrefix<abi::SavedDataV1Transfer>);

#[derive(Clone, Copy)]
pub struct CheckedSavedData(pub(crate) &'static abi::CheckedSavedDataV1);

pub fn require_checked() -> Result<CheckedSavedData, InterfaceUnavailable> {
    // SAFETY: the host publishes the entire checked saved-data v1 table.
    unsafe { crate::require_interface(abi::CHECKED_SAVED_DATA, 1) }.map(CheckedSavedData)
}

impl CheckedSavedData {
    /// Replace the in-memory record only if its current bytes match the expected image.
    pub fn write(self, world: World<'_>, edit: crate::block_output::ArchiveEdit<'_>) -> bool {
        let edit = crate::block_output::raw_archive(edit);
        // SAFETY: the descriptor and its borrowed images live through the call.
        unsafe { (self.0.write)(world.raw(), &raw const edit) }
    }
}

/// Flush the current nonempty image of a registered record without replacing it.
/// A later spend must still compare this exact preimage in its own transaction.
/// Missing extension, stale image, or another pending owner returns false.
pub fn flush_funded(world: World<'_>, key: Key, expected: &[u8]) -> bool {
    // SAFETY: lookup checks the complete optional tail, not just the v1 prefix.
    let Ok(api) = (unsafe {
        crate::require_interface::<abi::CheckedSavedDataV1Flush>(abi::CHECKED_SAVED_DATA, 1)
    }) else {
        return false;
    };
    // SAFETY: the world and expected bytes are borrowed only for this call.
    unsafe { (api.flush_funded)(world.raw(), key.0, abi::Str::new(expected)) }
}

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
