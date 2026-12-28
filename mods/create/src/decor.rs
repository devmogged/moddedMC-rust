//! Plain palette blocks and ingredients from Create's released registries.

#[rustfmt::skip]
#[path = "decor_data.rs"]
mod data;

#[rustfmt::skip]
#[path = "decor_slab_data.rs"]
mod slab_data;

#[rustfmt::skip]
#[path = "copper_roof_data.rs"]
mod copper_roof_data;

use std::{
    hash::{BuildHasher, RandomState},
    sync::OnceLock,
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    block_fire::{self, BlockFire},
    block_physics::{self, BlockPhysics, SoundProfile},
    content::{Block, BlockMaterial, Content, Placement, ShapeBox, State},
    effects::SOUND_BLOCKS,
    interaction::{UseOnBlock, UseResult},
    items::{self, Item, Items},
    weathering_copper::{self, WeatheringCopper},
};

use crate::{
    CONTENT, EFFECTS, ITEMS, TAGS,
    belt_tunnel::{read, shift},
    kinetics::face_axis,
};

static WEATHERING: OnceLock<WeatheringCopper> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
static FIRE: OnceLock<BlockFire> = OnceLock::new();

/// Keep item registration ordinary except where the released furnace table supplies fuel.
pub(crate) fn add_plain_item(
    items: &Items,
    registry: &mut Registry<'_>,
    item: &Item<'_>,
) -> Result<(), RegistrationError> {
    let Some(bytes) = crate::release_item_maps::item_fuel_defaults(item.id, item.carrier)? else {
        return items.add_item(registry, item);
    };
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(registry, item, &bytes)
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    moddedmc_api::content::require()?.require_state_map_color()?;
    let _ = WEATHERING.set(weathering_copper::require()?);
    let physics = block_physics::require()?;
    physics.require_sound_profile()?;
    let _ = PHYSICS.set(physics);
    let _ = FIRE.set(block_fire::require()?);
    crate::release_item_maps::start()?;
    Ok(())
}

const AXES: [&str; 3] = ["x", "y", "z"];
const AXIS_PROPERTIES: [&str; 3] = ["axis=x", "axis=y", "axis=z"];
const VERTICAL: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const CARDBOARD: [(&str, &str); 2] = [
    ("create:cardboard_block", "Block of Cardboard"),
    ("create:bound_cardboard_block", "Bound Block of Cardboard"),
];

pub(crate) fn is_copper_roof(id: &str) -> bool {
    id.strip_prefix("create:").is_some_and(|path| {
        path.contains("copper_")
            && copper_roof_data::FAMILIES
                .iter()
                .flatten()
                .any(|(block, _)| *block == path)
    })
}

pub(crate) fn is_palette_partial(id: &str) -> bool {
    if (id.ends_with("_slab") || id.ends_with("_stairs")) && is_copper_roof(id) {
        return true;
    }
    let Some((base, "slab" | "stairs" | "wall")) = id
        .strip_prefix("create:")
        .and_then(|id| id.rsplit_once('_'))
    else {
        return false;
    };
    slab_data::SLABS
        .iter()
        .any(|(path, _, _, _)| path.strip_suffix("_slab") == Some(base))
}

fn state<'a>(properties: &'a str, physical: &'a str, model: &'a str, x: i16, y: i16) -> State<'a> {
    State {
        properties,
        physical,
        model,
        rotating_model: "",
        x,
        y,
        orientation: VERTICAL,
        shape: &[],
    }
}

/// `PaletteBlockPartial` copies the pattern block's `AllPaletteStoneTypes` settings.
fn stone_material(path: &str) -> Option<BlockMaterial<'static>> {
    let (template, hardness, map_color) = path.split('_').find_map(|part| {
        Some(match part {
            "andesite" => ("minecraft:andesite", None, None),
            "asurine" => ("minecraft:deepslate", Some(1.25), Some("color_blue")),
            "calcite" => ("minecraft:calcite", None, None),
            "crimsite" => ("minecraft:deepslate", Some(1.25), Some("color_red")),
            "deepslate" => ("minecraft:deepslate", None, None),
            "diorite" => ("minecraft:diorite", None, None),
            "dripstone" => ("minecraft:dripstone_block", None, None),
            "granite" => ("minecraft:granite", None, None),
            "limestone" => ("minecraft:sandstone", Some(1.25), Some("sand")),
            "ochrum" => ("minecraft:calcite", Some(1.25), Some("terracotta_yellow")),
            "scoria" => ("minecraft:blackstone", None, Some("color_brown")),
            "scorchia" => ("minecraft:blackstone", None, Some("terracotta_gray")),
            "tuff" => ("minecraft:tuff", None, None),
            "veridium" => ("minecraft:tuff", Some(1.25), Some("warped_nylium")),
            _ => return None,
        })
    })?;
    Some(BlockMaterial {
        template,
        hardness,
        map_color,
    })
}

