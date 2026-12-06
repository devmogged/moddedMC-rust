//! The server's merged datapack files, for mods that load their own data such as recipe types.

use crate::{InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi};

pub use abi::{
    MAX_RESOURCE_BYTES, MAX_RESOURCE_PACK_ID_BYTES, MAX_RESOURCE_STACK_BYTES,
    MAX_RESOURCE_STACK_ENTRIES,
};

/// One file in an ordered datapack resource stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceEntry {
    pub pack_id: String,
    pub bytes: Vec<u8>,
}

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
    assert_eq!(std::mem::offset_of!(abi::ResourcesV1, read_stack), 40);
    assert_eq!(
        std::mem::offset_of!(abi::ResourcesV1, disable_pack_item),
        48
    );
    assert_eq!(
        std::mem::offset_of!(abi::ResourcesV1, disable_pack_resource),
        56
    );
    assert_eq!(
        std::mem::offset_of!(abi::ResourcesV1, packaged_mod_present),
        64
    );
    assert_eq!(std::mem::size_of::<abi::ResourcesV1>(), 72);
}

#[cfg(test)]
#[test]
fn pack_resource_prefix_cannot_call_packaged_mod_presence() {
    let old = Resources(InterfacePrefix {
        ptr: std::ptr::null(),
        size: std::mem::offset_of!(abi::ResourcesV1, packaged_mod_present),
    });
    assert!(old.require_packaged_mod_presence().is_err());
    assert!(old.packaged_mod_present("test").is_none());
}

#[cfg(test)]
#[test]
fn old_resource_prefix_cannot_call_appended_stack_operation() {
    // No pointer may be dereferenced: the older table ends before the new field.
    let old = Resources(InterfacePrefix {
        ptr: std::ptr::null(),
        size: std::mem::offset_of!(abi::ResourcesV1, read_stack),
    });
    assert!(old.require_resource_stack().is_err());
    assert!(old.read_stack("test:maps/sample.json", 1).is_none());
}

#[cfg(test)]
#[test]
fn resource_stack_prefix_cannot_call_pack_item_filter() {
    let old = Resources(InterfacePrefix {
        ptr: std::ptr::null(),
        size: std::mem::offset_of!(abi::ResourcesV1, disable_pack_item),
    });
    assert!(old.require_pack_item_filter().is_err());
}

unsafe extern "C" fn id(ctx: *mut std::ffi::c_void, _key: u64, value: abi::Str) {
    // SAFETY: ctx is the Vec the caller passed with this sink, and value is live until we return.
    let ids = unsafe { &mut *ctx.cast::<Vec<String>>() };
    // SAFETY: the host keeps value live until this sink returns.
    if let Ok(id) = std::str::from_utf8(unsafe { value.bytes() }) {
        ids.push(id.to_owned());
    }
}

#[derive(Default)]
struct StackSink {
    entries: Vec<ResourceEntry>,
    next: u64,
    valid: bool,
}

unsafe extern "C" fn stack_entry(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the caller passes a live StackSink and the host borrows bytes for this call.
    let sink = unsafe { &mut *ctx.cast::<StackSink>() };
    if !sink.valid || key != sink.next {
        sink.valid = false;
        return;
    }
    // SAFETY: the host keeps the bytes live until the sink returns.
    let bytes = unsafe { value.bytes() };
    if key.is_multiple_of(2) {
        let Ok(pack_id) = std::str::from_utf8(bytes) else {
            sink.valid = false;
            return;
        };
        sink.entries.push(ResourceEntry {
            pack_id: pack_id.to_owned(),
            bytes: Vec::new(),
        });
    } else if let Some(entry) = sink.entries.last_mut() {
        entry.bytes.extend_from_slice(bytes);
    } else {
        sink.valid = false;
        return;
    }
    sink.next += 1;
}

impl Resources {
    pub fn require_pack_resource_filter(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                disable_pack_resource
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:resources.disable_pack_resource",
                version: 1,
            })
    }

    /// Exclude a file in this mod's packaged datapack using `namespace:directory/path.json`.
    pub fn disable_pack_resource(
        self,
        reg: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(
                abi::ResourcesV1,
                disable_pack_resource
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the append-only field is present and both arguments are borrowed for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).disable_pack_resource).read())(reg.reg, abi::Str::from(id))
        })
    }

    pub fn require_packaged_mod_presence(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ResourcesV1, packaged_mod_present))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::RESOURCES,
                version: 1,
            })
    }

    /// Check the manifests discovered at startup, independent of registration order.
    pub fn packaged_mod_present(self, id: &str) -> Option<bool> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ResourcesV1, packaged_mod_present))?;
        // SAFETY: the size check covers the callback and the ID is borrowed synchronously.
        Some(unsafe { ((&raw const (*table).packaged_mod_present).read())(abi::Str::from(id)) })
    }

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

    /// Require the appended ordered resource stack operation at mod startup.
    pub fn require_resource_stack(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ResourcesV1, read_stack))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::RESOURCES,
                version: 1,
            })
    }

    /// All contributing files, lowest priority first, for a generation
    /// obtained from `generation()`. Returns None for missing/invalid IDs,
    /// stale generations, unsupported hosts or exceeded bounds. Cache parsed
    /// data only while the generation is unchanged; files are read from disk.
    pub fn read_stack(self, id: &str, generation: u64) -> Option<Vec<ResourceEntry>> {
        let table = self
            .0
            .upto(std::mem::offset_of!(abi::ResourcesV1, read_stack))?;
        let mut data = StackSink {
            valid: true,
            ..Default::default()
        };
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: stack_entry,
        };
        // SAFETY: the table includes the field; id and sink are live for this call.
        let ok = unsafe { ((*table).read_stack)(abi::Str::new(id.as_bytes()), generation, sink) };
        (ok && data.valid && data.next.is_multiple_of(2) && !data.entries.is_empty())
            .then_some(data.entries)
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
