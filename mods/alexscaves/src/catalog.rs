use moddedmc_api::{
    RegistrationError, Registry,
    block_light::BlockLight,
    block_physics::{BlockPhysics, StatePredicates},
    content::{Content, Placement},
    items::{self, Item, Items},
};

use crate::galena::{
    GALENA, Material, Variant, register_passive_block, slabs, stair_variants, whole_block,
};

const LIMESTONE: Material = material(
    "minecraft:cake",
    "minecraft:dripstone_block",
    "terracotta_yellow",
    (1.2, 4.5),
    true,
);
const RADROCK: Material = material(
    "minecraft:cake",
    "minecraft:tuff",
    "color_light_green",
    (4.0, 11.0),
    true,
);
const CINDER: Material = material(
    "minecraft:cake",
    "minecraft:stone_bricks",
    "color_light_gray",
    (5.0, 20.0),
    true,
);
pub(crate) const ABYSSMARINE: Material = material(
    "minecraft:cake",
    "minecraft:deepslate",
    "color_blue",
    (2.5, 50.0),
    true,
);
const SMOOTH_BONE: Material = material(
    "minecraft:cake",
    "minecraft:bone_block",
    "sand",
    (2.0, 2.0),
    true,
);
const GUANOSTONE: Material = material(
    "minecraft:cake",
    "minecraft:basalt",
    "terracotta_cyan",
    (1.3, 2.0),
    true,
);
const COPROLITH: Material = material(
    "minecraft:cake",
    "minecraft:calcite",
    "terracotta_orange",
    (1.75, 4.0),
    true,
);
const PEWEN: Material = material(
    "minecraft:oak_planks",
    "minecraft:cherry_planks",
    "wood",
    (2.0, 3.0),
    false,
);
const THORNWOOD: Material = material(
    "minecraft:oak_planks",
    "minecraft:oak_planks",
    "wood",
    (2.0, 3.0),
    false,
);
const GINGERBREAD: Material = material(
    "minecraft:oak_planks",
    "minecraft:stone",
    "dirt",
    (1.0, 1.5),
    false,
);
const COOKIE: Material = material(
    "minecraft:stone",
    "minecraft:stone",
    "wood",
    (1.5, 1.5),
    false,
);
const CHOCOLATE: Material = material(
    "minecraft:stone",
    "minecraft:stone",
    "color_brown",
    (1.0, 2.0),
    false,
);

const GINGERBREAD_FOOD: Food = Food(4, 0.1);
const COOKIE_FOOD: Food = Food(2, 0.1);

pub(crate) struct Food(pub(crate) i32, pub(crate) f32);

impl Food {
    pub(crate) fn defaults(&self) -> Result<Vec<u8>, RegistrationError> {
        self.defaults_with_effects(Vec::new())
    }

    pub(crate) fn defaults_with_effects(
        &self,
        effects: Vec<fastnbt::Value>,
    ) -> Result<Vec<u8>, RegistrationError> {
        let nutrition = self.0;
        let saturation = nutrition as f32 * self.1 * 2.0;
        fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 1i32,
            "components": {
                "minecraft:food": { "nutrition": nutrition, "saturation": saturation },
                "minecraft:consumable": {
                    "consume_seconds": 1.6f32,
                    "animation": "eat",
                    "has_consume_particles": 1i8,
                    "on_consume_effects": effects,
                },
            },
        }))
        .map_err(|_| RegistrationError::InvalidDefinition)
    }
}

const fn material(
    template: &'static str,
    sound_from: &'static str,
    map_color: &'static str,
    (hardness, blast_resistance): (f32, f32),
    tool_required: bool,
) -> Material {
    Material {
        template,
        hardness,
        blast_resistance,
        map_color: Some(map_color),
        sound_from,
        tool_required,
    }
}

struct Family {
    base: &'static str,
    stem: &'static str,
    name: &'static str,
    material: Material,
    food: Option<(&'static Food, &'static Food)>,
}

impl Family {
    const fn stone(
        base: &'static str,
        stem: &'static str,
        name: &'static str,
        material: Material,
    ) -> Self {
        Self {
            base,
            stem,
            name,
            material,
            food: None,
        }
    }

    const fn edible(
        base: &'static str,
        stem: &'static str,
        name: &'static str,
        material: Material,
        full: &'static Food,
        part: &'static Food,
    ) -> Self {
        Self {
            base,
            stem,
            name,
            material,
            food: Some((full, part)),
        }
    }
}

