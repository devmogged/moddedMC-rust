//! Banana slug slime and its crystallized fluid.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{
        self, Block, BlockMaterial, ContentEvent, Placement, ShapeBox, State, World, WorldExtension,
    },
};
use std::collections::{HashSet, VecDeque};

pub const SLIME: &str = "alexsmobs:banana_slug_slime_block";
pub const MUCUS: &str = "alexsmobs:crystalized_banana_slug_mucus";
const NEIGHBORS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

fn neighbors(p: Pos) -> [Pos; 6] {
    NEIGHBORS.map(|[x, y, z]| Pos {
        x: p.x + x,
        y: p.y + y,
        z: p.z + z,
    })
}

fn selector(distance: u8, persistent: bool) -> String {
    format!("{MUCUS}[distance={distance},persistent={persistent}]")
}

fn props(name: &str) -> Option<(u8, bool)> {
    let p = name
        .strip_prefix(MUCUS)?
        .strip_prefix('[')?
        .strip_suffix(']')?;
    let distance = p
        .split(',')
        .find_map(|s| s.strip_prefix("distance="))?
        .parse::<u8>()
        .ok()?;
    let persistent = p
        .split(',')
        .find_map(|s| s.strip_prefix("persistent="))?
        .parse::<bool>()
        .ok()?;
    (1..=7)
        .contains(&distance)
        .then_some((distance, persistent))
}

fn distance(name: &str) -> u8 {
    if name == SLIME {
        0
    } else {
        props(name).map_or(7, |(d, _)| d)
    }
}

fn next_distance<'a>(names: impl IntoIterator<Item = &'a str>) -> u8 {
    names
        .into_iter()
        .map(distance)
        .min()
        .unwrap_or(7)
        .saturating_add(1)
        .min(7)
}

fn nearby_distance(w: World<'_>, c: content::Content, p: Pos) -> Option<u8> {
    let mut states = [0; 6];
    if !w.read(&neighbors(p), &mut states) {
        return None;
    }
    let names: Vec<_> = states
        .into_iter()
        .filter_map(|s| c.describe_state(s))
        .collect();
    Some(next_distance(names.iter().map(String::as_str)))
}

pub fn place(p: Placement<'_>) -> Option<u32> {
    let c = content::require().ok()?;
    c.state(&selector(
        nearby_distance(p.world, c, p.position).unwrap_or(7),
        true,
    ))
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    c.require_block_material()?;
    for ext in [
        WorldExtension::CompareState,
        WorldExtension::DescribeState,
        WorldExtension::FluidId,
    ] {
        c.require_extension(ext)?;
    }
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    // shortcut: honey supplies reduced movement and sticky physics; custom
    // friction and incompatibility with other sticky blocks need host support.
    c.add_block(
        reg,
        &Block {
            id: SLIME,
            display_name: "Banana Slug Slime Block",
            entity: "",
            item_model: "minecraft:block/honey_block",
            states: &[State {
                properties: "",
                physical: "minecraft:honey_block",
                model: "minecraft:block/honey_block",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: &[ShapeBox {
                    min: [1, 1, 1],
                    max: [15, 15, 15],
                }],
            }],
        },
        None,
    )?;
    c.set_block_material(
        reg,
        SLIME,
        &BlockMaterial {
            template: "minecraft:slime_block",
            hardness: Some(0.),
            map_color: Some("color_yellow"),
        },
    )?;
    let properties: Vec<_> = (1..=7)
        .rev()
        .flat_map(|d| [false, true].map(|p| format!("distance={d},persistent={p}")))
        .collect();
    let states: Vec<_> = properties
        .iter()
        .map(|properties| State {
            properties,
            physical: "minecraft:yellow_stained_glass",
            model: "minecraft:block/yellow_stained_glass",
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
            id: MUCUS,
            display_name: "Crystalized Banana Slug Mucus",
            entity: "",
            item_model: "minecraft:block/yellow_stained_glass",
            states: &states,
        },
        Some(super::feeder::place),
    )?;
    c.set_block_material(
        reg,
        MUCUS,
        &BlockMaterial {
            template: "minecraft:glass",
            hardness: Some(0.1),
            map_color: Some("color_yellow"),
        },
    )?;
    Ok(())
}

