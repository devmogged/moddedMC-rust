//! Add-on track registration and lifecycle.
use crate::{
    InterfacePrefix, InterfaceUnavailable, RegistrationError, Registry, abi,
    content::{ContentEvent, World},
    interaction::{ItemUse, ItemUseResult, UseOnBlock, UseResult},
};

pub const NAME: &str = "create:tracks";
pub const VERSION: u32 = 1;

type RegisterTrack =
    unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, abi::Str, abi::Str) -> i32;

#[repr(C)]
pub struct Table {
    pub size: usize,
    /// reg, block/item ID, display name, material ID, block model prefix, item model.
    pub register: RegisterTrack,
    pub events: abi::ContentTick,
    pub use_item: abi::UseOnBlockFn,
    pub register_without_collision: RegisterTrack,
    /// reg, block ID, display name, graph material, piece model root.
    pub register_mixed_crossing:
        unsafe extern "C" fn(abi::Reg, abi::Str, abi::Str, abi::Str, abi::Str) -> i32,
    /// reg, block/item ID, display name, material ID, block model prefix, item model, gauge, collision.
    pub register_gauged: unsafe extern "C" fn(
        abi::Reg,
        abi::Str,
        abi::Str,
        abi::Str,
        abi::Str,
        abi::Str,
        u8,
        bool,
    ) -> i32,
    /// Register an addon bogey block for station assembly using its gauge and wheel spacing.
    pub add_bogey: unsafe extern "C" fn(abi::Str, u8, f64) -> bool,
    /// Register a non-directional train stop block mounted above or below straight rails.
    pub add_buffer: unsafe extern "C" fn(abi::Str) -> bool,
    pub add_track_fixture: unsafe extern "C" fn(abi::UseBlockFn, abi::ContentTick) -> bool,
    pub bind_operator: unsafe extern "C" fn(abi::WorldRef, *const [u8; 16], *const [u8; 16]) -> i32,
    pub dispatch_train: unsafe extern "C" fn(abi::WorldRef, *const TrainDispatch) -> bool,
    /// Set the default small bogey and its matching large bogey for one gauge.
    /// The large ID is empty for a fixed-size monorail bogey.
    pub add_bogey_sizes: unsafe extern "C" fn(u8, abi::Str, abi::Str) -> bool,
    /// The current graph aspect at a loaded signal block. Zero means invalid or absent.
    pub signal_aspect: unsafe extern "C" fn(abi::WorldRef, crate::Pos) -> u8,
    pub declare_liquid_fuel: unsafe extern "C" fn(abi::Str, u32, bool, FuelTicks) -> bool,
    /// Return schedules held by the operator. A null recipient drops them at the operator.
    pub return_operator_schedules:
        unsafe extern "C" fn(abi::WorldRef, abi::EntityRef, *const [u8; 16]) -> bool,
    pub declare_portable_train: unsafe extern "C" fn(*const PortableTrain) -> bool,
    pub use_portable_in_air: abi::ItemUseFn,
    pub declare_portable_train_sound: unsafe extern "C" fn(abi::Str, abi::Str) -> bool,
    pub set_bogey_pathfinding_gauges: unsafe extern "C" fn(abi::Str, u8) -> bool,
    pub declare_universal_material: unsafe extern "C" fn(abi::Str) -> bool,
    /// Supply tie, left rail and right rail item model IDs for curves of a registered material.
    pub declare_curve_parts: unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, abi::Str) -> bool,
    pub declare_switch: unsafe extern "C" fn(abi::Str, u16) -> bool,
    pub cycle_switch: unsafe extern "C" fn(abi::WorldRef, crate::Pos, u8) -> bool,
    pub switch_output: unsafe extern "C" fn(abi::WorldRef, crate::Pos) -> u8,
    pub enable_automatic_switch: unsafe extern "C" fn(abi::Str) -> bool,
    pub declare_coupler: unsafe extern "C" fn(abi::Str, bool) -> bool,
    pub coupler_output: unsafe extern "C" fn(abi::WorldRef, crate::Pos) -> u8,
    /// Emits the train name at each occupied target to sink key 0 or 1.
    pub inspect_coupler:
        unsafe extern "C" fn(abi::WorldRef, crate::Pos, abi::Sink) -> CouplerStatus,
    /// Enable the articulated pump renderer for a registered portable train.
    pub declare_portable_pump:
        unsafe extern "C" fn(abi::Str, abi::Str, abi::Str, abi::Str, abi::Str) -> bool,
    /// Refresh (or release with zero inputs) a non-player carriage-seat control lease.
    pub submit_seated_controls:
        unsafe extern "C" fn(abi::WorldRef, *const [u8; 16], *const [u8; 6]) -> bool,
    /// Enable Railways' nearby-station parking and optional Creative origin range waiver.
    pub configure_railways_relocation: extern "C" fn(bool) -> bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CouplerStatus {
    pub output: u8,
    pub valid_targets: bool,
    pub mode_blocked: bool,
}

