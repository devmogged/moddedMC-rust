//! Source-matched block identities and state mapping. Runtime IDs are resolved
//! once after the registry freezes; no string work on menu validity checks.
use moddedmc_api::{
    RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, Content, Placement, ShapeBox, State},
    tags::Tags,
};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Variant {
    pub id: &'static str,
    pub vanilla: &'static str,
    pub physical: &'static str,
    pub title: &'static str,
    pub entity: &'static str,
}

pub(crate) const VARIANTS: [Variant; 11] = [
    Variant {
        id: "lootr:chest",
        vanilla: "minecraft:chest",
        physical: "minecraft:chest",
        title: "Loot Chest",
        entity: "lootr:chest",
    },
    Variant {
        id: "lootr:trapped_chest",
        vanilla: "minecraft:trapped_chest",
        physical: "minecraft:trapped_chest",
        title: "Loot Chest",
        entity: "lootr:trapped_chest",
    },
    Variant {
        id: "lootr:barrel",
        vanilla: "minecraft:barrel",
        physical: "minecraft:barrel",
        title: "Loot Barrel",
        entity: "lootr:barrel",
    },
    Variant {
        id: "lootr:copper_chest",
        vanilla: "minecraft:copper_chest",
        physical: "minecraft:waxed_copper_chest",
        title: "Copper Loot Chest",
        entity: "lootr:chest",
    },
    Variant {
        id: "lootr:exposed_copper_chest",
        vanilla: "minecraft:exposed_copper_chest",
        physical: "minecraft:waxed_exposed_copper_chest",
        title: "Exposed Copper Loot Chest",
        entity: "lootr:chest",
    },
    Variant {
        id: "lootr:weathered_copper_chest",
        vanilla: "minecraft:weathered_copper_chest",
        physical: "minecraft:waxed_weathered_copper_chest",
        title: "Weathered Copper Loot Chest",
        entity: "lootr:chest",
    },
    Variant {
        id: "lootr:oxidized_copper_chest",
        vanilla: "minecraft:oxidized_copper_chest",
        physical: "minecraft:waxed_oxidized_copper_chest",
        title: "Oxidized Copper Loot Chest",
        entity: "lootr:chest",
    },
    Variant {
        id: "lootr:shulker_box",
        vanilla: "minecraft:shulker_box",
        physical: "minecraft:yellow_shulker_box",
        title: "Loot Shulker Box",
        entity: "lootr:shulker_box",
    },
    Variant {
        id: "lootr:decorated_pot",
        vanilla: "minecraft:decorated_pot",
        physical: "minecraft:decorated_pot",
        title: "Loot Decorated Pot",
        entity: "lootr:decorated_pot",
    },
    Variant {
        id: "lootr:suspicious_sand",
        vanilla: "minecraft:suspicious_sand",
        physical: "minecraft:suspicious_sand",
        title: "Loot Suspicious Sand",
        entity: "lootr:brushable_block",
    },
    Variant {
        id: "lootr:suspicious_gravel",
        vanilla: "minecraft:suspicious_gravel",
        physical: "minecraft:suspicious_gravel",
        title: "Loot Suspicious Gravel",
        entity: "lootr:brushable_block",
    },
];
const FACES: [&str; 6] = ["north", "east", "south", "west", "up", "down"];
const SHAPE: [ShapeBox; 1] = [ShapeBox {
    min: [1, 0, 1],
    max: [15, 14, 15],
}];
const TROPHY: &str = "lootr:trophy";
const TROPHY_NS: [ShapeBox; 1] = [ShapeBox {
    min: [4, 0, 1],
    max: [12, 15, 15],
}];
const TROPHY_EW: [ShapeBox; 1] = [ShapeBox {
    min: [1, 0, 4],
    max: [15, 15, 12],
}];

impl Variant {
    pub fn chest(self) -> bool {
        !self.barrel() && !self.single_slot() && !self.shulker()
    }

    pub fn trapped(self) -> bool {
        self.id == "lootr:trapped_chest"
    }

    pub fn barrel(self) -> bool {
        self.id == "lootr:barrel"
    }

    pub fn shulker(self) -> bool {
        self.id == "lootr:shulker_box"
    }

    pub fn pot(self) -> bool {
        self.id == "lootr:decorated_pot"
    }

    pub fn brushable(self) -> bool {
        self.entity == "lootr:brushable_block"
    }

