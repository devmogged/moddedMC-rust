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
static VIEWERS: LazyLock<Mutex<HashMap<usize, HashMap<i32, usize>>>> =
    LazyLock::new(Mutex::default);

// Face order: down, up, north, south, west, east. UVs are upright on
// the vertical faces, with outward winding on every face.
fn cube() -> [Quad; 6] {
    let face = |points: [[f32; 3]; 4]| Quad {
        vertices: std::array::from_fn(|i| {
            let [x, y, z] = points[i];
            let [u, v] = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]][i];
            [x, y, z, u, v]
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

fn alpha(time: u64) -> u32 {
    // Catnip: 0.55 - 0.2 * cos(2*pi*t/2500ms).
    let phase = (time % 50) as f64 * std::f64::consts::TAU / 50.;
    ((0.55 - 0.2 * phase.cos()) * 255.).round() as u32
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
        let old = previous.remove(&player).unwrap_or_default();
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
                        color: (alpha(time) << 24) | 0xffffff,
                        ttl: 15,
                        first_person_only: false,
                        quads,
                    },
                )
            });
        let keep = if sent { textures.len() } else { 0 };
        for key in KEYS.iter().take(old.max(textures.len())).skip(keep) {
            meshes.clear(world, player, key);
        }
        if sent {
            next.insert(player, keep);
        }
    }
    for (player, count) in previous {
        for key in KEYS.iter().take(count) {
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
        assert_eq!(alpha(0), 89);
        assert_eq!(alpha(25), 191);
        assert_eq!(alpha(50), alpha(0));
        assert_eq!(textures("minecraft:respawn_anchor").unwrap().len(), 3);
        assert_eq!(textures("create_new_age:redstone_magnet").unwrap().len(), 1);
        assert!(textures("minecraft:stick").is_none());
    }
}
