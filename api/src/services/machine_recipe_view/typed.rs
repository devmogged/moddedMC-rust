use super::{MAX_ALTERNATIVES, MAX_RESULTS, identifier};
use crate::{RegistrationError, Registry, abi, crafting::CookingKind};
use std::ffi::c_void;

/// Coexist with V1; old guides can still display the original ordinary rows.
pub const VERSION: u32 = 2;
pub const MAX_GROUPS: usize = 12;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Item = 0,
    Millibucket = 1,
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heat {
    None = 0,
    Heated = 1,
    Superheated = 2,
    Cooled = 3,
    Frozen = 4,
}

#[derive(Clone, Copy, Debug)]
pub struct Ingredient<'a> {
    pub unit: Unit,
    pub amount: u32,
    /// Exactly one alternative pays this group. All groups are required.
    pub alternatives: &'a [&'a str],
}

#[derive(Clone, Copy, Debug)]
pub struct Product<'a> {
    pub unit: Unit,
    pub amount: u32,
    pub id: &'a str,
    /// A roll, not a weight. Deterministic products use 1.
    pub chance: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Recipe<'a> {
    pub id: &'a str,
    pub machine: &'a str,
    /// Nominal speed-dependent recipe duration; zero uses the machine default.
    pub ticks: u32,
    pub heat: Heat,
    pub groups: &'a [Ingredient<'a>],
    pub outputs: &'a [Product<'a>],
}

/// A machine projects the active native cooking family instead of keeping a separate recipe list.
#[derive(Clone, Copy, Debug)]
pub struct Cooking<'a> {
    pub machine: &'a str,
    pub kind: CookingKind,
    /// Runtime rounds the scaled native cook time up, then applies the floor.
    pub numerator: u8,
    pub denominator: u8,
    pub minimum_ticks: u16,
}