// The released natural stones and exactly their six full-block patterns copy
// these seven base map colors; five also have an explicit hardness override.
// Do not infer palette material from an arbitrary name token: partials and
// other decorative registrations keep their own policy.
fn full_palette_family(path: &str) -> Option<&str> {
    let family = if let Some(family) = path.strip_prefix("polished_cut_") {
        family
    } else if let Some(family) = path.strip_prefix("cut_") {
        family.strip_suffix("_bricks").unwrap_or(family)
    } else if let Some(family) = path
        .strip_prefix("small_")
        .and_then(|path| path.strip_suffix("_bricks"))
    {
        family
    } else if let Some(family) = path.strip_prefix("layered_") {
        family
    } else if let Some(family) = path.strip_suffix("_pillar") {
        family
    } else {
        path
    };
    if !matches!(
        family,
        "asurine" | "crimsite" | "limestone" | "ochrum" | "scoria" | "scorchia" | "veridium"
    ) {
        return None;
    }
    Some(family)
}

fn full_palette_map_color(path: &str) -> Option<&'static str> {
    stone_material(full_palette_family(path)?)?.map_color
}

// The pinned physical donors' default blast resistance and tool requirement.
// Use the original physical donor for its exact sound profile; no material
// delegation, mining tag, map color or carrier shape is changed by this policy.
// The ordinary metadata regression verifies these values against the engine.
const FULL_PALETTE_DONOR_PHYSICS: [(&str, f32, bool); 4] = [
    ("minecraft:calcite", 0.75, true),
    ("minecraft:deepslate", 6.0, true),
    ("minecraft:sandstone", 0.8, true),
    ("minecraft:tuff", 6.0, true),
];

fn full_palette_hardness_override(
    path: &str,
    physical: &str,
) -> Result<Option<(f32, f32, bool)>, RegistrationError> {
    let Some(family) = full_palette_family(path) else {
        return Ok(None);
    };
    let material = stone_material(family).ok_or(RegistrationError::InvalidDefinition)?;
    let Some(hardness) = material.hardness else {
        return Ok(None);
    };
    if material.template != physical {
        return Err(RegistrationError::InvalidDefinition);
    }
    let (_, blast_resistance, tool_required) = FULL_PALETTE_DONOR_PHYSICS
        .iter()
        .copied()
        .find(|(donor, ..)| *donor == physical)
        .ok_or(RegistrationError::InvalidDefinition)?;
    Ok(Some((hardness, blast_resistance, tool_required)))
}

fn set_full_palette_hardness(
    registry: &mut Registry<'_>,
    path: &str,
    physical: &str,
    id: &str,
) -> Result<(), RegistrationError> {
    let Some((hardness, blast_resistance, tool_required)) =
        full_palette_hardness_override(path, physical)?
    else {
        return Ok(());
    };
    let physics = PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
    physics.set(
        registry,
        id,
        hardness,
        blast_resistance,
        tool_required,
        physical,
    )
}

fn full_palette_map_overrides<'a>(
    path: &str,
    properties: impl IntoIterator<Item = &'a str>,
) -> Vec<(String, &'static str)> {
    let Some(color) = full_palette_map_color(path) else {
        return Vec::new();
    };
    properties
        .into_iter()
        .map(|property| {
            let selector = if property.is_empty() {
                format!("create:{path}")
            } else {
                format!("create:{path}[{property}]")
            };
            (selector, color)
        })
        .collect()
}

fn set_full_palette_map_colors(
    content: Content,
    registry: &mut Registry<'_>,
    path: &str,
    states: &[State<'_>],
) -> Result<(), RegistrationError> {
    for (selector, color) in
        full_palette_map_overrides(path, states.iter().map(|state| state.properties))
    {
        content.set_state_map_color(registry, &selector, color)?;
    }
    Ok(())
}

// These released blocks have explicit map colors outside the seven stone
// palette families. Their physical donors are retained; only map IDs change.
const SPECIAL_DECOR_MAP_COLORS: [(&str, &str); 6] = [
    ("brass_block", "terracotta_yellow"),
    ("industrial_iron_block", "color_gray"),
    ("rose_quartz_block", "terracotta_pink"),
    ("rose_quartz_tiles", "terracotta_pink"),
    ("small_rose_quartz_tiles", "terracotta_pink"),
    ("weathered_iron_block", "color_gray"),
];

fn special_decor_map_overrides<'a>(
    path: &str,
    properties: impl IntoIterator<Item = &'a str>,
) -> Vec<(String, &'static str)> {
    let Some((_, color)) = SPECIAL_DECOR_MAP_COLORS
        .iter()
        .copied()
        .find(|(name, _)| *name == path)
    else {
        return Vec::new();
    };
    properties
        .into_iter()
        .map(|property| {
            let selector = if property.is_empty() {
                format!("create:{path}")
            } else {
                format!("create:{path}[{property}]")
            };
            (selector, color)
        })
        .collect()
}

