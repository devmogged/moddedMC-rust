//! Register and place persistent variants of the native minecart.

use std::{mem::offset_of, sync::OnceLock};

use crate::{
    InterfacePrefix, InterfaceUnavailable, Pos, RegistrationError, Registry, abi, content::World,
};

const BLOCK_USE_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, enable_block_use);
const STRAIGHT_RAIL_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, register_straight_rail);
const CART_CARGO_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, settle_mounted_cells);

const PORTABLE_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, place_portable);
const FURNACE_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, refill_furnace);
const CART_CLICK_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, move_coupled_cart);
const CART_PAIR_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, settle_mounted_pair);
const PORTABLE_FAMILY_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, register_portable_family);
const PORTABLE_DISPENSER_OFFSET: usize =
    offset_of!(abi::NativeMinecartsV1, enable_portable_dispenser);
const PORTABLE_SURVIVAL_OFFSET: usize =
    offset_of!(abi::NativeMinecartsV1, configure_portable_survival);
const COUPLING_REMOVAL_OFFSET: usize = offset_of!(abi::NativeMinecartsV1, settle_coupling_removal);

/// A real player clicked a native cart with one of the owner's tools.
pub struct CartClick<'a> {
    pub world: World<'a>,
    pub player: crate::entities::Entity<'a>,
    pub cart: crate::entities::Entity<'a>,
    pub item: &'a str,
    pub slot: u32,
    pub creative: bool,
}

pub type CartClickHandler = fn(CartClick<'_>) -> bool;
static CART_CLICK: OnceLock<CartClickHandler> = OnceLock::new();

unsafe extern "C" fn dispatch_click(raw: *const abi::NativeCartClick) -> bool {
    crate::guard("native cart click", false, || {
        // SAFETY: the Host lends the synchronous click descriptor and its handles.
        let Some(raw) = (unsafe { raw.as_ref() }) else {
            return false;
        };
        let (Some(world), Some(player), Some(cart), Some(handler)) = (
            World::borrowed(raw.world),
            crate::entities::Entity::borrowed(raw.player),
            crate::entities::Entity::borrowed(raw.cart),
            CART_CLICK.get(),
        ) else {
            return false;
        };
        // SAFETY: the native registered item ID is borrowed for this callback.
        let item = unsafe { raw.item.str() };
        handler(CartClick {
            world,
            player,
            cart,
            item,
            slot: raw.slot,
            creative: raw.creative,
        })
    })
}

/// The argument has no raw player/world/entity handle. The archive owner describes its
/// released cargo only; the host handles the real interaction and physical item.
pub struct PortableCart<'a> {
    pub placing: bool,
    pub creative: bool,
    pub facing: u8,
    /// Existing carrier when packing, newly generated native UUID when placing.
    pub cart: [u8; 16],
    pub dimension: &'a str,
    pub position: Pos,
    pub archive: Option<&'a [u8]>,
    pub payload: &'a [u8],
}

pub struct PortablePlan {
    pub archive: Vec<u8>,
    /// Required when packing, absent when placing.
    pub payload: Option<Vec<u8>>,
}