const FAMILIES: &[Family] = &[
    Family::stone("limestone", "limestone", "Limestone", LIMESTONE),
    Family::stone(
        "smooth_limestone",
        "smooth_limestone",
        "Smooth Limestone",
        LIMESTONE,
    ),
    Family::stone("radrock", "radrock", "Radrock", RADROCK),
    Family::stone("radrock_bricks", "radrock_brick", "Radrock Brick", RADROCK),
    Family::stone("cinder_block", "cinder_block", "Cinder Block", CINDER),
    Family::stone("abyssmarine", "abyssmarine", "Abyssmarine", ABYSSMARINE),
    Family::stone("smooth_bone", "smooth_bone", "Smooth Bone", SMOOTH_BONE),
    Family::stone("guanostone", "guanostone", "Guanostone", GUANOSTONE),
    Family::stone(
        "guanostone_bricks",
        "guanostone_brick",
        "Guanostone Brick",
        GUANOSTONE,
    ),
    Family::stone("coprolith", "coprolith", "Coprolith", COPROLITH),
    Family::stone(
        "smooth_coprolith",
        "smooth_coprolith",
        "Smooth Coprolith",
        COPROLITH,
    ),
    Family::edible(
        "wafer_cookie_block",
        "wafer_cookie",
        "Wafer Cookie",
        COOKIE,
        &COOKIE_FOOD,
        &Food(1, 0.05),
    ),
    Family::edible(
        "gingerbread_block",
        "gingerbread",
        "Gingerbread",
        GINGERBREAD,
        &GINGERBREAD_FOOD,
        &Food(2, 0.1),
    ),
    Family::edible(
        "frosted_gingerbread_block",
        "frosted_gingerbread",
        "Frosted Gingerbread",
        GINGERBREAD,
        &GINGERBREAD_FOOD,
        &Food(2, 0.1),
    ),
    Family::edible(
        "gingerbread_bricks",
        "gingerbread_brick",
        "Gingerbread Brick",
        GINGERBREAD,
        &GINGERBREAD_FOOD,
        &Food(2, 0.1),
    ),
    Family::edible(
        "frosted_gingerbread_bricks",
        "frosted_gingerbread_brick",
        "Frosted Gingerbread Brick",
        GINGERBREAD,
        &GINGERBREAD_FOOD,
        &Food(2, 0.1),
    ),
];

const CUBES: &[(&str, &str, Material)] = &[
    ("radrock_chiseled", "Chiseled Radrock", RADROCK),
    (
        "rusty_scrap_metal",
        "Rusty Scrap Metal",
        material(
            "minecraft:cake",
            "minecraft:iron_block",
            "metal",
            (5.0, 15.0),
            true,
        ),
    ),
    (
        "rusty_scrap_metal_plate",
        "Rusty Scrap Metal Plate",
        material(
            "minecraft:cake",
            "minecraft:iron_block",
            "color_brown",
            (5.0, 15.0),
            true,
        ),
    ),
    (
        "block_of_pearl",
        "Block of Pearl",
        material(
            "minecraft:cake",
            "minecraft:amethyst_block",
            "terracotta_white",
            (3.5, 3.5),
            false,
        ),
    ),
    ("guanostone_chiseled", "Chiseled Guanostone", GUANOSTONE),
    ("guanostone_tiles", "Guanostone Tiles", GUANOSTONE),
];