fn set_special_decor_map_colors(
    content: Content,
    registry: &mut Registry<'_>,
    path: &str,
    states: &[State<'_>],
) -> Result<(), RegistrationError> {
    for (selector, color) in
        special_decor_map_overrides(path, states.iter().map(|state| state.properties))
    {
        content.set_state_map_color(registry, &selector, color)?;
    }
    Ok(())
}

// Keep the actual physical carriers, geometry and map IDs. These are only
// the three released special decor material/tool and sound metadata profiles.
// In particular, netherite_block supplies a sound profile, not its strength.
type SpecialDecorPhysics = (f32, f32, bool, &'static str);
const SPECIAL_DECOR_PHYSICS: [(&str, &str, SpecialDecorPhysics); 3] = [
    (
        "industrial_iron_block",
        "minecraft:iron_block",
        (3.0, 6.0, true, "minecraft:netherite_block"),
    ),
    (
        "rose_quartz_block",
        "minecraft:amethyst_block",
        (1.5, 1.5, true, "minecraft:deepslate"),
    ),
    (
        "weathered_iron_block",
        "minecraft:iron_block",
        (3.0, 6.0, true, "minecraft:netherite_block"),
    ),
];

fn special_decor_physics_override(
    path: &str,
    physical: &str,
) -> Result<Option<SpecialDecorPhysics>, RegistrationError> {
    let Some((_, donor, physics)) = SPECIAL_DECOR_PHYSICS
        .iter()
        .copied()
        .find(|(name, ..)| *name == path)
    else {
        return Ok(None);
    };
    if donor != physical {
        return Err(RegistrationError::InvalidDefinition);
    }
    Ok(Some(physics))
}

fn set_special_decor_physics(
    registry: &mut Registry<'_>,
    path: &str,
    physical: &str,
    id: &str,
) -> Result<(), RegistrationError> {
    let Some((hardness, blast_resistance, tool_required, sound_from)) =
        special_decor_physics_override(path, physical)?
    else {
        return Ok(());
    };
    let physics = PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
    physics.set(
        registry,
        id,
        hardness,
        blast_resistance,
        tool_required,
        sound_from,
    )
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    register_cardboard(content, registry)?;
    for &(path, name, physical, model) in data::BLOCKS {
        let mut state = state("", physical, model, 0, 0);
        // The stock leaf carrier draws cutout, so use a display for transparent glass.
        if physical == "minecraft:glass" {
            state.model = "";
            state.rotating_model = model;
        }
        let states = [state];
        let id = format!("create:{path}");
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: name,
                entity: "",
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            None,
        )?;
        set_full_palette_map_colors(content, registry, path, &states)?;
        set_special_decor_map_colors(content, registry, path, &states)?;
        set_full_palette_hardness(registry, path, physical, &id)?;
        set_special_decor_physics(registry, path, physical, &id)?;
        content.skip_tick_events(registry, &id)?;
    }
    for &(path, name, physical, vertical, horizontal) in data::PILLARS {
        let states = [
            state(AXIS_PROPERTIES[1], physical, vertical, 0, 0),
            state(AXIS_PROPERTIES[0], physical, horizontal, 90, 90),
            state(AXIS_PROPERTIES[2], physical, horizontal, 90, 0),
        ];
        let id = format!("create:{path}");
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: name,
                entity: "",
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        set_full_palette_map_colors(content, registry, path, &states)?;
        set_special_decor_map_colors(content, registry, path, &states)?;
        set_full_palette_hardness(registry, path, physical, &id)?;
        set_special_decor_physics(registry, path, physical, &id)?;
        content.skip_tick_events(registry, &id)?;
    }
    for &(path, name, physical, double) in slab_data::SLABS {
        let material = stone_material(path).ok_or(RegistrationError::InvalidDefinition)?;
        register_slab(content, registry, path, name, physical, double, &material)?;
        let stairs = path
            .strip_suffix("_slab")
            .ok_or(RegistrationError::InvalidDefinition)?;
        let stairs_name = name
            .strip_suffix(" Slab")
            .ok_or(RegistrationError::InvalidDefinition)?;
        register_stairs(content, registry, stairs, stairs_name, &material)?;
        register_wall(content, registry, stairs, stairs_name, &material)?;
    }
    let weathering = WEATHERING
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    register_copper_roofs(content, *weathering, registry)?;
    for &(path, name, map_color) in data::PANES {
        register_connected_block(
            content,
            registry,
            path,
            name,
            "minecraft:glass_pane",
            map_color,
        )?;
    }
    for &(path, name, map_color) in data::BARS {
        register_connected_block(
            content,
            registry,
            path,
            name,
            "minecraft:copper_bars",
            Some(map_color),
        )?;
    }
    register_scaffolding(content, registry)?;
    let physics = *PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
    crate::train_trapdoor::register(content, physics, registry)?;
    crate::sliding_door::register(content, physics, registry)?;
    let items = ITEMS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for &(path, display_name, carrier) in data::ITEMS {
        add_plain_item(
            items,
            registry,
            &Item {
                id: &format!("create:{path}"),
                display_name,
                carrier,
                model: &format!("create:item/{path}"),
            },
        )?;
    }
    Ok(())
}

fn register_scaffolding(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    const SCAFFOLD_HALF: [ShapeBox; 1] = [ShapeBox {
        min: [0, 8, 0],
        max: [16, 16, 16],
    }];
    let physics = PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (path, display_name, map_color) in [
        ("andesite_scaffolding", "Andesite Scaffolding", "stone"),
        (
            "brass_scaffolding",
            "Brass Scaffolding",
            "terracotta_yellow",
        ),
        ("copper_scaffolding", "Copper Scaffolding", "color_orange"),
    ] {
        let id = format!("create:{path}");
        let models = [
            format!("create:block/{path}"),
            format!("create:block/{path}_horizontal"),
        ];
        let variants = std::array::from_fn::<_, 32, _>(|index| {
            let distance = 7 - index / 4;
            let bottom = index % 4 >= 2;
            let wet = index % 2 != 0;
            let properties = format!("bottom={bottom},distance={distance},waterlogged={wet}");
            let physical = format!("minecraft:scaffolding[{properties}]");
            (properties, physical, bottom)
        });
        let states = variants.each_ref().map(|(properties, physical, bottom)| {
            let mut variant = state(properties, physical, &models[usize::from(*bottom)], 0, 0);
            if *bottom {
                variant.shape = &SCAFFOLD_HALF;
            }
            variant
        });
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name,
                entity: "",
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            None,
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:scaffolding",
                hardness: None,
                map_color: Some(map_color),
            },
        )?;
        physics.set(registry, &id, 0.0, 0.0, false, "minecraft:copper_block")?;
    }
    Ok(())
}

