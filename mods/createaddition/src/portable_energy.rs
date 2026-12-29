//! Six-facing portable interface. Create owns the moving energy stores.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, Placement, ShapeBox, State, World},
    services::create_mounted_energy::{self, BASE_CAA_BEARING_SLOT, MountedEnergy},
    services::stationary_energy::settlement,
};
use std::{collections::HashMap, sync::OnceLock};

const ID: &str = crate::release_machine_owners::PORTABLE_ENERGY_INTERFACE[0];
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
static CONTENT: OnceLock<Content> = OnceLock::new();
static MOUNTED: OnceLock<MountedEnergy> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, u8>> = OnceLock::new();

fn selector(face: u8) -> String {
    format!("{ID}[facing={}]", FACES[face as usize])
}
fn states() -> &'static HashMap<u32, u8> {
    STATES.get_or_init(|| {
        (0..6)
            .filter_map(|face| Some((CONTENT.get()?.state(&selector(face))?, face)))
            .collect()
    })
}
pub(crate) fn handles(state: u32) -> bool {
    states().contains_key(&state)
}
pub(crate) fn visual_events(world: World<'_>, events: &[ContentEvent]) {
    if let Some(owner) = MOUNTED.get() {
        let docks: Vec<_> = events
            .iter()
            .copied()
            .filter(|event| handles(event.state) || handles(event.previous))
            .collect();
        owner.visual_events(world, &docks);
    }
}

pub(crate) fn is_interface(world: World<'_>, pos: Pos) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[pos], &mut state) && handles(state[0])
}
fn transfer_limit(amount: i32, receive: bool) -> i32 {
    transfer_limit_with(amount, receive, crate::config::get())
}
fn transfer_limit_with(amount: i32, receive: bool, settings: &crate::config::Settings) -> i32 {
    amount.max(0).min(if receive {
        settings.pei_max_input
    } else {
        settings.pei_max_output
    })
}
fn ordinary_base_input_defaults(settings: &crate::config::Settings) -> bool {
    let defaults = crate::config::DEFAULT;
    settings.accumulator_capacity == defaults.accumulator_capacity
        && settings.accumulator_max_input == defaults.accumulator_max_input
        && settings.accumulator_max_output == defaults.accumulator_max_output
        && settings.pei_max_input == defaults.pei_max_input
}

fn mounted_quote_admitted(slot: u32, settings: &crate::config::Settings) -> bool {
    slot != BASE_CAA_BEARING_SLOT || ordinary_base_input_defaults(settings)
}

pub(crate) fn transfer(
    world: World<'_>,
    pos: Pos,
    amount: i32,
    receive: bool,
    simulate: bool,
) -> i32 {
    MOUNTED.get().map_or(0, |m| {
        let amount = transfer_limit(amount, receive);
        let moved = m.transfer(world, pos, amount, receive, simulate);
        // Preserve the external owner route first. The new base bearing has
        // no direct unsourced transfer; only this default-rate simulation
        // can quote it for StationaryEnergy's existing finite settlement.
        if moved == 0
            && receive
            && simulate
            && amount > 0
            && ordinary_base_input_defaults(crate::config::get())
        {
            return m
                .quote(world, pos, true)
                .filter(|quote| quote.slot == BASE_CAA_BEARING_SLOT)
                .map_or(0, |quote| {
                    i32::try_from(quote.available.min(i64::from(amount))).unwrap_or(0)
                });
        }
        moved
    })
}
pub(crate) fn quote(
    world: World<'_>,
    pos: Pos,
    receive: bool,
) -> Option<moddedmc_api::services::stationary_energy::StoreQuote> {
    let mut quote = MOUNTED.get()?.quote(world, pos, receive)?;
    if !mounted_quote_admitted(quote.slot, crate::config::get()) {
        return None;
    }
    quote.available = quote
        .available
        .min(i64::from(transfer_limit(i32::MAX, receive)));
    Some(quote)
}
pub(crate) fn settle(request: settlement::Request, decision: settlement::Decision<'_>) {
    if let Some(owner) = MOUNTED.get()
        && mounted_quote_admitted(request.store.slot, crate::config::get())
        && request.amount <= i64::from(transfer_limit(i32::MAX, request.receive))
    {
        owner.settle(decision);
    }
}
pub(crate) struct Docks;
impl settlement::group::Provider for Docks {
    fn plan(
        world: World<'_>,
        from: settlement::Request,
        to: settlement::Request,
        decision: settlement::group::Decision<'_>,
    ) {
        if let Some(owner) = MOUNTED.get()
            && [from, to].iter().all(|r| {
                is_interface(world, r.port)
                    && r.amount <= i64::from(transfer_limit(i32::MAX, r.receive))
            })
        {
            owner.settle_group(decision);
        }
    }
}