    pub fn single_slot(self) -> bool {
        self.pot() || self.brushable()
    }

    fn flags(self) -> &'static [bool] {
        if self.shulker() || self.brushable() {
            &[false]
        } else {
            &[false, true]
        }
    }

    fn properties(self, face: &str, flag: bool) -> String {
        if self.brushable() {
            "dusted=0".into()
        } else if self.pot() {
            format!("cracked=false,facing={face},waterlogged={flag}")
        } else if self.shulker() {
            format!("facing={face}")
        } else if self.barrel() {
            format!("facing={face},open={flag}")
        } else {
            format!("facing={face},type=single,waterlogged={flag}")
        }
    }

    fn faces(self) -> &'static [&'static str] {
        if self.brushable() {
            &["up"]
        } else if self.shulker() {
            &["up", "down", "north", "east", "south", "west"]
        } else if self.barrel() {
            &FACES
        } else {
            &FACES[..4]
        }
    }

    /// Upstream copies only properties shared by the original and replacement.
    /// Exposed copper uniquely becomes a chain (as shipped in the source),
    /// retaining waterlogging but leaving the chain's default vertical axis.
    pub(crate) fn decay_selector(self, face: &str, flag: bool) -> Option<String> {
        if !self.faces().contains(&face) {
            return None;
        }
        Some(if self.id == "lootr:exposed_copper_chest" {
            format!("minecraft:waxed_exposed_copper_chain[axis=y,waterlogged={flag}]")
        } else if self.shulker() {
            format!("{}[{}]", self.vanilla, self.properties(face, flag))
        } else {
            format!("{}[{}]", self.physical, self.properties(face, flag))
        })
    }

    /// The vanilla destination must carry its own fresh saved entity, never
    /// the source's UUID, loot table, seed, lock or private reference items.
    fn decay_entity_id(self) -> Option<&'static str> {
        match self.id {
            "lootr:exposed_copper_chest" => None,
            "lootr:barrel" => Some("minecraft:barrel"),
            "lootr:trapped_chest" => Some("minecraft:trapped_chest"),
            "lootr:shulker_box" => Some("minecraft:shulker_box"),
            "lootr:decorated_pot" => Some("minecraft:decorated_pot"),
            "lootr:suspicious_sand" | "lootr:suspicious_gravel" => {
                Some("minecraft:brushable_block")
            }
            _ => Some("minecraft:chest"),
        }
    }

    fn decay_entity(self, pos: moddedmc_api::Pos) -> Option<Option<Vec<u8>>> {
        #[derive(serde::Serialize)]
        struct Fresh<'a> {
            id: &'a str,
            x: i32,
            y: i32,
            z: i32,
        }
        match self.decay_entity_id() {
            Some(id) => Some(Some(
                fastnbt::to_bytes(&Fresh {
                    id,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                })
                .ok()?,
            )),
            None => Some(None),
        }
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
    power_comparators: bool,
    physics: BlockPhysics,
    resistance: crate::lifecycle::ResistanceMode,
) -> Result<(), RegistrationError> {
    for variant in VARIANTS {
        let properties: Vec<_> = variant
            .faces()
            .iter()
            .flat_map(|face| {
                variant
                    .flags()
                    .iter()
                    .map(move |&flag| variant.properties(face, flag))
            })
            .collect();
        let physical: Vec<_> = properties
            .iter()
            .map(|p| format!("{}[{p}]", variant.physical))
            .collect();
        let model = if variant.id == "lootr:suspicious_sand" {
            "minecraft:block/suspicious_sand_0"
        } else if variant.id == "lootr:suspicious_gravel" {
            "minecraft:block/suspicious_gravel_0"
        } else if variant.pot() {
            "lootr:block/decorated_pot"
        } else if variant.shulker() {
            "lootr:block/shulker_box"
        } else if variant.barrel() {
            "minecraft:block/barrel"
        } else {
            "minecraft:block/chest"
        };
        let item_model = if variant.chest() {
            format!(
                "minecraft:item/{}",
                variant
                    .physical
                    .trim_start_matches("minecraft:")
                    .trim_start_matches("waxed_")
            )
        } else if variant.barrel() && cfg!(feature = "original-assets") {
            "lootr:block/barrel_release".to_owned()
        } else {
            model.to_owned()
        };
        let states: Vec<_> = properties
            .iter()
            .zip(&physical)
            .map(|(properties, physical)| {
                let (x, y) = if variant.shulker() {
                    match properties.as_str() {
                        "facing=down" => (180, 0),
                        "facing=north" => (90, 0),
                        "facing=east" => (90, 90),
                        "facing=south" => (90, 180),
                        "facing=west" => (90, 270),
                        _ => (0, 0),
                    }
                } else {
                    (0, 0)
                };
                State {
                    properties,
                    physical,
                    model,
                    rotating_model: "",
                    x,
                    y,
                    orientation: [0., 0., 0., 1.],
                    shape: if variant.barrel() || variant.shulker() || variant.single_slot() {
                        &[]
                    } else {
                        &SHAPE
                    },
                }
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: variant.id,
                display_name: variant.title,
                entity: variant.entity,
                item_model: &item_model,
                states: &states,
            },
            Some(placed),
        )?;
        let hardness = if variant.brushable() {
            0.25
        } else if variant.pot() {
            1.5
        } else {
            2.5
        };
        content.set_block_material(
            registry,
            variant.id,
            &BlockMaterial {
                template: variant.physical,
                hardness: Some(hardness),
                map_color: None,
            },
        )?;
        // Source strength sets both hardness and base resistance.
        // The configured mode changes only resistance, not mining or sound.
        physics.set(
            registry,
            variant.id,
            hardness,
            if resistance == crate::lifecycle::ResistanceMode::None {
                hardness
            } else {
                resistance.strength()
            },
            variant.physical.contains("copper_chest"),
            variant.physical,
        )?;
        if variant.single_slot() {
            content.allow_sneak_use(registry, variant.id)?;
        }
        // Java's default powerComparators=true yields strength one irrespective
        // of inventory contents. Trapped direct/weak power is a separate hook.
        for properties in &properties {
            let selector = format!("{}[{properties}]", variant.id);
            if variant.pot() {
                super::pot::register_shape(content, registry, &selector)?;
            }
            if variant.shulker() {
                super::visual::register_shulker_shape(content, registry, &selector, properties)?;
            }
            content.set_comparator_output(
                registry,
                &selector,
                u8::from(power_comparators && !variant.brushable()),
            )?;
        }
    }
    register_trophy(content, registry, physics)
}

