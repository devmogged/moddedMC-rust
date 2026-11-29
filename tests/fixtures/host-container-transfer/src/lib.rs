//! Exercise actual container lookup and exact stack transfers through the SDK.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    containers::{self, NO_FACE},
    content, stacks,
};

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
        containers::require()?;
        containers::require_transfers()?;
        stacks::require()?.require_extension(stacks::StacksExtension::Component)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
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

moddedmc_api::export_mod!(Fixture);
