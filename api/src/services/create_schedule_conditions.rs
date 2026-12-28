//! Add-on train schedule wait conditions. Create owns the train and timetable.
use crate::{InterfaceUnavailable, abi, services};

pub const NAME: &str = "create:schedule_conditions";
pub const VERSION: u32 = 1;
pub const INVALID: u8 = 0;
pub const WAITING: u8 = 1;
pub const READY: u8 = 2;
pub const MAX_SETTINGS_BYTES: usize = 1024;
pub const MAX_CONTEXT_BYTES: usize = 1024;
pub const MAX_STATUS_BYTES: usize = 256;

#[repr(C)]
pub struct Context {
    pub size: usize,
    /// Provider-defined UTF-8 configuration and persistent wait context.
    pub settings: abi::Str,
    pub saved: abi::Str,
    /// One authoritative stored-FE observation per available carriage.
    /// No duplicate controller/member or visual entity identities.
    pub energy: *const i64,
    pub carriage_count: usize,
}

/// Optional v1 suffix. The station and train can be in different chunks.
#[repr(C)]
pub struct StationContext {
    pub base: Context,
    /// -1 for no station or unavailable world, 0 for inactive, 1 for ticking.
    pub ticking: i8,
}

/// Read the station observation from a borrowed evaluation context.
///
/// # Safety
/// The pointer must be null or a valid context of the advertised size for this call.
pub unsafe fn station_ticking(context: *const Context) -> Option<bool> {
    // SAFETY: the caller guarantees a live prefix. Check its size before reading the suffix.
    if unsafe { context.as_ref() }?.size < std::mem::size_of::<StationContext>() {
        return None;
    }
    // SAFETY: the advertised prefix extends through the station activity byte.
    match unsafe { (*context.cast::<StationContext>()).ticking } {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

pub type Validate = unsafe extern "C" fn(abi::Str) -> bool;
/// Return INVALID, WAITING or READY. Emit replacement context (key 0) and
/// human-readable waiting status (key 1). Both are UTF-8, copied immediately.
/// Omitted keys retain their previous values. INVALID discards all outputs.
/// Callbacks must not mutate or reenter Create, retain pointers, or unwind.
pub type Evaluate = unsafe extern "C" fn(*const Context, abi::Sink) -> u8;

#[repr(C)]
pub struct Table {
    pub size: usize,
    pub register:
        unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, abi::Str, Validate, Evaluate) -> bool,
}

/// Providers advertising this suffix also supply the station context on evaluation.
#[repr(C)]
pub struct StationTable {
    pub base: Table,
    pub context_size: usize,
}

/// Optional v1 suffix for released, provider-owned extra schedule instruction kinds.
/// No external callback runs inside the train mutation or wireless network.
#[repr(C)]
pub struct InstructionTable {
    pub base: StationTable,
    pub enable: unsafe extern "C" fn(abi::Str) -> bool,
}

#[derive(Clone, Copy)]
pub struct Conditions(&'static Table);

pub fn require() -> Result<Conditions, InterfaceUnavailable> {
    // SAFETY: NAME and VERSION identify the immutable C table.
    unsafe { services::require(NAME, VERSION) }.map(Conditions)
}

/// Require station activity observations before registering a dependent condition.
pub fn require_station() -> Result<Conditions, InterfaceUnavailable> {
    // SAFETY: the size-prefixed extension shares the original v1 registration prefix.
    let table = unsafe { services::require::<StationTable>(NAME, VERSION)? };
    if table.context_size < std::mem::size_of::<StationContext>() {
        return Err(InterfaceUnavailable {
            name: NAME,
            version: VERSION,
        });
    }
    Ok(Conditions(&table.base))
}

impl Conditions {
    /// Enable one of the provider's implemented release instruction types.
    /// Old providers and unknown IDs refuse without changing the condition prefix.
    pub fn enable_instruction(self, id: &str) -> bool {
        if self.0.size < std::mem::size_of::<InstructionTable>() {
            return false;
        }
        // SAFETY: the immutable provider advertises the complete suffix.
        let table = unsafe { &*(std::ptr::from_ref(self.0).cast::<InstructionTable>()) };
        // SAFETY: the registration argument is borrowed for this synchronous call.
        unsafe { (table.enable)(id.into()) }
    }

    /// Register a unique namespaced condition, display label, item icon ID
    /// and valid default settings during mod registration.
    pub fn register(
        self,
        id: &str,
        label: &str,
        icon: &str,
        defaults: &str,
        validate: Validate,
        evaluate: Evaluate,
    ) -> bool {
        // SAFETY: strings live throughout this call; callbacks are static.
        unsafe {
            (self.0.register)(
                id.into(),
                label.into(),
                icon.into(),
                defaults.into(),
                validate,
                evaluate,
            )
        }
    }
}

#[test]
fn station_suffix_preserves_old_context_and_distinguishes_inactive() {
    use std::mem::{offset_of, size_of};
    assert_eq!(size_of::<Table>(), 16);
    assert_eq!(offset_of!(StationTable, context_size), 16);
    assert_eq!(size_of::<StationTable>(), 24);
    assert_eq!(offset_of!(InstructionTable, enable), 24);
    assert_eq!(size_of::<InstructionTable>(), 32);
    assert_eq!(size_of::<Context>(), 56);
    assert_eq!(offset_of!(StationContext, ticking), 56);
    assert_eq!(size_of::<StationContext>(), 64);
    let mut ctx = StationContext {
        base: Context {
            size: size_of::<Context>(),
            settings: "".into(),
            saved: "".into(),
            energy: std::ptr::NonNull::dangling().as_ptr(),
            carriage_count: 0,
        },
        ticking: 1,
    };
    // SAFETY: each pointer borrows the whole fixture, with a prefix no larger than its allocation.
    unsafe {
        assert_eq!(station_ticking((&raw const ctx).cast()), None);
        ctx.base.size = size_of::<StationContext>();
        assert_eq!(station_ticking((&raw const ctx).cast()), Some(true));
        ctx.ticking = 0;
        assert_eq!(station_ticking((&raw const ctx).cast()), Some(false));
        ctx.ticking = -1;
        assert_eq!(station_ticking((&raw const ctx).cast()), None);
    }
}