pub trait Catalogue {
    fn visit(emit: &mut dyn FnMut(Recipe<'_>) -> bool) -> bool;

    fn cooking() -> Option<Cooking<'static>> {
        None
    }
}

#[repr(C)]
struct RawIngredient {
    alternatives: *const abi::Str,
    len: usize,
    amount: u32,
    unit: u8,
}

#[repr(C)]
struct RawProduct {
    id: abi::Str,
    amount: u32,
    chance: f32,
    unit: u8,
}

#[repr(C)]
struct RawRecipe {
    id: abi::Str,
    machine: abi::Str,
    groups: *const RawIngredient,
    group_len: usize,
    outputs: *const RawProduct,
    output_len: usize,
    ticks: u32,
    heat: u8,
}

#[repr(C)]
struct RawCooking {
    machine: abi::Str,
    kind: u8,
    numerator: u8,
    denominator: u8,
    minimum_ticks: u16,
}

type Emit = unsafe extern "C" fn(*mut c_void, *const RawRecipe) -> bool;
type EmitCooking = unsafe extern "C" fn(*mut c_void, *const RawCooking) -> bool;

#[repr(C)]
struct Table {
    size: usize,
    visit: unsafe extern "C" fn(*mut c_void, Emit) -> bool,
    cooking: unsafe extern "C" fn(*mut c_void, EmitCooking) -> bool,
}

struct Provider<T>(std::marker::PhantomData<T>);
impl<T: Catalogue> Provider<T> {
    const TABLE: Table = Table {
        size: size_of::<Table>(),
        visit: emit_rows::<T>,
        cooking: emit_cooking::<T>,
    };
}

pub fn publish<T: Catalogue>(
    registry: &mut Registry<'_>,
    namespace: &str,
) -> Result<(), RegistrationError> {
    let name = super::super::item_service_name(namespace, super::NAME)
        .ok_or(RegistrationError::InvalidDefinition)?;
    let host = super::super::require_host().map_err(|_| RegistrationError::InvalidDefinition)?;
    // SAFETY: the version is exact and the table is valid for the process lifetime.
    unsafe {
        host.publish(
            registry,
            &name,
            VERSION,
            std::ptr::from_ref(&Provider::<T>::TABLE).cast(),
        )
    }
}

fn amount(unit: Unit, amount: u32) -> bool {
    amount > 0
        && match unit {
            Unit::Item => u16::try_from(amount).is_ok(),
            Unit::Millibucket => i32::try_from(amount).is_ok(),
        }
}

fn valid(row: Recipe<'_>) -> bool {
    identifier(row.id)
        && identifier(row.machine)
        && (1..=MAX_GROUPS).contains(&row.groups.len())
        && (1..=MAX_RESULTS).contains(&row.outputs.len())
        && row.groups.iter().all(|group| {
            amount(group.unit, group.amount)
                && (1..=MAX_ALTERNATIVES).contains(&group.alternatives.len())
                && group.alternatives.iter().all(|id| identifier(id))
        })
        && row.outputs.iter().all(|out| {
            identifier(out.id) && amount(out.unit, out.amount) && (0.0..=1.0).contains(&out.chance)
        })
}

fn valid_cooking(row: Cooking<'_>) -> bool {
    identifier(row.machine) && row.numerator > 0 && row.denominator > 0 && row.minimum_ticks > 0
}

unsafe extern "C" fn emit_rows<T: Catalogue>(ctx: *mut c_void, emit: Emit) -> bool {
    crate::guard("typed machine recipe catalogue", false, || {
        T::visit(&mut |row| {
            if !valid(row) {
                return false;
            }
            let alternatives = row
                .groups
                .iter()
                .map(|group| {
                    group
                        .alternatives
                        .iter()
                        .map(|&id| abi::Str::from(id))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            let groups = row
                .groups
                .iter()
                .zip(&alternatives)
                .map(|(group, ids)| RawIngredient {
                    alternatives: ids.as_ptr(),
                    len: ids.len(),
                    amount: group.amount,
                    unit: group.unit as u8,
                })
                .collect::<Vec<_>>();
            let outputs = row
                .outputs
                .iter()
                .map(|out| RawProduct {
                    id: out.id.into(),
                    amount: out.amount,
                    chance: out.chance,
                    unit: out.unit as u8,
                })
                .collect::<Vec<_>>();
            let raw = RawRecipe {
                id: row.id.into(),
                machine: row.machine.into(),
                groups: groups.as_ptr(),
                group_len: groups.len(),
                outputs: outputs.as_ptr(),
                output_len: outputs.len(),
                ticks: row.ticks,
                heat: row.heat as u8,
            };
            // SAFETY: all arrays and strings are borrowed for the synchronous visitor only.
            unsafe { emit(ctx, &raw) }
        })
    })
}

unsafe extern "C" fn emit_cooking<T: Catalogue>(ctx: *mut c_void, emit: EmitCooking) -> bool {
    crate::guard("machine cooking projection", false, || {
        let Some(row) = T::cooking() else { return true };
        let raw = RawCooking {
            machine: row.machine.into(),
            kind: row.kind as u8,
            numerator: row.numerator,
            denominator: row.denominator,
            minimum_ticks: row.minimum_ticks,
        };
        // SAFETY: the descriptor and machine ID remain live during the visitor.
        valid_cooking(row) && unsafe { emit(ctx, &raw) }
    })
}

fn unit(raw: u8) -> Option<Unit> {
    match raw {
        0 => Some(Unit::Item),
        1 => Some(Unit::Millibucket),
        _ => None,
    }
}

fn heat(raw: u8) -> Option<Heat> {
    match raw {
        0 => Some(Heat::None),
        1 => Some(Heat::Heated),
        2 => Some(Heat::Superheated),
        3 => Some(Heat::Cooled),
        4 => Some(Heat::Frozen),
        _ => None,
    }
}

/// # Safety
/// A valid provider lends this bounded span for the synchronous visitor.
unsafe fn span<'a, T>(ptr: *const T, len: usize, max: usize) -> Option<&'a [T]> {
    if ptr.is_null() || !(1..=max).contains(&len) {
        return None;
    }
    // SAFETY: guaranteed by the selected provider and the validated span.
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}

unsafe fn string<'a>(raw: abi::Str) -> Option<&'a str> {
    (!raw.ptr.is_null() && (1..=255).contains(&raw.len))
        // SAFETY: exact service lends the identifier for this visit.
        .then(|| unsafe { raw.str() })
}

type GroupImage<'a> = (Unit, u32, Vec<&'a str>);

unsafe fn decode_groups(raw: &RawRecipe) -> Option<Vec<GroupImage<'_>>> {
    // SAFETY: only the named V2 provider lends these bounded arrays and strings.
    unsafe {
        span(raw.groups, raw.group_len, MAX_GROUPS)?
            .iter()
            .map(|group| {
                Some((
                    unit(group.unit)?,
                    group.amount,
                    span(group.alternatives, group.len, MAX_ALTERNATIVES)?
                        .iter()
                        .copied()
                        .map(|id| string(id))
                        .collect::<Option<_>>()?,
                ))
            })
            .collect()
    }
}

unsafe extern "C" fn receive<F: FnMut(Recipe<'_>) -> bool>(
    ctx: *mut c_void,
    raw: *const RawRecipe,
) -> bool {
    // SAFETY: only the named version 2 service lends the descriptor and callback context.
    unsafe {
        let visit = || -> Option<bool> {
            let raw = raw.as_ref()?;
            let decoded = decode_groups(raw)?;
            let groups = decoded
                .iter()
                .map(|(unit, amount, alternatives)| Ingredient {
                    unit: *unit,
                    amount: *amount,
                    alternatives,
                })
                .collect::<Vec<_>>();
            let outputs = span(raw.outputs, raw.output_len, MAX_RESULTS)?
                .iter()
                .map(|out| {
                    Some(Product {
                        unit: unit(out.unit)?,
                        amount: out.amount,
                        id: string(out.id)?,
                        chance: out.chance,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            let row = Recipe {
                id: string(raw.id)?,
                machine: string(raw.machine)?,
                ticks: raw.ticks,
                heat: heat(raw.heat)?,
                groups: &groups,
                outputs: &outputs,
            };
            Some(valid(row) && (&mut *ctx.cast::<F>())(row))
        };
        visit().unwrap_or(false)
    }
}

unsafe extern "C" fn receive_cooking<F: FnMut(Cooking<'_>) -> bool>(
    ctx: *mut c_void,
    raw: *const RawCooking,
) -> bool {
    // SAFETY: only the named V2 provider lends the descriptor and visitor for the call.
    unsafe {
        let visit = || -> Option<bool> {
            let raw = raw.as_ref()?;
            let row = Cooking {
                machine: string(raw.machine)?,
                kind: match raw.kind {
                    0 => CookingKind::Smelting,
                    1 => CookingKind::Smoking,
                    2 => CookingKind::Blasting,
                    _ => return None,
                },
                numerator: raw.numerator,
                denominator: raw.denominator,
                minimum_ticks: raw.minimum_ticks,
            };
            Some(valid_cooking(row) && (&mut *ctx.cast::<F>())(row))
        };
        visit().unwrap_or(false)
    }
}

/// # Safety
/// The address must be the process-lifetime table published for this owner and version.
pub unsafe fn visit<R, C>(table: *const c_void, mut rows: R, mut cooking: C) -> bool
where
    R: FnMut(Recipe<'_>) -> bool,
    C: FnMut(Cooking<'_>) -> bool,
{
    // SAFETY: the registry guarantees an aligned readable size prefix for the named version.
    if table.is_null() || unsafe { table.cast::<usize>().read() } < size_of::<Table>() {
        return false;
    }
    // SAFETY: above size check and the caller's named layout guarantee both functions.
    unsafe {
        let table = &*table.cast::<Table>();
        (table.visit)(std::ptr::from_mut(&mut rows).cast(), receive::<R>)
            && (table.cooking)(
                std::ptr::from_mut(&mut cooking).cast(),
                receive_cooking::<C>,
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Basin;

    impl Catalogue for Basin {
        fn visit(emit: &mut dyn FnMut(Recipe<'_>) -> bool) -> bool {
            emit(Recipe {
                id: "create:mixing/chocolate",
                machine: "create:mixing",
                ticks: 0,
                heat: Heat::Heated,
                groups: &[
                    Ingredient {
                        unit: Unit::Item,
                        amount: 1,
                        alternatives: &["minecraft:sugar"],
                    },
                    Ingredient {
                        unit: Unit::Item,
                        amount: 1,
                        alternatives: &["minecraft:cocoa_beans"],
                    },
                    Ingredient {
                        unit: Unit::Millibucket,
                        amount: 250,
                        alternatives: &["minecraft:milk"],
                    },
                ],
                outputs: &[Product {
                    unit: Unit::Millibucket,
                    amount: 250,
                    id: "create:chocolate",
                    chance: 1.0,
                }],
            })
        }
    }

    #[test]
    fn mixed_rows_preserve_distinct_required_groups_and_fluid_units() {
        let mut seen = false;
        // SAFETY: same static V2 provider as publisher.
        assert!(unsafe {
            visit(
                std::ptr::from_ref(&Provider::<Basin>::TABLE).cast(),
                |row| {
                    seen = true;
                    assert_eq!(row.heat, Heat::Heated);
                    assert_eq!(row.groups.len(), 3);
                    assert_eq!(row.groups[1].alternatives, ["minecraft:cocoa_beans"]);
                    assert_eq!(row.groups[2].unit, Unit::Millibucket);
                    assert_eq!(row.groups[2].amount, 250);
                    assert_eq!(row.outputs[0].id, "create:chocolate");
                    true
                },
                |_| unreachable!(),
            )
        });
        assert!(seen);
    }
}