fn absorb(w: World<'_>, c: content::Content, start: Pos) {
    let mut queue = VecDeque::from([(start, 0u8)]);
    let mut visited = HashSet::from([start]);
    let mut fluid = None;
    let mut drained = 0;
    while let Some((p, depth)) = queue.pop_front() {
        for next in neighbors(p) {
            if drained >= 64 {
                return;
            }
            if !visited.insert(next) {
                continue;
            }
            let mut state = [0];
            if !w.read(&[next], &mut state) {
                continue;
            }
            let Some(name) = c.describe_state(state[0]) else {
                continue;
            };
            let kind = name.split('[').next().unwrap_or(&name);
            let liquid = match kind {
                "minecraft:water" => "minecraft:water",
                "minecraft:lava" => "minecraft:lava",
                _ if name.contains("waterlogged=true") => "minecraft:water",
                _ => continue,
            };
            if fluid.is_some_and(|f| f != liquid) {
                continue;
            }
            let target = if name.contains("waterlogged=true") {
                name.replace("waterlogged=true", "waterlogged=false")
            } else {
                selector((depth + 1).min(7), false)
            };
            if c.state(&target)
                .is_some_and(|s| super::replace_block(w, next, state[0], s))
            {
                fluid = Some(liquid);
                drained += 1;
                if depth < 6 {
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }
}

type SlimeAndMucusStates = (Option<u32>, std::collections::HashMap<u32, (u8, bool)>);
static SLIME_AND_MUCUS: std::sync::OnceLock<SlimeAndMucusStates> = std::sync::OnceLock::new();

pub fn tick(w: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let Ok(c) = content::require() else {
        return;
    };
    let (slime_id, mucus_ids) = SLIME_AND_MUCUS.get_or_init(|| {
        let slime = c.state(SLIME);
        let mut map = std::collections::HashMap::with_capacity(14);
        for d in 1..=7u8 {
            for persistent in [false, true] {
                if let Some(id) = c.state(&selector(d, persistent)) {
                    map.insert(id, (d, persistent));
                }
            }
        }
        (slime, map)
    });
    for event in events {
        if event.reason == content::UNLOADED {
            continue;
        }
        let n = neighbors(event.position);
        let positions = [event.position, n[0], n[1], n[2], n[3], n[4], n[5]];
        let mut states = [content::UNLOADED_STATE; 7];
        let _ = w.read(&positions, &mut states);
        for (p, state) in positions.into_iter().zip(states) {
            if state == content::UNLOADED_STATE {
                continue;
            }
            if Some(state) == *slime_id {
                absorb(w, c, p);
            } else if let Some(&(d, persistent)) = mucus_ids.get(&state)
                && let Some(next) = nearby_distance(w, c, p)
                && next != d
                && let Some(id) = c.state(&selector(next, persistent))
            {
                w.compare_state(p, state, id);
            }
        }
    }
}

pub fn random_tick(w: World<'_>, p: Pos, state: u32) {
    let Ok(c) = content::require() else {
        return;
    };
    if c.describe_state(state).as_deref().and_then(props) == Some((7, false))
        && nearby_distance(w, c, p) == Some(7)
        && let Some(air) = c.state("minecraft:air")
    {
        super::replace_block(w, p, state, air);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mucus_distance_and_persistence() {
        assert_eq!(next_distance([SLIME, "minecraft:stone"]), 1);
        assert_eq!(next_distance([selector(5, false).as_str()]), 6);
        assert_eq!(next_distance(["minecraft:air"]), 7);
        assert_eq!(props(&selector(7, true)), Some((7, true)));
        assert_eq!(props(&selector(8, false)), None);
    }
    #[test]
    fn compression_recipes_round_trip() {
        let block: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/banana_slug_slime_block.json"
        ))
        .unwrap();
        let slime: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/banana_slug_slime.json"
        ))
        .unwrap();
        assert_eq!(block["pattern"], serde_json::json!(["FFF", "FFF", "FFF"]));
        assert_eq!(block["result"]["id"], SLIME);
        assert_eq!(slime["result"]["count"], 9);
    }
}
