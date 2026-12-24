use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{BlockUpdate, CollisionBox, UNLOADED_STATE, UPDATE_ALL},
    block_physics::{BlockPhysics, PistonReaction, StatePredicates},
    content::{Content, NeighborShape, World, placement},
    items, tags,
};

use crate::{
    CONTENT,
    catalog::Food,
    galena::{Material, register_block, whole_block},
    neodymium::{FACES, relative},
    release_support,
};

#[derive(Clone, Copy)]
struct Cluster {
    path: &'static str,
    name: &'static str,
    material: Material,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Sulfur(u8),
    BoneWorms,
    Mussel,
    MothBall,
    Sprinkles,
    CandyCane,
}

const SULFUR: Material = Material {
    template: "minecraft:amethyst_cluster",
    hardness: 1.0,
    blast_resistance: 2.0,
    map_color: Some("color_yellow"),
    sound_from: "minecraft:amethyst_cluster",
    tool_required: false,
};
const CANDY: Material = Material {
    template: "minecraft:short_grass",
    hardness: 0.0,
    blast_resistance: 0.0,
    map_color: Some("color_pink"),
    sound_from: "minecraft:calcite",
    tool_required: false,
};
const CLUSTERS: &[Cluster] = &[
    Cluster {
        path: "sulfur_bud_small",
        name: "Small Sulfur Bud",
        material: SULFUR,
        kind: Kind::Sulfur(4),
    },
    Cluster {
        path: "sulfur_bud_medium",
        name: "Medium Sulfur Bud",
        material: SULFUR,
        kind: Kind::Sulfur(8),
    },
    Cluster {
        path: "sulfur_bud_large",
        name: "Large Sulfur Bud",
        material: SULFUR,
        kind: Kind::Sulfur(12),
    },
    Cluster {
        path: "sulfur_cluster",
        name: "Sulfur Cluster",
        material: SULFUR,
        kind: Kind::Sulfur(14),
    },
    Cluster {
        path: "bone_worms",
        name: "Bone Worms",
        kind: Kind::BoneWorms,
        material: Material {
            map_color: Some("color_pink"),
            sound_from: "minecraft:seagrass",
            ..CANDY
        },
    },
    Cluster {
        path: "mussel",
        name: "Mussel",
        kind: Kind::Mussel,
        material: Material {
            hardness: 1.0,
            blast_resistance: 1.0,
            map_color: Some("color_blue"),
            sound_from: "minecraft:basalt",
            ..CANDY
        },
    },
    Cluster {
        path: "moth_ball",
        name: "Moth Ball",
        kind: Kind::MothBall,
        material: Material {
            hardness: 0.5,
            blast_resistance: 0.5,
            map_color: Some("color_light_gray"),
            sound_from: "minecraft:white_wool",
            ..CANDY
        },
    },
    Cluster {
        path: "sprinkles",
        name: "Sprinkles",
        material: CANDY,
        kind: Kind::Sprinkles,
    },
    Cluster {
        path: "candy_cane",
        name: "Candy Cane",
        material: CANDY,
        kind: Kind::CandyCane,
    },
];

impl Kind {
    fn abyssal_mounted(self) -> bool {
        matches!(self, Self::Mussel | Self::BoneWorms)
    }

    fn count(self) -> Option<(&'static str, u8)> {
        match self {
            Self::Mussel => Some(("mussels", 5)),
            Self::MothBall => Some(("balls", 5)),
            Self::Sprinkles | Self::CandyCane => Some(("amount", 4)),
            _ => None,
        }
    }

