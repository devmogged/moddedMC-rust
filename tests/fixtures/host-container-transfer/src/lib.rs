//! Exercise actual container lookup and exact stack transfers through the SDK.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    containers::{self, NO_FACE},
    content::{self, Block, State},
    item_input, stacks,
};

use std::sync::atomic::{AtomicU32, Ordering};

const INPUT: &str = "abi_transfer:input";
const OUTPUT: &str = "abi_transfer:output";
const INERT: &str = "abi_transfer:inert";
static VIEWS: AtomicU32 = AtomicU32::new(0);

const SOURCE: Pos = Pos {
    x: 3002,
    y: 100,
    z: 3006,
};
const DESTINATION: Pos = Pos {
    x: 3003,
    y: 100,
    z: 3006,
};
const FURNACE: Pos = Pos {
    x: 3004,
    y: 100,
    z: 3006,
};

struct Fixture;

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        content::require()?;
        containers::require()?.require_handler_probe()?;
        item_input::require()?.require_output_view()?;
        containers::require_transfers()?;
        stacks::require()?.require_extension(stacks::StacksExtension::Component)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let api = content::require().unwrap();
        for id in [INPUT, OUTPUT, INERT] {
            api.add_block(
                reg,
                &Block {
                    id,
                    display_name: "Probe",
                    entity: "",
                    item_model: "minecraft:item/stone",
                    states: &[State {
                        properties: "",
                        physical: "minecraft:stone",
                        model: "minecraft:block/stone",
                        rotating_model: "",
                        x: 0,
                        y: 0,
                        orientation: [0., 0., 0., 1.],
                        shape: &[],
                    }],
                },
                None,
            )?;
        }
        let items = item_input::require().unwrap();
        items.register(reg, &[INPUT], |_| 0)?;
        items.register_output(reg, OUTPUT, 1, |_| None)?;
        items.register_output_candidates(reg, &[OUTPUT], |_, _| {})?;
        items.register_output_view(
            reg,
            &[OUTPUT],
            |_, _, _, _| {
                VIEWS.fetch_add(1, Ordering::Relaxed);
                Some(1)
            },
            |_, _| 64,
        )?;
        reg.add_command("abi_transfer_run", "Exercise exact transfer", 0)?;
        reg.add_command("abi_transfer_verify", "Verify persisted transfer", 1)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let result = verify(tag, &command).unwrap_or(false);
        moddedmc_api::info(&format!("abi transfer tag={tag} passed={result}"));
        i32::from(result)
    }
}

fn verify(tag: u64, command: &Command<'_>) -> Option<bool> {
    let world = content::require().ok()?.command_world(command)?;
    let containers = containers::require().ok()?;
    let transfers = containers::require_transfers().ok()?;
    let stacks = stacks::require().ok()?;
    let probe = |x| Pos { x, y: 100, z: 3005 };
    let before = VIEWS.load(Ordering::Relaxed);
    if !containers.has_handler(world, SOURCE, NO_FACE)
        || !containers.has_handler(world, FURNACE, 1)
        || !containers.has_handler(world, probe(3004), 2)
        || !containers.has_handler(world, probe(3005), NO_FACE)
        || containers.has_handler(world, probe(3006), NO_FACE)
        || containers.has_handler(world, probe(3005), u8::MAX)
        || containers.has_handler(world, probe(29_000_000), NO_FACE)
        || containers.at(world, probe(3005), NO_FACE).is_some()
        || VIEWS.load(Ordering::Relaxed) != before
    {
        return Some(false);
    }
    let source = containers.at(world, SOURCE, NO_FACE)?;
    let destination = containers.at(world, DESTINATION, NO_FACE)?;
    let furnace = containers.at(world, FURNACE, 1)?;
    let count = |stack: &[u8]| stacks.info(stack).map(|info| info.count);
    let component = |stack: &[u8]| stacks.component(stack, "minecraft:custom_data");
    if tag == 0 {
        let old = source.stack(0)?;
        let different = destination.stack(2)?;
        let src = (SOURCE, NO_FACE, 0);
        let dst = (DESTINATION, NO_FACE, 0);
        if count(&old) != Some(12)
            || count(&different) != Some(12)
            || component(&old) == component(&different)
            || transfers.transfer(world, src, &different, dst, 1) != 0
            || transfers.transfer(world, src, b"invalid", dst, 1) != 0
            || transfers.transfer(world, src, &old, (DESTINATION, NO_FACE, 2), 1) != 0
            || transfers.transfer(world, src, &old, dst, 8) != 4
            || transfers.transfer(world, src, &old, (DESTINATION, NO_FACE, 1), 1) != 0
            || destination.stack(1).is_some()
        {
            return Some(false);
        }
        let current = source.stack(0)?;
        if component(&old) != component(&current)
            || transfers.transfer(world, src, &current, src, 1) != 0
            || transfers.transfer(world, src, &current, (FURNACE, 0, 0), 1) != 0
            || transfers.transfer(world, src, &current, (FURNACE, 1, 0), 2) != 2
        {
            return Some(false);
        }
    }
    let a = source.stack(0)?;
    let b = destination.stack(0)?;
    let c = furnace.stack(0)?;
    let different = destination.stack(2)?;
    let data = component(&a)?;
    Some(
        count(&a) == Some(6)
            && count(&b) == Some(64)
            && count(&c) == Some(2)
            && component(&b).as_ref() == Some(&data)
            && component(&c).as_ref() == Some(&data)
            && count(&different) == Some(12)
            && component(&different)
                .as_ref()
                .is_some_and(|other| other != &data)
            && destination.stack(1).is_none(),
    )
}

moddedmc_api::export_mod!(Fixture, id = "abi_transfer");
