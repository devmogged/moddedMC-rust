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

pub(crate) const VARIANTS: [Variant; 7] = [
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
    pub fn barrel(self) -> bool {
        self.id == "lootr:barrel"
    }

    fn properties(self, face: &str, flag: bool) -> String {
        if self.barrel() {
            format!("facing={face},open={flag}")
        } else {
            format!("facing={face},type=single,waterlogged={flag}")
        }
    }

    fn faces(self) -> &'static [&'static str] {
        if self.barrel() { &FACES } else { &FACES[..4] }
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
            .flat_map(|face| [false, true].map(|flag| variant.properties(face, flag)))
            .collect();
        let physical: Vec<_> = properties
            .iter()
            .map(|p| format!("{}[{p}]", variant.physical))
            .collect();
        let model = if variant.barrel() {
            "minecraft:block/barrel"
        } else {
            "minecraft:block/chest"
        };
        let item_model = format!(
            "minecraft:item/{}",
            variant.physical.trim_start_matches("minecraft:")
        );
        let states: Vec<_> = properties
            .iter()
            .zip(&physical)
            .map(|(properties, physical)| State {
                properties,
                physical,
                model,
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0., 0., 0., 1.],
                shape: if variant.barrel() { &[] } else { &SHAPE },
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
        content.set_block_material(
            registry,
            variant.id,
            &BlockMaterial {
                template: variant.physical,
                hardness: Some(2.5),
                map_color: None,
            },
        )?;
        // Source strength(2.5f) sets both hardness and base resistance.
        // The configured mode changes only resistance, not mining or sound.
        physics.set(
            registry,
            variant.id,
            2.5,
            resistance.strength(),
            variant.physical.contains("copper_chest"),
            variant.physical,
        )?;
        // Java's default powerComparators=true yields strength one irrespective
        // of inventory contents. Trapped direct/weak power is a separate hook.
        for properties in &properties {
            content.set_comparator_output(
                registry,
                &format!("{}[{properties}]", variant.id),
                u8::from(power_comparators),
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
    for property in &properties {
        physics.set_state_predicates(
            registry,
            &format!("{TROPHY}[{property}]"),
            moddedmc_api::block_physics::StatePredicates {
                opacity: Some(0),
                solid: Some(false),
                conductor: Some(false),
                solid_render: Some(false),
                can_occlude: Some(false),
                ..Default::default()
            },
        )?;
    }
    moddedmc_api::block_light::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .set_emission(registry, TROPHY, 15)?;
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
            for flag in [false, true] {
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
    ("lootr:convert/gravels", None),
    (
        "lootr:convert/oxidized_copper_chests",
        Some("lootr:oxidized_copper_chest"),
    ),
    ("lootr:convert/pots", None),
    ("lootr:convert/sands", None),
    ("lootr:convert/shulkers", None),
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
    if variant.barrel() != entry.variant.barrel() {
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
    let face = if variant.barrel() {
        barrel_face(args.yaw, args.pitch)?
    } else {
        FACES[facing]
    };
    let flag =
        !variant.barrel() && args.world.fluid_id(args.position)?.as_str() == "minecraft:water";
    content.state(&format!(
        "{}[{}]",
        variant.id,
        variant.properties(face, flag)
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
            None
        );
    }

    #[test]
    fn decay_targets_copy_only_shared_properties_for_all_sixty_states() {
        let mut total = 0;
        for variant in VARIANTS {
            for face in variant.faces() {
                for flag in [false, true] {
                    let target = variant.decay_selector(face, flag).unwrap();
                    if variant.id == "lootr:exposed_copper_chest" {
                        assert_eq!(
                            target,
                            format!(
                                "minecraft:waxed_exposed_copper_chain[axis=y,waterlogged={flag}]"
                            )
                        );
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
        assert_eq!(total, 60);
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
