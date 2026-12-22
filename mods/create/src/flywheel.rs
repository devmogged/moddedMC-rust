use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    RegistrationError, Registry, abi,
    content::{self, Block, Content, State},
    services::{
        self,
        create_flywheels::{NAME, Table, VERSION},
    },
};

use crate::{AXES, Be, Kind, StateIds, WorldLevel};

pub(crate) const ID: &str = "create:flywheel";
const MODEL: &str = "create:block/flywheel/flywheel";

#[derive(Default)]
struct Definitions {
    frozen: bool,
    addons: HashMap<String, String>,
}

static PENDING: Mutex<Option<Definitions>> = Mutex::new(None);
static ADDONS: OnceLock<HashMap<String, String>> = OnceLock::new();
static TABLE: Table = Table {
    size: std::mem::size_of::<Table>(),
    register: register_addon,
    events,
    apply_recipe,
};

fn addons() -> &'static HashMap<String, String> {
    ADDONS.get_or_init(|| {
        let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        let pending = pending.get_or_insert_with(Definitions::default);
        pending.frozen = true;
        std::mem::take(&mut pending.addons)
    })
}

pub(super) fn publish(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let services = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the immutable service table lives for the process lifetime.
    unsafe { services.publish(registry, NAME, VERSION, (&raw const TABLE).cast()) }
}

pub(super) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    register_block(content, registry, ID, "Flywheel", MODEL)
}

fn register_block(
    content: Content,
    registry: &mut Registry<'_>,
    id: &str,
    name: &str,
    model: &str,
) -> Result<(), RegistrationError> {
    let variants = [1, 0, 2].map(|axis| {
        let name = AXES[usize::from(axis)];
        (
            format!("axis={name}"),
            format!("minecraft:iron_chain[axis={name},waterlogged=false]"),
            crate::relay_shape(Kind::Flywheel(axis)),
            crate::relay_orientation(axis),
        )
    });
    let states = variants
        .each_ref()
        .map(|(properties, physical, shape, orientation)| State {
            properties,
            physical,
            model: "",
            rotating_model: model,
            x: 0,
            y: 0,
            orientation: *orientation,
            shape,
        });
    content.add_block(
        registry,
        &Block {
            id,
            display_name: name,
            entity: id,
            item_model: model,
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn moving_model(block: &str) -> Option<&'static str> {
    addons().get(block).map(String::as_str)
}

pub(super) fn add_states(content: Content, states: &mut StateIds) {
    for id in std::iter::once(ID).chain(addons().keys().map(String::as_str)) {
        for (index, axis) in AXES.into_iter().enumerate() {
            states.add(
                content,
                id,
                &format!("axis={axis}"),
                Some(Kind::Flywheel(index as u8)),
            );
        }
    }
}

unsafe extern "C" fn apply_recipe(
    world: abi::WorldRef,
    player: abi::EntityRef,
    stack: abi::StackRef,
    input: *const abi::UseOnBlock,
) -> i32 {
    // SAFETY: the add-on forwards the host's current item-use borrows synchronously.
    unsafe {
        moddedmc_api::interaction::dispatch_borrowed_use(
            crate::manual_application::use_on_block,
            world,
            player,
            stack,
            input,
        )
    }
}

unsafe extern "C" fn register_addon(
    registry: abi::Reg,
    id: abi::Str,
    name: abi::Str,
    model: abi::Str,
    moving: abi::Str,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(&content) = crate::CONTENT.get() else {
            return abi::code::INVALID_DEFINITION;
        };
        if registry.is_null()
            || [id, name, model, moving]
                .iter()
                .any(|s| s.ptr.is_null() || !(1..=256).contains(&s.len))
        {
            return abi::code::INVALID_DEFINITION;
        }
        // SAFETY: the add-on supplies strings and a registrar borrowed for this call.
        let (id, name, model, moving) =
            unsafe { (id.str(), name.str(), model.str(), moving.str()) };
        let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
        let pending = pending.get_or_insert_with(Definitions::default);
        if pending.frozen {
            return abi::code::INVALID_DEFINITION;
        }
        if id == ID || pending.addons.contains_key(id) {
            return abi::code::DUPLICATE_ID;
        }
        // SAFETY: the host registration uses the current add-on's live registrar exclusively.
        match unsafe {
            services::with_borrowed_registry(registry, |registry| {
                register_block(content, registry, id, name, model)
            })
        } {
            Ok(()) => {
                pending.addons.insert(id.to_owned(), moving.to_owned());
                abi::code::OK
            }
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
    if events.is_null() || count == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(states) = crate::states() else {
            return;
        };
        let flywheel = |id| {
            let state = states.by_id.get(&id)?;
            moving_model(state.block).and(state.kind)
        };
        // SAFETY: the event buffer and world are borrowed from the live content callback.
        unsafe {
            let events = std::slice::from_raw_parts(events, count);
            services::with_borrowed_world(world, |world| {
                crate::with_world(world, |kinetics| {
                    let mut level = WorldLevel { world, states };
                    for event in events {
                        let (before, after) = (flywheel(event.previous), flywheel(event.state));
                        if before.is_none() && after.is_none() {
                            continue;
                        }
                        if before.is_none() && states.kind(event.previous).is_some()
                            || after.is_none() && states.kind(event.state).is_some()
                        {
                            continue;
                        }
                        let pos = event.position;
                        match (event.reason, before, after) {
                            (content::LOADED, _, Some(kind)) => {
                                kinetics.insert(pos, crate::load(world, pos, kind))
                            }
                            (content::UNLOADED, _, _) => kinetics.unload(pos),
                            (content::NEIGHBOR_CHANGED, _, _) => {
                                kinetics.neighbor_changed(&mut level, pos)
                            }
                            (_, Some(old), Some(new)) if old != new => kinetics.reset(pos, new),
                            (_, None, Some(kind)) => kinetics.insert(pos, Be::new(kind)),
                            (content::MOVED_STATE_CHANGED, Some(_), None) => {
                                kinetics.remove_moved(&mut level, pos)
                            }
                            (_, Some(_), None) => kinetics.remove(&mut level, pos),
                            _ => {}
                        }
                        states.refresh_impact(kinetics, event);
                    }
                });
            });
        }
    }));
}
