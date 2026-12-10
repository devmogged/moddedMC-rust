use moddedmc_api::{InterfaceUnavailable, Mod, RegistrationError, Registry, native_item_use};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        native_item_use::require().map(|_| ())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        native_item_use::require()
            .map_err(|_| RegistrationError::InvalidDefinition)?
            .on_use(reg, &["minecraft:glass_bottle"], exchange)
    }
}

fn exchange(action: &native_item_use::Use<'_>) -> bool {
    // Looking down declines interception so native bottle filling can run.
    if action.pitch > 30.0 {
        return false;
    }
    let Ok(output) = fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:diamond", "count":1i32}))
    else {
        return false;
    };
    // Main-hand policy explicitly debits creative; offhand retains creative input.
    action.exchange(&output, action.main_hand)
}

moddedmc_api::export_mod!(Fixture, id = "abi_native_item_use");
