//! Catnip's default placement helper previews the held block's default state.
//! New Age's released magnets are cubes; the placement search is shared with use.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, PoisonError},
};

use moddedmc_api::{
    abi::ENTITY_SNEAKING,
    content::{Content, World},
    entities::Entities,
    mobs::Mobs,
    placement_presentation::{Cue, PlacementPresentation, Update as PresentationUpdate},
    private_mesh::{Mesh, PrivateMeshes, Quad},
};

use crate::{
    machines::{is_magnet, magnet_preview_target},
    wire_visuals::{preview_reach, view_direction},
};

const KEYS: [&str; 3] = [
    "create_new_age:magnet_ghost",
    "create_new_age:magnet_ghost_top",
    "create_new_age:magnet_ghost_bottom",
];
struct GhostLease {
    count: usize,
    target: moddedmc_api::Pos,
    block_id: String,
    sent_tick: i64,
}

static VIEWERS: LazyLock<Mutex<HashMap<usize, HashMap<i32, GhostLease>>>> =
    LazyLock::new(Mutex::default);

// Face order: down, up, north, south, west, east. UVs are upright on
// the vertical faces, with outward winding on every face.
fn cube() -> [Quad; 6] {
    let face = |points: [[f32; 3]; 4]| Quad {
        vertices: std::array::from_fn(|i| {
            let [x, y, z] = points[i];
            let [u, v] = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]][i];
            // Catnip's transparent ghost scales the baked model about its center.
            let scale = |coordinate: f32| (coordinate - 0.5) * 0.85 + 0.5;
            [scale(x), scale(y), scale(z), u, v]
        }),
    };
    [
        face([[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]]),
        face([[0., 1., 1.], [1., 1., 1.], [1., 1., 0.], [0., 1., 0.]]),
        face([[1., 0., 0.], [0., 0., 0.], [0., 1., 0.], [1., 1., 0.]]),
        face([[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]]),
        face([[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]]),
        face([[1., 0., 1.], [1., 0., 0.], [1., 1., 0.], [1., 1., 1.]]),
    ]
}

fn textures(id: &str) -> Option<&'static [&'static str]> {
    Some(match id {
        "create_new_age:magnetite_block" => &["create_new_age:textures/block/magnetite_block.png"],
        "create_new_age:redstone_magnet" => &["create_new_age:textures/block/redstone_magnet.png"],
        "create_new_age:layered_magnet" => &["create_new_age:textures/block/layered_magnet.png"],
        "create_new_age:fluxuated_magnetite" => {
            &["create_new_age:textures/block/fluxuated_magnetite.png"]
        }
        "create_new_age:netherite_magnet" => {
            &["create_new_age:textures/block/netherite_magnet.png"]
        }
        "minecraft:respawn_anchor" => &[
            "minecraft:textures/block/respawn_anchor_side0.png",
            "minecraft:textures/block/respawn_anchor_top_off.png",
            "minecraft:textures/block/respawn_anchor_bottom.png",
        ],
        _ => return None,
    })
}