pub fn is_pane(path: &str) -> bool {
    data::PANES.iter().any(|(id, ..)| *id == path)
}

pub fn is_display_pane(path: &str) -> bool {
    is_pane(path)
        && !matches!(
            path,
            "framed_glass_pane" | "horizontal_framed_glass_pane" | "tiled_glass_pane"
        )
}

pub(crate) fn uses_bar_display(path: &str) -> bool {
    path.ends_with("_bars") && data::BARS.iter().any(|(id, ..)| *id == path)
}

pub(crate) fn wrench_pickup(context: &UseOnBlock<'_>) -> Option<UseResult> {
    if !context.sneaking || !context.player.is_some_and(|player| player.may_build()) {
        return None;
    }
    let world = context.world;
    let mut pos = context.position;
    let mut state = [0];
    if !world.read(&[pos], &mut state) {
        return None;
    }
    let description = CONTENT.get()?.describe_state(state[0])?;
    let block = description.split('[').next()?;
    let sliding = crate::sliding_door::is_door(block);
    if !crate::metal_ladder::is_metal_ladder(block)
        && !sliding
        && !crate::wrenchable::is_wrenchable(block)
        && !TAGS.get()?.contains("block", "create:wrench_pickup", block)
    {
        return None;
    }
    // An opted-in lit block declines the interaction before loot or add-on
    // preparation, allowing the other hand to be tried. Keep preparation
    // failures distinct: those hooks may have transactional responsibilities.
    if TAGS
        .get()?
        .contains("block", "create:wrench_pickup_requires_unlit", block)
        && !unlit_state(&description)
    {
        return Some(UseResult::Pass);
    }
    if sliding && description.contains("half=upper") {
        pos.y -= 1;
        if !world.read(&[pos], &mut state)
            || !CONTENT
                .get()?
                .describe_state(state[0])
                .is_some_and(|below| {
                    below.split('[').next() == Some(block) && below.contains("half=lower")
                })
        {
            return Some(UseResult::Fail);
        }
    }
    let drops = if context.creative {
        Vec::new()
    } else {
        world.block_drops(pos, None)?
    };
    if !crate::addon_wrench::prepare(block, context) {
        return Some(UseResult::Fail);
    }
    if !world.destroy(pos, false) {
        return Some(UseResult::Fail);
    }
    for stack in drops {
        context.give(&stack);
    }
    if let Some(effects) = EFFECTS.get() {
        let coords = [pos.x, pos.y, pos.z];
        let pitch = 0.75 * (0.5 + 0.5 * wrench_pitch(coords));
        for sound in [
            "minecraft:entity.item.pickup",
            "minecraft:block.netherite_block.hit",
        ] {
            effects.play_sound(
                world,
                coords.map(|n| f64::from(n) + 0.5),
                sound,
                SOUND_BLOCKS,
                0.25,
                pitch,
            );
        }
    }
    Some(UseResult::Success)
}

fn unlit_state(description: &str) -> bool {
    description
        .split_once('[')
        .and_then(|(_, properties)| properties.strip_suffix(']'))
        .is_some_and(|properties| properties.split(',').any(|p| p == "lit=false"))
}

pub(crate) fn wrench_pitch(coords: [i32; 3]) -> f32 {
    let sample = (RandomState::new().hash_one(coords) >> 48) as u16;
    f32::from(sample) / 65_536.0
}