const DYES: &[(&str, &str)] = &[
    ("white", "White"),
    ("orange", "Orange"),
    ("magenta", "Magenta"),
    ("light_blue", "Light Blue"),
    ("yellow", "Yellow"),
    ("lime", "Lime"),
    ("pink", "Pink"),
    ("gray", "Gray"),
    ("light_gray", "Light Gray"),
    ("cyan", "Cyan"),
    ("purple", "Purple"),
    ("blue", "Blue"),
    ("brown", "Brown"),
    ("green", "Green"),
    ("red", "Red"),
    ("black", "Black"),
];

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    light: BlockLight,
    items: Items,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    let register =
        |registry: &mut Registry<'_>, path: &str, name: &str, variants: &[Variant], material| {
            register_passive_block(
                content,
                physics,
                registry,
                (path, name),
                variants,
                None,
                material,
            )
            .and_then(|()| content.set_block_entityless(registry, &format!("alexscaves:{path}")))
            .inspect_err(|err| {
                moddedmc_api::error(&format!("Alex's Caves could not register {path}: {err:?}"))
            })
        };

    for family in FAMILIES {
        let name = match family.base {
            "radrock_bricks" => "Radrock Bricks",
            "guanostone_bricks" => "Guanostone Bricks",
            "wafer_cookie_block" => "Wafer Cookie Block",
            "gingerbread_block" => "Gingerbread Block",
            "frosted_gingerbread_block" => "Frosted Gingerbread Block",
            "gingerbread_bricks" => "Gingerbread Bricks",
            "frosted_gingerbread_bricks" => "Frosted Gingerbread Bricks",
            _ => family.name,
        };
        register(
            registry,
            family.base,
            name,
            &[whole_block(family.base, "minecraft:stone")],
            family.material,
        )?;
        if let Some((food, _)) = family.food {
            defaults.set(
                registry,
                &format!("alexscaves:{}", family.base),
                &food.defaults()?,
            )?;
        }
        let stem = family.stem;
        let slab = format!("{stem}_slab");
        let stairs = format!("{stem}_stairs");
        let wall = format!("{stem}_wall");
        for (path, suffix, variants) in [
            (&slab, "Slab", slabs(&slab, family.base)),
            (&stairs, "Stairs", stair_variants(&stairs)),
            (&wall, "Wall", walls(&wall)),
        ] {
            register(
                registry,
                path,
                &format!("{} {suffix}", family.name),
                &variants,
                family.material,
            )?;
            if let Some((_, food)) = family.food {
                defaults.set(registry, &format!("alexscaves:{path}"), &food.defaults()?)?;
            }
        }
    }

    for (stem, name, material, stripped_log, stripped_wood) in [
        (
            "pewen",
            "Pewen",
            PEWEN,
            "stripped_pewen_log",
            "stripped_pewen_wood",
        ),
        (
            "thornwood",
            "Thornwood",
            THORNWOOD,
            "stripped_thornwood_log",
            "stripped_thornwood_wood",
        ),
    ] {
        let planks = format!("{stem}_planks");
        let slab = format!("{stem}_slab");
        let stairs = format!("{stem}_stairs");
        for (path, label, variants) in [
            (
                &planks,
                "Planks",
                vec![whole_block(&planks, "minecraft:oak_planks")],
            ),
            (&slab, "Slab", slabs(&slab, &planks)),
            (&stairs, "Stairs", stair_variants(&stairs)),
        ] {
            register(
                registry,
                path,
                &format!("{name} {label}"),
                &variants,
                material,
            )?;
        }
        let log = Material {
            blast_resistance: 2.0,
            ..material
        };
        for (form, label, stripped) in [
            ("log", "Log", stripped_log),
            ("wood", "Wood", stripped_wood),
        ] {
            let raw = format!("{stem}_{form}");
            let raw_side = if stem == "thornwood" {
                raw.clone()
            } else {
                format!("{raw}_horizontal")
            };
            for (path, label, horizontal) in [
                (raw.as_str(), format!("{name} {label}"), raw_side),
                (
                    stripped,
                    format!("Stripped {name} {label}"),
                    format!("{stripped}_horizontal"),
                ),
            ] {
                register_passive_block(
                    content,
                    physics,
                    registry,
                    (path, &label),
                    &axis_variants(path, &horizontal),
                    Some(crate::place),
                    log,
                )?;
                content.set_block_entityless(registry, &format!("alexscaves:{path}"))?;
            }
            content.set_axe_stripped(
                registry,
                &format!("alexscaves:{raw}"),
                &format!("alexscaves:{stripped}"),
            )?;
        }
    }
    for (path, name) in [
        ("galena_wall", "Galena Wall"),
        ("galena_brick_wall", "Galena Brick Wall"),
    ] {
        register(registry, path, name, &walls(path), GALENA)?;
    }
    let amber = material(
        "minecraft:cake",
        "minecraft:amethyst_block",
        "color_orange",
        (0.3, 2.0),
        true,
    );
    register(
        registry,
        "amber",
        "Amber",
        &[whole_block("amber", "minecraft:glass")],
        amber,
    )?;
    content.set_glass_render(registry, "alexscaves:amber", true)?;

    let chiseled = "limestone_chiseled";
    let variants = [
        ("north", 0, 0),
        ("down", 90, 0),
        ("up", 270, 0),
        ("south", 0, 180),
        ("west", 0, 270),
        ("east", 0, 90),
    ]
    .map(|(facing, x, y)| Variant {
        properties: format!("facing={facing}"),
        x,
        y,
        ..whole_block(chiseled, "minecraft:stone")
    });
    register_passive_block(
        content,
        physics,
        registry,
        (chiseled, "Chiseled Limestone"),
        &variants,
        Some(crate::place),
        LIMESTONE,
    )?;
    content.set_block_entityless(registry, "alexscaves:limestone_chiseled")?;

    for &(path, name, material) in CUBES {
        register(
            registry,
            path,
            name,
            &[whole_block(path, "minecraft:stone")],
            material,
        )?;
    }

    for (path, name, model, material) in [
        (
            "porous_coprolith",
            "Porous Coprolith",
            "porous_coprolith_0",
            COPROLITH,
        ),
        (
            "peering_coprolith",
            "Peering Coprolith",
            "peering_coprolith_0",
            COPROLITH,
        ),
        (
            "fern_thatch",
            "Fern Thatch",
            "fern_thatch",
            material(
                "minecraft:cake",
                "minecraft:grass_block",
                "color_green",
                (0.5, 0.5),
                false,
            ),
        ),
    ] {
        register(
            registry,
            path,
            name,
            &[whole_block(model, "minecraft:stone")],
            material,
        )?;
        physics.set_state_predicates(
            registry,
            &format!("alexscaves:{path}"),
            StatePredicates {
                can_occlude: Some(false),
                conductor: Some(false),
                solid_render: Some(false),
                opacity: Some(0),
                ..StatePredicates::default()
            },
        )?;
    }
    for (path, name, material, model, emission) in [
        (
            "limestone_pillar",
            "Limestone Pillar",
            LIMESTONE,
            "limestone_pillar",
            0,
        ),
        (
            "flood_basalt",
            "Flood Basalt",
            material(
                "minecraft:cake",
                "minecraft:basalt",
                "terracotta_red",
                (3.0, 100.0),
                true,
            ),
            "flood_basalt",
            0,
        ),
        (
            "carmine_froglight",
            "Carmine Froglight",
            material(
                "minecraft:cake",
                "minecraft:ochre_froglight",
                "color_yellow",
                (0.3, 0.3),
                false,
            ),
            "carmine_froglight_horizontal",
            15,
        ),
    ] {
        let variants = axis_variants(path, model);
        register_passive_block(
            content,
            physics,
            registry,
            (path, name),
            &variants,
            Some(crate::place),
            material,
        )?;
        content.set_block_entityless(registry, &format!("alexscaves:{path}"))?;
        if emission != 0 {
            for variant in &variants {
                light.set_emission(
                    registry,
                    &format!("alexscaves:{path}[{}]", variant.properties),
                    emission,
                )?;
            }
        }
    }

    let lamp = material(
        "minecraft:cake",
        "minecraft:glass",
        "terracotta_white",
        (2.0, 11.0),
        true,
    );
    for (color, name) in DYES {
        let path = format!("radon_lamp_{color}");
        register(
            registry,
            &path,
            &format!("{name} Radon Lamp"),
            &[whole_block(&path, "minecraft:stone")],
            lamp,
        )?;
        light.set_emission(registry, &format!("alexscaves:{path}"), 15)?;
    }
    let rock_candy = material(
        "minecraft:oak_planks",
        "minecraft:stone",
        "terracotta_white",
        (1.0, 1.5),
        false,
    );
    let rock_candy_defaults = COOKIE_FOOD.defaults()?;
    for (color, name) in DYES {
        let path = format!("rock_candy_{color}");
        register(
            registry,
            &path,
            &format!("{name} Rock Candy"),
            &[whole_block(&path, "minecraft:stone")],
            rock_candy,
        )?;
        defaults.set(
            registry,
            &format!("alexscaves:{path}"),
            &rock_candy_defaults,
        )?;
    }

    for (path, name, material, food) in [
        (
            "block_of_polished_chocolate",
            "Block of Polished Chocolate",
            CHOCOLATE,
            &COOKIE_FOOD,
        ),
        (
            "block_of_chiseled_chocolate",
            "Block of Chiseled Chocolate",
            CHOCOLATE,
            &COOKIE_FOOD,
        ),
        (
            "block_of_chocolate_frosting",
            "Block of Chocolate Frosting",
            Material {
                blast_resistance: 1.0,
                ..CHOCOLATE
            },
            &Food(1, 0.1),
        ),
        (
            "block_of_frosting",
            "Block of Frosting",
            material(
                "minecraft:stone",
                "minecraft:slime_block",
                "color_pink",
                (1.0, 1.0),
                false,
            ),
            &Food(1, 0.1),
        ),
        (
            "block_of_vanilla_frosting",
            "Block of Vanilla Frosting",
            material(
                "minecraft:stone",
                "minecraft:slime_block",
                "terracotta_white",
                (1.0, 1.0),
                false,
            ),
            &Food(1, 0.1),
        ),
        (
            "dough_block",
            "Dough Block",
            material(
                "minecraft:oak_planks",
                "minecraft:white_wool",
                "wood",
                (1.0, 1.5),
                false,
            ),
            &COOKIE_FOOD,
        ),
        ("cookie_block", "Cookie Block", COOKIE, &COOKIE_FOOD),
    ] {
        register(
            registry,
            path,
            name,
            &[whole_block(path, "minecraft:stone")],
            material,
        )?;
        defaults.set(registry, &format!("alexscaves:{path}"), &food.defaults()?)?;
    }

    for (path, name) in [("pearl", "Pearl"), ("toxic_paste", "Toxic Paste")] {
        items.add_item(
            registry,
            &Item {
                id: &format!("alexscaves:{path}"),
                display_name: name,
                carrier: "minecraft:paper",
                model: &format!("alexscaves:item/{path}"),
            },
        )?;
    }

    let item_defaults =
        items::require_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    item_defaults.add_item(
        registry,
        &Item {
            id: "alexscaves:radon_bottle",
            display_name: "Radon Bottle",
            carrier: "minecraft:paper",
            model: "alexscaves:item/radon_bottle",
        },
        &fastnbt::to_bytes(&fastnbt::nbt!({"id":"minecraft:paper","count":1i32,"components":{"minecraft:max_stack_size":16i32}}))
            .map_err(|_| RegistrationError::InvalidDefinition)?,
    )?;
    items.crafting_remainder(
        registry,
        "alexscaves:radon_bottle",
        "minecraft:glass_bottle",
    )?;
    let id = "alexscaves:gingerbread_crumbs";
    item_defaults.add_item(
        registry,
        &Item {
            id,
            display_name: "Gingerbread Crumbs",
            carrier: "minecraft:paper",
            model: "alexscaves:item/gingerbread_crumbs",
        },
        &Food(1, 0.1).defaults()?,
    )
}

