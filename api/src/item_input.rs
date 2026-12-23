//! Let hoppers and droppers offer items to a mod-owned block, and hoppers extract them.

use std::{panic::catch_unwind, sync::OnceLock};

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
};

#[derive(Clone, Copy)]
pub struct ItemInput(InterfacePrefix<abi::ItemInputV1>);

pub struct Offer<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    pub face: u8,
    /// One item in saved stack NBT.
    pub stack: &'a [u8],
    pub simulate: bool,
}

pub struct HopperTransfer<'a> {
    pub world: World<'a>,
    /// Native hopper, or native dropper for a push into the content block.
    pub hopper: Pos,
    pub hopper_state: u32,
    pub hopper_slot: u32,
    pub expected: &'a [u8],
    pub item: &'a [u8],
    pub position: Pos,
    pub state: u32,
    pub face: u8,
    pub output_slot: Option<u32>,
}

impl<'a> HopperTransfer<'a> {
    /// Reuse an endpoint's normal offer and take checks for a one-item transfer.
    /// The selected handler must settle both sides when given `Some(request)`.
    /// Ordinary calls and simulations pass `None` to the same handlers.
    pub fn dispatch(
        self,
        receive: impl FnOnce(Offer<'a>, Option<&Self>) -> u32,
        extract: impl FnOnce(Take<'a>, Option<&Self>) -> Option<Vec<u8>>,
    ) -> bool {
        if let Some(slot) = self.output_slot {
            extract(
                Take {
                    world: self.world,
                    position: self.position,
                    state: self.state,
                    face: self.face,
                    slot,
                    expected: Some(self.item),
                },
                Some(&self),
            )
            .is_some()
        } else {
            receive(
                Offer {
                    world: self.world,
                    position: self.position,
                    state: self.state,
                    face: self.face,
                    stack: self.item,
                    simulate: false,
                },
                Some(&self),
            ) == 1
        }
    }
}

type Transfer = fn(HopperTransfer<'_>) -> bool;
static HOPPER_TRANSFER: OnceLock<Transfer> = OnceLock::new();

unsafe extern "C" fn hopper_transfer(
    world: abi::WorldRef,
    raw: *const abi::HopperTransfer,
) -> bool {
    crate::guard("hopper transfer", false, || {
        // SAFETY: the host borrows the descriptor and stack bytes for the call.
        let (Some(world), Some(raw), Some(callback)) = (
            World::borrowed(world),
            unsafe { raw.as_ref() },
            HOPPER_TRANSFER.get(),
        ) else {
            return false;
        };
        callback(HopperTransfer {
            world,
            hopper: raw.hopper,
            hopper_state: raw.hopper_state,
            hopper_slot: raw.hopper_slot,
            // SAFETY: the host lends the descriptor's bytes through this callback.
            expected: unsafe { raw.expected.bytes() },
            // SAFETY: the host lends the descriptor's bytes through this callback.
            item: unsafe { raw.item.bytes() },
            position: raw.position,
            state: raw.state,
            face: raw.face,
            output_slot: u32::try_from(raw.output_slot).ok(),
        })
    })
}

pub struct HopperEntityOutput<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    pub incarnation: u64,
    pub face: u8,
    pub slot: u32,
    pub item: &'a [u8],
    pub saved: &'a [u8],
    pub committed: bool,
}

pub type PlanHopperEntityOutput = fn(HopperEntityOutput<'_>) -> Option<Vec<u8>>;
static HOPPER_ENTITY_OUTPUT: OnceLock<PlanHopperEntityOutput> = OnceLock::new();

unsafe extern "C" fn hopper_entity_output(
    world: abi::WorldRef,
    output: *const abi::HopperEntityOutput,
    sink: abi::Sink,
) -> bool {
    crate::guard("hopper entity output", false, || {
        // SAFETY: the host holds all borrowed inputs through the synchronous callback.
        let (Some(world), Some(output), Some(plan)) = (
            World::borrowed(world),
            unsafe { output.as_ref() },
            HOPPER_ENTITY_OUTPUT.get(),
        ) else {
            return false;
        };
        let Some(after) = plan(HopperEntityOutput {
            world,
            position: output.position,
            state: output.state,
            incarnation: output.incarnation,
            face: output.face,
            slot: output.slot,
            // SAFETY: the host lends the descriptor's bytes through this callback.
            item: unsafe { output.item.bytes() },
            // SAFETY: the host lends the descriptor's bytes through this callback.
            saved: unsafe { output.saved.bytes() },
            committed: output.committed,
        }) else {
            return false;
        };
        if after.is_empty() || after.len() > abi::MAX_BLOCK_ENTITY_BYTES {
            return false;
        }
        // SAFETY: the sink copies the planned snapshot while it is borrowed.
        unsafe { (sink.put)(sink.ctx, 0, abi::Str::new(&after)) };
        true
    })
}

type Receive = fn(Offer<'_>) -> u32;
static RECEIVE: OnceLock<Receive> = OnceLock::new();
pub struct Take<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    pub face: u8,
    pub slot: u32,
    pub expected: Option<&'a [u8]>,
}
type Extract = fn(Take<'_>) -> Option<Vec<u8>>;
static EXTRACT: OnceLock<Extract> = OnceLock::new();

pub struct OutputQuery<'a> {
    pub world: World<'a>,
    pub position: Pos,
    pub state: u32,
    pub face: u8,
}

type OutputCandidates = fn(OutputQuery<'_>, &mut dyn FnMut(u32));
static OUTPUT_CANDIDATES: OnceLock<OutputCandidates> = OnceLock::new();

type OutputPage = fn(OutputQuery<'_>, u32, u32, &mut dyn FnMut(u32, &[u8])) -> Option<u32>;
type OutputLimit = fn(OutputQuery<'_>, u32) -> u32;
static OUTPUT_PAGE: OnceLock<OutputPage> = OnceLock::new();
static OUTPUT_LIMIT: OnceLock<OutputLimit> = OnceLock::new();

/// The three views of one physical output bank plus its bounded dense fallback.
/// The page and candidates report live physical indices, not compacted row numbers.
/// Only the owner callback can pay a take after rechecking the exact stack.
#[derive(Clone, Copy)]
pub struct SparseOutput {
    pub dense_slots: u32,
    pub take: Extract,
    pub candidates: OutputCandidates,
    pub page: OutputPage,
    pub limit: OutputLimit,
}

type StackInsert = fn(OutputQuery<'_>, Option<u32>, &[u8], bool) -> u32;
type StackExtract = fn(OutputQuery<'_>, u32, u32, bool) -> Option<Vec<u8>>;
static STACK_ACCESS: OnceLock<(StackInsert, StackExtract)> = OnceLock::new();

pub fn require() -> Result<ItemInput, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:item_input v1.
    unsafe {
        InterfacePrefix::require(
            abi::ITEM_INPUT,
            1,
            std::mem::offset_of!(abi::ItemInputV1, add_output),
        )
    }
    .map(ItemInput)
}

impl ItemInput {
    pub fn require_hopper_transfer(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemInputV1, add_hopper_transfer))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:item_input.add_hopper_transfer",
                version: 1,
            })
    }

    /// Register a callback that commits both exact endpoints, or returns false.
    pub fn register_hopper_transfer(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        transfer: Transfer,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemInputV1, add_hopper_transfer))
            .ok_or(RegistrationError::InvalidDefinition)?;
        HOPPER_TRANSFER
            .set(transfer)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the appended field is size-checked and all registration data is borrowed.
            RegistrationError::from_code(unsafe {
                ((*api).add_hopper_transfer)(registry.reg, abi::Str::from(*block), hopper_transfer)
            })?;
        }
        Ok(())
    }