fn register_connected_block(
    content: Content,
    registry: &mut Registry<'_>,
    path: &str,
    name: &str,
    template: &str,
    map_color: Option<&str>,
) -> Result<(), RegistrationError> {
    let id = format!("create:{path}");
    let model = path.strip_suffix("_bars").unwrap_or(path);
    let post = format!("create:block/{model}_post");
    let variants: [(String, String); 32] = std::array::from_fn(|index| {
        let flag = |bit: usize| index & (1usize << bit) != 0;
        let properties = format!(
            "east={},north={},south={},waterlogged={},west={}",
            flag(1),
            flag(0),
            flag(2),
            flag(4),
            flag(3)
        );
        let physical = format!("{template}[{properties}]");
        (properties, physical)
    });
    let states = variants.each_ref().map(|(properties, physical)| {
        let mut variant = state(properties, physical, &post, 0, 0);
        // Use three spare cutout carriers for the framed and tiled families.
        if is_display_pane(path) || uses_bar_display(path) {
            variant.model = "";
            variant.rotating_model = &post;
        }
        variant
    });
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: name,
            entity: "",
            item_model: &format!("create:item/{path}"),
            states: &states,
        },
        None,
    )?;
    if map_color.is_some() {
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template,
                hardness: None,
                map_color,
            },
        )?;
    }
    Ok(())
}

fn register_copper_roofs(
    content: Content,
    weathering: WeatheringCopper,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    const COPPER: [&str; 4] = [
        "minecraft:copper_block",
        "minecraft:exposed_copper",
        "minecraft:weathered_copper",
        "minecraft:oxidized_copper",
    ];
    for family in copper_roof_data::FAMILIES {
        let ids = family.map(|(path, _)| format!("create:{path}"));
        for (index, (path, name)) in family.into_iter().enumerate() {
            let template = COPPER[index % COPPER.len()];
            let material = BlockMaterial {
                template,
                hardness: None,
                map_color: None,
            };
            if let (Some(base), Some(name)) =
                (path.strip_suffix("_stairs"), name.strip_suffix(" Stairs"))
            {
                register_stairs(content, registry, base, name, &material)?;
            } else if let Some(base) = path.strip_suffix("_slab") {
                let double = base.strip_prefix("waxed_").unwrap_or(base);
                register_slab(
                    content,
                    registry,
                    path,
                    name,
                    "minecraft:cut_copper_slab",
                    &format!("create:block/{double}s"),
                    &material,
                )?;
            } else {
                content.add_block(
                    registry,
                    &Block {
                        id: &ids[index],
                        display_name: name,
                        entity: "",
                        item_model: &format!("create:item/{path}"),
                        states: &[state(
                            "",
                            template,
                            &format!(
                                "create:block/{}",
                                path.strip_prefix("waxed_").unwrap_or(path)
                            ),
                            0,
                            0,
                        )],
                    },
                    None,
                )?;
            }
        }
        weathering.register(registry, ids.each_ref().map(String::as_str))?;
    }
    Ok(())
}

fn register_slab(
    content: Content,
    registry: &mut Registry<'_>,
    path: &str,
    name: &str,
    physical: &str,
    double: &str,
    material: &BlockMaterial<'_>,
) -> Result<(), RegistrationError> {
    let id = format!("create:{path}");
    let model = path.strip_prefix("waxed_").unwrap_or(path);
    let bottom = format!("create:block/{model}");
    let top = format!("create:block/{model}_top");
    let variants = [
        ("type=bottom,waterlogged=false", bottom.as_str()),
        ("type=bottom,waterlogged=true", bottom.as_str()),
        ("type=top,waterlogged=false", top.as_str()),
        ("type=top,waterlogged=true", top.as_str()),
        ("type=double,waterlogged=false", double),
        ("type=double,waterlogged=true", double),
    ];
    let templates = variants.map(|(properties, _)| format!("{physical}[{properties}]"));
    let states = std::array::from_fn::<_, 6, _>(|i| {
        let (properties, model) = variants[i];
        state(properties, &templates[i], model, 0, 0)
    });
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: name,
            entity: "",
            item_model: &format!("create:item/{path}"),
            states: &states,
        },
        None,
    )?;
    content.skip_tick_events(registry, &id)?;
    content.set_block_material(registry, &id, material)
}

fn register_stairs(
    content: Content,
    registry: &mut Registry<'_>,
    base: &str,
    name: &str,
    material: &BlockMaterial<'_>,
) -> Result<(), RegistrationError> {
    let path = format!("{base}_stairs");
    let id = format!("create:{path}");
    let model_path = path.strip_prefix("waxed_").unwrap_or(&path);
    let mut variants = Vec::with_capacity(80);
    for (facing, y) in [("north", 270i16), ("east", 0), ("south", 90), ("west", 180)] {
        for (half, x) in [("bottom", 0), ("top", 180)] {
            for (shape, suffix, left) in [
                ("straight", "", false),
                ("inner_left", "_inner", true),
                ("inner_right", "_inner", false),
                ("outer_left", "_outer", true),
                ("outer_right", "_outer", false),
            ] {
                let y = (y - if left { 90 } else { 0 }
                    + if x == 180 && !suffix.is_empty() {
                        90
                    } else {
                        0
                    })
                .rem_euclid(360);
                for wet in [false, true] {
                    let properties =
                        format!("facing={facing},half={half},shape={shape},waterlogged={wet}");
                    let physical = format!("minecraft:stone_stairs[{properties}]");
                    let model = format!("create:block/{model_path}{suffix}");
                    variants.push((properties, physical, model, x, y));
                }
            }
        }
    }
    let states: Vec<_> = variants
        .iter()
        .map(|(properties, physical, model, x, y)| state(properties, physical, model, *x, *y))
        .collect();
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: &format!("{name} Stairs"),
            entity: "",
            item_model: &format!("create:item/{path}"),
            states: &states,
        },
        None,
    )?;
    content.skip_tick_events(registry, &id)?;
    content.set_block_material(registry, &id, material)
}

