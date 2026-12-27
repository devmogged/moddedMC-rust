//! Two same-look logical block states and live stock map-color witnesses.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, RegistrationError, Registry,
    abi::heightmap,
    content::{self, Block, Content, State, World, WorldExtension},
    entities::{self, EntitiesExtension},
};

const TILE: &str = "abi_map_colors:tile";
const RED: &str = "abi_map_colors:tile[shade=red]";
const BLUE: &str = "abi_map_colors:tile[shade=blue]";
const COLUMNS: [[i32; 2]; 9] = [
    [357, 367],
    [361, 367],
    [366, 367],
    [371, 367],
    [376, 367],
    [381, 367],
    [371, 373],
    [401, 367],
    [406, 367],
];
const BEFORE: [&str; 9] = [
    RED,
    RED,
    BLUE,
    "minecraft:red_concrete",
    "minecraft:blue_concrete",
    "minecraft:stone",
    "minecraft:jungle_leaves[distance=7,persistent=true,waterlogged=false]",
    RED,
    BLUE,
];
const RED_RGB: i32 = 0x993333;
const BLUE_RGB: i32 = 0x334cb2;
const RGB: [i32; 9] = [
    RED_RGB, RED_RGB, BLUE_RGB, RED_RGB, BLUE_RGB, 0x707070, 0x007c00, RED_RGB, BLUE_RGB,
];

struct Fixture;

const fn state(properties: &'static str) -> State<'static> {
    State {
        properties,
        physical: "minecraft:stone",
        model: "minecraft:block/stone",
        rotating_model: "",
        x: 0,
        y: 0,
        orientation: [0., 0., 0., 1.],
        shape: &[],
    }
}

impl Mod for Fixture {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        entities::require()?.require_extension(EntitiesExtension::Player)?;
        content.require_state_map_color()?;
        content.require_extension(WorldExtension::Surface)?;
        content.require_extension(WorldExtension::DescribeState)
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let content = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        content.add_block(
            reg,
            &Block {
                id: TILE,
                display_name: "Map Color Probe",
                entity: "",
                item_model: "minecraft:item/stone",
                states: &[state("shade=red"), state("shade=blue")],
            },
            None,
        )?;
        content.set_state_map_color(reg, RED, "color_red")?;
        content.set_state_map_color(reg, BLUE, "color_blue")?;
        reg.add_command(
            "abi_map_colors_before",
            "Check the original loaded map gallery",
            0,
        )?;
        reg.add_command(
            "abi_map_colors_after",
            "Check the changed loaded map gallery",
            1,
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let result = command
            .player
            .and_then(|player| player.with_entity_context(|world, _| check(world, tag)));
        if let Some(passed) = result {
            i32::from(passed)
        } else {
            moddedmc_api::info(&format!("abi map colors phase={tag} context unavailable"));
            0
        }
    }
}

fn carrier_candidates(content: Content) -> bool {
    // Bind persisted carrier IDs to their exact vanilla state selectors by
    // querying the actual pinned host, not by assuming an allocator number.
    for distance in 1..=6 {
        for persistent in [false, true] {
            let selector = format!(
                "minecraft:jungle_leaves[distance={distance},persistent={persistent},waterlogged=false]"
            );
            let Some(id) = content.state(&selector) else {
                return false;
            };
            let Some(actual) = content.describe_state(id) else {
                return false;
            };
            moddedmc_api::info(&format!("abi map carrier raw={id} state={actual}"));
        }
    }
    true
}

fn check(world: World<'_>, phase: u64) -> bool {
    let content = content::require().expect("required content");
    let mut selectors = BEFORE;
    let mut expected = RGB;
    match phase {
        0 => {}
        1 => {
            for i in [1, 7] {
                selectors[i] = BLUE;
                expected[i] = BLUE_RGB;
            }
        }
        _ => return false,
    }
    let matching_states = COLUMNS.iter().zip(selectors).all(|(&[x, z], selector)| {
        content
            .state(selector)
            .zip(world.block_state(moddedmc_api::Pos { x, y: 300, z }))
            .is_some_and(|(want, actual)| want == actual)
    });
    let heights = COLUMNS.map(|[x, z]| world.surface_height(x, z, heightmap::WORLD_SURFACE));
    let colors = world.surface_map_colors(&COLUMNS);
    let passed = matching_states
        && heights == [Some(301); 9]
        && colors.as_deref() == Some(expected.as_slice())
        && (phase == 1 || carrier_candidates(content));
    moddedmc_api::info(&format!(
        "abi map colors phase={phase} passed={passed} heights={heights:?} rgb={colors:?}"
    ));
    passed
}

moddedmc_api::export_mod!(Fixture, id = "abi_map_colors");
