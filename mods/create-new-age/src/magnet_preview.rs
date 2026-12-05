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
#[derive(Clone, Copy)]
struct GhostLease {
    count: usize,
    started: u64,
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

fn alpha(time: u64, started: u64) -> u32 {
    // Catnip: 0.55 - 0.2 * cos(2*pi*t/2500ms).
    let phase = (time % 50) as f64 * std::f64::consts::TAU / 50.;
    // TransparentGhostBlockRenderer applies 0.75 and PlacementClient ramps
    // its alpha from 1/10 to 1 over ten ticks. The lease is refreshed on the
    // server cadence; actual frame-clock breathing remains a client concern.
    let fade = time.saturating_sub(started).saturating_add(1).min(10) as f64 / 10.;
    ((0.55 - 0.2 * phase.cos()) * 0.75 * fade * 255.).round() as u32
}

pub(crate) fn tick(
    content: Content,
    world: World<'_>,
    time: u64,
    entities: Entities,
    meshes: PrivateMeshes,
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
        let old = previous.remove(&player);
        let started = old.map_or(time, |lease| lease.started);
        let old_count = old.map_or(0, |lease| lease.count);
        let sent = KEYS
            .iter()
            .zip(textures)
            .zip(groups)
            .all(|((key, texture), quads)| {
                meshes.show(
                    world,
                    player,
                    key,
                    &Mesh {
                        texture,
                        origin,
                        color: (alpha(time, started) << 24) | 0xffffff,
                        ttl: 15,
                        first_person_only: false,
                        quads,
                    },
                )
            });
        let keep = if sent { textures.len() } else { 0 };
        for key in KEYS.iter().take(old_count.max(textures.len())).skip(keep) {
            meshes.clear(world, player, key);
        }
        if sent {
            next.insert(
                player,
                GhostLease {
                    count: keep,
                    started,
                },
            );
        }
    }
    for (player, lease) in previous {
        for key in KEYS.iter().take(lease.count) {
            meshes.clear(world, player, key);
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
    fn ghost_uses_release_breathing_range_and_default_state_textures() {
        assert_eq!(alpha(50, 0), 67);
        assert_eq!(alpha(25, 0), 143);
        assert_eq!(alpha(100, 0), alpha(50, 0));
        assert_eq!(alpha(25, 25), 14);
        assert!(alpha(30, 25) < alpha(30, 0));
        assert_eq!(alpha(34, 25), alpha(34, 0));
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