pub(crate) fn extract_to(
    world: World<'_>,
    pos: Pos,
    amount: i32,
    sink: moddedmc_api::services::stationary_energy::Sink<'_>,
) -> i64 {
    MOUNTED.get().map_or(0, |m| {
        m.extract_to(world, pos, transfer_limit(amount, false), sink)
    })
}
pub(crate) fn place(args: Placement<'_>, look: u8) -> Option<u32> {
    CONTENT
        .get()?
        .state(&selector(if args.sneak { look } else { look ^ 1 }))
}
pub(crate) fn require(api: Content) -> Result<(), InterfaceUnavailable> {
    let _ = CONTENT.set(api);
    let _ = MOUNTED.set(create_mounted_energy::require()?);
    Ok(())
}
fn shape(face: u8) -> ShapeBox {
    let axis = match face {
        0 | 1 => 1,
        2 | 3 => 2,
        _ => 0,
    };
    let mut min = [0; 3];
    let mut max = [16; 3];
    if face % 2 == 1 {
        max[axis] = 14;
    } else {
        min[axis] = 2;
    }
    ShapeBox { min, max }
}
pub(crate) fn register(
    reg: &mut Registry<'_>,
    place: content::Place,
) -> Result<(), RegistrationError> {
    // The exact machine owner and independently generated display binding must agree.
    if ID != crate::release_display_parts::portable_energy_interface::BLOCK {
        return Err(RegistrationError::InvalidDefinition);
    }
    let api = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let faces = [2u8, 0, 1, 3, 4, 5];
    let props: Vec<_> = faces
        .iter()
        .map(|&f| format!("facing={}", FACES[f as usize]))
        .collect();
    let shapes: Vec<_> = faces.iter().map(|&f| [shape(f)]).collect();
    let rotations = [(90, 0), (180, 0), (0, 0), (90, 180), (90, 270), (90, 90)];
    let states: Vec<_> = props
        .iter()
        .zip(&shapes)
        .zip(rotations)
        .map(|((p, s), (x, y))| State {
            properties: p,
            physical: "minecraft:iron_block",
            model: "createaddition:block/portable_energy_interface/block",
            rotating_model: "",
            x,
            y,
            orientation: [0., 0., 0., 1.],
            shape: s,
        })
        .collect();
    api.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Portable Energy Interface",
            entity: ID,
            item_model: "createaddition:item/portable_energy_interface",
            states: &states,
        },
        Some(place),
    )?;
    api.set_block_material(
        reg,
        ID,
        &content::BlockMaterial {
            template: "minecraft:gold_block",
            hardness: None,
            map_color: None,
        },
    )?;
    let mounted = MOUNTED.get().ok_or(RegistrationError::InvalidDefinition)?;
    if !mounted.declare_interface(ID)
        || !mounted.declare_collar_profile(
            ID,
            crate::release_display_parts::portable_energy_interface::MOTION,
        )
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    Ok(())
}

#[cfg(test)]
mod ordinary_base_input_tests {
    use super::*;

    #[test]
    fn base_bearing_quote_only_admits_default_receiver_and_source_rates() {
        let defaults = crate::config::DEFAULT;
        assert!(mounted_quote_admitted(BASE_CAA_BEARING_SLOT, &defaults));
        for settings in [
            crate::config::Settings {
                accumulator_capacity: 1_000_000,
                ..defaults
            },
            crate::config::Settings {
                accumulator_max_input: 1_000,
                ..defaults
            },
            crate::config::Settings {
                accumulator_max_output: 1_000,
                ..defaults
            },
            crate::config::Settings {
                pei_max_input: 1_000,
                ..defaults
            },
        ] {
            assert!(!ordinary_base_input_defaults(&settings));
            assert!(!mounted_quote_admitted(BASE_CAA_BEARING_SLOT, &settings));
            assert!(mounted_quote_admitted(u32::MAX, &settings));
        }
    }
}
