//! Propose conversion of an untouched deferred-loot container before it opens.
use std::{panic::catch_unwind, sync::OnceLock};

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
};

#[derive(Clone, Copy)]
pub struct Conversion(InterfacePrefix<abi::ContainerConversionV1>);

pub struct Candidate<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    /// Complete named-root Java NBT of the source.
    pub nbt: &'a [u8],
}

pub enum Decision {
    Pass,
    Defer,
    Convert { state: u32, nbt: Vec<u8> },
}

type Propose = fn(Candidate<'_>) -> Decision;
static PROPOSE: OnceLock<Propose> = OnceLock::new();
static POPULATED_JOB: OnceLock<Propose> = OnceLock::new();

pub fn require() -> Result<Conversion, InterfaceUnavailable> {
    // SAFETY: this is the published table for container_conversion v1.
    unsafe {
        InterfacePrefix::require(
            abi::CONTAINER_CONVERSION,
            1,
            std::mem::offset_of!(abi::ContainerConversionV1, extended_families),
        )
    }
    .map(Conversion)
}

impl Conversion {
    /// Requires the extended native conversion family fence.
    pub fn require_extended(self) -> Result<Self, InterfaceUnavailable> {
        let api = self.0.upto(std::mem::offset_of!(
            abi::ContainerConversionV1,
            extended_families
        ));
        // SAFETY: a present field belongs to the checked table.
        if api.is_some_and(|api| unsafe { ((&raw const (*api).extended_families).read())() }) {
            Ok(self)
        } else {
            Err(InterfaceUnavailable {
                name: "moddedmc:container_conversion.extended_families",
                version: 1,
            })
        }
    }

    pub fn register(
        self,
        registry: &mut Registry<'_>,
        propose: Propose,
    ) -> Result<(), RegistrationError> {
        Self::register_with(
            registry,
            propose,
            // SAFETY: register is present in the original checked prefix.
            unsafe { (&raw const (*self.0.ptr).register).read() },
        )
    }

    /// Register conversions independent of the world's border. Readiness still
    /// requires all chunks in the 5-by-5 neighborhood to be loaded.
    pub fn register_ignoring_world_border(
        self,
        registry: &mut Registry<'_>,
        propose: Propose,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::ContainerConversionV1,
                register_ignoring_world_border
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        Self::register_with(
            registry,
            propose,
            // SAFETY: the size check covers this appended field.
            unsafe { (&raw const (*api).register_ignoring_world_border).read() },
        )
    }

    /// Retry deferred container proposals in loaded ticking chunks.
    /// A radius of zero selects the source chunk. None selects the dimension.
    pub fn queue_loaded(self, world: World<'_>, center: Pos, radius: Option<i32>) -> Option<u32> {
        let api = self.0.upto(std::mem::offset_of!(
            abi::ContainerConversionV1,
            queue_loaded
        ))?;
        // SAFETY: the appended field is size checked and the world is borrowed.
        let queued = unsafe {
            ((&raw const (*api).queue_loaded).read())(world.raw(), center, radius.unwrap_or(-1))
        };
        u32::try_from(queued).ok()
    }

    /// Convert an inclusive area of loaded cells or all loaded cells in a dimension.
    pub fn convert_populated(
        self,
        world: World<'_>,
        owner: &str,
        bounds: Option<[Pos; 2]>,
        propose: Propose,
    ) -> Option<u32> {
        // The synchronous callback can run repeatedly but may not escape this call.
        POPULATED.with(|slot| {
            if slot.get().is_some() {
                return None;
            }
            let api = self.0.upto(std::mem::offset_of!(
                abi::ContainerConversionV1,
                convert_populated
            ))?;
            let reset = PopulatedCallback(slot);
            slot.set(Some(propose));
            let bounds = bounds.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
            // SAFETY: the method is size checked, and the caller borrows all arguments.
            let result = unsafe {
                ((&raw const (*api).convert_populated).read())(
                    world.raw(),
                    abi::Str::from(owner),
                    bounds,
                    populated_proposal,
                )
            };
            drop(reset);
            u32::try_from(result).ok()
        })
    }

    /// Queue one job over saved or loaded chunks, with at most one job active.
    /// The planner must be valid throughout the process and accepts borrowed input only.
    pub fn queue_populated(
        self,
        world: World<'_>,
        owner: &str,
        bounds: Option<[Pos; 2]>,
        propose: Propose,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::ContainerConversionV1,
            queue_populated
        )) else {
            return false;
        };
        let installed = *POPULATED_JOB.get_or_init(|| propose);
        if !std::ptr::fn_addr_eq(installed, propose) {
            return false;
        }
        let bounds = bounds.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
        // SAFETY: the table is size checked. The host copies bounds and owner
        // before returning, and the program owns the callback for its lifetime.
        unsafe {
            ((&raw const (*api).queue_populated).read())(
                world.raw(),
                abi::Str::from(owner),
                bounds,
                populated_job_proposal,
            )
        }
    }

    fn register_with(
        registry: &mut Registry<'_>,
        propose: Propose,
        register: unsafe extern "C" fn(abi::Reg, abi::ContainerConversionFn) -> i32,
    ) -> Result<(), RegistrationError> {
        PROPOSE
            .set(propose)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the registration handle is borrowed for this call.
        RegistrationError::from_code(unsafe { register(registry.reg, proposal) })
    }
}

