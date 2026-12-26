//! Connected rainbow glass from Alex's Mobs 1.22.9.
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, ContentEvent, Placement, State, World},
};

pub const ID: &str = "alexsmobs:rainbow_glass";
const FACES: [(&str, [i32; 3]); 6] = [
    ("down", [0, -1, 0]),
    ("east", [1, 0, 0]),
    ("north", [0, 0, -1]),
    ("south", [0, 0, 1]),
    ("up", [0, 1, 0]),
    ("west", [-1, 0, 0]),
];

fn properties(mask: u8) -> String {
    FACES
        .iter()
        .enumerate()
        .map(|(i, (face, _))| format!("{face}={}", mask & (1 << i) != 0))
        .collect::<Vec<_>>()
        .join(",")
}

fn set_emission(
    props: &[String],
    mut set: impl FnMut(&str, u8) -> Result<(), RegistrationError>,
) -> Result<(), RegistrationError> {
    // The 1.22.9 light level is fixed across all connection masks.
    for properties in props {
        set(&format!("{ID}[{properties}]"), 11)?;
    }
    Ok(())
}

fn connection_mask(neighbors: [bool; 6]) -> u8 {
    neighbors
        .into_iter()
        .enumerate()
        .fold(0, |mask, (i, connected)| mask | (u8::from(connected) << i))
}

static GLASS_STATES: std::sync::OnceLock<[Option<u32>; 64]> = std::sync::OnceLock::new();

fn glass_states(c: content::Content) -> &'static [Option<u32>; 64] {
    GLASS_STATES.get_or_init(|| {
        std::array::from_fn(|mask| c.state(&format!("{ID}[{}]", properties(mask as u8))))
    })
}

fn is_glass(c: content::Content, state: u32) -> bool {
    glass_states(c).contains(&Some(state))
}

fn connected_state(c: content::Content, world: World<'_>, pos: Pos) -> Option<u32> {
    let neighbors = FACES.map(|(_, [x, y, z])| Pos {
        x: pos.x + x,
        y: pos.y + y,
        z: pos.z + z,
    });
    let mut states = [content::UNLOADED_STATE; 6];
    let _ = world.read(&neighbors, &mut states);
    let table = glass_states(c);
    let connected = states.map(|s| s != content::UNLOADED_STATE && table.contains(&Some(s)));
    table[usize::from(connection_mask(connected))]
}

pub fn place(p: Placement<'_>) -> Option<u32> {
    connected_state(content::require().ok()?, p.world, p.position)
}

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(c) = content::require() else { return };
    for event in events {
        if event.reason == content::UNLOADED || !is_glass(c, event.state) {
            continue;
        }
        let mut current = [0];
        if world.read(&[event.position], &mut current)
            && is_glass(c, current[0])
            && let Some(next) = connected_state(c, world, event.position)
            && next != current[0]
        {
            world.compare_state(event.position, current[0], next);
        }
    }
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let light =
        moddedmc_api::block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let props: Vec<_> = (0..64).map(properties).collect();
    let states: Vec<_> = props
        .iter()
        .map(|properties| State {
            properties,
            // shortcut: animated connected textures, position-dependent tint,
            // and friction of 0.97 still need client/host support.
            physical: "minecraft:purple_stained_glass",
            model: "minecraft:block/purple_stained_glass",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Rainbow Glass",
            entity: "",
            item_model: "minecraft:block/purple_stained_glass",
            states: &states,
        },
        Some(super::feeder::place),
    )?;
    c.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:glass",
            hardness: Some(0.2),
            map_color: Some("color_purple"),
        },
    )?;
    set_emission(&props, |selector, level| {
        light.set_emission(reg, selector, level)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_connected_state_registers_eleven_light() {
        let props: Vec<_> = (0..64).map(properties).collect();
        let mut seen = BTreeSet::new();
        set_emission(&props, |selector, level| {
            assert_eq!(level, 11);
            let suffix = selector
                .strip_prefix("alexsmobs:rainbow_glass[")
                .and_then(|rest| rest.strip_suffix(']'))
                .expect("canonical rainbow glass state selector");
            let fields: Vec<_> = suffix.split(',').collect();
            assert_eq!(fields.len(), 6);
            for (field, face) in fields
                .iter()
                .zip(["down", "east", "north", "south", "up", "west"])
            {
                let (key, value) = field.split_once('=').expect("boolean connection property");
                assert_eq!(key, face);
                assert!(matches!(value, "true" | "false"));
            }
            assert!(seen.insert(selector.to_owned()));
            Ok(())
        })
        .expect("every selector accepted");
        // Six independent booleans and 64 unique selectors cover the whole state space.
        assert_eq!(seen.len(), 64);
    }

    #[test]
    fn registration_stops_on_refused_emission() {
        let props: Vec<_> = (0..64).map(properties).collect();
        let mut calls = 0;
        assert_eq!(
            set_emission(&props, |_, _| {
                calls += 1;
                if calls == 2 {
                    Err(RegistrationError::DuplicateId)
                } else {
                    Ok(())
                }
            }),
            Err(RegistrationError::DuplicateId)
        );
        assert_eq!(calls, 2);
    }
}