    fn faces(self) -> &'static [usize] {
        match self {
            Self::MothBall | Self::Sprinkles => &[1],
            Self::CandyCane => &[2, 5, 3, 4],
            _ => &[1, 0, 2, 3, 4, 5],
        }
    }

    fn liquid(self) -> &'static [u8] {
        match self {
            Self::Sulfur(_) => &[0, 1, 2],
            Self::Mussel | Self::BoneWorms => &[1, 0],
            Self::MothBall => &[0, 1],
            _ => &[0],
        }
    }

    fn properties(self, face: usize, count: u8, liquid: u8) -> String {
        let facing = FACES[face].0;
        match self {
            Self::Sulfur(_) => format!("facing={facing},liquid_logged={liquid}"),
            Self::BoneWorms => format!("facing={facing},waterlogged={}", liquid == 1),
            Self::Mussel => format!(
                "facing={facing},mussels={count},waterlogged={}",
                liquid == 1
            ),
            Self::MothBall => format!("balls={count},waterlogged={}", liquid == 1),
            Self::Sprinkles => format!("amount={count}"),
            Self::CandyCane => format!("amount={count},facing={facing}"),
        }
    }

    fn model(self, path: &str, count: u8) -> String {
        match self {
            Self::Mussel => format!(
                "{path}{}",
                ["", "_two", "_three", "_four", "_five"][usize::from(count - 1)]
            ),
            Self::MothBall => format!("{path}_{count}"),
            Self::Sprinkles => format!("{path}_{}", count - 1),
            Self::CandyCane => format!("{path}_{}", count - 1),
            _ => path.to_owned(),
        }
    }

    fn shape(self, face: usize, count: u8) -> CollisionBox {
        let (edge, height, direction) = match self {
            // SulfurBudBlock has its north and south outlines reversed.
            Self::Sulfur(height) => (
                5.0,
                f64::from(height),
                if matches!(face, 2 | 3) {
                    face ^ 1
                } else {
                    face
                },
            ),
            Self::MothBall => (if count == 1 { 6.0 } else { 1.0 }, 4.0, 1),
            Self::Sprinkles => (0.0, 1.0, 1),
            Self::CandyCane => (3.0, 14.0, 1),
            _ => (1.0, 4.0, face),
        };
        let axial = FACES[direction].1;
        CollisionBox {
            min: axial.map(|sign| match sign {
                1 => 0.0,
                -1 => (16.0 - height) / 16.0,
                _ => edge / 16.0,
            }),
            max: axial.map(|sign| match sign {
                1 => height / 16.0,
                -1 => 1.0,
                _ => (16.0 - edge) / 16.0,
            }),
        }
    }
}

