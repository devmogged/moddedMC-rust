use std::panic::{AssertUnwindSafe, catch_unwind};

use moddedmc_api::{
    RegistrationError, Registry, abi, interaction,
    services::{
        self,
        create_tracks::{
            CouplerStatus, FuelTicks, Gauge, NAME, PortableTrain, StandardTrack, SwitchAction,
            Table, TrainDispatch, VERSION,
        },
    },
};

static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    register,
    events,
    use_item,
    register_without_collision,
    register_mixed_crossing,
    register_gauged,
    add_bogey,
    add_buffer,
    add_track_fixture,
    bind_operator,
    dispatch_train,
    add_bogey_sizes,
    signal_aspect,
    declare_liquid_fuel,
    return_operator_schedules,
    declare_portable_train,
    use_portable_in_air,
    declare_portable_train_sound,
    set_bogey_pathfinding_gauges,
    declare_universal_material,
    declare_curve_parts,
    declare_switch,
    cycle_switch,
    switch_output,
    enable_automatic_switch,
    declare_coupler,
    coupler_output,
    inspect_coupler,
    declare_portable_pump,
    submit_seated_controls,
};

static RELOCATION: services::create_train_relocation::Table =
    services::create_train_relocation::Table {
        size: size_of::<services::create_train_relocation::Table>(),
        configure_railways: configure_railways_relocation,
    };

extern "C" fn configure_railways_relocation(unlimited_creative: bool) -> bool {
    super::relocation::configure_railways(unlimited_creative)
}

static SWITCH_VIEWS: services::create_switch_views::Table = services::create_switch_views::Table {
    size: std::mem::size_of::<services::create_switch_views::Table>(),
    revision: switch_revision,
    visit: visit_switches,
};

extern "C" fn switch_revision() -> u64 {
    super::switches::view_revision()
}

unsafe extern "C" fn visit_switches(
    world: abi::WorldRef,
    ctx: *mut std::ffi::c_void,
    visit: services::create_switch_views::Visit,
) -> bool {
    catch_unwind(|| {
        // SAFETY: world and visitor context are borrowed for this synchronous call.
        let Some(views) =
            (unsafe { services::with_borrowed_world(world, super::switches::views) }).flatten()
        else {
            return false;
        };
        for view in &views {
            // SAFETY: each snapshot lives until the visitor returns.
            unsafe { visit(ctx, view) };
        }
        true
    })
    .unwrap_or(false)
}

unsafe extern "C" fn enable_automatic_switch(block: abi::Str) -> bool {
    catch_unwind(|| {
        if block.ptr.is_null() || !(3..=256).contains(&block.len) {
            return false;
        }
        // SAFETY: the caller borrows the block ID for this call.
        super::switches::enable_automatic(unsafe { block.str() })
    })
    .unwrap_or(false)
}