    /// Register a pure planner for one exact output moved into a hopper minecart.
    pub fn register_hopper_entity_output(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        plan: PlanHopperEntityOutput,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::ItemInputV1,
                add_hopper_entity_output
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        HOPPER_ENTITY_OUTPUT
            .set(plan)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the appended field is size-checked and registration data is borrowed.
            RegistrationError::from_code(unsafe {
                ((*api).add_hopper_entity_output)(
                    registry.reg,
                    abi::Str::from(*block),
                    hopper_entity_output,
                )
            })?;
        }
        Ok(())
    }

    pub fn require_output_view(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemInputV1, add_output_view))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEM_INPUT,
                version: 1,
            })
    }

    /// Register a live physical output view after registering sparse candidates.
    /// Page receives start and maximum slots and returns the current total.
    pub fn register_output_view(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        page: OutputPage,
        limit: OutputLimit,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemInputV1, add_output_view))
            .ok_or(RegistrationError::InvalidDefinition)?;
        OUTPUT_PAGE
            .set(page)
            .map_err(|_| RegistrationError::DuplicateId)?;
        OUTPUT_LIMIT
            .set(limit)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the checked table extension and registration borrows are live.
            RegistrationError::from_code(unsafe {
                ((*api).add_output_view)(
                    registry.reg,
                    abi::Str::from(*block),
                    output_page,
                    output_limit,
                )
            })?;
        }
        Ok(())
    }

    pub fn require_stack_access(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemInputV1, add_stack_access))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEM_INPUT,
                version: 1,
            })
    }

    pub fn register_stack_access(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        insert: StackInsert,
        extract: StackExtract,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemInputV1, add_stack_access))
            .ok_or(RegistrationError::InvalidDefinition)?;
        STACK_ACCESS
            .set((insert, extract))
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: registration and the checked extension are live for this call.
        RegistrationError::from_code(unsafe {
            ((*api).add_stack_access)(
                registry.reg,
                abi::Str::from(block),
                insert_stack,
                extract_stack,
            )
        })
    }

    /// Register one callback for the listed blocks after adding them to the registry.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        receive: Receive,
    ) -> Result<(), RegistrationError> {
        RECEIVE
            .set(receive)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for id in blocks {
            // SAFETY: registration and the id are borrowed for the call.
            RegistrationError::from_code(unsafe {
                ((&raw const (*self.0.ptr).add).read())(
                    registry.reg,
                    abi::Str::new(id.as_bytes()),
                    receive_item,
                )
            })?;
        }
        Ok(())
    }

    pub fn require_output(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(abi::ItemInputV1, add_output))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEM_INPUT,
                version: 1,
            })
    }

    pub fn require_output_candidates(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::ItemInputV1,
                add_output_candidates
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: abi::ITEM_INPUT,
                version: 1,
            })
    }

    pub fn require_sparse_output(self) -> Result<(), InterfaceUnavailable> {
        self.require_output()?;
        self.require_output_candidates()?;
        self.require_output_view()
    }

    /// Bind a sparse inventory to exactly the same owners for extraction, hopper
    /// candidate discovery and paged views. The dense bound is not the capacity.
    pub fn register_sparse_output(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        output: SparseOutput,
    ) -> Result<(), RegistrationError> {
        if blocks.is_empty() || !(1..=abi::MAX_CONTAINER_PAGE_SLOTS).contains(&output.dense_slots) {
            return Err(RegistrationError::InvalidDefinition);
        }
        self.require_sparse_output()
            .map_err(|_| RegistrationError::InvalidDefinition)?;
        self.register_outputs(
            registry,
            blocks.iter().map(|&block| (block, output.dense_slots)),
            output.take,
        )?;
        self.register_output_candidates(registry, blocks, output.candidates)?;
        self.register_output_view(registry, blocks, output.page, output.limit)
    }

    pub fn register_output(
        self,
        registry: &mut Registry<'_>,
        block: &str,
        slots: u32,
        take: Extract,
    ) -> Result<(), RegistrationError> {
        self.register_outputs(registry, [(block, slots)], take)
    }

    /// Register a shared extraction callback for several block types. Each
    /// block keeps its own slot count; the callback dispatches on Take::state.
    pub fn register_outputs<'a>(
        self,
        registry: &mut Registry<'_>,
        blocks: impl IntoIterator<Item = (&'a str, u32)>,
        take: Extract,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(abi::ItemInputV1, add_output))
            .ok_or(RegistrationError::InvalidDefinition)?;
        EXTRACT
            .set(take)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for (block, slots) in blocks {
            // SAFETY: the extension, registration and block string are live.
            RegistrationError::from_code(unsafe {
                ((*api).add_output)(
                    registry.reg,
                    abi::Str::new(block.as_bytes()),
                    slots,
                    extract_item,
                )
            })?;
        }
        Ok(())
    }

    /// Register a read-only list of occupied slot IDs for hoppers after registering outputs.
    pub fn register_output_candidates(
        self,
        registry: &mut Registry<'_>,
        blocks: &[&str],
        candidates: OutputCandidates,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::ItemInputV1,
                add_output_candidates
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        OUTPUT_CANDIDATES
            .set(candidates)
            .map_err(|_| RegistrationError::DuplicateId)?;
        for block in blocks {
            // SAFETY: the table extension and registration borrows are live.
            RegistrationError::from_code(unsafe {
                ((*api).add_output_candidates)(
                    registry.reg,
                    abi::Str::from(*block),
                    output_candidates,
                )
            })?;
        }
        Ok(())
    }
}