pub(crate) fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let placement = placement::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let defaults =
        items::require_block_defaults().map_err(|_| RegistrationError::InvalidDefinition)?;
    for cluster in CLUSTERS {
        let kind = cluster.kind;
        let id = format!("alexscaves:{}", cluster.path);
        let solid = matches!(kind, Kind::Sulfur(_));
        let mut variants = Vec::new();
        let mut shapes = Vec::new();
        for &face in kind.faces() {
            for count in 1..=kind.count().map_or(1, |(_, maximum)| maximum) {
                for &liquid in kind.liquid() {
                    let waterlogged = liquid == 1;
                    let facing = FACES[face].0;
                    let model = kind.model(cluster.path, count);
                    let physical = if solid {
                        format!(
                            "minecraft:amethyst_cluster[facing={facing},waterlogged={waterlogged}]"
                        )
                    } else if waterlogged {
                        "minecraft:tube_coral_fan[waterlogged=true]".to_owned()
                    } else {
                        "minecraft:short_grass".to_owned()
                    };
                    let mut variant = whole_block(&model, &physical)
                        .with_properties(kind.properties(face, count, liquid));
                    (variant.x, variant.y) = match kind {
                        Kind::CandyCane => (0, [0, 0, 0, 180, 270, 90][face]),
                        Kind::BoneWorms => {
                            [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)][face]
                        }
                        _ => [(180, 0), (0, 0), (90, 0), (270, 0), (90, 270), (90, 90)][face],
                    };
                    variants.push(variant);
                    shapes.push(kind.shape(face, count));
                }
            }
        }
        register_block(
            content,
            physics,
            registry,
            (cluster.path, cluster.name),
            &variants,
            None,
            cluster.material,
        )?;
        content.set_block_entityless(registry, &id)?;
        if matches!(kind, Kind::Sulfur(_)) {
            for &face in kind.faces() {
                crate::retained_terrain::register(
                    registry,
                    &id,
                    crate::retained_terrain::ACID,
                    |liquid| kind.properties(face, 1, liquid),
                )?;
            }
        } else if kind.abyssal_mounted() {
            // Both released mounted colonies are SimpleWaterloggedBlock.
            // Declare the exact existing water pair for EACH facing/count:
            // ordinary flow must not destroy dry supported living shells
            // using their independent piston-destroy behavior, and the
            // native bucket owns the real source/filled-item settlement.
            let retained = moddedmc_api::fluid_world::require_retained_sources()
                .map_err(|_| RegistrationError::InvalidDefinition)?;
            for &face in kind.faces() {
                for count in 1..=kind.count().map_or(1, |(_, maximum)| maximum) {
                    let dry = format!("{id}[{}]", kind.properties(face, count, 0));
                    let wet = format!("{id}[{}]", kind.properties(face, count, 1));
                    retained.register(registry, &dry, &wet, "minecraft:water")?;
                }
            }
        }
        placement.set(
            registry,
            &id,
            crate::native_place,
            crate::can_replace,
            kind.liquid().contains(&1),
        )?;
        for (variant, shape) in variants.iter().zip(shapes) {
            let selector = format!("{id}[{}]", variant.properties);
            let outline = [shape];
            let collision = if solid { &outline[..] } else { &[] };
            content.set_state_shapes(registry, &selector, collision, &outline, None)?;
            if kind.liquid().contains(&1) {
                placement.set_water_fill(registry, &selector, true)?;
            }
            if kind.abyssal_mounted() || matches!(kind, Kind::Sprinkles | Kind::CandyCane) {
                physics.set_state_predicates(
                    registry,
                    &selector,
                    StatePredicates {
                        piston: Some(PistonReaction::Destroy),
                        ..StatePredicates::default()
                    },
                )?;
            }
        }
        if matches!(kind, Kind::Sprinkles | Kind::CandyCane) {
            let nutrition = if kind == Kind::Sprinkles { 1 } else { 2 };
            defaults.set(registry, &id, &Food(nutrition, 0.1).defaults()?)?;
        }
    }
    Ok(())
}

fn property<'a>(properties: &'a str, key: &str) -> Option<&'a str> {
    properties
        .split(',')
        .filter_map(|part| part.split_once('='))
        .find(|&(name, _)| name == key)
        .map(|(_, value)| value)
}

fn describe(state: u32) -> Option<(&'static Cluster, usize, u8, u8)> {
    let value = CONTENT.get()?.describe_state(state)?;
    let (id, properties) = value
        .strip_prefix("alexscaves:")?
        .strip_suffix(']')?
        .split_once('[')?;
    let cluster = CLUSTERS.iter().find(|cluster| cluster.path == id)?;
    let face = property(properties, "facing")
        .and_then(|facing| FACES.iter().position(|(name, ..)| *name == facing))
        .unwrap_or(1);
    let count = cluster
        .kind
        .count()
        .and_then(|(key, _)| property(properties, key)?.parse().ok())
        .unwrap_or(1);
    let liquid = property(properties, "liquid_logged")
        .and_then(|value| value.parse().ok())
        .unwrap_or_else(|| u8::from(property(properties, "waterlogged") == Some("true")));
    Some((cluster, face, count, liquid))
}

fn supported(world: World<'_>, pos: Pos, kind: Kind, face: usize) -> Option<bool> {
    let rule = match kind {
        Kind::Sulfur(_) => release_support::SULFUR_BUD,
        Kind::BoneWorms => release_support::BONE_WORMS,
        Kind::Mussel => release_support::MUSSEL,
        Kind::MothBall => release_support::MOTH_BALL,
        Kind::Sprinkles => release_support::SPRINKLES,
        Kind::CandyCane => release_support::CANDY_CANE,
    };
    let result = rule.check_shape(world, pos, (face ^ 1) as u8);
    if kind.abyssal_mounted() {
        result
    } else {
        Some(result.unwrap_or(false))
    }
}

