//! Inspect the admitted recipes from a mod's current machine book.
//!
//! This version describes one ordinary item ingredient (including alternatives)
//! and independent ordinary item results. It never opens or fills a menu.
use crate::{RegistrationError, Registry, abi};
use std::ffi::c_void;

pub mod typed;

pub const NAME: &str = "machine_recipe_view";
pub const VERSION: u32 = 1;
pub const MAX_ALTERNATIVES: usize = 32;
pub const MAX_RESULTS: usize = 12;

#[derive(Clone, Copy, Debug)]
pub struct Product<'a> {
    pub item: &'a str,
    pub count: u16,
    /// Independent roll from 0 to 1, not a relative result weight.
    pub chance: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Recipe<'a> {
    pub id: &'a str,
    pub machine: &'a str,
    pub ticks: u32,
    pub inputs: &'a [&'a str],
    pub outputs: &'a [Product<'a>],
}

pub trait Catalogue {
    /// Return false when no generation could be read or the visitor reaches its bound.
    fn visit(emit: &mut dyn FnMut(Recipe<'_>) -> bool) -> bool;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawProduct {
    item: abi::Str,
    count: u16,
    chance: f32,
}

#[repr(C)]
struct RawRecipe {
    id: abi::Str,
    machine: abi::Str,
    ticks: u32,
    inputs: *const abi::Str,
    input_len: usize,
    outputs: *const RawProduct,
    output_len: usize,
}

#[repr(C)]
struct Table {
    size: usize,
    visit: unsafe extern "C" fn(*mut c_void, Emit) -> bool,
}

type Emit = unsafe extern "C" fn(*mut c_void, *const RawRecipe) -> bool;

struct Provider<T>(std::marker::PhantomData<T>);
impl<T: Catalogue> Provider<T> {
    const TABLE: Table = Table {
        size: size_of::<Table>(),
        visit: emit_catalogue::<T>,
    };
}

pub fn publish<T: Catalogue>(
    registry: &mut Registry<'_>,
    namespace: &str,
) -> Result<(), RegistrationError> {
    let name =
        super::item_service_name(namespace, NAME).ok_or(RegistrationError::InvalidDefinition)?;
    let host = super::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    let table: &'static Table = &Provider::<T>::TABLE;
    // SAFETY: fixed V1 ABI, and the table is valid for the entire process.
    unsafe { host.publish(registry, &name, VERSION, std::ptr::from_ref(table).cast()) }
}

fn identifier(id: &str) -> bool {
    let part = |s: &str, slash: bool| {
        !s.is_empty()
            && s.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-' | b'.')
                    || (slash && b == b'/')
            })
    };
    id.len() <= 255
        && id
            .split_once(':')
            .is_some_and(|(namespace, path)| part(namespace, false) && part(path, true))
}

fn valid(recipe: Recipe<'_>) -> bool {
    identifier(recipe.id)
        && identifier(recipe.machine)
        && (1..=MAX_ALTERNATIVES).contains(&recipe.inputs.len())
        && recipe.inputs.iter().all(|id| identifier(id))
        && (1..=MAX_RESULTS).contains(&recipe.outputs.len())
        && recipe
            .outputs
            .iter()
            .all(|out| out.count > 0 && (0.0..=1.0).contains(&out.chance) && identifier(out.item))
}

unsafe extern "C" fn emit_catalogue<T: Catalogue>(ctx: *mut c_void, emit: Emit) -> bool {
    crate::guard("machine recipe catalogue", false, || {
        T::visit(&mut |recipe| {
            if !valid(recipe) {
                return false;
            }
            let inputs = recipe
                .inputs
                .iter()
                .map(|id| abi::Str::from(*id))
                .collect::<Vec<_>>();
            let outputs = recipe
                .outputs
                .iter()
                .map(|out| RawProduct {
                    item: out.item.into(),
                    count: out.count,
                    chance: out.chance,
                })
                .collect::<Vec<_>>();
            let raw = RawRecipe {
                id: recipe.id.into(),
                machine: recipe.machine.into(),
                ticks: recipe.ticks,
                inputs: inputs.as_ptr(),
                input_len: inputs.len(),
                outputs: outputs.as_ptr(),
                output_len: outputs.len(),
            };
            // SAFETY: all arrays are live until the synchronous visitor returns.
            unsafe { emit(ctx, &raw) }
        })
    })
}

