//! Register native fluids and inspect fluid state and ticks in loaded chunks.

use crate::{InterfaceUnavailable, Pos, abi, content::World, require_interface};

pub use abi::{
    FluidHeights, NativeFluidPlacementFn, NativeFluidPlacementPlan, NativeFluidProperties,
    NativeFluidPropertiesV2,
};

#[derive(Clone, Copy)]
pub struct FluidReactions(&'static abi::FluidReactionsV1);

pub fn require_reactions() -> Result<FluidReactions, InterfaceUnavailable> {
    // SAFETY: v1 is the complete resident reaction table.
    unsafe { require_interface(abi::FLUID_REACTIONS, 1) }.map(FluidReactions)
}

/// Registration for reactions with different products at source and flowing residents.
#[derive(Clone, Copy)]
pub struct FluidReactionVariants(&'static abi::FluidReactionsV2);

pub fn require_reaction_variants() -> Result<FluidReactionVariants, InterfaceUnavailable> {
    // SAFETY: v2 appends registration of state-specific products to the complete v1 table.
    unsafe { require_interface(abi::FLUID_REACTIONS, 2) }.map(FluidReactionVariants)
}

impl FluidReactionVariants {
    /// Use different products for a resident source and a flowing resident of the same family.
    pub fn register(
        self,
        registry: &mut crate::Registry<'_>,
        resident: &str,
        neighbor: &str,
        source_product: &str,
        flowing_product: &str,
    ) -> Result<(), crate::RegistrationError> {
        // SAFETY: the staging handle and all four names are borrowed through registration.
        crate::RegistrationError::from_code(unsafe {
            (self.0.register_by_state)(
                registry.reg,
                resident.into(),
                neighbor.into(),
                source_product.into(),
                flowing_product.into(),
            )
        })
    }
}

unsafe extern "C" fn after_fluid_update<T: ResidentFluid>(world: abi::WorldRef, pos: Pos) {
    crate::guard("native resident fluid update", (), || {
        if let Some(world) = World::borrowed(world) {
            T::after_update(world, pos);
        }
    });
}

pub trait ResidentFluid {
    fn after_update(world: World<'_>, pos: Pos);
}

impl FluidReactions {
    /// At least one family must be a native fluid defined by this package.
    /// The product replaces only the resident and the neighbor is unchanged.
    pub fn register(
        self,
        registry: &mut crate::Registry<'_>,
        resident: &str,
        neighbor: &str,
        product: &str,
    ) -> Result<(), crate::RegistrationError> {
        // SAFETY: the staging handle and all strings are live for the call.
        crate::RegistrationError::from_code(unsafe {
            (self.0.register)(
                registry.reg,
                resident.into(),
                neighbor.into(),
                product.into(),
            )
        })
    }

    pub fn after_update<T: ResidentFluid>(
        self,
        registry: &mut crate::Registry<'_>,
        family: &str,
    ) -> Result<(), crate::RegistrationError> {
        // SAFETY: the staging handle and source ID live through the call.
        crate::RegistrationError::from_code(unsafe {
            (self.0.after_update)(registry.reg, family.into(), after_fluid_update::<T>)
        })
    }
}

/// An ordinary vanilla bucket action paid by an existing archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ArchiveBucketAction {
    EmptyWater = 0,
    EmptyLava = 1,
    FillWater = 2,
    FillLava = 3,
}

#[derive(Clone, Copy)]
pub struct ArchiveBucket(&'static abi::ArchiveBucketV1);

/// Optional. Older hosts do not enlist the archive or change the fluid cell.
pub fn require_archive_bucket() -> Result<ArchiveBucket, InterfaceUnavailable> {
    // SAFETY: the versioned table has the complete v1 signature.
    unsafe { require_interface(abi::ARCHIVE_BUCKET, 1) }.map(ArchiveBucket)
}

impl ArchiveBucket {
    /// Settle the archive and one exact loaded native cell together. The owner
    /// encodes a single bucket and remainder in its archive; the host selects
    /// the allowed state transition. Do not retry a refusal as a separate
    /// world action or archive debit.
    pub fn compare(
        self,
        world: World<'_>,
        target: (Pos, u32),
        action: ArchiveBucketAction,
        edit: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        if edit.expected.is_none() {
            return false;
        }
        let raw = crate::block_output::raw_archive(edit);
        // SAFETY: the world and bounded archive slices are borrowed for this call.
        unsafe { (self.0.compare)(world.raw(), target.0, target.1, action as u8, &raw) }
    }
}

/// The physical outlet of a filled return if the moving inventories are full.
pub type ArchiveBucketOverflow = ([f64; 3], [f64; 3]);

#[derive(Clone, Copy)]
pub struct RegisteredArchiveBucket(&'static abi::ArchiveBucketV2);

pub fn require_registered_archive_bucket() -> Result<RegisteredArchiveBucket, InterfaceUnavailable>
{
    // SAFETY: v2 contains the complete v1 table and its registered-source suffix.
    unsafe { require_interface(abi::ARCHIVE_BUCKET, 2) }.map(RegisteredArchiveBucket)
}

impl RegisteredArchiveBucket {
    /// Place/remove one ordinary or registered source with its privately funded
    /// archive. On pickup, the host can publish the exact native-derived filled
    /// bucket once if neither private slots nor carried cargo can accept it.
    pub fn compare_source(
        self,
        world: World<'_>,
        target: (Pos, u32),
        source: &str,
        place: bool,
        overflow: Option<ArchiveBucketOverflow>,
        edit: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        if edit.expected.is_none() {
            return false;
        }
        let raw = crate::block_output::raw_archive(edit);
        let overflow = overflow.map(|(position, velocity)| abi::ArchiveBucketOverflow {
            position: abi::Vec3(position),
            velocity: abi::Vec3(velocity),
        });
        // SAFETY: the world, id, outlet and bounded archive slices are borrowed for this call.
        unsafe {
            (self.0.compare_source)(
                world.raw(),
                target.0,
                target.1,
                source.into(),
                place,
                overflow
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                &raw,
            )
        }
    }
}

/// Exact plain liquid transfer with an adjacent native cauldron. Its selected
/// face points from the cauldron back toward the registered machine.
pub struct LinkedNativeFluidCell<'a> {
    pub position: Pos,
    pub face: u8,
    pub expected_state: u32,
    pub fluid: &'a str,
    pub amount: u32,
    /// True if the cauldron receives the liquid.
    pub insert: bool,
}

#[derive(Clone, Copy)]
pub struct LinkedFluidTransfer(&'static abi::LinkedFluidTransferV1);

pub fn require_linked_fluid_transfer() -> Result<LinkedFluidTransfer, InterfaceUnavailable> {
    // SAFETY: v1 validates the complete exact linked cauldron capability.
    unsafe { require_interface(abi::LINKED_FLUID_TRANSFER, 1) }.map(LinkedFluidTransfer)
}

impl LinkedFluidTransfer {
    /// Commit the selected native cauldron and owned digital delta together.
    /// The caller must be the adjacent machine's actual local world tick. It
    /// supplies unchanged local machine/receiver witnesses and accounts for
    /// the same amount in its exact remote stock edit and route witnesses.
    /// Absent, stale, full or busy participants spend nothing. No chunks load.
    pub fn compare_native_cell(
        self,
        local: World<'_>,
        tank: LinkedNativeFluidCell<'_>,
        local_guards: &[crate::multi_entity_cas::Participant<'_>],
        remote: World<'_>,
        remote_cells: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        compare_linked_native(
            self.0.compare_native_cell,
            local,
            tank,
            local_guards,
            remote,
            remote_cells,
        )
    }
}

#[derive(Clone, Copy)]
pub struct LinkedMachineSourcePlacement(&'static abi::LinkedFluidTransferV2);

pub fn require_linked_machine_source_placement()
-> Result<LinkedMachineSourcePlacement, InterfaceUnavailable> {
    // SAFETY: v2 adds the complete constructor call after the original cauldron prefix.
    unsafe { require_interface(abi::LINKED_FLUID_TRANSFER, 2) }.map(LinkedMachineSourcePlacement)
}

impl LinkedMachineSourcePlacement {
    /// Settle one full native source and the actual linked owned digital debit.
    ///
    /// The target face points toward the calling machine on its actual world
    /// tick. Both loaded worlds and all route/stock witnesses are rechecked.
    /// This is not permission for another action, partial payment, or a chunk load.
    pub fn compare(
        self,
        local: World<'_>,
        placement: LinkedNativeFluidCell<'_>,
        local_guards: &[crate::multi_entity_cas::Participant<'_>],
        remote: World<'_>,
        remote_cells: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        if !placement.insert || placement.amount != 1000 {
            return false;
        }
        compare_linked_native(
            self.0.compare_machine_source,
            local,
            placement,
            local_guards,
            remote,
            remote_cells,
        )
    }
}

/// An exact native plain source facing a real local linked Destructor.
pub struct LinkedNativeSourceDrain<'a> {
    pub position: Pos,
    pub face: u8,
    pub expected_state: u32,
    pub fluid: &'a str,
}

#[derive(Clone, Copy)]
pub struct LinkedMachineSourceDrain(&'static abi::LinkedFluidTransferV3);

pub fn require_linked_machine_source_drain()
-> Result<LinkedMachineSourceDrain, InterfaceUnavailable> {
    // SAFETY: v3 adds a complete, new drain call after the existing prefixes.
    unsafe { require_interface(abi::LINKED_FLUID_TRANSFER, 3) }.map(LinkedMachineSourceDrain)
}

impl LinkedMachineSourceDrain {
    /// Remove one native full source only with the same 1,000 mB exact owned
    /// remote credit. All route witnesses stay pinned through that decision.
    /// Flowing, waterlogged, registered and unloaded cells cannot be drained.
    pub fn compare(
        self,
        local: World<'_>,
        source: LinkedNativeSourceDrain<'_>,
        local_guards: &[crate::multi_entity_cas::Participant<'_>],
        remote: World<'_>,
        remote_cells: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        compare_linked_native(
            self.0.compare_machine_drain,
            local,
            LinkedNativeFluidCell {
                position: source.position,
                face: source.face,
                expected_state: source.expected_state,
                fluid: source.fluid,
                amount: 1000,
                insert: false,
            },
            local_guards,
            remote,
            remote_cells,
        )
    }
}

/// Place or drain one plain native source against digital stock in both worlds.
#[derive(Clone, Copy)]
pub struct LinkedMachineSourceCohort(&'static abi::LinkedFluidTransferV6);

pub fn require_linked_machine_source_cohort()
-> Result<LinkedMachineSourceCohort, InterfaceUnavailable> {
    // SAFETY: v6 lends the complete appended two-world source operation.
    unsafe { require_interface(abi::LINKED_FLUID_TRANSFER, 6) }.map(LinkedMachineSourceCohort)
}

impl LinkedMachineSourceCohort {
    /// Settle a complete ordinary source in the actual adjacent machine tick.
    ///
    /// An insertion uses the linked Constructor's native placement rules; a
    /// removal accepts only a matching literal source. Include two unchanged
    /// route witnesses and at least one changed owned cell in each world, with
    /// room in the existing budget for the native source itself.
    pub fn compare(
        self,
        local: World<'_>,
        source: LinkedNativeFluidCell<'_>,
        local_cells: &[crate::multi_entity_cas::Participant<'_>],
        remote: World<'_>,
        remote_cells: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        if source.amount != 1000 || local_cells.len() < 3 || remote_cells.len() < 3 {
            return false;
        }
        compare_linked_native(
            self.0.compare_machine_source_cohort,
            local,
            source,
            local_cells,
            remote,
            remote_cells,
        )
    }
}

#[derive(Clone, Copy)]
pub struct LinkedCauldronProvider(&'static abi::LinkedFluidTransferV4);

pub fn require_linked_cauldron_provider() -> Result<LinkedCauldronProvider, InterfaceUnavailable> {
    // SAFETY: v4 validates the complete optional provider suffix.
    unsafe { require_interface(abi::LINKED_FLUID_TRANSFER, 4) }.map(LinkedCauldronProvider)
}

impl LinkedCauldronProvider {
    /// Pay one whole measure of plain water or lava through an adjacent native cauldron.
    /// The other world lends one opted-in physical provider, not a digital cell or archive.
    /// Exact unchanged witnesses include the local machine and remote provider-facing station.
    pub fn compare(
        self,
        local: World<'_>,
        tank: LinkedNativeFluidCell<'_>,
        local_guards: &[crate::multi_entity_cas::Participant<'_>],
        remote: World<'_>,
        remote_guards: &[crate::multi_entity_cas::Participant<'_>],
        provider: crate::containers::LinkedFluidProvider<'_>,
    ) -> bool {
        if tank.amount != 1000
            || provider.amount != tank.amount
            || provider.insert == tank.insert
            || provider.fluid.id != tank.fluid
            || !provider.fluid.components.is_empty()
            || local_guards.len().saturating_add(remote_guards.len())
                >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 1
        {
            return false;
        }
        let (Some(local_guards), Some(remote_guards)) = (
            crate::multi_entity_cas::encode_participants(local_guards),
            crate::multi_entity_cas::encode_participants(remote_guards),
        ) else {
            return false;
        };
        let tank = linked_native_edit(tank);
        let provider = provider_edit(
            provider.target,
            provider.fluid,
            provider.amount,
            provider.insert,
        );
        // SAFETY: the worlds and the exact bounded descriptors are borrowed through this call.
        unsafe {
            (self.0.compare_cauldron_provider)(
                local.raw(),
                &tank,
                local_guards.as_ptr(),
                local_guards.len(),
                remote.raw(),
                remote_guards.as_ptr(),
                remote_guards.len(),
                &provider,
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct LinkedLocalFluidProvider(&'static abi::LinkedFluidTransferV5);

pub fn require_linked_local_fluid_provider()
-> Result<LinkedLocalFluidProvider, InterfaceUnavailable> {
    // SAFETY: v5 adds one complete local provider call after the previous prefixes.
    unsafe { require_interface(abi::LINKED_FLUID_TRANSFER, 5) }.map(LinkedLocalFluidProvider)
}

impl LinkedLocalFluidProvider {
    /// Settle one opted-in local provider against exact owned remote digital stock.
    ///
    /// The provider's face points toward the calling machine in its owned local
    /// tick. The caller supplies unchanged local machine and Receiver witnesses,
    /// unchanged far Controller and Transmitter witnesses, and the exact opposite
    /// typed amount in far digital cells. The participant bound includes the
    /// entire provider cohort. No archive, partial payment or fallback is admitted.
    pub fn compare(
        self,
        local: World<'_>,
        provider: crate::containers::LinkedFluidProvider<'_>,
        local_guards: &[crate::multi_entity_cas::Participant<'_>],
        remote: World<'_>,
        remote_cells: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        if provider.amount == 0
            || local_guards.len() < 2
            || remote_cells.len() < 3
            || local_guards.len().saturating_add(remote_cells.len())
                >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
        {
            return false;
        }
        let (Some(local_guards), Some(remote_cells)) = (
            crate::multi_entity_cas::encode_participants(local_guards),
            crate::multi_entity_cas::encode_participants(remote_cells),
        ) else {
            return false;
        };
        let provider = provider_edit(
            provider.target,
            provider.fluid,
            provider.amount,
            provider.insert,
        );
        // SAFETY: the worlds and bounded exact descriptors are borrowed through this call.
        unsafe {
            (self.0.compare_local_provider)(
                local.raw(),
                &provider,
                local_guards.as_ptr(),
                local_guards.len(),
                remote.raw(),
                remote_cells.as_ptr(),
                remote_cells.len(),
            )
        }
    }
}

fn linked_native_edit(cell: LinkedNativeFluidCell<'_>) -> abi::LinkedNativeFluidEdit {
    abi::LinkedNativeFluidEdit {
        position: cell.position,
        face: cell.face,
        expected_state: cell.expected_state,
        fluid: abi::Str::from(cell.fluid),
        amount: cell.amount,
        insert: cell.insert,
    }
}

fn compare_linked_native(
    compare: abi::LinkedNativeFluidFn,
    local: World<'_>,
    cell: LinkedNativeFluidCell<'_>,
    local_guards: &[crate::multi_entity_cas::Participant<'_>],
    remote: World<'_>,
    remote_cells: &[crate::multi_entity_cas::Participant<'_>],
) -> bool {
    if local_guards.is_empty()
        || remote_cells.is_empty()
        || local_guards.len().saturating_add(remote_cells.len())
            >= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
    {
        return false;
    }
    let cell = linked_native_edit(cell);
    let local_guards = local_guards
        .iter()
        .map(crate::multi_entity_cas::Participant::raw)
        .collect::<Vec<_>>();
    let remote_cells = remote_cells
        .iter()
        .map(crate::multi_entity_cas::Participant::raw)
        .collect::<Vec<_>>();
    // SAFETY: both worlds, bounded participant arrays and the target are borrowed.
    unsafe {
        compare(
            local.raw(),
            &cell,
            local_guards.as_ptr(),
            local_guards.len(),
            remote.raw(),
            remote_cells.as_ptr(),
            remote_cells.len(),
        )
    }
}

/// Explicitly consume a whole source authorized by the caller's saved storage policy.
#[derive(Clone, Copy)]
pub struct GuardedFluidSourceDebit(&'static abi::GuardedFluidSourceDebitV1);

pub fn require_guarded_source_debit() -> Result<GuardedFluidSourceDebit, InterfaceUnavailable> {
    // SAFETY: the named v1 interface exposes this complete table.
    unsafe { require_interface(abi::GUARDED_FLUID_SOURCE_DEBIT, 1) }.map(GuardedFluidSourceDebit)
}

impl GuardedFluidSourceDebit {
    /// The caller must have deliberately admitted a full bucket for disposal. The host checks
    /// the literal source and every unchanged policy preimage under one same-world checkpoint.
    /// A refusal is final. Never fall back from this call to a normal transfer or a world edit.
    pub fn drain(
        self,
        world: World<'_>,
        source: (Pos, u32),
        fluid: &str,
        guards: &[(Pos, &crate::content::EntitySnapshot)],
    ) -> bool {
        if fluid.is_empty()
            || fluid.len() > 1024
            || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&guards.len())
        {
            return false;
        }
        let raw: Vec<_> = guards
            .iter()
            .map(|&(position, snapshot)| abi::OutputCellGuard {
                position,
                state: snapshot.state,
                incarnation: snapshot.incarnation,
                expected: abi::Str::new(&snapshot.nbt),
            })
            .collect();
        // SAFETY: the world, id, descriptors and snapshot images are borrowed for this call.
        unsafe {
            (self.0.drain)(
                world.raw(),
                source.0,
                source.1,
                fluid.into(),
                raw.as_ptr(),
                raw.len(),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct MixedFluidTransfer(&'static abi::MixedFluidTransferV1);

pub fn require_mixed_transfer() -> Result<MixedFluidTransfer, InterfaceUnavailable> {
    // SAFETY: this is the published complete v1 table.
    unsafe { require_interface(abi::MIXED_FLUID_TRANSFER, 1) }.map(MixedFluidTransfer)
}

#[derive(Clone, Copy)]
pub struct FluidProviderPlans(&'static abi::MixedFluidTransferV2);

pub fn require_provider_plans() -> Result<FluidProviderPlans, InterfaceUnavailable> {
    // SAFETY: this is the published, complete v2 table.
    unsafe { require_interface(abi::MIXED_FLUID_TRANSFER, 2) }.map(FluidProviderPlans)
}

#[derive(Clone, Copy)]
pub struct PlayerFluidTransfer(&'static abi::MixedFluidTransferV3);

pub fn require_player_transfer() -> Result<PlayerFluidTransfer, InterfaceUnavailable> {
    // SAFETY: this is the published complete v3 table.
    unsafe { require_interface(abi::MIXED_FLUID_TRANSFER, 3) }.map(PlayerFluidTransfer)
}

/// A single world-fluid source paid by exact content-entity edits.
#[derive(Clone, Copy)]
pub struct SourcePlacement(abi::PlaceFluidSource);

/// Require the separate machine source-placement route; v1-v3 stay unchanged.
pub fn require_source_placement() -> Result<SourcePlacement, InterfaceUnavailable> {
    // SAFETY: this is the published complete v4 table.
    unsafe { require_interface::<abi::MixedFluidTransferV4>(abi::MIXED_FLUID_TRANSFER, 4) }
        .map(|table| SourcePlacement(table.place_source))
}

/// Machine placement can fill a supported native liquid container without
/// replacing its block. Selection of any older route must happen before acting,
/// never as a retry after a refused placement.
pub fn require_machine_source_placement() -> Result<SourcePlacement, InterfaceUnavailable> {
    // SAFETY: v5 appends a single typed native machine placement function.
    unsafe { require_interface::<abi::MixedFluidTransferV5>(abi::MIXED_FLUID_TRANSFER, 5) }
        .map(|table| SourcePlacement(table.place_machine_source))
}

impl SourcePlacement {
    /// Place one whole supported fluid source and debit these participant images.
    /// The mod must account for a full bucket; component-bearing fluids cannot be
    /// represented by this operation. Rejection leaves the exact cell and debits alone.
    pub fn place(
        self,
        world: World<'_>,
        target: (Pos, u32),
        fluid: &str,
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        let cells = participants
            .iter()
            .map(|cell| abi::ContentEntityEdit {
                position: cell.position,
                state: cell.expected.state,
                incarnation: cell.expected.incarnation,
                expected: abi::Str::new(&cell.expected.nbt),
                replacement: abi::Str::new(cell.replacement),
            })
            .collect::<Vec<_>>();
        // SAFETY: the world, name and expected participant images live through the call.
        unsafe {
            (self.0)(
                world.raw(),
                target.0,
                target.1,
                fluid.into(),
                cells.as_ptr(),
                cells.len(),
            )
        }
    }
}

impl PlayerFluidTransfer {
    /// Commit one bucket of world fluid and the supplied exact player slot changes.
    /// The mod accounts for its carried fluid in the replacement stack images.
    pub fn compare(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        target: (Pos, u32),
        fluid: &str,
        insert: bool,
        slots: &[crate::player_transactions::SlotEdit<'_>],
    ) -> bool {
        let edit = abi::PlayerFluidCell {
            position: target.0,
            state: target.1,
            fluid: fluid.into(),
            insert,
        };
        let slots = slots
            .iter()
            .map(|slot| abi::PlayerSlotEdit {
                slot: slot.slot,
                expected: abi::Str::new(slot.expected),
                replacement: abi::Str::new(slot.replacement),
            })
            .collect::<Vec<_>>();
        // SAFETY: the handles, descriptors and stack bytes are borrowed for the call.
        unsafe {
            (self.0.compare_player)(
                world.raw(),
                player.raw(),
                &raw const edit,
                slots.as_ptr(),
                slots.len(),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct FluidStockView(&'static abi::FluidStockViewV1);

pub fn require_stock_view() -> Result<FluidStockView, InterfaceUnavailable> {
    // SAFETY: this interface is the exact versioned read-only table.
    unsafe { require_interface(abi::FLUID_STOCK_VIEW, 1) }.map(FluidStockView)
}

pub enum KnownFluidStock {
    Unsupported,
    Refused,
    Loaded { bank: Pos, amount: u32 },
}

fn stock_request<'a>(
    (position, face, state): (Pos, u8, u32),
    expected: Option<&'a crate::content::EntitySnapshot>,
    id: &'a str,
    components: &'a [u8],
) -> abi::FluidStockRequest {
    abi::FluidStockRequest {
        position,
        face,
        state,
        incarnation: expected.map_or(0, |cell| cell.incarnation),
        expected: abi::Str::new(expected.map_or(&[], |cell| cell.nbt.as_slice())),
        fluid: abi::Str::from(id),
        components: abi::Str::new(components),
    }
}

impl FluidStockView {
    /// Read one exact resource in an opted-in reservoir in the caller's
    /// loaded save. The caller is in its real world tick; the provider is not
    /// granted that tick even when it lends current stock in a different world.
    pub fn read(
        &self,
        caller: World<'_>,
        provider: World<'_>,
        (position, face, state): (Pos, u8, u32),
        expected: Option<&crate::content::EntitySnapshot>,
        resource: &crate::services::item_fluid::Fluid,
    ) -> KnownFluidStock {
        let request = stock_request(
            (position, face, state),
            expected,
            &resource.id,
            &resource.components,
        );
        // SAFETY: the descriptors and loaded world handles are lent synchronously.
        let result = unsafe { (self.0.read)(caller.raw(), provider.raw(), &request) };
        match result.status {
            abi::FLUID_STOCK_UNSUPPORTED => KnownFluidStock::Unsupported,
            abi::FLUID_STOCK_LOADED => KnownFluidStock::Loaded {
                bank: result.bank,
                amount: result.amount,
            },
            _ => KnownFluidStock::Refused,
        }
    }
}

#[derive(Clone, Copy)]
pub struct FluidStockVariants(&'static abi::FluidStockViewV2);

pub fn require_stock_variants() -> Result<FluidStockVariants, InterfaceUnavailable> {
    // SAFETY: this interface is the optional size-checked read-only V2 table.
    unsafe { require_interface(abi::FLUID_STOCK_VIEW, 2) }.map(FluidStockVariants)
}

pub enum KnownFluidVariants {
    Unsupported,
    Refused,
    Loaded {
        bank: Pos,
        tanks: Vec<crate::services::item_fluid::Tank>,
    },
}

impl FluidStockVariants {
    /// Observe all exact variants of one base fluid that this side exposes.
    pub fn read(
        &self,
        caller: World<'_>,
        provider: World<'_>,
        cell: (Pos, u8, u32),
        expected: Option<&crate::content::EntitySnapshot>,
        id: &str,
    ) -> KnownFluidVariants {
        let request = stock_request(cell, expected, id, &[]);
        let mut observed = None;
        let tanks = crate::services::item_fluid::inspect_tanks(|context, visit| {
            // SAFETY: handles and the bounded inspection callback are borrowed through this call.
            let result = unsafe {
                (self.0.variants)(caller.raw(), provider.raw(), &request, context, visit)
            };
            let loaded = result.status == abi::FLUID_STOCK_LOADED;
            observed = Some(result);
            loaded
        });
        match (observed, tanks) {
            (Some(result), _) if result.status == abi::FLUID_STOCK_UNSUPPORTED => {
                KnownFluidVariants::Unsupported
            }
            (Some(result), Some(tanks)) if result.status == abi::FLUID_STOCK_LOADED => {
                KnownFluidVariants::Loaded {
                    bank: result.bank,
                    tanks,
                }
            }
            _ => KnownFluidVariants::Refused,
        }
    }
}

#[derive(Clone, Copy)]
pub struct LiveProviderTransfer(&'static abi::MixedFluidTransferV6);

/// Require the optional same-world typed physical provider settlement.
pub fn require_live_provider_transfer() -> Result<LiveProviderTransfer, InterfaceUnavailable> {
    // SAFETY: this requests the complete V6 table and validates its size.
    unsafe { require_interface(abi::MIXED_FLUID_TRANSFER, 6) }.map(LiveProviderTransfer)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveFluidQuote {
    Unsupported,
    Refused,
    Amount { amount: u32, provider_cells: usize },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveFluidOutcome {
    Unsupported,
    Refused,
    Applied,
}

type ProviderCell<'a> = (Pos, u8, &'a crate::content::EntitySnapshot);

pub(crate) fn provider_edit(
    (position, face, before): ProviderCell<'_>,
    fluid: &crate::services::item_fluid::Fluid,
    amount: u32,
    insert: bool,
) -> abi::FluidProviderEdit {
    abi::FluidProviderEdit {
        position,
        face,
        state: before.state,
        incarnation: before.incarnation,
        expected: abi::Str::new(&before.nbt),
        fluid: abi::Str::from(fluid.id.as_str()),
        components: abi::Str::new(&fluid.components),
        amount,
        insert,
    }
}

fn live_fluid_quote(quote: abi::LiveFluidQuote, limit: u32) -> LiveFluidQuote {
    match quote.status {
        abi::LIVE_FLUID_UNSUPPORTED => LiveFluidQuote::Unsupported,
        abi::LIVE_FLUID_ADMITTED
            if (1..=limit).contains(&quote.amount)
                && (1..abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS)
                    .contains(&usize::from(quote.provider_cells)) =>
        {
            LiveFluidQuote::Amount {
                amount: quote.amount,
                provider_cells: usize::from(quote.provider_cells),
            }
        }
        _ => LiveFluidQuote::Refused,
    }
}

/// Same-world opted-in typed refund insertion; never reports accepted Void as stock.
#[derive(Clone, Copy)]
pub struct LiveRetainedProviderTransfer(&'static abi::MixedFluidTransferV7);

/// Negotiate the retained-only suffix without changing ordinary provider transfers.
pub fn require_live_retained_provider_transfer()
-> Result<LiveRetainedProviderTransfer, InterfaceUnavailable> {
    // SAFETY: v7 has both complete retained-only calls after the prior prefixes.
    unsafe { require_interface(abi::MIXED_FLUID_TRANSFER, 7) }.map(LiveRetainedProviderTransfer)
}

impl LiveRetainedProviderTransfer {
    /// Quote only the exact positive retained prefix and its physical participant count.
    pub fn quote(
        self,
        world: World<'_>,
        target: ProviderCell<'_>,
        fluid: &crate::services::item_fluid::Fluid,
        limit: u32,
    ) -> LiveFluidQuote {
        let edit = provider_edit(target, fluid, limit, true);
        // SAFETY: the exact descriptor and world borrow last until return.
        live_fluid_quote(
            unsafe { (self.0.quote_retained)(world.raw(), &raw const edit) },
            limit,
        )
    }

    /// Replan the exact quoted retained amount and settle with caller-owned loaded cells.
    pub fn compare(
        self,
        world: World<'_>,
        target: ProviderCell<'_>,
        fluid: &crate::services::item_fluid::Fluid,
        amount: u32,
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> LiveFluidOutcome {
        let Some(edits) = crate::multi_entity_cas::encode_participants(participants) else {
            return LiveFluidOutcome::Refused;
        };
        let edit = provider_edit(target, fluid, amount, true);
        // SAFETY: the typed descriptor and exact settlement images are borrowed to return.
        match unsafe {
            (self.0.compare_retained)(world.raw(), &raw const edit, edits.as_ptr(), edits.len())
        } {
            abi::LIVE_FLUID_UNSUPPORTED => LiveFluidOutcome::Unsupported,
            abi::LIVE_FLUID_ADMITTED => LiveFluidOutcome::Applied,
            _ => LiveFluidOutcome::Refused,
        }
    }
}

impl LiveProviderTransfer {
    /// Read only: quotes at most `limit` and the exact number of provider cell
    /// participants (including its touched alias). An optional archive does
    /// not consume this cell budget. Only Unsupported permits legacy fallback.
    pub fn quote(
        self,
        world: World<'_>,
        target: ProviderCell<'_>,
        fluid: &crate::services::item_fluid::Fluid,
        limit: u32,
        insert: bool,
    ) -> LiveFluidQuote {
        let edit = provider_edit(target, fluid, limit, insert);
        // SAFETY: the world and typed resource descriptor are borrowed to return.
        let quote = unsafe { (self.0.quote_live)(world.raw(), &raw const edit) };
        live_fluid_quote(quote, limit)
    }

    /// Re-plan this exact resource and amount jointly with the consumer-owned
    /// cells. Refusal leaves both participants untouched.
    pub fn compare(
        self,
        world: World<'_>,
        target: ProviderCell<'_>,
        fluid: &crate::services::item_fluid::Fluid,
        amount: u32,
        insert: bool,
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> LiveFluidOutcome {
        let Some(edits) = crate::multi_entity_cas::encode_participants(participants) else {
            return LiveFluidOutcome::Refused;
        };
        let edit = provider_edit(target, fluid, amount, insert);
        // SAFETY: the world, typed resource and exact settlement images are borrowed.
        match unsafe {
            (self.0.compare_live)(world.raw(), &raw const edit, edits.as_ptr(), edits.len())
        } {
            abi::LIVE_FLUID_UNSUPPORTED => LiveFluidOutcome::Unsupported,
            abi::LIVE_FLUID_ADMITTED => LiveFluidOutcome::Applied,
            _ => LiveFluidOutcome::Refused,
        }
    }
}

impl FluidProviderPlans {
    /// Plan only. Compare this replacement with the provider preimage during settlement.
    pub fn plan(
        self,
        world: World<'_>,
        endpoint: (Pos, u8, &crate::content::EntitySnapshot),
        fluid: &crate::services::item_fluid::Fluid,
        amount: u32,
        insert: bool,
    ) -> Option<Vec<u8>> {
        let edit = provider_edit(endpoint, fluid, amount, insert);
        let mut result = Vec::new();
        // SAFETY: the descriptors and sink borrow their contents for this call.
        unsafe {
            (self.0.plan)(
                world.raw(),
                &raw const edit,
                crate::content::sink(&mut result),
            )
        }
        .then_some(result)
    }
}

impl MixedFluidTransfer {
    /// Transfer an exact quantity with the supplied digital entity edits.
    /// For world fluids and cauldrons use None for the provider and empty
    /// components. Opted-in tanks require their complete entity snapshot.
    #[allow(clippy::too_many_arguments)]
    pub fn compare(
        self,
        world: World<'_>,
        position: Pos,
        face: u8,
        expected_state: u32,
        provider: Option<&crate::content::EntitySnapshot>,
        fluid: &str,
        components: &[u8],
        amount: u32,
        insert: bool,
        participants: &[crate::multi_entity_cas::Participant<'_>],
    ) -> bool {
        let max = abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - usize::from(provider.is_some());
        if face >= 6
            || fluid.is_empty()
            || amount == 0
            || !(1..=max).contains(&participants.len())
            || provider.is_some_and(|snapshot| snapshot.state != expected_state)
        {
            return false;
        }
        let edits: Vec<_> = participants
            .iter()
            .map(|participant| abi::ContentEntityEdit {
                position: participant.position,
                state: participant.expected.state,
                incarnation: participant.expected.incarnation,
                expected: abi::Str::new(&participant.expected.nbt),
                replacement: abi::Str::new(participant.replacement),
            })
            .collect();
        // SAFETY: the descriptors, world and images are borrowed for this call.
        unsafe {
            (self.0.compare)(
                world.raw(),
                position,
                face,
                expected_state,
                provider.map_or(0, |snapshot| snapshot.incarnation),
                abi::Str::new(provider.map_or(&[], |snapshot| snapshot.nbt.as_slice())),
                fluid.into(),
                abi::Str::new(components),
                amount,
                insert,
                edits.as_ptr(),
                edits.len(),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct NativeFluids(&'static abi::FluidWorldV1Native);

pub struct NativeFluidDefinition<'a> {
    pub source: &'a str,
    pub flowing: &'a str,
    pub block: &'a str,
    pub bucket: &'a str,
    pub still_texture: &'a str,
    pub flow_texture: &'a str,
    pub properties: NativeFluidProperties,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NativeFluidInfo {
    pub block: String,
    pub still_texture: String,
    pub flow_texture: String,
    pub properties: NativeFluidProperties,
}

pub fn require_native() -> Result<NativeFluids, InterfaceUnavailable> {
    // SAFETY: this is the appended native registration table for moddedmc:fluid_world v1.
    unsafe { require_interface::<abi::FluidWorldV1Native>(abi::FLUID_WORLD, 1) }.map(NativeFluids)
}

#[derive(Clone, Copy)]
pub struct FluidBucketVaporize(&'static abi::FluidWorldV1BucketVaporize);

pub fn require_bucket_vaporize() -> Result<FluidBucketVaporize, InterfaceUnavailable> {
    // SAFETY: the complete appended table is required before accessing the callback setter.
    unsafe { require_interface(abi::FLUID_WORLD, 1) }.map(FluidBucketVaporize)
}

pub trait VaporizeBucket {
    /// Called after a player or dispenser may place the fluid at this position.
    /// Return true to keep the ordinary bucket remainder but skip fluid placement.
    fn vaporize(world: World<'_>, position: Pos) -> bool;
}

impl FluidBucketVaporize {
    /// Set the vaporization behavior for an already registered native filled bucket.
    pub fn register<B: VaporizeBucket>(
        self,
        registry: &mut crate::Registry<'_>,
        bucket: &str,
    ) -> Result<(), crate::RegistrationError> {
        unsafe extern "C" fn vaporize<B: VaporizeBucket>(world: abi::WorldRef, pos: Pos) -> bool {
            crate::guard("vaporize filled bucket", false, || {
                World::borrowed(world).is_some_and(|world| B::vaporize(world, pos))
            })
        }
        // SAFETY: the registrar and item id are borrowed; the trampoline is static.
        crate::RegistrationError::from_code(unsafe {
            (self.0.set_bucket_vaporize)(registry.reg, bucket.into(), vaporize::<B>)
        })
    }
}

impl NativeFluids {
    /// Stage a liquid with persistent block levels and a filled bucket staged by this mod.
    pub fn register(
        self,
        reg: &mut crate::Registry<'_>,
        definition: NativeFluidDefinition<'_>,
    ) -> Result<(), crate::RegistrationError> {
        let definition = abi::NativeFluidDefinition {
            source: definition.source.into(),
            flowing: definition.flowing.into(),
            block: definition.block.into(),
            bucket: definition.bucket.into(),
            still_texture: definition.still_texture.into(),
            flow_texture: definition.flow_texture.into(),
            properties: definition.properties,
        };
        // SAFETY: the registration and all parts of the definition are borrowed synchronously.
        crate::RegistrationError::from_code(unsafe {
            (self.0.register)(reg.reg, &raw const definition)
        })
    }

    /// Look up the liquid's block, textures and properties from either canonical fluid id.
    pub fn definition(self, fluid: &str) -> Option<NativeFluidInfo> {
        let mut properties = NativeFluidProperties::default();
        let mut values = [String::new(), String::new(), String::new()];
        let sink = abi::Sink {
            ctx: (&raw mut values).cast(),
            put: collect_identity,
        };
        // SAFETY: both outputs and the fluid name are borrowed for this call.
        if !unsafe { (self.0.definition)(fluid.into(), &raw mut properties, sink) } {
            return None;
        }
        let [block, still_texture, flow_texture] = values;
        Some(NativeFluidInfo {
            block,
            still_texture,
            flow_texture,
            properties,
        })
    }
}

/// Author ordinary source-bearing states without supplying a mutable fluid callback.
#[derive(Clone, Copy)]
pub struct RetainedSources(&'static abi::FluidWorldV1RetainedSources);

pub fn require_retained_sources() -> Result<RetainedSources, InterfaceUnavailable> {
    // SAFETY: this requires the complete append-only registration suffix.
    unsafe { require_interface(abi::FLUID_WORLD, 1) }.map(RetainedSources)
}

impl RetainedSources {
    /// Register already staged entityless states owned by the same block. The native
    /// bucket owns the payment, the state transition, and the filled-item publication.
    pub fn register(
        self,
        registry: &mut crate::Registry<'_>,
        dry: &str,
        wet: &str,
        still: &str,
    ) -> Result<(), crate::RegistrationError> {
        // SAFETY: registration borrows the valid handle and selectors only here.
        crate::RegistrationError::from_code(unsafe {
            (self.0.register_retained_source)(registry.reg, dry.into(), wet.into(), still.into())
        })
    }
}

#[derive(Clone, Copy)]
pub struct NativeFluidPlacement(&'static abi::FluidWorldV1Placement);

pub struct NativeFluidDefinitionV2<'a> {
    pub source: &'a str,
    pub flowing: &'a str,
    pub block: &'a str,
    pub bucket: &'a str,
    pub still_texture: &'a str,
    pub flow_texture: &'a str,
    pub properties: NativeFluidPropertiesV2,
    pub placement: Option<NativeFluidPlacementFn>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NativeFluidInfoV2 {
    pub block: String,
    pub still_texture: String,
    pub flow_texture: String,
    pub properties: NativeFluidPropertiesV2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeFluidPlacementStatus {
    Placed,
    Handled,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum NativeFluidPlacementSource {
    /// Reserved for actual player bucket interactions. Direct `place` calls with this source
    /// are refused because they cannot provide the callback's `PlayerRef`.
    PlayerBucket = abi::NATIVE_FLUID_SOURCE_PLAYER_BUCKET,
    Dispenser = abi::NATIVE_FLUID_SOURCE_DISPENSER,
    Api = abi::NATIVE_FLUID_SOURCE_API,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeFluidPlacementOutcome {
    pub status: NativeFluidPlacementStatus,
    pub amount: u32,
}

/// Require the append-only placement and v2 registration table for fluid_world v1.
pub fn require_placement() -> Result<NativeFluidPlacement, InterfaceUnavailable> {
    // SAFETY: this is the appended placement table for moddedmc:fluid_world v1.
    unsafe { require_interface::<abi::FluidWorldV1Placement>(abi::FLUID_WORLD, 1) }
        .map(NativeFluidPlacement)
}

impl NativeFluidPlacement {
    /// Stage a native fluid with physics metadata and an optional transactional placement handler.
    pub fn register(
        self,
        reg: &mut crate::Registry<'_>,
        definition: NativeFluidDefinitionV2<'_>,
    ) -> Result<(), crate::RegistrationError> {
        let definition = abi::NativeFluidDefinitionV2 {
            source: definition.source.into(),
            flowing: definition.flowing.into(),
            block: definition.block.into(),
            bucket: definition.bucket.into(),
            still_texture: definition.still_texture.into(),
            flow_texture: definition.flow_texture.into(),
            properties: definition.properties,
            placement: definition.placement,
        };
        // SAFETY: the registration and all parts of the definition are borrowed synchronously.
        crate::RegistrationError::from_code(unsafe {
            (self.0.register_v2)(reg.reg, &raw const definition)
        })
    }

    /// Look up v2 metadata from either canonical fluid id.
    pub fn definition(self, fluid: &str) -> Option<NativeFluidInfoV2> {
        let mut properties = NativeFluidPropertiesV2::default();
        let mut values = [String::new(), String::new(), String::new()];
        let sink = abi::Sink {
            ctx: (&raw mut values).cast(),
            put: collect_identity,
        };
        // SAFETY: both outputs and the fluid name are borrowed for this call.
        if !unsafe { (self.0.definition_v2)(fluid.into(), &raw mut properties, sink) } {
            return None;
        }
        let [block, still_texture, flow_texture] = values;
        Some(NativeFluidInfoV2 {
            block,
            still_texture,
            flow_texture,
            properties,
        })
    }

    /// Simulate or commit placement of an exact native-fluid quantity in a loaded cell.
    /// Simulation performs validation and callback planning without changing the world or
    /// applying effects. A handled commit consumes the amount without placing a source block;
    /// a normal commit places the source block. A refused placement accepts zero.
    pub fn place(
        self,
        world: World<'_>,
        fluid: &str,
        pos: Pos,
        amount: u32,
        source: NativeFluidPlacementSource,
        simulate: bool,
    ) -> Option<NativeFluidPlacementOutcome> {
        if source == NativeFluidPlacementSource::PlayerBucket {
            return Some(NativeFluidPlacementOutcome {
                status: NativeFluidPlacementStatus::Refused,
                amount: 0,
            });
        }
        let mut out = abi::NativeFluidPlacementOutcome::default();
        // SAFETY: the world, fluid name and output are borrowed for this call.
        if !unsafe {
            (self.0.place)(
                world.raw(),
                fluid.into(),
                pos,
                amount,
                source as u8,
                simulate,
                &raw mut out,
            )
        } {
            return None;
        }
        let status = match out.status {
            abi::NATIVE_FLUID_OUTCOME_PLACED => NativeFluidPlacementStatus::Placed,
            abi::NATIVE_FLUID_OUTCOME_HANDLED => NativeFluidPlacementStatus::Handled,
            abi::NATIVE_FLUID_OUTCOME_REFUSED => NativeFluidPlacementStatus::Refused,
            _ => return None,
        };
        Some(NativeFluidPlacementOutcome {
            status,
            amount: out.amount,
        })
    }
}

#[derive(Clone, Copy)]
pub struct FluidGeometry(&'static abi::FluidWorldV1Geometry);

/// Require the appended vanilla fluid geometry queries.
pub fn require_geometry() -> Result<FluidGeometry, InterfaceUnavailable> {
    // SAFETY: this is the appended geometry table for moddedmc:fluid_world v1.
    unsafe { require_interface::<abi::FluidWorldV1Geometry>(abi::FLUID_WORLD, 1) }
        .map(FluidGeometry)
}

impl FluidGeometry {
    /// Own height and world-aware height (full when matching fluid is above).
    /// Dry cells return zero heights; unavailable positions return None.
    pub fn heights(self, world: World<'_>, pos: Pos) -> Option<FluidHeights> {
        let mut out = FluidHeights::default();
        // SAFETY: the world and output are borrowed for this call.
        unsafe { (self.0.heights)(world.raw(), pos, &raw mut out) }.then_some(out)
    }

    /// Vanilla fluid-shape hit in world coordinates for this cell alone.
    /// Returns None for a miss or unavailable cell. Does not clip blocks or entities.
    pub fn clip(
        self,
        world: World<'_>,
        pos: Pos,
        from: [f64; 3],
        to: [f64; 3],
    ) -> Option<[f64; 3]> {
        let mut out = abi::Vec3::default();
        // SAFETY: the world and output are borrowed for this call.
        unsafe {
            (self.0.clip)(
                world.raw(),
                pos,
                abi::Vec3(from),
                abi::Vec3(to),
                &raw mut out,
            )
        }
        .then_some(out.0)
    }
}

#[derive(Clone, Copy)]
pub struct FluidContact(&'static abi::FluidWorldV1Contact);

pub fn require_contact() -> Result<FluidContact, InterfaceUnavailable> {
    // SAFETY: this is the appended contact table for moddedmc:fluid_world v1.
    unsafe { require_interface(abi::FLUID_WORLD, 1) }.map(FluidContact)
}

impl FluidContact {
    /// First block-outline or source-fluid shape hit, with exact face and position.
    /// A loaded miss returns the endpoint. An unavailable or invalid trace returns None.
    pub fn source_outline(
        self,
        world: World<'_>,
        from: [f64; 3],
        to: [f64; 3],
    ) -> Option<abi::OutlineHit> {
        let mut hit = abi::OutlineHit::default();
        // SAFETY: the world and writable output are borrowed for this call.
        unsafe {
            (self.0.source_outline)(world.raw(), abi::Vec3(from), abi::Vec3(to), &raw mut hit)
        }
        .then_some(hit)
    }

    /// Intersecting cubic blocks of the named fluid family, including flowing
    /// cells and waterlogging. None indicates a bad query or an unavailable cell.
    pub fn volume(
        self,
        world: World<'_>,
        fluid: &str,
        min: [f64; 3],
        max: [f64; 3],
    ) -> Option<f64> {
        let mut volume = 0.0;
        // SAFETY: the world, fluid name and output are borrowed for this call.
        unsafe {
            (self.0.volume)(
                world.raw(),
                fluid.into(),
                abi::CollisionBox { min, max },
                &raw mut volume,
            )
        }
        .then_some(volume)
    }
}

#[derive(Clone, Copy)]
pub struct FluidRegistration(&'static abi::FluidWorldV1Registration);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FluidIdentity {
    pub source: String,
    pub flowing: String,
    pub bucket: String,
}

pub fn require_registration() -> Result<FluidRegistration, InterfaceUnavailable> {
    // SAFETY: this is the appended registration table for moddedmc:fluid_world v1.
    unsafe { require_interface::<abi::FluidWorldV1Registration>(abi::FLUID_WORLD, 1) }
        .map(FluidRegistration)
}

impl FluidRegistration {
    /// Declare a fluid pair for a previously staged filled bucket. This does not install
    /// world fluid states or bucket interactions.
    pub fn register_pair(
        self,
        reg: &mut crate::Registry<'_>,
        source: &str,
        flowing: &str,
        bucket: &str,
    ) -> Result<(), crate::RegistrationError> {
        // SAFETY: the registrar and names are borrowed for this call.
        crate::RegistrationError::from_code(unsafe {
            (self.0.register_pair)(
                reg.reg,
                abi::Str::from(source),
                abi::Str::from(flowing),
                abi::Str::from(bucket),
            )
        })
    }

    pub fn by_fluid(self, id: &str) -> Option<FluidIdentity> {
        self.identity(id, false)
    }

    pub fn by_bucket(self, id: &str) -> Option<FluidIdentity> {
        self.identity(id, true)
    }

    fn identity(self, id: &str, by_bucket: bool) -> Option<FluidIdentity> {
        let mut values = [String::new(), String::new(), String::new()];
        let sink = abi::Sink {
            ctx: (&raw mut values).cast(),
            put: collect_identity,
        };
        // SAFETY: the id and sink context are borrowed for this call.
        if !unsafe { (self.0.identity)(abi::Str::from(id), by_bucket, sink) } {
            return None;
        }
        let [source, flowing, bucket] = values;
        Some(FluidIdentity {
            source,
            flowing,
            bucket,
        })
    }
}

unsafe extern "C" fn collect_identity(ctx: *mut std::ffi::c_void, key: u64, value: abi::Str) {
    // SAFETY: the caller supplies the borrowed array and string for this synchronous sink.
    let (values, value) = unsafe { (&mut *ctx.cast::<[String; 3]>(), value.str()) };
    if let Some(slot) = usize::try_from(key)
        .ok()
        .and_then(|index| values.get_mut(index))
    {
        *slot = value.to_owned();
    }
}

#[derive(Clone, Copy)]
pub struct FluidWorld {
    base: &'static abi::FluidWorldV1,
    tick_control: Option<&'static abi::FluidWorldV1TickControl>,
}

#[derive(Clone, Copy)]
pub struct FluidFlow(&'static abi::FluidWorldV1Flow);

#[derive(Clone, Copy)]
pub struct FluidRegistry(&'static abi::FluidWorldV1Registry);

/// Require the appended live fluid registry queries.
pub fn require_registry() -> Result<FluidRegistry, InterfaceUnavailable> {
    // SAFETY: this is the appended registry table for moddedmc:fluid_world v1.
    unsafe { require_interface::<abi::FluidWorldV1Registry>(abi::FLUID_WORLD, 1) }
        .map(FluidRegistry)
}

impl FluidRegistry {
    /// Resolve a canonical namespaced fluid identifier to its live numeric ID.
    pub fn registry_id(self, fluid: &str) -> Option<u32> {
        // SAFETY: the registry name is borrowed for the call.
        u32::try_from(unsafe { (self.0.registry_id)(abi::Str::from(fluid)) }).ok()
    }

    /// Resolve a live numeric ID to its canonical namespaced fluid identifier.
    pub fn registry_name(self, id: u32) -> Option<String> {
        let mut data = Vec::new();
        let sink = abi::Sink {
            ctx: (&raw mut data).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the sink borrows data for this synchronous call.
        if !unsafe { (self.0.registry_name)(id, sink) } {
            return None;
        }
        String::from_utf8(data).ok()
    }
}

pub fn require_flow() -> Result<FluidFlow, InterfaceUnavailable> {
    // SAFETY: this is the appended flow table type for moddedmc:fluid_world v1.
    unsafe { require_interface::<abi::FluidWorldV1Flow>(abi::FLUID_WORLD, 1) }.map(FluidFlow)
}

impl FluidFlow {
    /// The loaded fluid cell's flow vector, or zero for a dry cell.
    pub fn velocity(self, world: World<'_>, pos: Pos) -> Option<[f64; 3]> {
        let mut out = abi::Vec3([0.0; 3]);
        // SAFETY: the world and output are borrowed for the call.
        unsafe { (self.0.velocity)(world.raw(), pos, &raw mut out) }.then_some(out.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FluidCell {
    pub state: u32,
    /// The still-fluid resource id. Empty cells have no fluid.
    pub fluid: Option<String>,
    pub source: bool,
    pub replaceable: bool,
    pub has_waterlogged_property: bool,
    pub waterlogged: bool,
    pub liquid_block: bool,
    pub blocks_motion: bool,
}

pub fn require() -> Result<FluidWorld, InterfaceUnavailable> {
    // SAFETY: this is the published table type for moddedmc:fluid_world v1.
    unsafe { require_interface(abi::FLUID_WORLD, 1) }.map(|base| FluidWorld {
        base,
        tick_control: None,
    })
}

/// Require fluid tick cancellation and block writes with `UPDATE_KNOWN_SHAPE`.
pub fn require_tick_control() -> Result<FluidWorld, InterfaceUnavailable> {
    // SAFETY: this is the extended table type for moddedmc:fluid_world v1.
    unsafe { require_interface::<abi::FluidWorldV1TickControl>(abi::FLUID_WORLD, 1) }.map(|table| {
        FluidWorld {
            base: &table.base,
            tick_control: Some(table),
        }
    })
}

impl FluidWorld {
    /// Distinguish a loaded dry cell from an unavailable position.
    pub fn inspect(self, world: World<'_>, pos: Pos) -> Option<FluidCell> {
        let mut fluid = Vec::new();
        let mut cell = abi::FluidCell::default();
        let sink = abi::Sink {
            ctx: (&raw mut fluid).cast(),
            put: crate::content::bytes,
        };
        // SAFETY: the world, out value and sink are borrowed for this call.
        if !unsafe { (self.base.inspect)(world.raw(), pos, &raw mut cell, sink) } {
            return None;
        }
        Some(FluidCell {
            state: cell.state,
            fluid: if fluid.is_empty() {
                None
            } else {
                Some(String::from_utf8(fluid).ok()?)
            },
            source: cell.flags & abi::FLUID_SOURCE != 0,
            replaceable: cell.flags & abi::FLUID_REPLACEABLE != 0,
            has_waterlogged_property: cell.flags & abi::FLUID_HAS_WATERLOGGED != 0,
            waterlogged: cell.flags & abi::FLUID_WATERLOGGED != 0,
            liquid_block: cell.flags & abi::FLUID_LIQUID_BLOCK != 0,
            blocks_motion: cell.flags & abi::FLUID_BLOCKS_MOTION != 0,
        })
    }

    pub fn schedule_tick(self, world: World<'_>, pos: Pos, fluid: &str, delay: u32) -> bool {
        // SAFETY: the world and registry name are borrowed for this call.
        unsafe { (self.base.schedule_tick)(world.raw(), pos, abi::Str::from(fluid), delay) }
    }

    pub fn schedule_default_tick(self, world: World<'_>, pos: Pos, fluid: &str) -> bool {
        self.schedule_tick(world, pos, fluid, abi::DEFAULT_FLUID_TICK_DELAY)
    }

    /// Predict source recreation for a liquid block replaced by its flowing state.
    pub fn would_regenerate_source(self, world: World<'_>, pos: Pos, fluid: &str) -> Option<bool> {
        // SAFETY: the world and registry name are borrowed for this call.
        match unsafe {
            (self.base.would_regenerate_source)(world.raw(), pos, abi::Str::from(fluid))
        } {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn water_evaporates(self, world: World<'_>, pos: Pos) -> bool {
        // SAFETY: the world is borrowed for this call.
        unsafe { (self.base.water_evaporates)(world.raw(), pos) }
    }

    pub fn clear_ticks(self, world: World<'_>, pos: Pos) -> bool {
        self.tick_control.is_some_and(|table| {
            // SAFETY: the world is borrowed for the call.
            unsafe { (table.clear_ticks)(world.raw(), pos) }
        })
    }
}