fn register_trophy(
    content: Content,
    registry: &mut Registry<'_>,
    physics: BlockPhysics,
) -> Result<(), RegistrationError> {
    let properties = FACES[..4]
        .iter()
        .map(|face| format!("facing={face}"))
        .collect::<Vec<_>>();
    let states = properties
        .iter()
        .enumerate()
        .map(|(i, properties)| State {
            properties,
            physical: "minecraft:gold_block",
            model: "lootr:block/trophy",
            rotating_model: "",
            x: 0,
            y: [0, 90, 180, 270][i],
            orientation: [0., 0., 0., 1.],
            shape: if i % 2 == 0 { &TROPHY_NS } else { &TROPHY_EW },
        })
        .collect::<Vec<_>>();
    content.add_block(
        registry,
        &Block {
            id: TROPHY,
            display_name: "Centennial Trophy",
            entity: "",
            item_model: "lootr:block/trophy",
            states: &states,
        },
        Some(placed),
    )?;
    content.set_block_material(
        registry,
        TROPHY,
        &BlockMaterial {
            template: "minecraft:gold_block",
            hardness: Some(15.0),
            map_color: None,
        },
    )?;
    physics.set(registry, TROPHY, 15.0, 15.0, false, "minecraft:iron_block")?;
    let light =
        moddedmc_api::block_light::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for property in &properties {
        let selector = format!("{TROPHY}[{property}]");
        physics.set_state_predicates(
            registry,
            &selector,
            moddedmc_api::block_physics::StatePredicates {
                opacity: Some(0),
                solid: Some(false),
                conductor: Some(false),
                solid_render: Some(false),
                can_occlude: Some(false),
                ..Default::default()
            },
        )?;
        light.set_emission(registry, &selector, 15)?;
    }
    let defaults = fastnbt::to_bytes(&std::collections::HashMap::from([
        ("id", fastnbt::Value::String("minecraft:paper".into())),
        (
            "components",
            fastnbt::Value::Compound(std::collections::HashMap::from([(
                "minecraft:rarity".into(),
                fastnbt::Value::String("epic".into()),
            )])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)?;
    moddedmc_api::items::require_block_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set(registry, TROPHY, &defaults)
}

pub(crate) fn is_trophy(content: Content, state: u32) -> bool {
    FACES[..4]
        .iter()
        .any(|face| content.state(&format!("{TROPHY}[facing={face}]")) == Some(state))
}

#[derive(Clone, Copy)]
struct Mapping {
    variant: Variant,
    face: &'static str,
    flag: bool,
    custom: u32,
    original: u32,
    physical: u32,
}
static STATES: OnceLock<Vec<Mapping>> = OnceLock::new();

fn mapping(content: Content) -> Option<&'static [Mapping]> {
    if let Some(states) = STATES.get() {
        return Some(states);
    }
    let mut states = Vec::new();
    for variant in VARIANTS {
        for face in variant.faces() {
            for &flag in variant.flags() {
                let properties = variant.properties(face, flag);
                states.push(Mapping {
                    variant,
                    face,
                    flag,
                    custom: content.state(&format!("{}[{properties}]", variant.id))?,
                    original: content.state(&format!("{}[{properties}]", variant.vanilla))?,
                    physical: content.state(&format!("{}[{properties}]", variant.physical))?,
                });
            }
        }
    }
    let _ = STATES.set(states);
    STATES.get().map(Vec::as_slice)
}

pub(crate) fn kind(content: Content, state: u32) -> Option<Variant> {
    mapping(content)?
        .iter()
        .find(|m| m.custom == state)
        .map(|m| m.variant)
}

// ServiceLoader order in the released Fabric JAR, sorted by descending
// provider priority (trapped +10, ordinary chest -10, others 0).
const PROVIDERS: [(&str, Option<&str>); 11] = [
    ("lootr:convert/trapped_chests", Some("lootr:trapped_chest")),
    ("lootr:convert/barrels", Some("lootr:barrel")),
    ("lootr:convert/copper_chests", Some("lootr:copper_chest")),
    (
        "lootr:convert/exposed_copper_chests",
        Some("lootr:exposed_copper_chest"),
    ),
    ("lootr:convert/gravels", Some("lootr:suspicious_gravel")),
    (
        "lootr:convert/oxidized_copper_chests",
        Some("lootr:oxidized_copper_chest"),
    ),
    ("lootr:convert/pots", Some("lootr:decorated_pot")),
    ("lootr:convert/sands", Some("lootr:suspicious_sand")),
    ("lootr:convert/shulkers", Some("lootr:shulker_box")),
    (
        "lootr:convert/weathered_copper_chests",
        Some("lootr:weathered_copper_chest"),
    ),
    ("lootr:convert/chests", Some("lootr:chest")),
];

fn conversion_provider(mut contains: impl FnMut(&str) -> bool) -> Option<&'static str> {
    // A matching provider for an unported destination must not fall through
    // to a different container type and silently change its behavior.
    PROVIDERS.iter().find(|(tag, _)| contains(tag))?.1
}

pub(crate) fn converted(content: Content, tags: Tags, source: u32) -> Option<u32> {
    let states = mapping(content)?;
    let entry = states
        .iter()
        .find(|m| m.original == source || m.physical == source)?;
    let source_id = if entry.original == source {
        entry.variant.vanilla
    } else {
        entry.variant.physical
    };
    let target = conversion_provider(|tag| tags.contains("block", tag, source_id))?;
    let variant = VARIANTS.iter().find(|v| v.id == target)?;
    // Only same-family conversions share the released property objects. A
    // barrel and a chest have different facing domains and different flags.
    if variant.barrel() != entry.variant.barrel()
        || variant.shulker() != entry.variant.shulker()
        || variant.pot() != entry.variant.pot()
        || variant.brushable() != entry.variant.brushable()
        || (variant.brushable() && variant.id != entry.variant.id)
    {
        return None;
    }
    states
        .iter()
        .find(|m| m.variant.id == target && m.face == entry.face && m.flag == entry.flag)
        .map(|m| m.custom)
}

/// Plan only; never mutate the world here. None means unresolved source/target,
/// not permission to fall back to an unguarded destruction.
pub(crate) fn decay_replacement(
    content: Content,
    source: u32,
    pos: moddedmc_api::Pos,
) -> Option<(u32, Option<Vec<u8>>)> {
    let entry = mapping(content)?.iter().find(|m| m.custom == source)?;
    if entry.variant.single_slot() {
        return None;
    }
    let destination = content.state(&entry.variant.decay_selector(entry.face, entry.flag)?)?;
    Some((destination, entry.variant.decay_entity(pos)?))
}

fn placed(args: Placement<'_>) -> Option<u32> {
    let content = super::API.get()?.content;
    let facing = super::placement_facing(args.yaw)?;
    if is_trophy(content, args.state) {
        return content.state(&format!("{TROPHY}[facing={}]", FACES[facing]));
    }
    let variant = kind(content, args.state)?;
    if variant.brushable() {
        return content.state(&format!("{}[dusted=0]", variant.id));
    }
    let face = if variant.shulker() {
        *["down", "up", "north", "south", "west", "east"].get(usize::from(args.face))?
    } else if variant.barrel() {
        barrel_face(args.yaw, args.pitch)?
    } else {
        FACES[facing]
    };
    let flag = !variant.barrel()
        && !variant.shulker()
        && args.world.fluid_id(args.position)?.as_str() == "minecraft:water";
    content.state(&format!(
        "{}[{}]",
        variant.id,
        variant.properties(face, flag)
    ))
}

pub(crate) fn appearance(content: Content, state: u32) -> Option<(Variant, u8)> {
    let entry = mapping(content)?
        .iter()
        .find(|entry| entry.custom == state)?;
    let face = ["down", "up", "north", "south", "west", "east"]
        .iter()
        .position(|&face| face == entry.face)?;
    Some((entry.variant, face as u8))
}

/// Closed shulker lid needs half a block of clearance along its facing.
pub(crate) fn shulker_lid_clear(
    content: Content,
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
    state: u32,
) -> bool {
    let Some(entry) =
        mapping(content).and_then(|m| m.iter().find(|m| m.custom == state && m.variant.shulker()))
    else {
        return false;
    };
    let (axis, positive) = match entry.face {
        "down" => (1, false),
        "up" => (1, true),
        "north" => (2, false),
        "south" => (2, true),
        "west" => (0, false),
        "east" => (0, true),
        _ => return false,
    };
    let mut adjacent = [pos.x, pos.y, pos.z];
    let Some(coordinate) = adjacent[axis].checked_add(if positive { 1 } else { -1 }) else {
        return false;
    };
    adjacent[axis] = coordinate;
    world
        .collision_shape(moddedmc_api::Pos {
            x: adjacent[0],
            y: adjacent[1],
            z: adjacent[2],
        })
        .is_some_and(|boxes| boxes.iter().all(|b| !lid_intersects(b, axis, positive)))
}

fn lid_intersects(b: &moddedmc_api::abi::CollisionBox, axis: usize, positive: bool) -> bool {
    let mut min = [0.; 3];
    let mut max = [1.; 3];
    if positive {
        max[axis] = 0.5;
    } else {
        min[axis] = 0.5;
    }
    (0..3).all(|i| b.max[i] > min[i] + 1e-6 && b.min[i] < max[i] - 1e-6)
}

pub(crate) fn creation_state(
    content: Content,
    variant: Variant,
    yaw: f32,
    pitch: f32,
) -> Option<u32> {
    let face = if variant.barrel() || variant.shulker() {
        barrel_face(yaw, pitch)?
    } else {
        FACES[crate::placement_facing(yaw)?]
    };
    content.state(&format!(
        "{}[{}]",
        variant.id,
        variant.properties(face, false)
    ))
}

fn barrel_face(yaw: f32, pitch: f32) -> Option<&'static str> {
    if !yaw.is_finite() || !pitch.is_finite() {
        return None;
    }
    // Source Direction.orderedByNearest selects Z over X on equality,
    // and a horizontal axis over Y on equality; return its opposite.
    let (pitch_sin, pitch_cos) = pitch.to_radians().sin_cos();
    let (yaw_sin, yaw_cos) = (-yaw).to_radians().sin_cos();
    let x_wins = yaw_sin.abs() > yaw_cos.abs();
    let horizontal = if x_wins { yaw_sin.abs() } else { yaw_cos.abs() };
    Some(if pitch_sin.abs() > horizontal * pitch_cos {
        if pitch_sin < 0. { "down" } else { "up" }
    } else if x_wins {
        if yaw_sin > 0. { "west" } else { "east" }
    } else if yaw_cos > 0. {
        "north"
    } else {
        "south"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversion_provider_priority_and_unsupported_destinations() {
        assert_eq!(conversion_provider(|_| false), None);
        assert_eq!(
            conversion_provider(|tag| tag == "lootr:convert/chests"),
            Some("lootr:chest")
        );
        assert_eq!(
            conversion_provider(|tag| matches!(
                tag,
                "lootr:convert/chests" | "lootr:convert/trapped_chests"
            )),
            Some("lootr:trapped_chest")
        );
        assert_eq!(
            conversion_provider(|tag| matches!(
                tag,
                "lootr:convert/chests" | "lootr:convert/gravels"
            )),
            Some("lootr:suspicious_gravel")
        );
    }

    #[test]
    fn decay_targets_copy_only_shared_properties_for_all_states() {
        let mut total = 0;
        for variant in VARIANTS {
            for face in variant.faces() {
                for &flag in variant.flags() {
                    let target = variant.decay_selector(face, flag).unwrap();
                    if variant.id == "lootr:exposed_copper_chest" {
                        assert_eq!(
                            target,
                            format!(
                                "minecraft:waxed_exposed_copper_chain[axis=y,waterlogged={flag}]"
                            )
                        );
                    } else if variant.shulker() {
                        assert_eq!(target, format!("minecraft:shulker_box[facing={face}]"));
                    } else {
                        assert_eq!(
                            target,
                            format!("{}[{}]", variant.physical, variant.properties(face, flag))
                        );
                    }
                    total += 1;
                }
            }
        }
        assert_eq!(total, 76);
        assert!(VARIANTS[0].decay_selector("up", false).is_none());
        assert!(VARIANTS[2].decay_selector("invalid", true).is_none());
    }

    #[test]
    fn decay_replacement_entity_is_empty_and_has_exact_destination_metadata() {
        let pos = moddedmc_api::Pos {
            x: -7,
            y: 64,
            z: 12,
        };
        for (variant, expected) in VARIANTS.into_iter().zip([
            Some("minecraft:chest"),
            Some("minecraft:trapped_chest"),
            Some("minecraft:barrel"),
            Some("minecraft:chest"),
            None,
            Some("minecraft:chest"),
            Some("minecraft:chest"),
            Some("minecraft:shulker_box"),
            Some("minecraft:decorated_pot"),
            Some("minecraft:brushable_block"),
            Some("minecraft:brushable_block"),
        ]) {
            let data = variant.decay_entity(pos).unwrap();
            if let Some(expected) = expected {
                let fields: std::collections::HashMap<String, fastnbt::Value> =
                    fastnbt::from_bytes(&data.unwrap()).unwrap();
                assert_eq!(fields.len(), 4);
                assert_eq!(fields["id"], fastnbt::Value::String(expected.into()));
                assert_eq!(fields["x"], fastnbt::Value::Int(-7));
                assert_eq!(fields["y"], fastnbt::Value::Int(64));
                assert_eq!(fields["z"], fastnbt::Value::Int(12));
            } else {
                assert!(data.is_none());
            }
        }
    }

    #[test]
    fn lid_clearance_only_intersects_the_nearest_half() {
        for axis in 0..3 {
            let mut near = moddedmc_api::abi::CollisionBox {
                min: [0.; 3],
                max: [1.; 3],
            };
            near.max[axis] = 0.5;
            assert!(lid_intersects(&near, axis, true));
            assert!(!lid_intersects(&near, axis, false));
            near.max[axis] = 1.;
            near.min[axis] = 0.5;
            assert!(!lid_intersects(&near, axis, true));
            assert!(lid_intersects(&near, axis, false));
        }
    }

    #[test]
    fn barrel_opposes_nearest_look_axis() {
        for (yaw, pitch, face) in [
            (0., 0., "north"),
            (90., 0., "east"),
            (180., 0., "south"),
            (-90., 0., "west"),
            (0., 80., "up"),
            (0., -80., "down"),
            (0., 20., "north"),
            (45., 40., "up"),
        ] {
            assert_eq!(barrel_face(yaw, pitch), Some(face));
        }
        assert_eq!(barrel_face(0., f32::NAN), None);
        assert_eq!(barrel_face(f32::INFINITY, 0.), None);
    }
}