fn register_wall(
    content: Content,
    registry: &mut Registry<'_>,
    base: &str,
    name: &str,
    material: &BlockMaterial<'_>,
) -> Result<(), RegistrationError> {
    const SIDES: [&str; 3] = ["none", "low", "tall"];
    let path = format!("{base}_wall");
    let id = format!("create:{path}");
    // The registry singularizes brick names, while models use the full palette pattern.
    let model = if base.ends_with("_brick") {
        format!("create:block/{base}s_wall_post")
    } else {
        format!("create:block/{path}_post")
    };
    let mut variants = Vec::with_capacity(324);
    for up in [true, false] {
        for wet in [false, true] {
            for north in SIDES {
                for east in SIDES {
                    for south in SIDES {
                        for west in SIDES {
                            let props = format!(
                                "east={east},north={north},south={south},up={up},waterlogged={wet},west={west}"
                            );
                            let physical = format!("minecraft:cobblestone_wall[{props}]");
                            variants.push((props, physical));
                        }
                    }
                }
            }
        }
    }
    let states: Vec<_> = variants
        .iter()
        .map(|(props, physical)| state(props, physical, &model, 0, 0))
        .collect();
    content.add_block(
        registry,
        &Block {
            id: &id,
            display_name: &format!("{name} Wall"),
            entity: "",
            item_model: &format!("create:item/{path}"),
            states: &states,
        },
        None,
    )?;
    content.skip_tick_events(registry, &id)?;
    content.set_block_material(registry, &id, material)
}

fn register_cardboard(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let physics = PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
    let fire = FIRE.get().ok_or(RegistrationError::InvalidDefinition)?;
    let material = "minecraft:mushroom_stem";
    for (id, display_name) in CARDBOARD {
        let path = &id["create:".len()..];
        let model = format!("create:block/{path}");
        let states = [
            state("axis=x", material, &model, 0, 90),
            state("axis=z", material, &model, 0, 0),
        ];
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: "",
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: material,
                hardness: None,
                map_color: Some("color_brown"),
            },
        )?;
        let profile = SoundProfile {
            break_sound: "minecraft:block.chiseled_bookshelf.break",
            step_sound: "minecraft:block.chiseled_bookshelf.step",
            place_sound: "minecraft:block.chiseled_bookshelf.place",
            hit_sound: "minecraft:block.chiseled_bookshelf.hit",
            fall_sound: "minecraft:block.chiseled_bookshelf.fall",
            volume: 1.0,
            pitch: 1.0,
        };
        physics.set_sound_profile(registry, id, profile)?;
        fire.set(registry, id, 100, 20, true, false)?;
    }
    Ok(())
}

pub(crate) fn placed_state(args: &Placement<'_>, content: Content) -> Option<u32> {
    let default = content.describe_state(args.state)?;
    let (name, _) = default.split_once('[')?;
    if CARDBOARD.iter().any(|(id, _)| *id == name) {
        let axis = face_axis(crate::nearest_looking_direction(args.yaw, 0.0));
        return content.state(&format!("{name}[{}]", AXIS_PROPERTIES[usize::from(axis)]));
    }
    let path = name.strip_prefix("create:")?;
    data::PILLARS
        .binary_search_by_key(&path, |entry| entry.0)
        .ok()?;
    let mut properties = AXIS_PROPERTIES[usize::from(face_axis(args.face))];
    if path != "rose_quartz_block"
        && !args.sneak
        && let Some(adjacent) =
            content.describe_state(read(args.world, shift(args.position, args.face ^ 1)))
        && let Some((neighbor, axis)) = adjacent.split_once('[')
        && neighbor == name
        && let Some(axis) = axis
            .strip_prefix("axis=")
            .and_then(|axis| axis.strip_suffix(']'))
        && let Some(index) = AXES.iter().position(|&property| property == axis)
    {
        properties = AXIS_PROPERTIES[index];
    }
    content.state(&format!("{name}[{properties}]"))
}

#[cfg(test)]
mod palette_map_tests {
    use super::{AXIS_PROPERTIES, data, full_palette_map_overrides};
    use std::collections::BTreeMap;

