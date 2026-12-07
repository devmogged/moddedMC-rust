//! The native predator goals added by ServerEvents.java in Alex's Mobs 1.22.9.
use moddedmc_api::{
    RegistrationError, Registry,
    mob_ai::{self, VanillaTarget},
};

struct Hunt {
    hunters: &'static [&'static str],
    prey: &'static str,
    interval: u16,
    priority: u8,
    visibility: bool,
    reachability: bool,
    untamed_only: bool,
}

const HUNTS: [Hunt; 5] = [
    Hunt {
        hunters: &["minecraft:spider", "minecraft:cave_spider"],
        prey: super::insects::FLY,
        interval: 1,
        priority: 4,
        visibility: true,
        reachability: false,
        untamed_only: false,
    },
    Hunt {
        hunters: &["minecraft:wolf"],
        prey: super::moose::KIND,
        interval: 10,
        priority: 6,
        visibility: false,
        reachability: false,
        untamed_only: true,
    },
    Hunt {
        hunters: &["minecraft:polar_bear"],
        prey: super::seal::KIND,
        interval: 15,
        priority: 6,
        visibility: true,
        reachability: true,
        untamed_only: false,
    },
    Hunt {
        hunters: &["minecraft:cat", "minecraft:ocelot", "minecraft:fox"],
        prey: super::jerboa::JERBOA,
        interval: 45,
        priority: 6,
        visibility: true,
        reachability: true,
        untamed_only: false,
    },
    Hunt {
        hunters: &["minecraft:dolphin"],
        prey: super::flying_fish::KIND,
        interval: 70,
        priority: 2,
        visibility: true,
        reachability: true,
        untamed_only: false,
    },
];

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let ai = mob_ai::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    if ai.require_vanilla_target().is_err() {
        return Ok(());
    }
    for (hunt, enabled) in HUNTS.iter().zip(super::config::vanilla_predators()) {
        if !enabled {
            continue;
        }
        for hunter in hunt.hunters {
            ai.add_vanilla_target(
                reg,
                &VanillaTarget {
                    kind: hunter,
                    target_kind: hunt.prey,
                    check_interval: hunt.interval,
                    priority: hunt.priority,
                    check_visibility: hunt.visibility,
                    check_can_navigate: hunt.reachability,
                    untamed_only: hunt.untamed_only,
                },
            )?;
        }
    }
    Ok(())
}
