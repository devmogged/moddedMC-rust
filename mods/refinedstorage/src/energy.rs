//! Released Fabric Controller's receive-only external FE storage. The network
//! consumption policy is separate from the external capability.
use crate::{
    RUNTIME, Runtime, blocks,
    settings::{self, Compound, Settings},
};
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError,
    content::World,
    services::stationary_energy::{self, RECEIVE},
};
use std::sync::OnceLock;

const DEFAULT_CAPACITY: i64 = 1000;
const CONTROLLER: &str = "refinedstorage:controller";
const CREATIVE: &str = "refinedstorage:creative_controller";
static CAPACITY: OnceLock<i64> = OnceLock::new();

fn parse_capacity(text: &str) -> Result<i64, String> {
    let root: toml::Value = toml::from_str(text).map_err(|err| err.to_string())?;
    let Some(controller) = root.get("controller") else {
        return Ok(DEFAULT_CAPACITY);
    };
    let controller = controller.as_table().ok_or("controller must be a table")?;
    let Some(capacity) = controller.get("energyCapacity") else {
        return Ok(DEFAULT_CAPACITY);
    };
    capacity
        .as_integer()
        .filter(|&value| value > 0)
        .ok_or_else(|| "controller.energyCapacity must be a positive long".into())
}

pub fn load_config() {
    CAPACITY.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("refinedstorage.toml");
        match std::fs::read_to_string(path) {
            Ok(text) => parse_capacity(&text).unwrap_or_else(|err| {
                moddedmc_api::warn(&format!(
                    "refinedstorage: invalid controller capacity: {err}"
                ));
                DEFAULT_CAPACITY
            }),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => DEFAULT_CAPACITY,
            Err(err) => {
                moddedmc_api::warn(&format!(
                    "refinedstorage: cannot read controller capacity: {err}"
                ));
                DEFAULT_CAPACITY
            }
        }
    });
}

fn capacity() -> i64 {
    *CAPACITY.get().unwrap_or(&DEFAULT_CAPACITY)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Buffer {
    stored: i64,
    capacity: i64,
}
impl Buffer {
    fn receive(&mut self, requested: i64, simulate: bool) -> i64 {
        let accepted = requested.max(0).min(self.capacity - self.stored);
        if !simulate {
            self.stored += accepted;
        }
        accepted
    }
}

impl Settings for Buffer {
    fn decode(root: &Compound) -> Option<Self> {
        let capacity = capacity();
        let stored = match root.get("stored") {
            None => 0,
            Some(Value::Long(value)) if *value >= 0 => (*value).min(capacity),
            _ => return None,
        };
        Some(Self { stored, capacity })
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.capacity <= 0 || !(0..=self.capacity).contains(&self.stored) {
            return None;
        }
        root.insert("stored".into(), Value::Long(self.stored));
        root.insert("capacity".into(), Value::Long(self.capacity));
        Some(())
    }
}

fn ordinary_state(api: Runtime, state: u32) -> bool {
    blocks::kind(api.content, state).is_some_and(|(definition, _)| definition.id == CONTROLLER)
}

/// Source CreativeEnergyStorage is infinite and does not expose an external
/// capability. Keep its energy independent of any ordinary-controller NBT.
pub fn status(api: Runtime, world: World<'_>, site: Pos) -> Option<(i64, i64)> {
    let before = world.entity_snapshot(site)?;
    let (definition, _) = blocks::kind(api.content, before.state)?;
    match definition.id {
        CREATIVE => Some((i64::MAX, i64::MAX)),
        CONTROLLER => {
            let buffer = Buffer::decode(&fastnbt::from_bytes(&before.nbt).ok()?)?;
            Some((buffer.stored, buffer.capacity))
        }
        _ => None,
    }
}

fn access(world: World<'_>, site: Pos, face: u8) -> u8 {
    if face < 6
        && RUNTIME.get().copied().is_some_and(|api| {
            let mut state = [moddedmc_api::content::UNLOADED_STATE];
            world.read(&[site], &mut state) && ordinary_state(api, state[0])
        })
    {
        RECEIVE
    } else {
        0
    }
}

fn transfer(
    world: World<'_>,
    site: Pos,
    face: u8,
    requested: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    if !receive || requested <= 0 || access(world, site, face) == 0 {
        return 0;
    }
    if simulate {
        return settings::load::<Buffer>(world, site)
            .map_or(0, |mut buffer| buffer.receive(requested, true));
    }
    let Some((before, replacement, accepted)) =
        settings::prepare::<Buffer, _>(world, site, |buffer| {
            let accepted = buffer.receive(requested, false);
            (accepted > 0).then_some(accepted)
        })
    else {
        return 0;
    };
    if RUNTIME
        .get()
        .copied()
        .is_some_and(|api| ordinary_state(api, before.state))
        && world.compare_entity(site, &before, &replacement)
    {
        accepted
    } else {
        0
    }
}

/// Standalone Refined Storage does not depend on Create. In the combined
/// pack Create is registered eagerly as a dependency of its add-ons.
pub fn register() -> Result<(), RegistrationError> {
    if let Ok(service) = stationary_energy::require() {
        if !service.declare(CONTROLLER, access, transfer) {
            return Err(RegistrationError::InvalidDefinition);
        }
        moddedmc_api::info("refinedstorage: stationary controller FE endpoint registered");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_simulation_capacity_and_reload_preserve_other_fields() {
        let mut buffer = Buffer::decode(&Compound::new()).unwrap();
        assert_eq!(buffer.receive(1200, true), 1000);
        assert_eq!(buffer.stored, 0);
        assert_eq!(buffer.receive(450, false), 450);
        assert_eq!(buffer.receive(i64::MAX, false), 550);
        assert_eq!(buffer.receive(1, false), 0);
        assert_eq!(buffer.receive(-1, false), 0);
        let mut root = Compound::from([("foreign".into(), Value::Int(7))]);
        buffer.encode(&mut root).unwrap();
        let copy: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        assert_eq!(Buffer::decode(&copy), Some(buffer));
        assert_eq!(copy.get("foreign"), Some(&Value::Int(7)));
        assert_eq!(copy.get("stored"), Some(&Value::Long(1000)));
        root.insert("stored".into(), Value::Long(-1));
        assert!(Buffer::decode(&root).is_none());
    }

    #[test]
    fn fabric_capacity_config_and_lower_capacity_reload() {
        assert_eq!(parse_capacity("").unwrap(), 1000);
        assert_eq!(
            parse_capacity("[controller]\nenergyCapacity = 2000").unwrap(),
            2000
        );
        assert!(parse_capacity("[controller]\nenergyCapacity = 0").is_err());
        assert_eq!(
            Buffer::decode(&Compound::from([("stored".into(), Value::Long(2000))]))
                .unwrap()
                .stored,
            1000
        );
    }
}