unsafe extern "C" fn insert_stack(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    slot: u32,
    stack: abi::Str,
    simulate: bool,
) -> u32 {
    let (Some(world), Some((insert, _))) = (World::borrowed(raw), STACK_ACCESS.get()) else {
        return 0;
    };
    // SAFETY: saved stack bytes are borrowed for this call.
    let stack = unsafe { stack.bytes() };
    catch_unwind(|| {
        insert(
            OutputQuery {
                world,
                position,
                state,
                face,
            },
            (slot != u32::MAX).then_some(slot),
            stack,
            simulate,
        )
    })
    .unwrap_or_default()
}

unsafe extern "C" fn extract_stack(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    slot: u32,
    amount: u32,
    simulate: bool,
    out: abi::Sink,
) -> bool {
    let (Some(world), Some((_, extract))) = (World::borrowed(raw), STACK_ACCESS.get()) else {
        return false;
    };
    let Some(stack) = catch_unwind(|| {
        extract(
            OutputQuery {
                world,
                position,
                state,
                face,
            },
            slot,
            amount,
            simulate,
        )
    })
    .ok()
    .flatten() else {
        return false;
    };
    // SAFETY: the host consumes the stack synchronously.
    unsafe { (out.put)(out.ctx, 0, abi::Str::new(&stack)) };
    true
}