unsafe extern "C" fn receive<F: FnMut(Recipe<'_>) -> bool>(
    context: *mut c_void,
    row: *const RawRecipe,
) -> bool {
    // SAFETY: the selected V1 service lends one descriptor and both arrays.
    let Some(raw) = (unsafe { row.as_ref() }) else {
        return false;
    };
    if raw.inputs.is_null()
        || raw.outputs.is_null()
        || !(1..=MAX_ALTERNATIVES).contains(&raw.input_len)
        || !(1..=MAX_RESULTS).contains(&raw.output_len)
    {
        return false;
    }
    // SAFETY: the V1 provider lends both bounded arrays for this call.
    let (inputs, outputs) = unsafe {
        (
            std::slice::from_raw_parts(raw.inputs, raw.input_len),
            std::slice::from_raw_parts(raw.outputs, raw.output_len),
        )
    };
    let string = |raw: abi::Str| {
        (!raw.ptr.is_null() && (1..=255).contains(&raw.len))
            // SAFETY: lent by the service for the duration of this callback.
            .then(|| unsafe { raw.str() })
    };
    let Some(inputs) = inputs
        .iter()
        .map(|raw| string(*raw))
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let Some(outputs) = outputs
        .iter()
        .map(|out| {
            Some(Product {
                item: string(out.item)?,
                count: out.count,
                chance: out.chance,
            })
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let (Some(id), Some(machine)) = (string(raw.id), string(raw.machine)) else {
        return false;
    };
    let recipe = Recipe {
        id,
        machine,
        ticks: raw.ticks,
        inputs: &inputs,
        outputs: &outputs,
    };
    // SAFETY: visit lends the correctly typed synchronous context.
    valid(recipe) && unsafe { (&mut *context.cast::<F>())(recipe) }
}

/// # Safety
/// table must be a process-lifetime, named V1 machine recipe service table.
pub unsafe fn visit<F: FnMut(Recipe<'_>) -> bool>(table: *const c_void, mut emit: F) -> bool {
    if table.is_null() {
        return false;
    }
    // SAFETY: the registry guarantees alignment and the table's size prefix.
    let len = unsafe { table.cast::<usize>().read() };
    if len < size_of::<Table>() {
        return false;
    }
    // SAFETY: the caller guarantees this is the named V1 service.
    let table = unsafe { &*table.cast::<Table>() };
    // SAFETY: the provider borrows emit for this synchronous call only.
    unsafe { (table.visit)(std::ptr::from_mut(&mut emit).cast(), receive::<F>) }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Wheat;
    impl Catalogue for Wheat {
        fn visit(emit: &mut dyn FnMut(Recipe<'_>) -> bool) -> bool {
            emit(Recipe {
                id: "create:milling/wheat",
                machine: "create:milling",
                ticks: 150,
                inputs: &["minecraft:wheat"],
                outputs: &[
                    Product {
                        item: "create:wheat_flour",
                        count: 1,
                        chance: 1.0,
                    },
                    Product {
                        item: "create:wheat_flour",
                        count: 2,
                        chance: 0.25,
                    },
                ],
            })
        }
    }

    #[test]
    fn keeps_independent_rolls_and_stops_on_refusal() {
        let table: &'static Table = &Provider::<Wheat>::TABLE;
        // SAFETY: use exactly the table published by this service type.
        let paid = unsafe {
            visit(std::ptr::from_ref(table).cast(), |recipe| {
                assert_eq!(recipe.inputs, ["minecraft:wheat"]);
                assert_eq!(recipe.outputs[0].count, 1);
                assert_eq!(recipe.outputs[1].count, 2);
                assert_eq!(recipe.outputs[1].chance, 0.25);
                false
            })
        };
        assert!(!paid);
    }
}