    #[test]
    fn all_released_full_palette_states_use_their_exact_base_color() {
        let mut expected = BTreeMap::new();
        for (family, color) in [
            ("asurine", "color_blue"),
            ("crimsite", "color_red"),
            ("limestone", "sand"),
            ("ochrum", "terracotta_yellow"),
            ("scoria", "color_brown"),
            ("scorchia", "terracotta_gray"),
            ("veridium", "warped_nylium"),
        ] {
            for path in [
                family.to_owned(),
                format!("cut_{family}"),
                format!("polished_cut_{family}"),
                format!("cut_{family}_bricks"),
                format!("small_{family}_bricks"),
                format!("layered_{family}"),
            ] {
                assert!(expected.insert(format!("create:{path}"), color).is_none());
            }
            for property in AXIS_PROPERTIES {
                assert!(
                    expected
                        .insert(format!("create:{family}_pillar[{property}]"), color)
                        .is_none()
                );
            }
        }

        let mut actual = BTreeMap::new();
        for &(path, ..) in data::BLOCKS {
            for (selector, color) in full_palette_map_overrides(path, [""]) {
                assert!(actual.insert(selector, color).is_none());
            }
        }
        for &(path, ..) in data::PILLARS {
            for (selector, color) in full_palette_map_overrides(path, AXIS_PROPERTIES) {
                assert!(actual.insert(selector, color).is_none());
            }
        }
        assert_eq!(actual.len(), 63);
        assert_eq!(actual, expected);
    }

    #[test]
    fn other_decor_and_partial_names_have_no_full_palette_override() {
        for path in [
            "andesite_casing",
            "andesite_pillar",
            "rose_quartz_block",
            "framed_glass",
            "asurine_stairs",
            "cut_asurine_slab",
            "cut_asurine_brick_wall",
            "asurine_casing",
            "small_asurine",
            "cut_cut_asurine",
            "polished_cut_asurine_bricks",
            "create:asurine",
        ] {
            assert!(full_palette_map_overrides(path, [""]).is_empty(), "{path}");
        }
    }
}

#[cfg(test)]
mod palette_hardness_tests {
    use super::{AXIS_PROPERTIES, data, full_palette_hardness_override};
    use std::collections::BTreeMap;

    #[test]
    fn all_released_full_palette_hardness_overrides_preserve_donor_fields() {
        let mut expected = BTreeMap::new();
        for (family, blast_resistance) in [
            ("asurine", 6.0),
            ("crimsite", 6.0),
            ("limestone", 0.8),
            ("ochrum", 0.75),
            ("veridium", 6.0),
        ] {
            for path in [
                family.to_owned(),
                format!("cut_{family}"),
                format!("polished_cut_{family}"),
                format!("cut_{family}_bricks"),
                format!("small_{family}_bricks"),
                format!("layered_{family}"),
            ] {
                assert!(
                    expected
                        .insert(format!("create:{path}"), (1.25, blast_resistance, true))
                        .is_none()
                );
            }
            for property in AXIS_PROPERTIES {
                assert!(
                    expected
                        .insert(
                            format!("create:{family}_pillar[{property}]"),
                            (1.25, blast_resistance, true),
                        )
                        .is_none()
                );
            }
        }
        let mut actual = BTreeMap::new();
        let mut blocks = 0;
        for &(path, _, physical, _) in data::BLOCKS {
            if let Some(properties) = full_palette_hardness_override(path, physical).unwrap() {
                blocks += 1;
                assert!(
                    actual
                        .insert(format!("create:{path}"), properties)
                        .is_none()
                );
            }
        }
        for &(path, _, physical, ..) in data::PILLARS {
            if let Some(properties) = full_palette_hardness_override(path, physical).unwrap() {
                blocks += 1;
                for property in AXIS_PROPERTIES {
                    assert!(
                        actual
                            .insert(format!("create:{path}[{property}]"), properties)
                            .is_none()
                    );
                }
            }
        }
        assert_eq!(blocks, 35);
        assert_eq!(actual.len(), 45);
        assert_eq!(actual, expected);
    }

    #[test]
    fn unrelated_palette_paths_do_not_override_hardness_and_wrong_donors_refuse() {
        for path in [
            "scoria",
            "scorchia_pillar",
            "calcite",
            "andesite_casing",
            "rose_quartz_block",
            "asurine_stairs",
            "cut_asurine_slab",
            "cut_asurine_brick_wall",
            "asurine_casing",
            "small_asurine",
            "cut_cut_asurine",
            "polished_cut_asurine_bricks",
            "create:asurine",
        ] {
            assert!(
                full_palette_hardness_override(path, "minecraft:deepslate")
                    .unwrap()
                    .is_none(),
                "{path}"
            );
        }
        assert!(full_palette_hardness_override("asurine", "minecraft:calcite").is_err());
        assert!(full_palette_hardness_override("ochrum_pillar", "minecraft:stone").is_err());
    }
}

#[cfg(test)]
mod special_decor_map_tests {
    use super::{AXIS_PROPERTIES, data, full_palette_map_overrides, special_decor_map_overrides};
    use std::collections::BTreeMap;

