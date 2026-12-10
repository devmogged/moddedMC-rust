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
    let props: Vec<_> = (0..64).map(properties).collect();
    let states: Vec<_> = props
        .iter()
        .map(|properties| State {
            properties,
            // shortcut: animated connected textures, position-dependent tint,
            // emission of 11 and friction of 0.97 need client/host support.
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
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_independent_connections_have_all_64_states() {
        let states: std::collections::HashSet<_> = (0..64).map(properties).collect();
        assert_eq!(states.len(), 64);
        assert_eq!(
            properties(connection_mask([false, true, false, true, true, false])),
            "down=false,east=true,north=false,south=true,up=true,west=false"
        );
        assert_eq!(connection_mask([false; 6]), 0);
        assert_eq!(connection_mask([true; 6]), 63);
    }

    #[test]
    fn glass_recipe_and_silk_touch_drop_match_source() {
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/rainbow_glass.json"
        ))
        .unwrap();
        assert_eq!(recipe["pattern"], serde_json::json!(["GGG", "GRG", "GGG"]));
        assert_eq!(recipe["key"]["R"]["item"], "alexsmobs:rainbow_jelly");
        assert_eq!(recipe["key"]["G"]["tag"], "forge:glass");
        assert_eq!(recipe["result"]["id"], ID);
        assert_eq!(recipe["result"]["count"], 8);
        let loot: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/loot_table/blocks/rainbow_glass.json"
        ))
        .unwrap();
        let pool = &loot["pools"][0];
        assert_eq!(pool["entries"][0]["name"], ID);
        assert_eq!(
            pool["conditions"][0]["predicate"]["predicates"]["minecraft:enchantments"][0]["enchantments"],
            "minecraft:silk_touch"
        );
    }
}