pub(crate) fn tick(
    content: Content,
    world: World<'_>,
    entities: Entities,
    meshes: PrivateMeshes,
    presentations: PlacementPresentation,
    mobs: Mobs,
) {
    let mut previous = VIEWERS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&world.id())
        .unwrap_or_default();
    let mut next = HashMap::new();
    let mut seen = HashSet::new();
    for player in entities.players(world) {
        if !seen.insert(player) {
            continue;
        }
        let Some(Some((id, eye, direction, range))) =
            entities.with_entity(world, player, |entity| {
                if entity.flags() & ENTITY_SNEAKING != 0 {
                    return None;
                }
                let selected = entity.player_selected_slot().filter(|&slot| slot < 9)?;
                let id = [selected, 40]
                    .into_iter()
                    .filter_map(|slot| entity.player_inventory_item(slot))
                    .find(|id| is_magnet(id))?;
                let view = entity.view()?;
                let mut eye = view.position;
                eye[1] += entity.eye_height()?;
                let range = preview_reach(
                    mobs.game_mode(entity)? == 1,
                    entity.attribute_value("minecraft:block_interaction_range"),
                );
                Some((id, eye, view_direction(view.yaw, view.pitch), range))
            })
        else {
            continue;
        };
        let Some(textures) = textures(&id) else {
            continue;
        };
        let end = std::array::from_fn(|i| eye[i] + direction[i] * range);
        let Some(hit) = world.outline(eye, end).filter(|hit| hit.hit) else {
            continue;
        };
        if !world
            .raycast(eye, hit.location.0, Some(player))
            .is_some_and(|(_, entity)| entity.is_none())
        {
            continue;
        }
        let Some(target) = magnet_preview_target(content, world, hit.block) else {
            continue;
        };
        let origin = [
            f64::from(target.x),
            f64::from(target.y),
            f64::from(target.z),
        ];
        let quads = cube();
        let groups: [&[Quad]; 3] = if textures.len() == 1 {
            [&quads, &[], &[]]
        } else {
            [&quads[2..], &quads[1..2], &quads[..1]]
        };
        let now = world.game_time().unwrap_or(0);
        let old = previous.remove(&player);
        if let Some(lease) = &old
            && lease.target == target
            && lease.block_id == id
            && now >= lease.sent_tick
            && now - lease.sent_tick < 7
        {
            next.insert(
                player,
                GhostLease {
                    count: lease.count,
                    target: lease.target,
                    block_id: id,
                    sent_tick: lease.sent_tick,
                },
            );
            continue;
        }
        let old_count = old.map_or(0, |lease| lease.count);
        let presentation_target = origin.map(|coordinate| coordinate + 0.5);
        let sent = KEYS.iter().zip(textures).zip(groups).enumerate().all(
            |(index, ((key, texture), quads))| {
                meshes.show(
                    world,
                    player,
                    key,
                    &Mesh {
                        texture,
                        origin,
                        color: 0xffffffff,
                        ttl: 15,
                        first_person_only: false,
                        quads,
                    },
                ) && presentations.show(
                    world,
                    player,
                    key,
                    PresentationUpdate {
                        target: presentation_target,
                        ttl: 15,
                        valid: true,
                        cue: if index == 0 {
                            Cue::Triangle
                        } else {
                            Cue::Disabled
                        },
                        texture: "",
                        opacity: 0.75,
                        pulse: true,
                    },
                )
            },
        );
        let keep = if sent { textures.len() } else { 0 };
        for key in KEYS.iter().take(old_count.max(textures.len())).skip(keep) {
            let _ = meshes.clear(world, player, key);
            let _ = presentations.clear(world, player, key);
        }
        if sent {
            next.insert(
                player,
                GhostLease {
                    count: keep,
                    target,
                    block_id: id,
                    sent_tick: now,
                },
            );
        }
    }
    for (player, lease) in previous {
        for key in KEYS.iter().take(lease.count) {
            let _ = meshes.clear(world, player, key);
            let _ = presentations.clear(world, player, key);
        }
    }
    if !next.is_empty() {
        VIEWERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(world.id(), next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghost_uses_default_state_textures() {
        assert_eq!(textures("minecraft:respawn_anchor").unwrap().len(), 3);
        assert_eq!(textures("create_new_age:redstone_magnet").unwrap().len(), 1);
        assert!(textures("minecraft:stick").is_none());
    }

    #[test]
    fn transparent_ghost_is_scaled_around_the_block_center() {
        let quads = cube();
        for axis in 0..3 {
            let coords = quads
                .iter()
                .flat_map(|quad| quad.vertices.iter().map(|v| v[axis]));
            let (min, max) = coords
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), coord| {
                    (min.min(coord), max.max(coord))
                });
            assert!((min - 0.075).abs() < 1e-6);
            assert!((max - 0.925).abs() < 1e-6);
            assert!((max + min - 1.).abs() < 1e-6);
        }
    }
}