/// A solid deck, two spinning axles, and an animated lever on a single bogey.
#[repr(C)]
pub struct PortableTrain {
    pub item: abi::Str,
    pub deck_model: abi::Str,
    pub axle_model: abi::Str,
    pub lever_model: abi::Str,
    pub wheel_spacing: f64,
    pub wheel_radius: f64,
    pub speed_scale: f64,
    pub turn_scale: f64,
    pub hunger_multiplier: f32,
    pub gauge: Gauge,
}

/// Returns the running time of one measure of the borrowed fluid ID.
pub type FuelTicks = unsafe extern "C" fn(abi::Str) -> u32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum SignalAspect {
    Invalid = 0,
    Red = 1,
    Yellow = 2,
    Green = 3,
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum SwitchAction {
    Cycle,
    Left,
    Right,
}

#[repr(C)]
pub struct TrainDispatch {
    pub train: i32,
    pub owner: [u8; 16],
    pub operator: [u8; 16],
    pub destination: crate::Pos,
    pub yaw: f32,
    pub flag_state: u32,
}

#[derive(Clone, Copy)]
pub struct Tracks(InterfacePrefix<Table>);

pub fn require() -> Result<Tracks, InterfaceUnavailable> {
    // SAFETY: Create publishes this static C table under NAME and VERSION.
    unsafe {
        InterfacePrefix::require(
            NAME,
            VERSION,
            std::mem::offset_of!(Table, register_without_collision),
        )
    }
    .map(Tracks)
}

pub struct StandardTrack<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub material: &'a str,
    pub model_prefix: &'a str,
    pub item_model: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Gauge {
    Standard = 0,
    Narrow = 1,
    Wide = 2,
    Monorail = 3,
}

impl Tracks {
    /// Enable wrench-selectable automatic routing on a declared switch block.
    pub fn enable_automatic_switch(self, block: &str) -> Option<bool> {
        let table = self
            .0
            .upto(std::mem::offset_of!(Table, enable_automatic_switch))?;
        // SAFETY: the checked member borrows the block identifier.
        Some(unsafe { ((&raw const (*table).enable_automatic_switch).read())(block.into()) })
    }

    /// Register a coupler whose second target follows its adjustable spacing.
    pub fn declare_coupler(self, block: &str, strict: bool) -> Option<bool> {
        let table = self.0.upto(std::mem::offset_of!(Table, declare_coupler))?;
        // SAFETY: the checked member borrows the block identifier.
        Some(unsafe { ((&raw const (*table).declare_coupler).read())(block.into(), strict) })
    }

    /// Return the native coupler's occupied-target and action bits.
    pub fn coupler_output(self, world: World<'_>, position: crate::Pos) -> u8 {
        let Some(table) = self.0.upto(std::mem::offset_of!(Table, coupler_output)) else {
            return 0;
        };
        // SAFETY: the checked member borrows the world for this call.
        unsafe { ((&raw const (*table).coupler_output).read())(world.raw(), position) }
    }

    pub fn inspect_coupler(
        self,
        world: World<'_>,
        position: crate::Pos,
    ) -> Option<(CouplerStatus, [String; 2])> {
        unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, key: u64, name: abi::Str) {
            if key < 2 && !name.ptr.is_null() && name.len <= 256 {
                // SAFETY: this synchronous sink owns the array and borrows the name.
                let names = unsafe { &mut *ctx.cast::<[String; 2]>() };
                names[key as usize] = unsafe { name.str() }.into();
            }
        }

        let table = self.0.upto(std::mem::offset_of!(Table, inspect_coupler))?;
        let mut names = [String::new(), String::new()];
        let sink = abi::Sink {
            ctx: (&raw mut names).cast(),
            put: collect,
        };
        // SAFETY: the world and sink are valid for the duration of this call.
        let status =
            unsafe { ((&raw const (*table).inspect_coupler).read())(world.raw(), position, sink) };
        Some((status, names))
    }

    /// Register a straight-track targeting block with facing and locked states.
    pub fn declare_switch(self, block: &str, placement_range: u16) -> Option<bool> {
        let table = self.0.upto(std::mem::offset_of!(Table, declare_switch))?;
        // SAFETY: the checked member borrows the block ID during this call.
        Some(unsafe {
            ((&raw const (*table).declare_switch).read())(block.into(), placement_range)
        })
    }

    /// Change to an available exit, subject to the switch's lock.
    pub fn cycle_switch(
        self,
        world: World<'_>,
        position: crate::Pos,
        action: SwitchAction,
    ) -> bool {
        let Some(table) = self.0.upto(std::mem::offset_of!(Table, cycle_switch)) else {
            return false;
        };
        // SAFETY: the checked member borrows the world for this call.
        unsafe { ((&raw const (*table).cycle_switch).read())(world.raw(), position, action as u8) }
    }

    /// Return the current exit as straight (0), left (1), or right (2).
    pub fn switch_output(self, world: World<'_>, position: crate::Pos) -> u8 {
        let Some(table) = self.0.upto(std::mem::offset_of!(Table, switch_output)) else {
            return 0;
        };
        // SAFETY: the checked member borrows the world for this call.
        unsafe { ((&raw const (*table).switch_output).read())(world.raw(), position) }
    }

    pub fn declare_curve_parts(
        self,
        material: &str,
        tie: &str,
        left: &str,
        right: &str,
    ) -> Option<bool> {
        let table = self
            .0
            .upto(std::mem::offset_of!(Table, declare_curve_parts))?;
        // SAFETY: the checked table contains this member; the provider copies the borrowed IDs.
        Some(unsafe {
            ((&raw const (*table).declare_curve_parts).read())(
                material.into(),
                tie.into(),
                left.into(),
                right.into(),
            )
        })
    }

    /// Queue delivery after the empty-hand interaction releases the player's borrowed hand.
    pub fn collect_operator_schedules(
        self,
        world: World<'_>,
        operator: crate::entities::Entity<'_>,
        recipient: [u8; 16],
    ) -> bool {
        self.return_operator_schedules(world, operator, Some(&recipient))
    }

    pub fn drop_operator_schedules(
        self,
        world: World<'_>,
        operator: crate::entities::Entity<'_>,
    ) -> bool {
        self.return_operator_schedules(world, operator, None)
    }

    fn return_operator_schedules(
        self,
        world: World<'_>,
        operator: crate::entities::Entity<'_>,
        recipient: Option<&[u8; 16]>,
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(Table, return_operator_schedules))
        else {
            return false;
        };
        // SAFETY: the checked member borrows the world, operator and optional UUID for the call.
        unsafe {
            ((&raw const (*api).return_operator_schedules).read())(
                world.raw(),
                operator.raw(),
                recipient.map_or(std::ptr::null(), std::ptr::from_ref),
            )
        }
    }

    /// Assign a loop that follows this portable train whenever it moves.
    pub fn declare_portable_train_sound(self, item: &str, sound: &str) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(Table, declare_portable_train_sound))
        else {
            return false;
        };
        // SAFETY: the provider copies both borrowed identifiers during registration.
        unsafe {
            ((&raw const (*table).declare_portable_train_sound).read())(item.into(), sound.into())
        }
    }

    /// Select the pump linkage profile, with additional first-person handle,
    /// coupling rod, large cog and small cog models in that order.
    pub fn declare_portable_pump(self, item: &str, models: [&str; 4]) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(Table, declare_portable_pump))
        else {
            return false;
        };
        // SAFETY: the provider copies all borrowed model identifiers during registration.
        unsafe {
            ((&raw const (*table).declare_portable_pump).read())(
                item.into(),
                models[0].into(),
                models[1].into(),
                models[2].into(),
                models[3].into(),
            )
        }
    }

    /// Register an item that the track service places directly on its graph.
    ///
    /// # Safety
    /// The specification's strings must remain readable for this call.
    pub unsafe fn declare_portable_train(self, train: &PortableTrain) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(Table, declare_portable_train))
        else {
            return false;
        };
        // SAFETY: the provider copies the specification and all model IDs during the call.
        unsafe { ((&raw const (*table).declare_portable_train).read())(train) }
    }

    pub fn use_portable_in_air(self, context: &mut ItemUse<'_>) -> ItemUseResult {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(Table, use_portable_in_air))
        else {
            return ItemUseResult::Pass;
        };
        // SAFETY: the provider uses the host's normal borrowed item-use context.
        unsafe { context.forward((&raw const (*table).use_portable_in_air).read()) }
    }

    /// Set the track gauges an already registered bogey can use in a scheduled route.
    pub fn set_bogey_pathfinding_gauges(self, bogey: &str, gauges: &[Gauge]) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(Table, set_bogey_pathfinding_gauges))?;
        let mask = gauges
            .iter()
            .fold(0, |mask, &gauge| mask | (1 << gauge as u8));
        // SAFETY: the checked member only borrows the identifier for this call.
        Some(unsafe {
            ((&raw const (*api).set_bogey_pathfinding_gauges).read())(bogey.into(), mask)
        })
    }

    /// Admit a registered track material to routes for every nonempty common bogey gauge set.
    pub fn declare_universal_material(self, material: &str) -> Option<bool> {
        let api = self
            .0
            .upto(std::mem::offset_of!(Table, declare_universal_material))?;
        // SAFETY: the checked member only borrows the identifier for this call.
        Some(unsafe { ((&raw const (*api).declare_universal_material).read())(material.into()) })
    }

    pub fn require_bogey_sizes(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, add_bogey_sizes))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.add_bogey_sizes",
                version: VERSION,
            })
    }

    pub fn add_bogey_sizes(self, gauge: Gauge, small: &str, large: &str) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(Table, add_bogey_sizes)) else {
            return false;
        };
        // SAFETY: checked appended member and synchronously borrowed names.
        unsafe { ((*api).add_bogey_sizes)(gauge as u8, small.into(), large.into()) }
    }

    pub fn add_bogey(self, id: &str, gauge: Gauge, wheel_spacing: f64) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(Table, add_bogey)) else {
            return false;
        };
        // SAFETY: checked service member and a synchronous string borrow.
        unsafe { ((*api).add_bogey)(id.into(), gauge as u8, wheel_spacing) }
    }

    pub fn add_buffer(self, id: &str) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(Table, add_buffer)) else {
            return false;
        };
        // SAFETY: checked service member and a synchronous string borrow.
        unsafe { ((*api).add_buffer)(id.into()) }
    }

    /// # Safety
    /// The callbacks must obey the normal interaction and content tick borrow contracts.
    pub unsafe fn add_track_fixture(
        self,
        use_block: abi::UseBlockFn,
        events: abi::ContentTick,
    ) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(Table, add_track_fixture)) else {
            return false;
        };
        // SAFETY: the checked service stores borrowed-callback function pointers.
        unsafe { ((*api).add_track_fixture)(use_block, events) }
    }

    pub fn bind_operator(
        self,
        world: World<'_>,
        owner: [u8; 16],
        operator: [u8; 16],
    ) -> Option<i32> {
        let api = self.0.upto(std::mem::offset_of!(Table, bind_operator))?;
        // SAFETY: the world and UUIDs are borrowed synchronously.
        let id =
            unsafe { ((*api).bind_operator)(world.raw(), &raw const owner, &raw const operator) };
        (id > 0).then_some(id)
    }

    pub fn dispatch_train(self, world: World<'_>, request: &TrainDispatch) -> bool {
        let Some(api) = self.0.upto(std::mem::offset_of!(Table, dispatch_train)) else {
            return false;
        };
        // SAFETY: the world and request are borrowed synchronously.
        unsafe { ((*api).dispatch_train)(world.raw(), request) }
    }

    pub fn require_seated_controls(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, submit_seated_controls))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.submit_seated_controls",
                version: VERSION,
            })
    }

    pub fn require_railways_relocation(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, configure_railways_relocation))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.configure_railways_relocation",
                version: VERSION,
            })
    }

    pub fn configure_railways_relocation(self, unlimited_creative: bool) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(Table, configure_railways_relocation))
        else {
            return false;
        };
        // SAFETY: the appended member is present in the checked service prefix.
        unsafe { ((*api).configure_railways_relocation)(unlimited_creative) }
    }

    /// Forward, backward, left, right, brake, horn strengths (each 0–15).
    /// The provider checks the live UUID, carriage seat and driver/schedule ownership.
    pub fn submit_seated_controls(
        self,
        world: World<'_>,
        rider: [u8; 16],
        strengths: [u8; 6],
    ) -> bool {
        let Some(api) = self
            .0
            .upto(std::mem::offset_of!(Table, submit_seated_controls))
        else {
            return false;
        };
        // SAFETY: checked service member and synchronous borrows of the world and inputs.
        unsafe {
            ((*api).submit_seated_controls)(world.raw(), &raw const rider, &raw const strengths)
        }
    }

    pub fn require_signal_aspect(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, signal_aspect))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.signal_aspect",
                version: VERSION,
            })
    }

    pub fn signal_aspect(self, world: World<'_>, position: crate::Pos) -> SignalAspect {
        let Some(api) = self.0.upto(std::mem::offset_of!(Table, signal_aspect)) else {
            return SignalAspect::Invalid;
        };
        // SAFETY: the checked field exists and the world is borrowed synchronously.
        match unsafe { ((&raw const (*api).signal_aspect).read())(world.raw(), position) } {
            1 => SignalAspect::Red,
            2 => SignalAspect::Yellow,
            3 => SignalAspect::Green,
            _ => SignalAspect::Invalid,
        }
    }

    /// Declare the mounted tank family and amount consumed to power a train.
    ///
    /// # Safety
    /// The callback borrows a UTF-8 fluid ID and must remain callable while loaded.
    pub unsafe fn declare_liquid_fuel(
        self,
        tank: &str,
        measure: u32,
        require_fuel: bool,
        ticks: FuelTicks,
    ) -> bool {
        let Some(table) = self
            .0
            .upto(std::mem::offset_of!(Table, declare_liquid_fuel))
        else {
            return false;
        };
        // SAFETY: the checked field borrows the family and stores a process-lifetime callback.
        unsafe {
            ((&raw const (*table).declare_liquid_fuel).read())(
                tank.into(),
                measure,
                require_fuel,
                ticks,
            )
        }
    }

    /// Register the standard track states and their normal placement callback.
    pub fn register(
        self,
        reg: &mut Registry<'_>,
        track: &StandardTrack<'_>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the validated prefix contains register.
        let register = unsafe { (&raw const (*self.0.ptr).register).read() };
        Self::register_using(register, reg, track)
    }

    /// Require support for tracks with empty collision geometry.
    pub fn require_without_collision(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, register_without_collision))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.register_without_collision",
                version: VERSION,
            })
    }

    /// Register a track whose state supplies no collision geometry.
    pub fn register_without_collision(
        self,
        reg: &mut Registry<'_>,
        track: &StandardTrack<'_>,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(Table, register_without_collision))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: upto checked the complete appended field.
        let register = unsafe { (&raw const (*table).register_without_collision).read() };
        Self::register_using(register, reg, track)
    }

    /// Require support for a block with two independently oriented track pieces.
    pub fn require_mixed_crossing(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, register_mixed_crossing))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.register_mixed_crossing",
                version: VERSION,
            })
    }

    /// Register the add-on-owned mixed crossing and its saved material-pair format.
    pub fn register_mixed_crossing(
        self,
        reg: &mut Registry<'_>,
        id: &str,
        name: &str,
        graph_material: &str,
        model_root: &str,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(Table, register_mixed_crossing))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the checked field exists and the registrar and strings are live for the call.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).register_mixed_crossing).read())(
                reg.reg,
                id.into(),
                name.into(),
                graph_material.into(),
                model_root.into(),
            )
        })
    }

    pub fn require_gauges(self) -> Result<(), InterfaceUnavailable> {
        self.0
            .upto(std::mem::offset_of!(Table, register_gauged))
            .map(|_| ())
            .ok_or(InterfaceUnavailable {
                name: "create:tracks.register_gauged",
                version: VERSION,
            })
    }

    /// Register a material with its rail gauge and collision behavior.
    pub fn register_gauged(
        self,
        reg: &mut Registry<'_>,
        track: &StandardTrack<'_>,
        gauge: Gauge,
        has_collision: bool,
    ) -> Result<(), RegistrationError> {
        let table = self
            .0
            .upto(std::mem::offset_of!(Table, register_gauged))
            .ok_or(RegistrationError::InvalidDefinition)?;
        // SAFETY: the gauge field is present and the provider borrows the registrar and strings.
        RegistrationError::from_code(unsafe {
            ((&raw const (*table).register_gauged).read())(
                reg.reg,
                track.id.into(),
                track.name.into(),
                track.material.into(),
                track.model_prefix.into(),
                track.item_model.into(),
                gauge as u8,
                has_collision,
            )
        })
    }

    fn register_using(
        register: RegisterTrack,
        reg: &mut Registry<'_>,
        track: &StandardTrack<'_>,
    ) -> Result<(), RegistrationError> {
        // SAFETY: the provider borrows the registrar and strings synchronously.
        let result = unsafe {
            register(
                reg.reg,
                track.id.into(),
                track.name.into(),
                track.material.into(),
                track.model_prefix.into(),
                track.item_model.into(),
            )
        };
        RegistrationError::from_code(result)
    }

    /// Forward the track owner's content events from its tick callback.
    pub fn events(self, world: World<'_>, tick: u64, events: &[ContentEvent]) {
        // SAFETY: the callback borrows the world and the event array synchronously.
        unsafe {
            ((&raw const (*self.0.ptr).events).read())(
                world.as_raw(),
                tick,
                events.as_ptr(),
                events.len(),
            )
        };
    }

    /// Use a registered standard track through Create's track item behavior.
    pub fn use_item(self, context: &mut UseOnBlock<'_>) -> UseResult {
        // SAFETY: the validated prefix contains use_item.
        let callback = unsafe { (&raw const (*self.0.ptr).use_item).read() };
        context.forward(callback)
    }
}
