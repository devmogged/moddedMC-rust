//! Managed inventory menu operations on the existing public SDK handle.

use crate::{InterfaceUnavailable, Player, RegistrationError, Registry, abi, content::World};

use super::{
    Access, Capacity, CloseInputs, Conversion, Infinity, Managed, ManagedSlots, MenuKind,
    ON_ACCEPT, ON_CAPACITY, ON_CONVERSION, ON_MANAGED_ACTION, ON_MANAGED_CHANGE,
    ON_MANAGED_VALIDITY, ON_ROUTE, OnAccept, OnAction, OnManagedChange, OnRoute, OnValidity,
    dispatch_accept, dispatch_capacity, dispatch_conversion, dispatch_managed,
    dispatch_managed_action, dispatch_managed_validity, dispatch_route, display_name_api,
    dropping_api, encode_access, infinity_api, open_menu, persist_external, recovery_api,
    return_api,
};

impl Managed {
    pub fn require_open_view(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::InventoryMenuV1ManagedView,
                managed_view_open
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.managed_view_open",
                version: 1,
            })
    }

    /// Check a view's lifetime without opening or modifying it.
    pub fn is_open(self, world: World<'_>, kind: MenuKind, inventory: u64) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::InventoryMenuV1ManagedView,
            managed_view_open
        )) else {
            return false;
        };
        let api = api.cast::<abi::InventoryMenuV1ManagedView>();
        // SAFETY: the size-checked callback borrows the current world.
        unsafe { ((&raw const (*api).managed_view_open).read())(world.raw(), kind.0, inventory) }
    }

    pub fn require_conversion(self) -> Result<(), InterfaceUnavailable> {
        (self.0.size >= size_of::<abi::InventoryMenuV1Conversion>())
            .then_some(())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.conversion",
                version: 1,
            })
    }

    /// Like open_capacity, with a pure, opt-in right-click conversion. The
    /// callback maps a single installed item and the cursor template to a
    /// replacement item. The host consumes one cursor item and commits the
    /// conversion with the normal durable menu transaction.
    #[allow(clippy::too_many_arguments)]
    pub fn open_conversion<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u32],
        capacity: Capacity,
        conversion: Conversion,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if self.require_conversion().is_err()
            || limits.len() != slots.access.len()
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
        {
            return false;
        }
        if !std::ptr::fn_addr_eq(*ON_CAPACITY.get_or_init(|| capacity), capacity)
            || !std::ptr::fn_addr_eq(*ON_CONVERSION.get_or_init(|| conversion), conversion)
        {
            return false;
        }
        let api = self.0.ptr.cast::<abi::InventoryMenuV1Conversion>();
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                let request = abi::InventoryMenuManagedOpen {
                    base: abi::InventoryMenuOpen { ..*request },
                    world: slots.world.raw(),
                    controls: slots.controls.as_ptr(),
                    control_count: slots.controls.len(),
                    context: abi::Str::new(slots.context),
                    validity: dispatch_managed_validity,
                    accepts: dispatch_accept,
                    quick_move: dispatch_route,
                };
                // SAFETY: checked table size and borrowed inputs.
                unsafe {
                    ((*api).open_conversion)(
                        &request,
                        limits.as_ptr(),
                        dispatch_capacity,
                        dispatch_conversion,
                    )
                }
            },
        )
    }
    pub fn require_capacity(self) -> Result<(), InterfaceUnavailable> {
        (self.0.size >= size_of::<abi::InventoryMenuV1Capacity>())
            .then_some(())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.capacity",
                version: 1,
            })
    }

    /// Open a wide menu with candidate-specific limits. The pure callback
    /// receives the native max count and a one-item template. Fixed limits
    /// remain the fallback for ordinary controls and empty slots.
    #[allow(clippy::too_many_arguments)]
    pub fn open_capacity<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u32],
        capacity: fn(&[u8], u8, &[u8], u32) -> u32,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if self.require_capacity().is_err()
            || limits.len() != slots.access.len()
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
        {
            return false;
        }
        let installed = ON_CAPACITY.get_or_init(|| capacity);
        if !std::ptr::fn_addr_eq(*installed, capacity) {
            return false;
        }
        let api = self.0.ptr.cast::<abi::InventoryMenuV1Capacity>();
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                let request = abi::InventoryMenuManagedOpen {
                    base: abi::InventoryMenuOpen { ..*request },
                    world: slots.world.raw(),
                    controls: slots.controls.as_ptr(),
                    control_count: slots.controls.len(),
                    context: abi::Str::new(slots.context),
                    validity: dispatch_managed_validity,
                    accepts: dispatch_accept,
                    quick_move: dispatch_route,
                };
                // SAFETY: extension size checked; all inputs borrowed for this call.
                unsafe { ((*api).open_capacity)(&request, limits.as_ptr(), dispatch_capacity) }
            },
        )
    }

    /// Require the separate opt-in saved over-limit recovery interface.
    pub fn require_recovery(self) -> Result<(), InterfaceUnavailable> {
        recovery_api().map(|_| ())
    }

    /// Open exact saved wide stacks after a reduction in slot capacity. A
    /// takeable over-limit slot may be drained, but its insertion capacity
    /// remains unchanged. Optional callbacks provide candidate capacity and
    /// right-click conversion using the same rules as the other wide menus.
    #[allow(clippy::too_many_arguments)]
    pub fn open_recovery<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u32],
        capacity: Option<Capacity>,
        conversion: Option<Conversion>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        let Ok(api) = recovery_api() else {
            return false;
        };
        if limits.len() != slots.access.len()
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
            || capacity.is_some_and(|callback| {
                !std::ptr::fn_addr_eq(*ON_CAPACITY.get_or_init(|| callback), callback)
            })
            || conversion.is_some_and(|callback| {
                !std::ptr::fn_addr_eq(*ON_CONVERSION.get_or_init(|| callback), callback)
            })
        {
            return false;
        }
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                let request = abi::InventoryMenuManagedOpen {
                    base: abi::InventoryMenuOpen { ..*request },
                    world: slots.world.raw(),
                    controls: slots.controls.as_ptr(),
                    control_count: slots.controls.len(),
                    context: abi::Str::new(slots.context),
                    validity: dispatch_managed_validity,
                    accepts: dispatch_accept,
                    quick_move: dispatch_route,
                };
                // SAFETY: the interface is size checked and all arguments live through the call.
                unsafe {
                    (api.open)(
                        &request,
                        limits.as_ptr(),
                        capacity.map(|_| dispatch_capacity as abi::InventoryMenuCapacity),
                        conversion.map(|_| dispatch_conversion as abi::InventoryMenuConversion),
                    )
                }
            },
        )
    }

    /// Replace a wide view using an exact saved slot preimage. The persist
    /// callback must compare the backing record against the same preimage and
    /// commit atomically. Above-capacity counts can stay unchanged or decrease
    /// for the same item/components, never increase or change identity.
    #[allow(clippy::too_many_arguments)]
    pub fn mutate_wide_recovery<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        before: &[Option<Vec<u8>>],
        stacks: &[Option<Vec<u8>>],
        limits: &[u32],
        persist: F,
    ) -> bool {
        self.recovery_write(
            world,
            kind,
            inventory,
            access,
            Some(before),
            stacks,
            limits,
            persist,
        )
    }

    /// Refresh a wide view from an authoritative saved snapshot. The guard
    /// must only compare that snapshot with the backing record, never write.
    /// A live view supplies the previous count for any over-limit slot.
    #[allow(clippy::too_many_arguments)]
    pub fn refresh_wide_recovery<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        stacks: &[Option<Vec<u8>>],
        limits: &[u32],
        unchanged: F,
    ) -> bool {
        self.recovery_write(
            world, kind, inventory, access, None, stacks, limits, unchanged,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn recovery_write<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        before: Option<&[Option<Vec<u8>>]>,
        stacks: &[Option<Vec<u8>>],
        limits: &[u32],
        persist: F,
    ) -> bool {
        let Ok(api) = recovery_api() else {
            return false;
        };
        if access.len() != stacks.len()
            || limits.len() != stacks.len()
            || before.is_some_and(|before| before.len() != stacks.len())
        {
            return false;
        }
        let access: Vec<_> = access.iter().map(encode_access).collect();
        let before: Option<Vec<_>> = before.map(|before| {
            before
                .iter()
                .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
                .collect()
        });
        let stacks: Vec<_> = stacks
            .iter()
            .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
            .collect();
        let mut persist = Some(persist);
        // SAFETY: checked interface, borrowed arrays and synchronous guarded callback.
        unsafe {
            (api.mutate)(
                &abi::InventoryMenuMutation {
                    world: world.raw(),
                    kind: kind.0,
                    inventory,
                    stacks: stacks.as_ptr(),
                    access: access.as_ptr(),
                    count: stacks.len(),
                    persist_context: (&raw mut persist).cast(),
                    persist: persist_external::<F>,
                },
                limits.as_ptr(),
                before
                    .as_ref()
                    .map_or(std::ptr::null(), |before| before.as_ptr()),
            )
        }
    }

    fn journal_replacement_api(
        self,
    ) -> Result<*const abi::InventoryMenuV1JournalReplacement, InterfaceUnavailable> {
        if self.0.size >= size_of::<abi::InventoryMenuV1JournalReplacement>() {
            Ok(self.0.ptr.cast())
        } else {
            Err(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.journal_replacement",
                version: 1,
            })
        }
    }

    /// Compare and durably replace the backing archive and/or cell before
    /// publishing the new shared slots. Pass capacities for a wide menu.
    /// The caller owns the correspondence between slots and backing records.
    #[allow(clippy::too_many_arguments)]
    pub fn replace_journaled(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        stacks: &[Option<Vec<u8>>],
        limits: Option<&[u32]>,
        archive: Option<crate::block_output::ArchiveEdit<'_>>,
        cell: Option<crate::block_output::CellEdit<'_>>,
    ) -> bool {
        let Ok(api) = self.journal_replacement_api() else {
            return false;
        };
        if access.len() != stacks.len()
            || limits.is_some_and(|limits| limits.len() != stacks.len())
            || (archive.is_none() && cell.is_none())
        {
            return false;
        }
        if cell.as_ref().is_some_and(|cell| {
            (cell.incarnation == 0) != cell.expected.is_none()
                || cell.expected.is_some_and(<[u8]>::is_empty)
                || cell.replacement.is_some_and(<[u8]>::is_empty)
        }) {
            return false;
        }
        let access: Vec<_> = access.iter().map(encode_access).collect();
        let stacks: Vec<_> = stacks
            .iter()
            .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
            .collect();
        let archive = archive.map(|edit| abi::OutputArchiveEdit {
            key: edit.key.0,
            expected_present: edit.expected.is_some(),
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement: abi::Str::new(edit.replacement),
        });
        let cell = cell.map(|edit| abi::OutputCellEdit {
            position: edit.position,
            state: edit.state,
            incarnation: edit.incarnation,
            expected: abi::Str::new(edit.expected.unwrap_or_default()),
            replacement_state: edit.replacement_state,
            replacement: abi::Str::new(edit.replacement.unwrap_or_default()),
        });
        // SAFETY: the appended table field and every borrowed descriptor are live.
        unsafe {
            ((*api).replace_journaled)(&abi::InventoryMenuReplacement {
                world: world.raw(),
                kind: kind.0,
                inventory,
                stacks: stacks.as_ptr(),
                access: access.as_ptr(),
                count: stacks.len(),
                limits: limits.map_or(std::ptr::null(), <[u32]>::as_ptr),
                archive: archive
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                cell: cell.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
            })
        }
    }

    fn wide_api(self) -> Result<*const abi::InventoryMenuV1Wide, InterfaceUnavailable> {
        if self.0.size >= size_of::<abi::InventoryMenuV1Wide>() {
            Ok(self.0.ptr.cast())
        } else {
            Err(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.wide",
                version: 1,
            })
        }
    }

    /// Open a managed page with exact logical counts. Stack NBT uses the usual
    /// item identity/components, with an int count or a long for values beyond
    /// i32::MAX. A zero limit uses the item's native maximum. Only this
    /// extension accepts counts larger than ordinary saved ItemStacks.
    #[allow(clippy::too_many_arguments)]
    pub fn open_wide<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u32],
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        let Ok(api) = self.wide_api() else {
            return false;
        };
        if limits.len() != slots.access.len()
            || slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
        {
            return false;
        }
        open_menu(
            player,
            kind,
            inventory,
            title,
            slots.access,
            load,
            |request| {
                let request = abi::InventoryMenuManagedOpen {
                    base: abi::InventoryMenuOpen { ..*request },
                    world: slots.world.raw(),
                    controls: slots.controls.as_ptr(),
                    control_count: slots.controls.len(),
                    context: abi::Str::new(slots.context),
                    validity: dispatch_managed_validity,
                    accepts: dispatch_accept,
                    quick_move: dispatch_route,
                };
                // SAFETY: table size checked; request and limits borrowed synchronously.
                unsafe { ((*api).open_wide)(&request, limits.as_ptr()) }
            },
        )
    }

    /// Change exact slots and their logical capacities with a guarded backing
    /// record write. A downgrade that would leave any overfull slot fails.
    #[allow(clippy::too_many_arguments)]
    pub fn mutate_wide<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        stacks: &[Option<Vec<u8>>],
        limits: &[u32],
        persist: F,
    ) -> bool {
        let Ok(api) = self.wide_api() else {
            return false;
        };
        if access.len() != stacks.len() || limits.len() != stacks.len() {
            return false;
        }
        let access: Vec<_> = access.iter().map(encode_access).collect();
        let stacks: Vec<_> = stacks
            .iter()
            .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
            .collect();
        let mut persist = Some(persist);
        // SAFETY: all arrays and persistence context are live for the synchronous call.
        unsafe {
            ((*api).mutate_wide)(
                &abi::InventoryMenuMutation {
                    world: world.raw(),
                    kind: kind.0,
                    inventory,
                    stacks: stacks.as_ptr(),
                    access: access.as_ptr(),
                    count: stacks.len(),
                    persist_context: (&raw mut persist).cast(),
                    persist: persist_external::<F>,
                },
                limits.as_ptr(),
            )
        }
    }

    pub fn require_infinity(self) -> Result<(), InterfaceUnavailable> {
        infinity_api().map(|_| ())
    }

    pub fn gamemaster(self, player: &Player<'_>) -> bool {
        // SAFETY: the checked extension borrows a live player for this call.
        infinity_api().is_ok_and(|api| unsafe { (api.gamemaster)(player.raw) })
    }

    pub fn require_limits(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(
                abi::InventoryMenuV1Managed,
                open_limited
            ))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "moddedmc:inventory_menu.open_limited",
                version: 1,
            })
    }

    pub fn register(
        self,
        registry: &mut Registry<'_>,
        on_change: OnManagedChange,
        on_action: OnAction,
        on_validity: OnValidity,
        on_accept: OnAccept,
        on_route: OnRoute,
    ) -> Result<MenuKind, RegistrationError> {
        ON_MANAGED_CHANGE
            .set(on_change)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_MANAGED_VALIDITY
            .set(on_validity)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_MANAGED_ACTION
            .set(on_action)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_ACCEPT
            .set(on_accept)
            .map_err(|_| RegistrationError::DuplicateId)?;
        ON_ROUTE
            .set(on_route)
            .map_err(|_| RegistrationError::DuplicateId)?;
        let api = self
            .0
            .upto(std::mem::offset_of!(
                abi::InventoryMenuV1Managed,
                register_managed
            ))
            .ok_or(RegistrationError::InvalidDefinition)?;
        let mut kind = 0;
        // SAFETY: the checked table and borrowed registry/output are live.
        RegistrationError::from_code(unsafe {
            ((*api).register_managed)(registry.reg, dispatch_managed, &raw mut kind)
        })?;
        // SAFETY: register_managed lies after the complete actions prefix.
        RegistrationError::from_code(unsafe {
            ((*api).base.base.on_action)(registry.reg, dispatch_managed_action)
        })?;
        Ok(MenuKind(kind))
    }

    pub fn open<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        self.open_with_display_name(player, kind, inventory, (title, None), slots, load)
    }

    /// Open the same managed view with an optional bounded NBT display name.
    /// On older hosts all controls continue to work under the ordinary title.
    pub fn open_with_display_name<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: (&str, Option<&[u8]>),
        slots: ManagedSlots<'_>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        self.open_inner(
            player, kind, inventory, title, slots, None, None, None, load,
        )
    }

    /// Limits contain one entry per container slot. Zero keeps the native limit.
    #[allow(clippy::too_many_arguments)]
    pub fn open_limited<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u8],
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if limits.len() != slots.access.len() {
            return false;
        }
        self.open_inner(
            player,
            kind,
            inventory,
            (title, None),
            slots,
            Some(limits),
            None,
            None,
            load,
        )
    }

    /// Require exclusive workstations that return selected slots on close.
    pub fn require_return(self) -> Result<(), InterfaceUnavailable> {
        return_api().map(|_| ())
    }

    /// Open a private workstation. Use a stable inventory id for this player
    /// and reload any saved slots left by an interrupted or rejected return.
    /// The host returns each selected takeable stack in ascending slot order.
    #[allow(clippy::too_many_arguments)]
    pub fn open_returning<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u8],
        return_slots: u64,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        self.open_with_close(
            player,
            kind,
            inventory,
            title,
            slots,
            limits,
            CloseInputs::Inventory(return_slots),
            load,
        )
    }

    /// Require ground drops on close, in addition to inventory returns.
    pub fn require_ground_returns(self) -> Result<(), InterfaceUnavailable> {
        dropping_api().map(|_| ())
    }

    /// Open an exclusive workstation with an explicit destination for its inputs.
    /// Ground items spawn at the player's block position. A rejected or interrupted
    /// settlement leaves every unpaid slot in the backing record.
    #[allow(clippy::too_many_arguments)]
    pub fn open_with_close<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u8],
        close: CloseInputs,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if matches!(close, CloseInputs::Inventory(0) | CloseInputs::Ground(0))
            || limits.len() != slots.access.len()
        {
            return false;
        }
        self.open_inner(
            player,
            kind,
            inventory,
            (title, None),
            slots,
            Some(limits),
            None,
            Some(close),
            load,
        )
    }

    /// Open managed slots with extraction policies. Limits and policies must cover every slot.
    #[allow(clippy::too_many_arguments)]
    pub fn open_infinite<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: &str,
        slots: ManagedSlots<'_>,
        limits: &[u8],
        policies: &[Infinity],
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        if self.require_infinity().is_err()
            || limits.len() != slots.access.len()
            || policies.len() != slots.access.len()
        {
            return false;
        }
        let encoded: Vec<_> = slots
            .access
            .iter()
            .zip(policies)
            .map(|(access, policy)| encode_access(access) | policy.bits())
            .collect();
        self.open_inner(
            player,
            kind,
            inventory,
            (title, None),
            slots,
            Some(limits),
            Some(&encoded),
            None,
            load,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_inner<F>(
        self,
        player: &Player<'_>,
        kind: MenuKind,
        inventory: u64,
        title: (&str, Option<&[u8]>),
        slots: ManagedSlots<'_>,
        limits: Option<&[u8]>,
        encoded: Option<&[u8]>,
        close: Option<CloseInputs>,
        load: F,
    ) -> bool
    where
        F: FnOnce() -> Option<Vec<Option<Vec<u8>>>>,
    {
        let Some(api) = self.0.upto(std::mem::offset_of!(
            abi::InventoryMenuV1Managed,
            open_managed
        )) else {
            return false;
        };
        if slots.context.len() > abi::MAX_MENU_VALIDITY_CONTEXT
            || limits.is_some() && self.require_limits().is_err()
        {
            return false;
        }
        open_menu(
            player,
            kind,
            inventory,
            title.0,
            slots.access,
            load,
            |request| {
                // SAFETY: the host borrows this request and copies the view context.
                unsafe {
                    let request = abi::InventoryMenuManagedOpen {
                        base: abi::InventoryMenuOpen {
                            access: encoded.map_or(request.access, |access| access.as_ptr()),
                            ..*request
                        },
                        world: slots.world.raw(),
                        controls: slots.controls.as_ptr(),
                        control_count: slots.controls.len(),
                        context: abi::Str::new(slots.context),
                        validity: dispatch_managed_validity,
                        accepts: dispatch_accept,
                        quick_move: dispatch_route,
                    };
                    match (limits, close) {
                        (Some(limits), Some(CloseInputs::Inventory(mask))) => return_api()
                            .is_ok_and(|table| (table.open)(&request, limits.as_ptr(), mask)),
                        (Some(limits), Some(CloseInputs::Ground(mask))) => dropping_api()
                            .is_ok_and(|table| {
                                (table.open_dropping)(&request, limits.as_ptr(), mask)
                            }),
                        (Some(limits), None) => ((*api).open_limited)(&request, limits.as_ptr()),
                        (None, None) => {
                            if let Some(name) = title.1
                                && let Ok(named) = display_name_api()
                            {
                                (named.open_named_managed)(&request, abi::Str::new(name))
                            } else {
                                ((*api).open_managed)(&request)
                            }
                        }
                        (None, Some(_)) => false,
                    }
                }
            },
        )
    }

    /// Replace slots and shared access only if the backing record is committed successfully.
    /// Use a compare-and-write in the persistence closure to reject stale snapshots.
    pub fn mutate<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[Access],
        stacks: &[Option<Vec<u8>>],
        persist: F,
    ) -> bool {
        let access: Vec<_> = access.iter().map(encode_access).collect();
        self.mutate_encoded(world, kind, inventory, &access, stacks, persist)
    }

    fn mutate_encoded<F: FnOnce() -> bool>(
        self,
        world: World<'_>,
        kind: MenuKind,
        inventory: u64,
        access: &[u8],
        stacks: &[Option<Vec<u8>>],
        persist: F,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(abi::InventoryMenuV1Managed, mutate))
        else {
            return false;
        };
        if access.len() != stacks.len() {
            return false;
        }
        let stacks: Vec<_> = stacks
            .iter()
            .map(|stack| stack.as_deref().map_or(abi::Str::EMPTY, abi::Str::new))
            .collect();
        let mut persist = Some(persist);
        // SAFETY: all borrowed arrays and the synchronous callback context are live.
        unsafe {
            ((*api).mutate)(&abi::InventoryMenuMutation {
                world: world.raw(),
                kind: kind.0,
                inventory,
                stacks: stacks.as_ptr(),
                access: access.as_ptr(),
                count: stacks.len(),
                persist_context: (&raw mut persist).cast(),
                persist: persist_external::<F>,
            })
        }
    }
}
