//! Small Ships dockyard factories published by native add-ons.

use crate::{InterfacePrefix, RegistrationError, Registry, abi, services};

const VERSION: u32 = 1;
const MAX_GEOMETRY_BYTES: usize = 8192;

#[repr(C)]
pub struct FactoryV1 {
    pub size: usize,
    /// Provide one UTF-8 JSON geometry object at sink index zero for the given
    /// wood name. This is a pure synchronous callback, used before payment.
    pub geometry: unsafe extern "C" fn(abi::Str, abi::Sink) -> bool,
}

impl FactoryV1 {
    pub const fn new(geometry: unsafe extern "C" fn(abi::Str, abi::Sink) -> bool) -> Self {
        Self {
            size: size_of::<Self>(),
            geometry,
        }
    }
}

fn name(id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':')?;
    Some(format!("{namespace}:smallships_factory/{path}"))
}

/// Publish during the add-on's registration. The ship ID must use its namespace.
pub fn publish(
    registry: &mut Registry<'_>,
    id: &str,
    factory: &'static FactoryV1,
) -> Result<(), RegistrationError> {
    let name = name(id).ok_or(RegistrationError::InvalidDefinition)?;
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: FactoryV1 is a static, immutable C table with a byte-size header.
    unsafe {
        services.publish(
            registry,
            &name,
            VERSION,
            (factory as *const FactoryV1).cast(),
        )
    }
}

/// Ask the add-on for the geometry of the selected wood.
pub fn geometry(id: &str, wood: &str) -> Option<Vec<u8>> {
    let name = name(id)?;
    // SAFETY: this namespace path is reserved for the v1 factory table.
    let table =
        unsafe { InterfacePrefix::<FactoryV1>::lookup(&name, VERSION, size_of::<FactoryV1>()) }?;
    // SAFETY: the size check covers the complete process-lifetime table.
    call(unsafe { &*table.ptr }, wood)
}

fn call(table: &FactoryV1, wood: &str) -> Option<Vec<u8>> {
    let mut output = Some(Vec::<u8>::new());
    let sink = abi::Sink {
        ctx: (&raw mut output).cast(),
        put: copy_geometry,
    };
    // SAFETY: the wood and sink context are valid until the synchronous callback returns.
    if unsafe { (table.geometry)(abi::Str::from(wood), sink) } {
        output.filter(|bytes| !bytes.is_empty())
    } else {
        None
    }
}

unsafe extern "C" fn copy_geometry(context: *mut std::ffi::c_void, index: u64, bytes: abi::Str) {
    // SAFETY: call owns the output and lends it to the callback synchronously.
    let out = unsafe { &mut *context.cast::<Option<Vec<u8>>>() };
    if index != 0
        || bytes.ptr.is_null()
        || !(1..=MAX_GEOMETRY_BYTES).contains(&bytes.len)
        || out.as_ref().is_none_or(|value| !value.is_empty())
    {
        *out = None;
        return;
    }
    // SAFETY: the factory lends these bounded bytes to the sink.
    *out = Some(unsafe { bytes.bytes() }.to_vec());
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn factory(wood: abi::Str, out: abi::Sink) -> bool {
        // SAFETY: the caller provides live test wood and a synchronous sink.
        let wood = unsafe { wood.str() };
        // SAFETY: the emitted bytes are static and the sink is borrowed for the call.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(b"{}")) };
        if wood == "oak" {
            return true;
        }
        // SAFETY: the test intentionally checks rejection of a second emission.
        unsafe { (out.put)(out.ctx, 0, abi::Str::new(b"{}")) };
        true
    }

    #[test]
    fn factory_copies_one_output_and_rejects_duplicate_writes() {
        let table = FactoryV1::new(factory);
        assert_eq!(call(&table, "oak").as_deref(), Some(b"{}".as_slice()));
        assert!(call(&table, "spruce").is_none());
        assert_eq!(
            name("demo:a/b").as_deref(),
            Some("demo:smallships_factory/a/b")
        );
    }
}
