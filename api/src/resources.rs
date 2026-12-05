//! The server's merged datapack files, for mods that load their own data such as recipe types.

use crate::{InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi};

pub use abi::MAX_RESOURCE_BYTES;

#[derive(Clone, Copy)]
pub struct Resources(InterfacePrefix<abi::ResourcesV1>);

pub fn require() -> Result<Resources, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:resources v1.
    unsafe {
        InterfacePrefix::require(
            abi::RESOURCES,
            1,
            std::mem::offset_of!(abi::ResourcesV1, disable_structure_set),
        )
    }
    .map(Resources)
}

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn structure_switch_is_appended() {
    assert_eq!(
        std::mem::offset_of!(abi::ResourcesV1, disable_structure_set),
        32
    );
    assert_eq!(
        std::mem::offset_of!(abi::ResourcesV1, disable_pack_item),
        40
    );
    assert_eq!(std::mem::size_of::<abi::ResourcesV1>(), 48);
}

unsafe extern "C" fn id(ctx: *mut std::ffi::c_void, _key: u64, value: abi::Str) {
    // SAFETY: ctx is the Vec the caller passed with this sink, and value is live until we return.
    let ids = unsafe { &mut *ctx.cast::<Vec<String>>() };
    // SAFETY: the host keeps value live until this sink returns.
    if let Ok(id) = std::str::from_utf8(unsafe { value.bytes() }) {
        ids.push(id.to_owned());
    }
}

impl Resources {
    pub fn require_pack_item_filter(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ResourcesV1, disable_pack_item))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::RESOURCES,
                version: 1,
            })
    }

    /// Register a startup exclusion in this mod's own packaged datapack only.
    pub fn disable_pack_item(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ResourcesV1, disable_pack_item))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: table size checked, registration and id are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((*table).disable_pack_item)(reg.reg, abi::Str::new(id.as_bytes()))
        })
    }

    /// Vanilla `ResourceManager.listResources`: the sorted `namespace:directory/...` ids of every
    /// file under `data/<namespace>/<directory>/`. `None` before datapacks load.
    pub fn list(self, directory: &str) -> Option<Vec<String>> {
        let mut ids = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut ids).cast(),
            put: id,
        };
        // SAFETY: the directory is borrowed for the call and the sink fills the local Vec.
        unsafe { ((*self.0.ptr).list)(abi::Str::new(directory.as_bytes()), sink) }.then_some(ids)
    }

    /// The highest-priority pack's bytes for a `list` id.
    pub fn read(self, id: &str) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the id is borrowed for the call and the sink fills the local Vec.
        unsafe { ((*self.0.ptr).read)(abi::Str::new(id.as_bytes()), sink) }.then_some(data)
    }

    /// 0 before datapacks load, then a new value after every load, `/reload` included.
    pub fn generation(self) -> u64 {
        // SAFETY: the table is live for the program.
        unsafe { ((*self.0.ptr).generation)() }
    }

    pub fn require_structure_switch(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                disable_structure_set
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::RESOURCES,
                version: 1,
            })
    }

    /// Register a startup exclusion; the structure itself remains in the registry.
    pub fn disable_structure_set(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                disable_structure_set
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: table size checked, registration and id are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((*table).disable_structure_set)(reg.reg, abi::Str::new(id.as_bytes()))
        })
    }
}