pub type PortablePlanner = fn(PortableCart<'_>) -> Option<PortablePlan>;
static PORTABLE: OnceLock<PortablePlanner> = OnceLock::new();

pub type PortablePlaced = fn(World<'_>);
static PORTABLE_PLACED: OnceLock<PortablePlaced> = OnceLock::new();

unsafe extern "C" fn dispatch_portable_placed(raw: abi::WorldRef) {
    crate::guard("portable cart dispensed", (), || {
        if let Some((world, callback)) = World::borrowed(raw).zip(PORTABLE_PLACED.get()) {
            callback(world);
        }
    });
}

pub type PortablePickup = fn(crate::entities::Entity<'_>, &[u8]);
static PORTABLE_PICKUP: OnceLock<PortablePickup> = OnceLock::new();

unsafe extern "C" fn dispatch_portable_pickup(raw: abi::EntityRef, body: abi::Str) {
    crate::guard("portable cart picked up", (), || {
        if body.ptr.is_null() || body.len == 0 || body.len > abi::MAX_STACK_DATA {
            return;
        }
        if let Some((player, callback)) =
            crate::entities::Entity::borrowed(raw).zip(PORTABLE_PICKUP.get())
        {
            // SAFETY: the Host lends the bounded committed body during the callback.
            callback(player, unsafe { body.bytes() });
        }
    });
}

unsafe extern "C" fn dispatch_portable(
    raw: *const abi::NativePortableCart,
    out: abi::Sink,
) -> bool {
    crate::guard("native portable cart", false, || {
        // SAFETY: the host borrows all input bytes, context and sink for this callback.
        let Some((raw, planner)) = (unsafe { raw.as_ref() }).zip(PORTABLE.get()) else {
            return false;
        };
        // SAFETY: the host lends each bounded descriptor until this exact callback returns.
        let (dimension, archive, payload) = unsafe {
            (
                raw.dimension.str(),
                raw.archive.bytes(),
                raw.payload.bytes(),
            )
        };
        let Some(plan) = planner(PortableCart {
            placing: raw.placing,
            creative: raw.creative,
            facing: raw.facing,
            cart: raw.cart,
            dimension,
            position: raw.position,
            archive: raw.archive_present.then_some(archive),
            payload,
        }) else {
            return false;
        };
        if raw.placing == plan.payload.is_some()
            || plan.archive.len() > abi::MAX_SAVED_DATA_BYTES
            || plan
                .payload
                .as_ref()
                .is_some_and(|data| data.is_empty() || data.len() > abi::MAX_STACK_DATA)
        {
            return false;
        }
        // SAFETY: output buffers live until the synchronous sink returns.
        unsafe {
            (out.put)(out.ctx, 0, abi::Str::new(&plan.archive));
            if let Some(data) = &plan.payload {
                (out.put)(out.ctx, 1, abi::Str::new(data));
            }
        }
        true
    })
}
/// Discharge the marked cart's cargo when ordinary vehicle damage would remove it.
pub type CartPreDestroy = fn(World<'_>, crate::entities::Entity<'_>) -> bool;

static PRE_DESTROY: OnceLock<CartPreDestroy> = OnceLock::new();
static COUPLING_REMOVAL: OnceLock<CartPreDestroy> = OnceLock::new();

unsafe extern "C" fn dispatch_coupling_removal(world: abi::WorldRef, cart: abi::EntityRef) -> bool {
    let (Some(world), Some(cart), Some(callback)) = (
        World::borrowed(world),
        crate::entities::Entity::borrowed(cart),
        COUPLING_REMOVAL.get(),
    ) else {
        return false;
    };
    crate::guard("native ordinary cart coupling removal", false, || {
        callback(world, cart)
    })
}

unsafe extern "C" fn dispatch_destroy(world: abi::WorldRef, cart: abi::EntityRef) -> bool {
    let (Some(world), Some(cart), Some(callback)) = (
        World::borrowed(world),
        crate::entities::Entity::borrowed(cart),
        PRE_DESTROY.get(),
    ) else {
        return false;
    };
    crate::guard("native cart pre-destroy", false, || callback(world, cart))
}

#[derive(Clone, Copy)]
pub struct Minecarts(InterfacePrefix<abi::NativeMinecartsV1>);

pub fn require() -> Result<Minecarts, InterfaceUnavailable> {
    // SAFETY: this is the published named v1 ABI table.
    unsafe { InterfacePrefix::require(abi::NATIVE_MINECARTS, 1, BLOCK_USE_OFFSET) }.map(Minecarts)
}

impl Minecarts {
    /// Whether the host admits cargo transfers against two cart checkpoints.
    pub fn supports_mounted_pairs(self) -> bool {
        self.0.upto(CART_PAIR_OFFSET).is_some()
    }

    /// Commit precisely one mounted body while both real carts stay eligible.
    pub fn settle_mounted_pair(
        self,
        world: World<'_>,
        carts: [crate::entities::Entity<'_>; 2],
        anchors: [Pos; 2],
        action: u8,
        cells: &[crate::block_output::CellEdit<'_>],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let Some(api) = self.0.upto(CART_PAIR_OFFSET) else {
            return false;
        };
        let Some((cells, archive)) = cargo_edits(cells, archive) else {
            return false;
        };
        let pair = abi::NativeCartPair {
            anchor_cart: carts[0].raw(),
            peer: carts[1].raw(),
            anchor: anchors[0],
            peer_cell: anchors[1],
            action,
        };
        // SAFETY: the suffix, borrowed handles and cell buffers are live here.
        unsafe {
            ((&raw const (*api).settle_mounted_pair).read())(
                world.raw(),
                &raw const pair,
                cells.as_ptr(),
                cells.len(),
                &raw const archive,
            )
        }
    }

    /// Whether this host routes genuine native cart clicks to registered held tools.
    pub fn supports_cart_clicks(self) -> bool {
        self.0.upto(CART_CLICK_OFFSET).is_some()
    }

    /// Call after registering this module's cart cargo owner and both tool items.
    pub fn on_cart_click(
        self,
        registry: &mut Registry<'_>,
        item: &str,
        wrench: &str,
        archive: crate::saved_data::Key,
        handler: CartClickHandler,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(CART_CLICK_OFFSET)
            .ok_or(RegistrationError::InvalidDefinition)?;
        CART_CLICK
            .set(handler)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the full suffix, registration handle and item keys are live here.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).on_cart_click).read())(
                registry.reg,
                item.into(),
                wrench.into(),
                archive.0,
                dispatch_click,
            )
        })
    }

    /// Whether this Host supports a real ordinary cart destruction callback and paid link settlement.
    pub fn supports_coupling_removal(self) -> bool {
        self.0.upto(COUPLING_REMOVAL_OFFSET).is_some()
    }

    /// Register the ordinary link removal callback for the existing click archive.
    /// Return true when no links remain; false preserves the actual native cart.
    pub fn register_coupling_removal(
        self,
        registry: &mut Registry<'_>,
        archive: crate::saved_data::Key,
        callback: CartPreDestroy,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(COUPLING_REMOVAL_OFFSET)
            .ok_or(RegistrationError::InvalidDefinition)?;
        COUPLING_REMOVAL
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the full suffix and startup registration are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_coupling_removal).read())(
                registry.reg,
                archive.0,
                dispatch_coupling_removal,
            )
        })
    }

    /// Retire only actual loaded ordinary peers under the same native destruction lease.
    /// Each replacement corresponds to a nonzero peer bitmask minus one;
    /// the host selects the supported subset. None is a failed decision,
    /// Some(0) preserves old unsupported links and allows destruction.
    pub fn settle_coupling_removal(
        self,
        world: World<'_>,
        cart: crate::entities::Entity<'_>,
        peers: &[[u8; 16]],
        key: crate::saved_data::Key,
        expected: &[u8],
        replacements: [&[u8]; 3],
    ) -> Option<u8> {
        if !(1..=2).contains(&peers.len()) {
            return None;
        }
        let api = self.0.upto(COUPLING_REMOVAL_OFFSET)?;
        let plan = abi::NativeCartCouplingRemoval {
            archive: key.0,
            expected: abi::Str::new(expected),
            peers: peers.as_ptr(),
            count: peers.len(),
            replacements: replacements.map(abi::Str::new),
        };
        // SAFETY: the bounded peer array and all exact archive images are borrowed.
        let result = unsafe {
            ((&raw const (*api).settle_coupling_removal).read())(
                world.raw(),
                cart.raw(),
                &raw const plan,
            )
        };
        result
            .checked_sub(1)
            .filter(|&mask| mask < (1_u8 << peers.len()))
    }

    /// Inspect a real linked carrier on this archive owner's world tick.
    pub fn coupled_cart(
        self,
        world: World<'_>,
        cart: crate::entities::Entity<'_>,
        archive: crate::saved_data::Key,
    ) -> Option<abi::NativeCoupledCart> {
        let api = self.0.upto(CART_CLICK_OFFSET)?;
        let mut state = abi::NativeCoupledCart::default();
        // SAFETY: all handles and the writable result remain live for this checked suffix.
        unsafe {
            ((&raw const (*api).coupled_cart).read())(
                world.raw(),
                cart.raw(),
                archive.0,
                &mut state,
            )
        }
        .then_some(state)
    }

    /// Apply a bounded physical correction, not a teleport, on the owner's world tick.
    pub fn move_coupled_cart(
        self,
        world: World<'_>,
        cart: crate::entities::Entity<'_>,
        archive: crate::saved_data::Key,
        delta: [f64; 3],
    ) -> bool {
        let Some(api) = self.0.upto(CART_CLICK_OFFSET) else {
            return false;
        };
        // SAFETY: the complete suffix is checked and both borrowed handles stay live.
        unsafe {
            ((&raw const (*api).move_coupled_cart).read())(
                world.raw(),
                cart.raw(),
                archive.0,
                abi::Vec3(delta),
            )
        }
    }

    /// Chest and Furnace Minecarts can carry mounted cargo on this host.
    pub fn supports_furnace_cargo(self) -> bool {
        self.0.upto(FURNACE_OFFSET).is_some()
    }

    /// Read the exact native furnace reservoir and current loaded rail.
    pub fn furnace_state(
        self,
        world: World<'_>,
        cart: crate::entities::Entity<'_>,
        key: crate::saved_data::Key,
    ) -> Option<abi::NativeFurnaceState> {
        let api = self.0.upto(FURNACE_OFFSET)?;
        let mut state = abi::NativeFurnaceState::default();
        // SAFETY: the complete suffix and borrowed actor/world are live for this call.
        unsafe {
            ((&raw const (*api).furnace_state).read())(world.raw(), cart.raw(), key.0, &mut state)
        }
        .then_some(state)
    }

    /// Settle one bounded, paid 3,600-tick refill while native fuel remains below five ticks.
    ///
    /// The owner removes a real fuel item from its preimage; the host keeps the
    /// native push direction and admits only the same cart/reservoir on success.
    pub fn refill_furnace(
        self,
        world: World<'_>,
        cart: crate::entities::Entity<'_>,
        fuel: i16,
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let Some(api) = self.0.upto(FURNACE_OFFSET) else {
            return false;
        };
        if archive.expected.is_none() {
            return false;
        }
        let archive = crate::block_output::raw_archive(archive);
        // SAFETY: the suffix and borrowed descriptors stay live for settlement.
        unsafe {
            ((&raw const (*api).refill_furnace).read())(world.raw(), cart.raw(), fuel, &archive)
        }
    }

    pub fn require_portable(self) -> Result<Self, InterfaceUnavailable> {
        self.0
            .upto(PORTABLE_OFFSET)
            .map(|_| self)
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:native_minecarts.place_portable",
                version: 1,
            })
    }

    /// Call after registering this module's mounted cart cargo archive.
    pub fn register_portable(
        self,
        registry: &mut Registry<'_>,
        wrench: &str,
        item: &str,
        planner: PortablePlanner,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(PORTABLE_OFFSET)
            .ok_or(RegistrationError::InvalidDefinition)?;
        if PORTABLE.get().is_some() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the interface covers the tail; strings and registrar are borrowed at startup.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_portable).read())(
                registry.reg,
                wrench.into(),
                item.into(),
                dispatch_portable,
            )
        })?;
        PORTABLE
            .set(planner)
            .map_err(|_| RegistrationError::DuplicateId)
    }

    /// Register one shape planner for a portable body regardless of its native chassis.
    /// Returns false on older hosts; in that case callers can register a rideable item.
    pub fn register_portable_family(
        self,
        registry: &mut Registry<'_>,
        wrench: &str,
        rideable: &str,
        chest: &str,
        furnace: &str,
        planner: PortablePlanner,
    ) -> Result<bool, RegistrationError> {
        let Some(api) = self.0.upto(PORTABLE_FAMILY_OFFSET) else {
            return Ok(false);
        };
        if PORTABLE.get().is_some() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: this checked suffix exists; all IDs are borrowed for registration only.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_portable_family).read())(
                registry.reg,
                wrench.into(),
                rideable.into(),
                chest.into(),
                furnace.into(),
                dispatch_portable,
            )
        })?;
        PORTABLE
            .set(planner)
            .map_err(|_| RegistrationError::DuplicateId)?;
        Ok(true)
    }

    /// Enable the native item outlet after registering the portable family.
    /// Older hosts continue to support ordinary player placement only.
    pub fn enable_portable_dispenser(
        self,
        registry: &mut Registry<'_>,
        placed: PortablePlaced,
    ) -> Result<bool, RegistrationError> {
        let Some(api) = self.0.upto(PORTABLE_DISPENSER_OFFSET) else {
            return Ok(false);
        };
        if PORTABLE_PLACED.get().is_some() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the checked suffix is installed and the registrar is borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).enable_portable_dispenser).read())(
                registry.reg,
                dispatch_portable_placed,
            )
        })?;
        PORTABLE_PLACED
            .set(placed)
            .map_err(|_| RegistrationError::DuplicateId)?;
        Ok(true)
    }

    /// Apply the family's nested-item rule (Bundle and Shulker Box), leaving
    /// ordinary block inventories untouched, and observe committed paid pickups.
    pub fn configure_portable_survival(
        self,
        registry: &mut Registry<'_>,
        allow_nested: bool,
        picked_up: PortablePickup,
    ) -> Result<bool, RegistrationError> {
        let Some(api) = self.0.upto(PORTABLE_SURVIVAL_OFFSET) else {
            return Ok(false);
        };
        if PORTABLE_PICKUP.get().is_some() {
            return Err(RegistrationError::DuplicateId);
        }
        // SAFETY: the checked suffix is installed and the registrar is borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).configure_portable_survival).read())(
                registry.reg,
                allow_nested,
                dispatch_portable_pickup,
            )
        })?;
        PORTABLE_PICKUP
            .set(picked_up)
            .map_err(|_| RegistrationError::DuplicateId)?;
        Ok(true)
    }

    /// Request placement from the portable item's active ordinary on-block callback. The
    /// server resolves the exact hand and clicked rail; the mod supplies no position or stack.
    pub fn place_portable(self, player: crate::entities::Entity<'_>) -> bool {
        let Some(api) = self.0.upto(PORTABLE_OFFSET) else {
            return false;
        };
        // SAFETY: this table includes the appended entry and the actor is borrowed.
        unsafe { ((&raw const (*api).place_portable).read())(player.raw()) }
    }
    pub fn require_block_use(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(BLOCK_USE_OFFSET)
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:native_minecarts.enable_block_use",
                version: 1,
            })
    }

    pub fn enable_block_use(
        self,
        registry: &mut Registry<'_>,
        id: &str,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(BLOCK_USE_OFFSET)
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the table covers the appended field and both arguments are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).enable_block_use).read())(registry.reg, id.into())
        })
    }

    /// Require the optional straight content rail interface.
    pub fn require_straight_rails(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(STRAIGHT_RAIL_OFFSET)
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:native_minecarts.register_straight_rail",
                version: 1,
            })
    }

    /// Opt an already staged entity block into flat rail motion and read-only passage.
    ///
    /// Every state must have `shape=east_west` or `shape=north_south`. The engine does not
    /// provide any powered-rail behavior. Revalidate the receipt on a later normal world tick
    /// before using gameplay APIs.
    pub fn register_straight_rail(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        callback: abi::NativeRailPassFn,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(STRAIGHT_RAIL_OFFSET)
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the tail is size-checked and the registration arguments are borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_straight_rail).read())(registry.reg, id.into(), callback)
        })
    }

    /// Require both owned-cart destruction preparation and durable cargo settlement.
    pub fn require_pre_destroy(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(CART_CARGO_OFFSET)
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:native_minecarts.settle_mounted_cells",
                version: 1,
            })
    }

    /// Register the module's own saved archive and namespaced marker compound.
    ///
    /// Bind the marker (canonical `Cart` UUID string and `Dimension`) together with
    /// a cargo reservation using `Entity::compare_data_archive`. A reservation is
    /// not ownership of any cells. The callback borrows the exact marked cart
    /// only after normal vehicle removal admission. Return true once it owns
    /// no live cargo, or false to keep this exact owned cart.
    pub fn register_pre_destroy(
        self,
        registry: &mut Registry<'_>,
        marker_key: &str,
        archive: crate::saved_data::Key,
        callback: CartPreDestroy,
    ) -> Result<(), RegistrationError> {
        let api = self
            .0
            .upto(CART_CARGO_OFFSET)
            .ok_or(RegistrationError::InvalidDefinition)?;
        PRE_DESTROY
            .set(callback)
            .map_err(|_| RegistrationError::DuplicateId)?;
        // SAFETY: the table covers both fields; registration arguments remain borrowed.
        RegistrationError::from_code(unsafe {
            ((&raw const (*api).register_pre_destroy).read())(
                registry.reg,
                marker_key.into(),
                archive.0,
                dispatch_destroy,
            )
        })
    }

    /// Commit the marked cart's reserved source, or place live cargo in clear cells.
    ///
    /// Use one owned archive and a bounded structure of exact loaded cells near the cart.
    /// Native block entities use a full NBT preimage and incarnation zero;
    /// registered content block entities use their exact nonzero incarnation.
    /// Caller computes the actual released shape and opaque cargo accounting.
    #[allow(clippy::too_many_arguments)]
    pub fn settle_mounted_cells(
        self,
        world: World<'_>,
        cart: crate::entities::Entity<'_>,
        anchor: Pos,
        action: u8,
        cells: &[crate::block_output::CellEdit<'_>],
        archive: crate::block_output::ArchiveEdit<'_>,
    ) -> bool {
        let Some(api) = self.0.upto(CART_CARGO_OFFSET) else {
            return false;
        };
        let Some((cells, archive)) = cargo_edits(cells, archive) else {
            return false;
        };
        // SAFETY: the full appended field and all descriptors remain live.
        unsafe {
            ((&raw const (*api).settle_mounted_cells).read())(
                world.raw(),
                cart.raw(),
                anchor,
                action,
                cells.as_ptr(),
                cells.len(),
                &raw const archive,
            )
        }
    }

    /// Register a variant ID and its default displayed block.
    pub fn register(
        self,
        registry: &mut Registry<'_>,
        id: &str,
        display: &str,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the registration handle and strings are borrowed for this call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*self.0.ptr).register).read())(registry.reg, id.into(), display.into())
        })
    }

    /// Place the cart on a loaded rail. The caller debits the placing stack after success.
    pub fn place(
        self,
        world: World<'_>,
        player: crate::entities::Entity<'_>,
        pos: Pos,
        id: &str,
        stack: &[u8],
    ) -> bool {
        // SAFETY: the world, player, and stack are borrowed for the synchronous call.
        unsafe {
            ((&raw const (*self.0.ptr).place).read())(
                world.raw(),
                player.raw(),
                pos,
                id.into(),
                abi::Str::new(stack),
            )
        }
    }
}

fn cargo_edits(
    cells: &[crate::block_output::CellEdit<'_>],
    archive: crate::block_output::ArchiveEdit<'_>,
) -> Option<(Vec<abi::OutputCellEdit>, abi::OutputArchiveEdit)> {
    if !(1..=abi::MAX_NATIVE_CART_STRUCTURE_CELLS).contains(&cells.len())
        || archive.expected.is_none()
    {
        return None;
    }
    let cells = cells
        .iter()
        .map(|cell| abi::OutputCellEdit {
            position: cell.position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: abi::Str::new(cell.expected.unwrap_or_default()),
            replacement_state: cell.replacement_state,
            replacement: abi::Str::new(cell.replacement.unwrap_or_default()),
        })
        .collect();
    Some((cells, crate::block_output::raw_archive(archive)))
}