pub(crate) fn select(context: &placement::Context<'_>) -> Option<u32> {
    let (cluster, _, _, _) = describe(context.hit.default_state)?;
    let kind = cluster.kind;
    let content = CONTENT.get()?;
    let (face, count, liquid) =
        if let Some((existing, face, count, liquid)) = describe(context.hit.existing_state)
            && existing.path == cluster.path
            && context.hit.replacing_same
        {
            (face, count + 1, liquid)
        } else {
            let face = match kind {
                Kind::Sprinkles | Kind::MothBall => 1,
                Kind::CandyCane => [2, 5, 3, 4]
                    [((context.hit.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize],
                _ => usize::from(context.hit.clicked_face),
            };
            let liquid = if matches!(kind, Kind::Sulfur(_)) {
                crate::retained_terrain::placing(context, crate::retained_terrain::ACID)
            } else {
                u8::from(context.hit.water_source && kind.liquid().contains(&1))
            };
            (face, 1, liquid)
        };
    if supported(context.world, context.hit.position, kind, face) != Some(true) {
        return Some(UNLOADED_STATE);
    }
    content.state(&format!(
        "alexscaves:{}[{}]",
        cluster.path,
        kind.properties(face, count, liquid)
    ))
}

pub(crate) fn can_replace(context: &placement::Context<'_>) -> bool {
    let Some((cluster, _, count, _)) = describe(context.hit.existing_state) else {
        return false;
    };
    describe(context.hit.default_state).is_some_and(|(placed, ..)| placed.path == cluster.path)
        && (!context.hit.sneak || cluster.kind == Kind::MothBall)
        && cluster
            .kind
            .count()
            .is_some_and(|(_, maximum)| count < maximum)
}

pub(crate) fn survives(world: World<'_>, pos: Pos, state: u32) -> Option<bool> {
    let (cluster, face, _, _) = describe(state)?;
    // The host calls the survival gate before deferred shape updates. Keep the
    // existing cluster on an unknown chunk edge, but never place one there.
    Some(supported(world, pos, cluster.kind, face) != Some(false))
}

pub(crate) fn update_shape(query: &NeighborShape<'_>) -> Option<u32> {
    let (cluster, face, _, liquid) = describe(query.state)?;
    let face = if cluster.kind == Kind::CandyCane {
        1
    } else {
        face
    };
    if usize::from(query.direction) != face ^ 1
        || supported(query.world, query.position, cluster.kind, face) != Some(false)
    {
        return None;
    }
    CONTENT
        .get()?
        .state(if liquid == 1 && !cluster.kind.abyssal_mounted() {
            "minecraft:water[level=0]"
        } else {
            "minecraft:air"
        })
}

fn next_mussel(count: u8) -> Option<u8> {
    (1..5).contains(&count).then(|| count + 1)
}

fn marine_state(content: Content, face: usize, count: u8, waterlogged: u8) -> Option<u32> {
    let properties = Kind::Mussel.properties(face, count, waterlogged);
    content.state(&format!("alexscaves:mussel[{properties}]"))
}

fn spread_count(source: Pos, destination: Pos, current: u8) -> u8 {
    if current == 0 {
        return 1;
    }
    let distance2 = (source.x - destination.x).pow(2)
        + (source.y - destination.y).pow(2)
        + (source.z - destination.z).pow(2);
    let maximum = u8::try_from((6 - distance2).clamp(1, 5))
        .unwrap_or(1)
        .max(current);
    (current + 1).min(maximum)
}

fn mature_spread(
    world: World<'_>,
    content: Content,
    source: Pos,
    backing: Pos,
) -> Option<(Pos, u32, u32)> {
    let target = Pos {
        x: backing.x + world.random_int(6)? - 3,
        y: backing.y + world.random_int(6)? - 3,
        z: backing.z + world.random_int(6)? - 3,
    };
    let before = world.block_state(target)?;
    let old = describe(before);
    let existing = old.filter(|(cluster, _, _, wet)| cluster.kind == Kind::Mussel && *wet == 1);
    if existing.is_none()
        && !content
            .describe_state(before)?
            .starts_with("minecraft:water[")
    {
        return None;
    }
    // Direction.values() is exactly FACES order. The released nextInt(size - 1)
    // deliberately never chooses the last support when several are available.
    let supported: Vec<_> = (0..FACES.len())
        .filter_map(|backwards| {
            let forward = backwards ^ 1;
            (supported(world, target, Kind::Mussel, forward) == Some(true)).then_some(forward)
        })
        .collect();
    let chosen = match supported.as_slice() {
        [] => return None,
        [side] => *side,
        sides => {
            sides[usize::try_from(world.random_int(i32::try_from(sides.len() - 1).ok()?)?).ok()?]
        }
    };
    let (face, prior_count) = existing.map_or((chosen, 0), |(_, face, count, _)| (face, count));
    let new_count = spread_count(source, target, prior_count);
    Some((target, before, marine_state(content, face, new_count, 1)?))
}

pub(crate) fn random_mussel_tick(world: World<'_>, at: Pos, state: u32) {
    let (Some((species, face, count, waterlogged)), Some(content), Ok(tags)) =
        (describe(state), CONTENT.get().copied(), tags::require())
    else {
        return;
    };
    if species.kind != Kind::Mussel || world.random_int(20) != Some(0) {
        return;
    }
    let backing = relative(at, face ^ 1);
    let growing_backing = world
        .block_state(backing)
        .and_then(|state| content.describe_state(state))
        .is_some_and(|value| {
            tags.contains(
                "block",
                "alexscaves:grows_mussels",
                value.split('[').next().unwrap_or(&value),
            )
        });
    if !growing_backing {
        return;
    }
    if let Some(next) = next_mussel(count) {
        if let Some(next) = marine_state(content, face, next, waterlogged) {
            world.compare_state(at, state, next);
        }
    } else if let Some((destination, before, after)) = mature_spread(world, content, at, backing)
        && before != after
    {
        world.compare_transition(
            BlockUpdate {
                position: destination,
                state: after,
                flags: UPDATE_ALL,
            },
            before,
            None,
        );
    }
}

/// The Marine Snow transaction uses the same exact state/count/facing model as
/// ordinary player placement, so the ecological paths cannot disagree on wet variants.
pub(crate) fn mussel_growth(state: u32) -> Option<u32> {
    let (cluster, face, count, liquid) = describe(state)?;
    if cluster.kind != Kind::Mussel {
        return None;
    }
    marine_state(*CONTENT.get()?, face, next_mussel(count)?, liquid)
}

#[cfg(test)]
mod mussel_tests {
    use super::{Kind, Pos, next_mussel, spread_count};

    #[test]
    fn released_spread_is_one_new_shell_or_a_distance_capped_reinforcement() {
        let origin = Pos { x: 0, y: 0, z: 0 };
        let near = Pos { x: 1, y: 0, z: 0 };
        let far = Pos { x: 3, y: 0, z: 0 };
        assert_eq!(spread_count(origin, far, 0), 1);
        assert_eq!(spread_count(origin, near, 4), 5);
        assert_eq!(spread_count(origin, near, 5), 5);
        assert_eq!(spread_count(origin, far, 3), 3);
    }

    #[test]
    fn maturation_uses_the_registered_shape_facing_and_water_selector() {
        assert_eq!(
            Kind::Mussel.properties(0, next_mussel(4).unwrap(), 1),
            "facing=down,mussels=5,waterlogged=true"
        );
        assert_eq!(
            Kind::Mussel.properties(3, next_mussel(1).unwrap(), 0),
            "facing=south,mussels=2,waterlogged=false"
        );
        assert_eq!(next_mussel(5), None);
        assert_eq!(next_mussel(0), None);
    }
}
