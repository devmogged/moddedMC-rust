use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    resources::{self, ResourceEntry},
};
use std::sync::Mutex;

const ID: &str = "stack_probe:maps/sample.json";
const LOW: &[u8] = include_bytes!("../low/data/stack_probe/maps/sample.json");
const HIGH: &[u8] = include_bytes!("../high/data/stack_probe/maps/sample.json");
static LAST: Mutex<Option<u64>> = Mutex::new(None);

struct Probe;

impl Mod for Probe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        resources::require()?.require_resource_stack()
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        reg.add_command("stack_both", "Check ordered resource stack", 0)?;
        reg.add_command("stack_low", "Check lower resource only", 1)?;
        reg.add_command("stack_reverse", "Check reversed resource precedence", 2)?;
        reg.add_command("stack_missing", "Check absent resource", 3)
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let passed = check(tag).unwrap_or(false);
        let message = format!("resource stack tag={tag} passed={passed}");
        moddedmc_api::info(&message);
        command.reply(&message);
        i32::from(passed)
    }
}

fn check(tag: u64) -> Option<bool> {
    let resources = resources::require().ok()?;
    let generation = resources.generation();
    let mut last = LAST.lock().ok()?;
    let low = || ResourceEntry {
        pack_id: "file/stack-low".into(),
        bytes: LOW.to_vec(),
    };
    let high = || ResourceEntry {
        pack_id: "file/stack-high".into(),
        bytes: HIGH.to_vec(),
    };
    let expected = match tag {
        0 => Some(vec![low(), high()]),
        1 => Some(vec![low()]),
        2 => Some(vec![high(), low()]),
        3 => None,
        _ => return Some(false),
    };
    let ids = resources.list("maps")?;
    let passed = generation != 0
        && last.is_none_or(|old| old < generation && resources.read_stack(ID, old).is_none())
        && resources.read_stack(ID, generation) == expected
        && resources.read(ID)
            == expected
                .as_ref()
                .and_then(|v| v.last().map(|e| e.bytes.clone()))
        && ids.iter().filter(|id| id.as_str() == ID).count() == usize::from(expected.is_some())
        && resources.read_stack(ID, 0).is_none()
        && resources
            .read_stack("stack_probe:maps/missing.json", generation)
            .is_none()
        && resources
            .read_stack("stack_probe:../pack.mcmeta", generation)
            .is_none()
        && resources.generation() == generation;
    if passed {
        *last = Some(generation);
    }
    Some(passed)
}

moddedmc_api::export_mod!(Probe, id = "resource_stack_probe");
