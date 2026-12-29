//! Staged native menu kind registration and publication.

use std::sync::{PoisonError, atomic::Ordering};

use moddedmc_api::abi::{self, Reg, code};

use crate::native;

use super::{KINDS, Kind, NEXT_KIND, Registration};

pub(super) unsafe extern "C" fn stage_kind(
    reg: Reg,
    callback: abi::InventoryMenuCallback,
    out: *mut u64,
) -> i32 {
    if out.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the staging argument and output belong to the current registration.
    let staging = unsafe { native::staging(reg) };
    if staging.inventory_menu.binding.is_some() {
        return code::DUPLICATE_ID;
    }
    let id = NEXT_KIND.fetch_add(1, Ordering::Relaxed);
    staging.inventory_menu.binding = Some((id, callback));
    staging.inventory_menu.last_managed = false;
    // SAFETY: a successful registration receives the assigned ID in the caller's output.
    unsafe { out.write(id) };
    code::OK
}

pub(super) unsafe extern "C" fn stage_managed(
    reg: Reg,
    callback: abi::InventoryMenuManagedCallback,
    out: *mut u64,
) -> i32 {
    if out.is_null() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the staging context and output belong to the current registration.
    let staging = &mut unsafe { native::staging(reg) }.inventory_menu;
    if staging.managed.is_some() {
        return code::DUPLICATE_ID;
    }
    let id = NEXT_KIND.fetch_add(1, Ordering::Relaxed);
    staging.managed = Some((id, callback));
    staging.last_managed = true;
    // SAFETY: the caller supplies a valid output for the assigned kind.
    unsafe { out.write(id) };
    code::OK
}

/// Only the module's currently staged managed kind may elect to receive new input.
pub(super) unsafe extern "C" fn stage_catalogue_wheel(reg: Reg, kind: u64) -> i32 {
    // SAFETY: the SDK lends the current module's staging context during registration.
    let staged = &mut unsafe { native::staging(reg) }.inventory_menu;
    enable_staged_input(staged, kind, |staging| &mut staging.catalogue_wheel)
}

pub(super) unsafe extern "C" fn stage_catalogue_insert(reg: Reg, kind: u64) -> i32 {
    // SAFETY: the caller lends this module's live registration context.
    let staged = &mut unsafe { native::staging(reg) }.inventory_menu;
    enable_staged_input(staged, kind, |staging| &mut staging.catalogue_insert)
}

pub(super) unsafe extern "C" fn stage_catalogue_preview(reg: Reg, kind: u64) -> i32 {
    // SAFETY: the caller lends this module's live registration context.
    let staged = &mut unsafe { native::staging(reg) }.inventory_menu;
    enable_staged_input(staged, kind, |staging| &mut staging.catalogue_preview)
}

fn enable_staged_input(
    staged: &mut Registration,
    kind: u64,
    field: fn(&mut Registration) -> &mut bool,
) -> i32 {
    if staged.managed.is_none_or(|(id, _)| id != kind) {
        return code::INVALID_DEFINITION;
    }
    let flag = field(staged);
    if *flag {
        return code::DUPLICATE_ID;
    }
    *flag = true;
    code::OK
}

pub(super) unsafe extern "C" fn stage_action(
    reg: Reg,
    callback: abi::InventoryMenuActionCallback,
) -> i32 {
    // SAFETY: the caller borrows the staging context during registration.
    let staged = &mut unsafe { native::staging(reg) }.inventory_menu;
    if staged.binding.is_none() && staged.managed.is_none() {
        return code::INVALID_DEFINITION;
    }
    let action = if staged.last_managed {
        &mut staged.managed_action
    } else {
        &mut staged.legacy_action
    };
    if action.is_some() {
        return code::DUPLICATE_ID;
    }
    *action = Some(callback);
    code::OK
}

pub fn register(owner: &'static str, mod_idx: usize, registration: Registration) {
    if let Some((id, callback)) = registration.binding {
        KINDS
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Kind {
                    owner,
                    mod_idx,
                    callback: Some(callback),
                    managed: None,
                    action: registration.legacy_action,
                    catalogue_wheel: false,
                    catalogue_insert: false,
                    catalogue_preview: false,
                },
            );
    }
    if let Some((id, callback)) = registration.managed {
        KINDS
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Kind {
                    owner,
                    mod_idx,
                    callback: None,
                    managed: Some(callback),
                    action: registration.managed_action,
                    catalogue_wheel: registration.catalogue_wheel,
                    catalogue_insert: registration.catalogue_insert,
                    catalogue_preview: registration.catalogue_preview,
                },
            );
    }
}
