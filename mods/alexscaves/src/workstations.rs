//! A mod registers one set of managed inventory callbacks.
use std::sync::OnceLock;

use moddedmc_api::{
    RegistrationError, Registry,
    inventory_menu::{self, MenuKind},
};

use crate::{discovery::spelunkery, nuclear_furnace::processing as furnace};

pub(crate) static MENU: OnceLock<MenuKind> = OnceLock::new();

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menu = inventory_menu::require_managed()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(
            registry,
            |event| {
                if spelunkery::is_view(event.context) {
                    spelunkery::change(event);
                } else {
                    furnace::menu_change(event);
                }
            },
            spelunkery::action,
            |event| {
                if spelunkery::is_view(event.context) {
                    spelunkery::valid(event)
                } else {
                    furnace::valid(event)
                }
            },
            |ctx, slot, stack| {
                if spelunkery::is_view(ctx) {
                    spelunkery::route(stack) & (1 << slot) != 0
                } else {
                    furnace::accepts(ctx, slot, stack)
                }
            },
            |ctx, stack| {
                if spelunkery::is_view(ctx) {
                    spelunkery::route(stack)
                } else {
                    furnace::route(ctx, stack)
                }
            },
        )?;
    MENU.set(menu).map_err(|_| RegistrationError::DuplicateId)
}