pub(crate) fn axis_variants(path: &str, horizontal: &str) -> [Variant; 3] {
    [
        ("y", 0, 0, path),
        ("x", 90, 90, horizontal),
        ("z", 90, 0, horizontal),
    ]
    .map(|(axis, x, y, model)| {
        let properties = format!("axis={axis}");
        Variant {
            x,
            y,
            ..whole_block(model, &format!("minecraft:quartz_pillar[{properties}]"))
        }
        .with_properties(properties)
    })
}

pub(crate) fn place_axis(placement: &Placement<'_>) -> Option<u32> {
    let content = *crate::CONTENT.get()?;
    let default = content.describe_state(placement.state)?;
    let (id, props) = default.split_once('[')?;
    if id == "alexscaves:limestone_chiseled" {
        let direction = crate::galena::face_towards_player(placement);
        let facing = ["down", "up", "north", "south", "west", "east"][direction];
        return content.state(&format!("{id}[facing={facing}]"));
    }
    if !matches!(props, "axis=x]" | "axis=y]" | "axis=z]") {
        return None;
    }
    let axis = ["y", "y", "z", "z", "x", "x"].get(usize::from(placement.face))?;
    content.state(&format!("{id}[axis={axis}]"))
}

pub(crate) fn walls(path: &str) -> Vec<Variant> {
    const SIDES: [&str; 3] = ["none", "low", "tall"];
    let model = format!("{path}_post");
    let mut variants = Vec::with_capacity(324);
    for up in [true, false] {
        for wet in [false, true] {
            for east in SIDES {
                for north in SIDES {
                    for south in SIDES {
                        for west in SIDES {
                            let properties = format!(
                                "east={east},north={north},south={south},up={up},waterlogged={wet},west={west}"
                            );
                            variants.push(
                                whole_block(
                                    &model,
                                    &format!("minecraft:cobblestone_wall[{properties}]"),
                                )
                                .with_properties(properties),
                            );
                        }
                    }
                }
            }
        }
    }
    variants
}
