//! A mod registers one set of managed inventory callbacks.
use std::{collections::BTreeMap, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    inventory_menu::{self, MenuKind},
};

use crate::{barrels, discovery::spelunkery, nuclear_furnace::processing as furnace};

pub(crate) static MENU: OnceLock<MenuKind> = OnceLock::new();

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let menu = inventory_menu::require_managed()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(
            registry,
            |event| {
                if spelunkery::is_view(event.context) {
                    spelunkery::change(event);
                } else if barrels::is_view(event.context) {
                    barrels::change(event);
                } else {
                    furnace::menu_change(event);
                }
            },
            spelunkery::action,
            |event| {
                if spelunkery::is_view(event.context) {
                    spelunkery::valid(event)
                } else if barrels::is_view(event.context) {
                    barrels::valid(event)
                } else {
                    furnace::valid(event)
                }
            },
            |ctx, slot, stack| {
                if spelunkery::is_view(ctx) {
                    spelunkery::route(stack) & (1 << slot) != 0
                } else if barrels::is_view(ctx) {
                    barrels::accepts(ctx, slot)
                } else {
                    furnace::accepts(ctx, slot, stack)
                }
            },
            |ctx, stack| {
                if spelunkery::is_view(ctx) {
                    spelunkery::route(stack)
                } else if barrels::is_view(ctx) {
                    barrels::route(ctx)
                } else {
                    furnace::route(ctx, stack)
                }
            },
        )?;
    MENU.set(menu).map_err(|_| RegistrationError::DuplicateId)
}

pub(crate) fn normalize_stack(mut item: BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    // The native menu codec emits an empty component patch for plain stacks.
    if matches!(item.get("components"), Some(Value::Compound(patch)) if patch.is_empty()) {
        item.remove("components");
    }
    item.entry("count".into()).or_insert(Value::Int(1));
    item
}