    #[test]
    fn all_six_special_decor_blocks_use_eight_exact_disjoint_map_selectors() {
        let expected = BTreeMap::from([
            ("create:brass_block".to_owned(), "terracotta_yellow"),
            ("create:industrial_iron_block".to_owned(), "color_gray"),
            ("create:weathered_iron_block".to_owned(), "color_gray"),
            (
                "create:rose_quartz_block[axis=x]".to_owned(),
                "terracotta_pink",
            ),
            (
                "create:rose_quartz_block[axis=y]".to_owned(),
                "terracotta_pink",
            ),
            (
                "create:rose_quartz_block[axis=z]".to_owned(),
                "terracotta_pink",
            ),
            ("create:rose_quartz_tiles".to_owned(), "terracotta_pink"),
            (
                "create:small_rose_quartz_tiles".to_owned(),
                "terracotta_pink",
            ),
        ]);
        let mut actual = BTreeMap::new();
        let mut blocks = 0;
        for &(path, ..) in data::BLOCKS {
            let overrides = special_decor_map_overrides(path, [""]);
            if !overrides.is_empty() {
                blocks += 1;
                assert!(full_palette_map_overrides(path, [""]).is_empty());
            }
            for (selector, color) in overrides {
                assert!(actual.insert(selector, color).is_none());
            }
        }
        for &(path, ..) in data::PILLARS {
            let overrides = special_decor_map_overrides(path, AXIS_PROPERTIES);
            if !overrides.is_empty() {
                blocks += 1;
                assert!(full_palette_map_overrides(path, AXIS_PROPERTIES).is_empty());
            }
            for (selector, color) in overrides {
                assert!(actual.insert(selector, color).is_none());
            }
        }
        assert_eq!(blocks, 6);
        assert_eq!(actual.len(), 8);
        assert_eq!(actual, expected);
    }

    #[test]
    fn unrelated_materials_and_partial_names_have_no_special_map_override() {
        for path in [
            "andesite_alloy_block",
            "brass_bars",
            "zinc_block",
            "cut_asurine",
            "rose_quartz_tiles_slab",
            "small_rose_quartz_tiles_wall",
            "rose_quartz_block_stairs",
            "weathered_iron_window",
            "create:brass_block",
        ] {
            assert!(special_decor_map_overrides(path, [""]).is_empty(), "{path}");
        }
    }
}

#[cfg(test)]
mod special_decor_physics_tests {
    use super::{
        AXIS_PROPERTIES, data, full_palette_hardness_override, special_decor_physics_override,
    };
    use std::collections::BTreeMap;

    #[test]
    fn three_special_decor_blocks_use_exact_disjoint_physics_profiles() {
        let metal = (3.0, 6.0, true, "minecraft:netherite_block");
        let rose = (1.5, 1.5, true, "minecraft:deepslate");
        let expected = BTreeMap::from([
            ("create:industrial_iron_block".to_owned(), metal),
            ("create:weathered_iron_block".to_owned(), metal),
            ("create:rose_quartz_block[axis=x]".to_owned(), rose),
            ("create:rose_quartz_block[axis=y]".to_owned(), rose),
            ("create:rose_quartz_block[axis=z]".to_owned(), rose),
        ]);
        let mut actual = BTreeMap::new();
        let mut blocks = 0;
        for &(path, _, physical, _) in data::BLOCKS {
            if let Some(profile) = special_decor_physics_override(path, physical).unwrap() {
                blocks += 1;
                assert!(
                    full_palette_hardness_override(path, physical)
                        .unwrap()
                        .is_none()
                );
                assert!(
                    actual
                        .insert(format!("create:{path}"), profile)
                        .is_none()
                );
            }
        }
        for &(path, _, physical, ..) in data::PILLARS {
            if let Some(profile) = special_decor_physics_override(path, physical).unwrap() {
                blocks += 1;
                assert!(
                    full_palette_hardness_override(path, physical)
                        .unwrap()
                        .is_none()
                );
                for property in AXIS_PROPERTIES {
                    assert!(
                        actual
                            .insert(format!("create:{path}[{property}]"), profile)
                            .is_none()
                    );
                }
            }
        }
        assert_eq!(blocks, 3);
        assert_eq!(actual.len(), 5);
        assert_eq!(actual, expected);
    }

    #[test]
    fn unrelated_special_map_and_partial_paths_keep_their_physics() {
        for path in [
            "brass_block",
            "rose_quartz_tiles",
            "small_rose_quartz_tiles",
            "asurine",
            "cut_asurine",
            "rose_quartz_block_slab",
            "industrial_iron_window",
            "weathered_iron_block_stairs",
            "create:industrial_iron_block",
        ] {
            assert!(
                special_decor_physics_override(path, "minecraft:iron_block")
                    .unwrap()
                    .is_none(),
                "{path}"
            );
        }
        assert!(
            special_decor_physics_override("industrial_iron_block", "minecraft:gold_block")
                .is_err()
        );
        assert!(
            special_decor_physics_override("rose_quartz_block", "minecraft:deepslate")
                .is_err()
        );
    }
}
