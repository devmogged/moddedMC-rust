//! Isolated read-only stock host material witness. Fixed authored test columns.
use moddedmc_api::{
    Command, InterfaceUnavailable, Mod, Pos, RegistrationError, Registry,
    commands::{self, Argument, Commands, Node},
    content::{self, Content, World, WorldExtension},
};
use std::sync::OnceLock;

static APIS: OnceLock<(Content, Commands)> = OnceLock::new();
const ROWS: &[(&str, &str, &str)] = &[
    ("dragonheart_alloy_block", "netherite_block", "red_wool"),
    ("dragonheart_block", "netherite_block", "red_wool"),
    (
        "deepslate_worldroot_ore",
        "deepslate_diamond_ore",
        "light_blue_wool",
    ),
    ("dragonheart_ore", "end_stone", "yellow_wool"),
    ("worldroot_block", "iron_block", "brown_wool"),
    ("raw_worldroot_block", "raw_iron_block", "brown_wool"),
    ("draconian_pellucida", "slime_block", "purple_wool"),
    ("ignivorus_incubator_block", "raw_iron_block", "red_wool"),
    ("ignivorus_egg", "turtle_egg", "red_wool"),
    ("stegonaut_egg", "turtle_egg", "brown_terracotta"),
    ("varasuchus_egg", "turtle_egg", "black_wool"),
    ("atroxiia_egg", "turtle_egg", "light_blue_wool"),
    ("volitans_egg", "turtle_egg", "light_blue_wool"),
    ("cindervane_egg", "turtle_egg", "orange_wool"),
    ("raevyx_egg", "turtle_egg", "black_wool"),
];

struct MaterialProbe;

fn observed(
    content: Content,
    world: World<'_>,
    x: i32,
    (name, material, map): (&str, &str, &str),
) -> Option<String> {
    let pos = |z| Pos { x, y: 300, z };
    let own = format!("saintsdragons:{name}");
    let physics = format!("minecraft:{material}");
    let color = format!("minecraft:{map}");
    for (id, z) in [(&own, 1025), (&physics, 1027), (&color, 1029)] {
        let state = content.state(id)?;
        if world.block_state(pos(z))? != state
            || world.surface_height(x, z, moddedmc_api::abi::heightmap::WORLD_SURFACE)? != 301
        {
            return None;
        }
    }
    let hardness = world.destroy_speed(pos(1025))?;
    let reference_hardness = world.destroy_speed(pos(1027))?;
    let resistance = world.blast_resistance(pos(1025))?;
    let reference_resistance = world.blast_resistance(pos(1027))?;
    let colors = world.surface_map_colors(&[[x, 1025], [x, 1029]])?;
    let [color, reference_color] = colors.as_slice() else {
        return None;
    };
    // The observed loaded WORLD_SURFACE cell is already exact. Native map
    // color ID zero deliberately returns -1 (transparent), not an RGB value.
    let own_color = if *color == -1 {
        "none".to_owned()
    } else if (0..=0x00ff_ffff).contains(color) {
        format!("{color:06x}")
    } else {
        return None;
    };
    if !(0..=0x00ff_ffff).contains(reference_color) {
        return None;
    }
    Some(format!(
        "material {name} hardness={hardness} resistance={resistance} template_hardness={reference_hardness} template_resistance={reference_resistance} same_hardness={} same_resistance={} color={own_color} reference={reference_color:06x} same_color={}",
        hardness == reference_hardness,
        resistance == reference_resistance,
        color == reference_color,
    ))
}

impl Mod for MaterialProbe {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let content = content::require()?;
        content.require_extension(WorldExtension::Survival)?;
        content.require_extension(WorldExtension::BlastResistance)?;
        content.require_extension(WorldExtension::Surface)?;
        let _ = APIS.set((content, commands::require()?));
        Ok(())
    }

    fn register(&self, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let &(_, commands) = APIS.get().ok_or(RegistrationError::InvalidDefinition)?;
        commands.add(
            reg,
            "saintsmaterialprobe",
            "Inspect the fixed loaded test material rows",
            4,
            &[Node {
                parent: None,
                name: "inspect",
                argument: Argument::Literal,
                tag: Some(1),
            }],
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        if tag != 1 {
            return 0;
        }
        let Some(&(content, _)) = APIS.get() else {
            return 0;
        };
        let Some(world) = content.command_world(&command) else {
            return 0;
        };
        for (index, &row) in ROWS.iter().enumerate() {
            let Ok(index) = i32::try_from(index) else {
                return 0;
            };
            let Some(line) = observed(content, world, 1025 + index, row) else {
                command.reply(&format!("material unavailable {}", row.0));
                for (name, z) in [(row.0, 1025), (row.1, 1027), (row.2, 1029)] {
                    let x = 1025 + index;
                    let pos = Pos { x, y: 300, z };
                    command.reply(&format!(
                        "material cell {name} state={:?} surface={:?}",
                        world
                            .block_state(pos)
                            .and_then(|id| content.describe_state(id)),
                        world.surface_height(x, z, moddedmc_api::abi::heightmap::WORLD_SURFACE),
                    ));
                }
                return 0;
            };
            command.reply(&line);
        }
        i32::try_from(ROWS.len()).unwrap_or_default()
    }
}
moddedmc_api::export_mod!(MaterialProbe);