thread_local! {
    static POPULATED: std::cell::Cell<Option<Propose>> = const { std::cell::Cell::new(None) };
}

struct PopulatedCallback<'a>(&'a std::cell::Cell<Option<Propose>>);

impl Drop for PopulatedCallback<'_> {
    fn drop(&mut self) {
        self.0.set(None);
    }
}

unsafe extern "C" fn populated_job_proposal(
    candidate: *const abi::ConversionCandidate,
    out: abi::Sink,
) -> i32 {
    // SAFETY: the host supplies borrowed descriptors for each invocation.
    unsafe { dispatch_proposal(candidate, out, POPULATED_JOB.get().copied()) }
}

unsafe extern "C" fn populated_proposal(
    candidate: *const abi::ConversionCandidate,
    out: abi::Sink,
) -> i32 {
    // SAFETY: the same callback borrowing contract applies as for the deferred proposal.
    unsafe { dispatch_proposal(candidate, out, POPULATED.get()) }
}

unsafe extern "C" fn proposal(candidate: *const abi::ConversionCandidate, out: abi::Sink) -> i32 {
    // SAFETY: the host supplies the borrowed ABI descriptors for the duration of this call.
    unsafe { dispatch_proposal(candidate, out, PROPOSE.get().copied()) }
}

unsafe fn dispatch_proposal(
    candidate: *const abi::ConversionCandidate,
    out: abi::Sink,
    propose: Option<Propose>,
) -> i32 {
    // SAFETY: the host borrows the candidate, its handles and its NBT for this call.
    let Some(candidate) = (unsafe { candidate.as_ref() }) else {
        return abi::CONVERSION_PASS;
    };
    let (Some(world), Some(propose)) = (World::borrowed(candidate.world), propose) else {
        return abi::CONVERSION_PASS;
    };
    if !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&candidate.nbt.len) {
        return abi::CONVERSION_PASS;
    }
    // SAFETY: the length is bounded and the bytes live until the callback returns.
    let nbt = unsafe { candidate.nbt.bytes() };
    match catch_unwind(|| {
        propose(Candidate {
            world,
            position: candidate.position,
            state: candidate.state,
            nbt,
        })
    }) {
        Ok(Decision::Pass) => abi::CONVERSION_PASS,
        Ok(Decision::Convert { state, nbt })
            if (1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&nbt.len()) =>
        {
            // SAFETY: the sink copies the bytes synchronously before they drop.
            unsafe { (out.put)(out.ctx, u64::from(state), abi::Str::new(&nbt)) };
            abi::CONVERSION_REPLACE
        }
        _ => abi::CONVERSION_DEFER,
    }
}
