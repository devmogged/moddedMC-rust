//! Independent generic long charge presentation with old-host and legacy controls.
use moddedmc_api::{
    InterfaceUnavailable, Mod, RegistrationError, Registry,
    items::{self, Item, ItemEnergyGauge, ItemGauge},
};

const LONG: &str = "abi_item_energy:long";
const MAX: &str = "abi_item_energy:max";
const LEGACY: &str = "abi_item_energy:legacy";
const DISABLED: &str = "abi_item_energy:disabled";
const KEY: &str = "abi_item_energy:charge";
const BIG: i64 = 9_000_000_000;

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        items::require()?.require_item_gauge()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let host = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for (id, name) in [
            (LONG, "Long charge"),
            (MAX, "Maximum charge"),
            (LEGACY, "Compact charge"),
            (DISABLED, "Disabled charge"),
        ] {
            host.add_item(
                reg,
                &Item {
                    id,
                    display_name: name,
                    carrier: "minecraft:paper",
                    model: "minecraft:item/paper",
                },
            )?;
        }
        let legacy = ItemGauge {
            data_key: KEY,
            capacity: 100,
            bar_color: 0x123456,
            text_color: 0xffffff,
            unit: "FE",
        };
        host.item_gauge(reg, LEGACY, &legacy)?;
        if host.require_item_energy_gauge().is_err() {
            moddedmc_api::info("abi item energy old-host fallback");
            return Ok(());
        }
        let profile = ItemEnergyGauge {
            data_key: KEY,
            capacity: BIG,
            tooltip_key: "",
        };
        for (id, candidate) in [
            ("minecraft:paper", ItemEnergyGauge { ..profile }),
            ("abi_item_energy:missing", ItemEnergyGauge { ..profile }),
            (
                LONG,
                ItemEnergyGauge {
                    capacity: 0,
                    ..profile
                },
            ),
            (
                LONG,
                ItemEnergyGauge {
                    capacity: -1,
                    ..profile
                },
            ),
            (
                LONG,
                ItemEnergyGauge {
                    data_key: "bad key",
                    ..profile
                },
            ),
            (
                LONG,
                ItemEnergyGauge {
                    tooltip_key: "bad key",
                    ..profile
                },
            ),
        ] {
            if host.item_energy_gauge(reg, id, &candidate)
                != Err(RegistrationError::InvalidDefinition)
            {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
        if host.item_energy_gauge(reg, LEGACY, &profile) != Err(RegistrationError::DuplicateId) {
            return Err(RegistrationError::InvalidDefinition);
        }
        host.item_energy_gauge(reg, LONG, &profile)?;
        if host.item_energy_gauge(reg, LONG, &profile) != Err(RegistrationError::DuplicateId)
            || host.item_gauge(reg, LONG, &legacy) != Err(RegistrationError::DuplicateId)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        host.item_energy_gauge(
            reg,
            MAX,
            &ItemEnergyGauge {
                capacity: i64::MAX,
                ..profile
            },
        )?;
        // DISABLED intentionally registers no gauge: requireEnergy=false is caller policy.
        moddedmc_api::info(
            "abi item energy long, invalid, duplicate and disabled registration passed",
        );
        Ok(())
    }
}

moddedmc_api::export_mod!(Fixture, id = "abi_item_energy");