unsafe extern "C" fn output_page(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    start: u32,
    max: u32,
    out: abi::Sink,
) -> i32 {
    let (Some(world), Some(callback)) = (World::borrowed(raw), OUTPUT_PAGE.get()) else {
        return -1;
    };
    catch_unwind(|| {
        callback(
            OutputQuery {
                world,
                position,
                state,
                face,
            },
            start,
            max,
            &mut |slot, stack| {
                // SAFETY: the host borrows the stack synchronously.
                unsafe { (out.put)(out.ctx, u64::from(slot), abi::Str::new(stack)) };
            },
        )
    })
    .ok()
    .flatten()
    .and_then(|count| i32::try_from(count).ok())
    .unwrap_or(-1)
}

unsafe extern "C" fn output_limit(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    slot: u32,
) -> u32 {
    let (Some(world), Some(callback)) = (World::borrowed(raw), OUTPUT_LIMIT.get()) else {
        return 0;
    };
    catch_unwind(|| {
        callback(
            OutputQuery {
                world,
                position,
                state,
                face,
            },
            slot,
        )
    })
    .unwrap_or_default()
}

unsafe extern "C" fn output_candidates(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    out: abi::Sink,
) {
    let (Some(world), Some(callback)) = (World::borrowed(raw), OUTPUT_CANDIDATES.get()) else {
        return;
    };
    let _ = catch_unwind(|| {
        callback(
            OutputQuery {
                world,
                position,
                state,
                face,
            },
            &mut |slot| {
                // SAFETY: the host supplied a synchronous output sink and borrows no payload.
                unsafe { (out.put)(out.ctx, u64::from(slot), abi::Str::new(&[])) };
            },
        );
    });
}

unsafe extern "C" fn extract_item(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    slot: u32,
    expected: abi::Str,
    out: abi::Sink,
) -> bool {
    let (Some(world), Some(take)) = (World::borrowed(raw), EXTRACT.get()) else {
        return false;
    };
    // SAFETY: the expected stack is borrowed for this call.
    let expected = (expected.len != 0).then(|| unsafe { expected.bytes() });
    let Some(stack) = catch_unwind(|| {
        take(Take {
            world,
            position,
            state,
            face,
            slot,
            expected,
        })
    })
    .ok()
    .flatten() else {
        return false;
    };
    // SAFETY: the host copies the stack before returning.
    unsafe { (out.put)(out.ctx, 0, abi::Str::new(&stack)) };
    true
}

unsafe extern "C" fn receive_item(
    raw: abi::WorldRef,
    position: Pos,
    state: u32,
    face: u8,
    stack: abi::Str,
    simulate: bool,
) -> u32 {
    let (Some(world), Some(receive)) = (World::borrowed(raw), RECEIVE.get()) else {
        return 0;
    };
    // SAFETY: the host lends the saved stack until this callback returns.
    let stack = unsafe { stack.bytes() };
    catch_unwind(|| {
        receive(Offer {
            world,
            position,
            state,
            face,
            stack,
            simulate,
        })
    })
    .unwrap_or_default()
}