unsafe extern "C" fn declare_coupler(block: abi::Str, strict: bool) -> bool {
    catch_unwind(|| {
        if block.ptr.is_null() || !(3..=256).contains(&block.len) {
            return false;
        }
        // SAFETY: the caller borrows the ID during registration.
        super::couplers::declare(unsafe { block.str() }, strict)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn coupler_output(world: abi::WorldRef, position: moddedmc_api::Pos) -> u8 {
    catch_unwind(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return 0;
        };
        // SAFETY: the SDK borrows the world during this call.
        unsafe {
            services::with_borrowed_world(world, |world| {
                super::couplers::output(world, content, position)
            })
        }
        .flatten()
        .unwrap_or(0)
    })
    .unwrap_or(0)
}

unsafe extern "C" fn inspect_coupler(
    world: abi::WorldRef,
    position: moddedmc_api::Pos,
    sink: abi::Sink,
) -> CouplerStatus {
    catch_unwind(|| {
        let &content = crate::CONTENT.get()?;
        // SAFETY: both the world and result sink are borrowed for this call.
        unsafe {
            services::with_borrowed_world(world, |world| {
                super::couplers::inspect(world, content, position, |index, name| {
                    (sink.put)(sink.ctx, index, name.into());
                })
            })
        }
        .flatten()
    })
    .ok()
    .flatten()
    .unwrap_or_default()
}

unsafe extern "C" fn declare_switch(block: abi::Str, range: u16) -> bool {
    catch_unwind(|| {
        if block.ptr.is_null() || !(3..=256).contains(&block.len) {
            return false;
        }
        // SAFETY: the caller borrows the block ID for this call.
        super::switches::declare(unsafe { block.str() }, range)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn cycle_switch(
    world: abi::WorldRef,
    position: moddedmc_api::Pos,
    action: u8,
) -> bool {
    catch_unwind(|| {
        let action = match action {
            0 => SwitchAction::Cycle,
            1 => SwitchAction::Left,
            2 => SwitchAction::Right,
            _ => return false,
        };
        let Some(&content) = crate::CONTENT.get() else {
            return false;
        };
        // SAFETY: the SDK borrows the world during this call.
        unsafe {
            services::with_borrowed_world(world, |world| {
                super::switches::cycle(world, content, position, action).is_some()
            })
        }
        .unwrap_or(false)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn switch_output(world: abi::WorldRef, position: moddedmc_api::Pos) -> u8 {
    catch_unwind(|| {
        // SAFETY: the SDK borrows the world during this call.
        unsafe {
            services::with_borrowed_world(world, |world| super::switches::output(world, position))
        }
        .flatten()
        .unwrap_or(0)
    })
    .unwrap_or(0)
}

unsafe extern "C" fn declare_curve_parts(
    material: abi::Str,
    tie: abi::Str,
    left: abi::Str,
    right: abi::Str,
) -> bool {
    catch_unwind(|| {
        if [material, tie, left, right]
            .iter()
            .any(|id| id.ptr.is_null() || !(3..=256).contains(&id.len))
        {
            return false;
        }
        // SAFETY: the caller borrows all four IDs for registration only.
        unsafe {
            super::runtime::declare_curve_parts(
                material.str(),
                [tie.str(), left.str(), right.str()],
            )
        }
    })
    .unwrap_or(false)
}

unsafe extern "C" fn return_operator_schedules(
    world: abi::WorldRef,
    operator: abi::EntityRef,
    recipient: *const [u8; 16],
) -> bool {
    catch_unwind(|| {
        // SAFETY: the SDK borrows the world, operator and optional UUID for this call.
        unsafe {
            services::with_borrowed_world(world, |world| {
                services::with_borrowed_entity(operator, |operator| {
                    super::station::return_operator_schedules(
                        world,
                        operator,
                        recipient.as_ref().copied(),
                    )
                })
                .unwrap_or(false)
            })
            .unwrap_or(false)
        }
    })
    .unwrap_or(false)
}

unsafe extern "C" fn declare_portable_train_sound(item: abi::Str, sound: abi::Str) -> bool {
    catch_unwind(|| {
        if [item, sound]
            .iter()
            .any(|id| id.ptr.is_null() || !(3..=256).contains(&id.len))
        {
            return false;
        }
        // SAFETY: the add-on borrows both strings for registration only.
        unsafe { super::portable::declare_sound(item.str(), sound.str()) }
    })
    .unwrap_or(false)
}

unsafe extern "C" fn declare_portable_pump(
    item: abi::Str,
    first_person: abi::Str,
    coupling: abi::Str,
    large_cog: abi::Str,
    small_cog: abi::Str,
) -> bool {
    catch_unwind(|| {
        let models = [first_person, coupling, large_cog, small_cog];
        if [item, first_person, coupling, large_cog, small_cog]
            .iter()
            .any(|id| id.ptr.is_null() || !(3..=256).contains(&id.len))
        {
            return false;
        }
        // SAFETY: the add-on borrows all strings for this synchronous call.
        unsafe { super::portable::declare_pump(item.str(), models.map(|id| id.str())) }
    })
    .unwrap_or(false)
}

unsafe extern "C" fn set_bogey_pathfinding_gauges(id: abi::Str, gauges: u8) -> bool {
    catch_unwind(|| {
        if id.ptr.is_null() || !(3..=256).contains(&id.len) {
            return false;
        }
        // SAFETY: the caller borrows the identifier for the duration of this call.
        super::bogey::set_pathfinding_gauges(unsafe { id.str() }, gauges)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn declare_portable_train(train: *const PortableTrain) -> bool {
    catch_unwind(|| {
        // SAFETY: the caller borrows a specification and its strings for this call.
        unsafe {
            train
                .as_ref()
                .is_some_and(|train| super::portable::declare(train))
        }
    })
    .unwrap_or(false)
}

unsafe extern "C" fn declare_universal_material(material: abi::Str) -> bool {
    catch_unwind(|| {
        if material.ptr.is_null() || !(3..=256).contains(&material.len) {
            return false;
        }
        // SAFETY: the caller borrows the identifier for the duration of this call.
        super::runtime::declare_universal_material(unsafe { material.str() })
    })
    .unwrap_or(false)
}

unsafe extern "C" fn declare_liquid_fuel(
    family: abi::Str,
    measure: u32,
    require_fuel: bool,
    ticks: FuelTicks,
) -> bool {
    catch_unwind(|| {
        if family.ptr.is_null() || !(3..=256).contains(&family.len) {
            return false;
        }
        // SAFETY: the add-on lends the family identifier only during registration.
        let family = unsafe { family.str() };
        super::fuel::declare(family, measure, require_fuel, ticks)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn signal_aspect(raw: abi::WorldRef, position: moddedmc_api::Pos) -> u8 {
    catch_unwind(|| {
        // SAFETY: the caller supplies a world borrowed for this synchronous query.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                crate::with_world(world, |kinetics| {
                    kinetics.signal_updates.aspect_at(position)
                }) as u8
            })
        }
        .unwrap_or(0)
    })
    .unwrap_or(0)
}

unsafe extern "C" fn bind_operator(
    raw: abi::WorldRef,
    owner: *const [u8; 16],
    operator: *const [u8; 16],
) -> i32 {
    catch_unwind(|| {
        // SAFETY: the SDK provides live borrowed UUIDs and a world handle.
        unsafe {
            let (Some(owner), Some(operator)) = (owner.as_ref(), operator.as_ref()) else {
                return 0;
            };
            services::with_borrowed_world(raw, |world| {
                super::station::bind_operator(world, *owner, *operator).unwrap_or(0)
            })
            .unwrap_or(0)
        }
    })
    .unwrap_or(0)
}

unsafe extern "C" fn dispatch_train(raw: abi::WorldRef, request: *const TrainDispatch) -> bool {
    catch_unwind(|| {
        // SAFETY: the SDK provides a live borrowed dispatch request and world handle.
        unsafe {
            let Some(request) = request.as_ref() else {
                return false;
            };
            services::with_borrowed_world(raw, |world| {
                super::station::dispatch_train(world, request).is_some()
            })
            .unwrap_or(false)
        }
    })
    .unwrap_or(false)
}

unsafe extern "C" fn submit_seated_controls(
    raw: abi::WorldRef,
    rider: *const [u8; 16],
    strengths: *const [u8; 6],
) -> bool {
    catch_unwind(|| {
        // SAFETY: the caller borrows the world and both arrays for this synchronous call.
        unsafe {
            let (Some(rider), Some(strengths)) = (rider.as_ref(), strengths.as_ref()) else {
                return false;
            };
            services::with_borrowed_world(raw, |world| {
                crate::with_world(world, |kinetics| {
                    kinetics
                        .train_runtime
                        .submit_seated_controls(world, *rider, *strengths)
                        .is_some()
                })
            })
            .unwrap_or(false)
        }
    })
    .unwrap_or(false)
}

static FIXTURE: std::sync::OnceLock<(abi::UseBlockFn, abi::ContentTick)> =
    std::sync::OnceLock::new();

unsafe extern "C" fn add_track_fixture(
    use_block: abi::UseBlockFn,
    events: abi::ContentTick,
) -> bool {
    FIXTURE.set((use_block, events)).is_ok()
}

pub(crate) fn use_fixture(
    context: &mut interaction::UseBlock<'_>,
) -> Option<interaction::BlockUseResult> {
    use interaction::BlockUseResult as Result;
    let (callback, _) = *FIXTURE.get()?;
    // SAFETY: the registered provider uses the block-use ABI.
    match unsafe { context.forward(callback) } {
        abi::USE_SUCCESS => Some(Result::Success),
        abi::USE_CONSUME => Some(Result::Consume),
        abi::USE_FAIL => Some(Result::Fail),
        abi::USE_TRY_EMPTY_HAND => Some(Result::TryEmptyHand),
        _ => None,
    }
}

pub(crate) fn fixture_events(
    world: moddedmc_api::content::World<'_>,
    tick: u64,
    events: &[abi::ContentEvent],
) {
    if let Some(&(_, callback)) = FIXTURE.get() {
        // SAFETY: the registered provider uses the content tick ABI.
        unsafe { world.forward_events(tick, events, callback) };
    }
}

unsafe extern "C" fn add_bogey(id: abi::Str, gauge: u8, spacing: f64) -> bool {
    catch_unwind(|| {
        let gauge = match gauge {
            0 => Gauge::Standard,
            1 => Gauge::Narrow,
            2 => Gauge::Wide,
            3 => Gauge::Monorail,
            _ => return false,
        };
        if id.ptr.is_null() || !(1..=256).contains(&id.len) || !(0.5..=8.0).contains(&spacing) {
            return false;
        }
        // SAFETY: the caller borrows the ID for the duration of this call.
        super::bogey::add(unsafe { id.str() }, gauge, spacing)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn add_bogey_sizes(gauge: u8, small: abi::Str, large: abi::Str) -> bool {
    catch_unwind(|| {
        let gauge = match gauge {
            1 => Gauge::Narrow,
            2 => Gauge::Wide,
            3 => Gauge::Monorail,
            _ => return false,
        };
        if small.ptr.is_null()
            || !(1..=256).contains(&small.len)
            || (gauge == Gauge::Monorail) != (large.len == 0)
            || (large.len > 0 && (large.ptr.is_null() || large.len > 256))
        {
            return false;
        }
        // SAFETY: the caller lends each valid name through this synchronous call.
        let (small, large) = unsafe { (small.str(), (large.len > 0).then(|| large.str())) };
        super::bogey::add_sizes(gauge, small, large)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn add_buffer(id: abi::Str) -> bool {
    catch_unwind(|| {
        if id.ptr.is_null() || !(1..=256).contains(&id.len) {
            return false;
        }
        // SAFETY: the caller borrows the ID for the duration of this call.
        super::buffer::add(unsafe { id.str() })
    })
    .unwrap_or(false)
}

pub(crate) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: Create owns these immutable process-lifetime tables.
    unsafe {
        services.publish(registry, NAME, VERSION, (&raw const TABLE).cast())?;
        services.publish(
            registry,
            services::create_train_relocation::NAME,
            services::create_train_relocation::VERSION,
            (&raw const RELOCATION).cast(),
        )?;
        services.publish(
            registry,
            services::create_switch_views::NAME,
            services::create_switch_views::VERSION,
            (&raw const SWITCH_VIEWS).cast(),
        )
    }
}

unsafe extern "C" fn register(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    material: abi::Str,
    model_prefix: abi::Str,
    item_model: abi::Str,
) -> i32 {
    // SAFETY: forward all borrows unchanged from the caller.
    unsafe {
        register_track(
            registry,
            id,
            name,
            material,
            model_prefix,
            item_model,
            (Gauge::Standard, true),
        )
    }
}

unsafe extern "C" fn register_without_collision(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    material: abi::Str,
    model_prefix: abi::Str,
    item_model: abi::Str,
) -> i32 {
    // SAFETY: forward all borrows unchanged from the caller.
    unsafe {
        register_track(
            registry,
            id,
            name,
            material,
            model_prefix,
            item_model,
            (Gauge::Standard, false),
        )
    }
}

unsafe extern "C" fn register_gauged(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    material: abi::Str,
    model_prefix: abi::Str,
    item_model: abi::Str,
    gauge: u8,
    has_collision: bool,
) -> i32 {
    let gauge = match gauge {
        1 => Gauge::Narrow,
        2 => Gauge::Wide,
        3 => Gauge::Monorail,
        _ => return abi::code::INVALID_DEFINITION,
    };
    // SAFETY: forward the caller's registration and string borrows unchanged.
    unsafe {
        register_track(
            registry,
            id,
            name,
            material,
            model_prefix,
            item_model,
            (gauge, has_collision),
        )
    }
}

unsafe fn register_track(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    material: abi::Str,
    model_prefix: abi::Str,
    item_model: abi::Str,
    (gauge, has_collision): (Gauge, bool),
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return abi::code::INVALID_DEFINITION;
        };
        if registry.is_null()
            || [id, name, material, model_prefix, item_model]
                .iter()
                .any(|value| value.ptr.is_null() || !(1..=256).contains(&value.len))
        {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: the caller supplies a live registrar and strings for this call.
        let result = unsafe {
            let track = StandardTrack {
                id: id.str(),
                name: name.str(),
                material: material.str(),
                model_prefix: model_prefix.str(),
                item_model: item_model.str(),
            };
            services::with_borrowed_registry(registry, |registry| {
                super::runtime::register_addon(content, registry, &track, gauge, has_collision)
            })
        };
        match result {
            Ok(()) => abi::code::OK,
            Err(RegistrationError::DuplicateId) => abi::code::DUPLICATE_ID,
            Err(_) => abi::code::INVALID_DEFINITION,
        }
    }))
    .unwrap_or(abi::code::INVALID_DEFINITION)
}

unsafe extern "C" fn register_mixed_crossing(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    graph_material: abi::Str,
    model_root: abi::Str,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return abi::code::INVALID_DEFINITION;
        };
        if registry.is_null()
            || [id, name, graph_material, model_root]
                .iter()
                .any(|value| value.ptr.is_null() || !(1..=256).contains(&value.len))
        {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: the caller supplies the live registrar and definition strings.
        let result = unsafe {
            services::with_borrowed_registry(registry, |registry| {
                super::crossing::register(
                    content,
                    registry,
                    id.str(),
                    name.str(),
                    graph_material.str(),
                    model_root.str(),
                )
            })
        };
        match result {
            Ok(()) => abi::code::OK,
            Err(RegistrationError::DuplicateId) => abi::code::DUPLICATE_ID,
            Err(_) => abi::code::INVALID_DEFINITION,
        }
    }))
    .unwrap_or(abi::code::INVALID_DEFINITION)
}

unsafe extern "C" fn events(
    world: abi::WorldRef,
    _: u64,
    events: *const abi::ContentEvent,
    count: usize,
) {
    if count == 0 || events.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return;
        };
        // SAFETY: the add-on forwards the host's slice and world during its content tick.
        unsafe {
            let events = std::slice::from_raw_parts(events, count);
            services::with_borrowed_world(world, |world| {
                super::buffer::observe(world, content, events);
                crate::with_world(world, |kinetics| {
                    super::switches::observe(world, content, events);
                    super::couplers::observe(world, content, events, &mut kinetics.train_runtime);
                    kinetics.rail_updates.observe(world, content, events);
                });
            })
        };
    }));
}

unsafe extern "C" fn use_item(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    context: *const abi::UseOnBlock,
) -> i32 {
    // SAFETY: all parameters are the add-on's unchanged, synchronous host callback borrows.
    unsafe {
        interaction::dispatch_borrowed_use(
            |context| {
                crate::CONTENT
                    .get()
                    .and_then(|&content| {
                        super::switches::use_item(context, content)
                            .or_else(|| super::couplers::use_item(context, content))
                            .or_else(|| super::portable::use_on_block(context, content))
                    })
                    .unwrap_or_else(|| super::item::use_on_block(context))
            },
            world,
            player,
            stack,
            context,
        )
    }
}

unsafe extern "C" fn use_portable_in_air(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    other: abi::StackRef,
    context: *const abi::ItemUseContext,
) -> i32 {
    // SAFETY: the add-on forwards the actor, hands, and context from the host callback.
    unsafe {
        interaction::dispatch_item_use(world, player, stack, other, context, |context| {
            crate::CONTENT
                .get()
                .and_then(|&content| super::portable::use_item(context, content))
                .unwrap_or(interaction::ItemUseResult::Pass)
        })
    }
}
