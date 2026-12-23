//! Fabric's ResourceContainerFluidStorageAdapter exposes the same output cells as items.
use super::{Entry, FLUID_LIMIT, Interface, Record};
use crate::{RUNTIME, blocks, fluid_storage::Resource};
use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    services::{self, fluid_handlers, item_fluid},
};
use std::ffi::c_void;

static HANDLERS: fluid_handlers::ResourceTable = fluid_handlers::ResourceTable {
    base: fluid_handlers::Table {
        size: size_of::<fluid_handlers::ResourceTable>(),
        query,
        transfer,
    },
    query_resources,
};
static PLAN: fluid_handlers::PlanTable = fluid_handlers::PlanTable::exact::<InterfaceFluidPlan>();

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = services::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: Both tables are static, immutable and match their published versions.
    unsafe {
        host.publish(
            reg,
            "refinedstorage:fluid_handlers",
            fluid_handlers::VERSION,
            (&raw const HANDLERS).cast(),
        )?;
        host.publish(
            reg,
            "refinedstorage:fluid_transfer_plan",
            fluid_handlers::PLAN_VERSION,
            (&raw const PLAN).cast(),
        )
    }
}

impl Interface {
    /// A single offer may span several slots. Never mix component variants.
    pub(crate) fn move_fluid(&mut self, resource: &Resource, amount: u32, insert: bool) -> u32 {
        let mut left = u64::from(amount);
        for slot in &mut self.stock {
            if left == 0 {
                break;
            }
            let current = match slot {
                None if insert => 0,
                Some(Entry::Fluid(r)) if &r.resource == resource => r.amount,
                _ => continue,
            };
            let moved = left.min(if insert {
                FLUID_LIMIT - current
            } else {
                current
            });
            if moved == 0 {
                continue;
            }
            let next = if insert {
                current + moved
            } else {
                current - moved
            };
            *slot = (next > 0).then(|| {
                Entry::Fluid(Record {
                    resource: resource.clone(),
                    amount: next,
                })
            });
            left -= moved;
        }
        amount - left as u32
    }
}

fn live(world: World<'_>, pos: Pos) -> Option<(moddedmc_api::content::EntitySnapshot, Interface)> {
    let before = world.entity_snapshot(pos)?;
    if blocks::node(RUNTIME.get()?.content, before.state)?.role != crate::Role::Interface {
        return None;
    }
    let state = Interface::from_nbt(&before.nbt)?;
    Some((before, state))
}

fn visit_tanks(
    world: World<'_>,
    pos: Pos,
    exact: bool,
    mut emit: impl FnMut(&str, &[u8], u32),
) -> Option<()> {
    let (_, state) = live(world, pos)?;
    for slot in state.stock {
        match slot {
            None => emit("", &[], 0),
            Some(Entry::Fluid(r)) => {
                let bytes = if r.resource.components.is_empty() {
                    Vec::new()
                } else if exact {
                    fastnbt::to_bytes(&r.resource.components).ok()?
                } else {
                    continue;
                };
                emit(&r.resource.id, &bytes, r.amount as u32);
            }
            Some(Entry::Item(_)) => {}
        }
    }
    Some(())
}

unsafe extern "C" fn query(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut c_void,
    visit: fluid_handlers::TankVisit,
) -> bool {
    std::panic::catch_unwind(|| {
        if face >= 6 {
            return false;
        }
        // SAFETY: The host lends the world and visitor for this call and copies each tank.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                visit_tanks(world, pos, false, |id, _, amount| {
                    visit(ctx, abi::Str::from(id), amount, FLUID_LIMIT as u32)
                })
            })
        }
        .flatten()
        .is_some()
    })
    .unwrap_or(false)
}

unsafe extern "C" fn query_resources(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut c_void,
    visit: item_fluid::Visit,
) -> bool {
    std::panic::catch_unwind(|| {
        if face >= 6 {
            return false;
        }
        // SAFETY: The resource and component bytes live through the synchronous visit.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                visit_tanks(world, pos, true, |id, data, amount| {
                    visit(
                        ctx,
                        abi::Str::from(id),
                        abi::Str::new(data),
                        amount,
                        FLUID_LIMIT as u32,
                    )
                })
            })
        }
        .flatten()
        .is_some()
    })
    .unwrap_or(false)
}

unsafe extern "C" fn transfer(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    fluid: abi::Str,
    amount: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    std::panic::catch_unwind(|| {
        if face >= 6 || fluid.len == 0 || fluid.len > 1024 || amount == 0 {
            return None;
        }
        // SAFETY: The host lends the fluid ID through this callback.
        let id = unsafe { fluid.str() };
        RUNTIME.get()?.fluid_registry.registry_id(id)?;
        // SAFETY: No reference to the host world escapes the callback.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let (before, mut state) = live(world, pos)?;
                let moved = state.move_fluid(&Resource::vanilla(id), amount, insert);
                if moved > 0 && !simulate {
                    if !world.compare_entity(pos, &before, &state.replacement(&before.nbt)?) {
                        return None;
                    }
                    super::menu::queue(world, pos);
                }
                Some(moved)
            })?
        }
    })
    .ok()
    .flatten()
    .unwrap_or(0)
}

struct InterfaceFluidPlan;

impl fluid_handlers::ExactFluidPlan for InterfaceFluidPlan {
    fn exchange(request: fluid_handlers::PlanRequest<'_>) -> Option<(u32, Vec<u8>)> {
        if !blocks::is_interface(request.state) {
            return None;
        }
        let mut resource = Resource::vanilla(request.fluid);
        if !resource.valid() {
            return None;
        }
        if !request.components.is_empty() {
            resource.components = fastnbt::from_bytes(request.components).ok()?;
        }
        let mut interface = Interface::from_nbt(request.saved)?;
        let moved = interface.move_fluid(&resource, request.amount, request.insert);
        Some((moved, interface.replacement(request.saved)?))
    }
}
