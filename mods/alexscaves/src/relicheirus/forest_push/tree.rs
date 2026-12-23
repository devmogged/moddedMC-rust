//! One saved falling-tree body; its block displays are disposable views of
//! the paid native terrain and never become a second material owner.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError,
    abi::{BlockDisplay, NativeTerrainCell},
    block_displays,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity},
    native_entity::{self, ActorKind, Event, Phase},
    projectile_world::{self, ProjectileFactory},
};
use serde::{Deserialize, Serialize};

use crate::terrain_actor::{self, Component, Key, Views};

pub const FALLING_TREE: &str = "alexscaves:falling_tree_block";
const TOPPLE: &str = "alexscaves:relicheirus_topple";
static KIND: OnceLock<ActorKind> = OnceLock::new();
static ACTIVE: LazyLock<Mutex<HashMap<Key, Animation>>> = LazyLock::new(Mutex::default);

#[derive(Serialize, Deserialize)]
struct Tree {
    kind: String,
    direction: u8,
    blocks: Vec<Component>,
}

impl Tree {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let tree: Self = serde_json::from_slice(bytes).ok()?;
        if tree.kind != FALLING_TREE
            || tree.direction > 3
            || tree.blocks.len() > moddedmc_api::abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS
        {
            return None;
        }
        Some(tree)
    }
}

struct Animation {
    tree: Tree,
    progress: f32,
    views: Views,
}

pub struct TreeFactory;

impl ProjectileFactory for TreeFactory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == FALLING_TREE)
            .then(|| {
                serde_json::to_vec(&Tree {
                    kind: kind.to_owned(),
                    direction: 0,
                    blocks: Vec::new(),
                })
                .ok()
            })
            .flatten()
    }
}

pub fn register_kind(kind: ActorKind) -> Result<(), RegistrationError> {
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    native_entity::require()?.require_terrain_capture()?;
    entities::require()?.require_registry_id()?;
    projectile_world::require_named_actors()?;
    block_displays::require()?;
    let content = content::require()?;
    for extension in [
        WorldExtension::DimensionMinimumY,
        WorldExtension::DescribeState,
    ] {
        content.require_extension(extension)?;
    }
    Ok(())
}

pub(super) fn takeoff(
    world: World<'_>,
    source: Entity<'_>,
    root: Pos,
    direction: u8,
    cells: &[NativeTerrainCell],
) -> Option<bool> {
    let blocks = terrain_actor::snapshot(world, root, cells)?;
    let data = serde_json::to_vec(&Tree {
        kind: FALLING_TREE.to_owned(),
        direction,
        blocks,
    })
    .ok()?;
    let position = [root.x, root.y, root.z].map(|axis| f64::from(axis) + 0.5);
    // The released paid goal itself is not gated by mobGriefing. Native
    // entity block vetoes, exact preimages and protected cells still apply.
    let published =
        terrain_actor::takeoff(world, source, *KIND.get()?, position, &data, cells, false)?;
    if published && let (Ok(fx), Some(view)) = (effects::require(), source.view()) {
        fx.play_sound(
            world,
            view.position,
            TOPPLE,
            effects::SOUND_NEUTRAL,
            1.0,
            1.0,
        );
    }
    Some(published)
}

fn direction_vector(direction: u8) -> [f32; 2] {
    [[0., -1.], [1., 0.], [0., 1.], [-1., 0.]][usize::from(direction % 4)]
}

fn turned([x, y, z]: [f32; 3], axis: [f32; 2], angle: f32) -> [f32; 3] {
    let [ax, az] = axis;
    let (sin, cos) = angle.sin_cos();
    let dot = (ax * x + az * z) * (1.0 - cos);
    [
        x * cos - az * y * sin + ax * dot,
        y * cos + (az * x - ax * z) * sin,
        z * cos + ax * y * sin + az * dot,
    ]
}

impl Animation {
    fn draw(&mut self, world: World<'_>, origin: [f64; 3]) {
        let [x, z] = direction_vector(self.tree.direction);
        let axis = [z, -x];
        // The released FallingTree renderer accelerates with progress squared.
        let angle = self.progress * self.progress * std::f32::consts::FRAC_PI_2;
        let (sin_half, cos_half) = (angle * 0.5).sin_cos();
        let quaternion = [axis[0] * sin_half, 0.0, axis[1] * sin_half, cos_half];
        let translation = turned([-0.5; 3], axis, angle);
        self.views.draw(world, &self.tree.blocks, |block| {
            let offset = turned(block.offset.map(|axis| axis as f32), axis, angle);
            BlockDisplay {
                position: std::array::from_fn(|i| origin[i] + f64::from(offset[i])),
                translation,
                rotation: quaternion,
                scale: [1.0; 3],
                transform_interpolation: 2,
                position_interpolation: 2,
                brightness: -1,
            }
        });
    }
}

fn loot_offset([x, y, _]: [i32; 3], direction: u8) -> [i32; 2] {
    match direction {
        1 => [y, x],
        2 => [-x, y],
        3 => [-y, -x],
        _ => [x, -y],
    }
}

fn landing(world: World<'_>, origin: [f64; 3], tree: &Tree) -> Option<Vec<NativeTerrainCell>> {
    let content = content::require().ok()?;
    let min = world.min_y()?;
    let [x, y, z] = origin.map(|axis| axis.floor() as i32);
    let top = tree
        .blocks
        .iter()
        .map(|block| block.offset[1])
        .max()?
        .max(0);
    let air = ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"]
        .into_iter()
        .filter_map(|state| content.state(state))
        .collect::<Vec<_>>();
    tree.blocks
        .iter()
        .filter(|block| block.offset != [0; 3])
        .map(|block| {
            let [dx, dz] = loot_offset(block.offset, tree.direction);
            let mut at = Pos {
                x: x + dx,
                y: y + top + 1,
                z: z + dz,
            };
            while at.y > min && air.contains(&world.block_state(at)?) {
                at.y -= 1;
            }
            at.y += 1;
            Some(NativeTerrainCell {
                position: at,
                state: content.state(&block.state)?,
            })
        })
        .collect()
}

pub fn actor_event(event: &Event<'_>) -> bool {
    let (Some(dimension), Some(view)) = (event.world.dimension_id(), event.actor.entity.view())
    else {
        return false;
    };
    let id = (dimension, event.actor.uuid);
    match event.phase {
        Phase::Loaded => {
            let Some(tree) = event.actor.data().and_then(|raw| Tree::decode(&raw)) else {
                return false;
            };
            if tree.blocks.is_empty() {
                event.actor.entity.discard();
                return true;
            }
            if !projectile_world::require_named_actors()
                .is_ok_and(|types| types.assign(event.actor.entity, FALLING_TREE))
            {
                return false;
            }
            // In 2.0.2 FallProgress is deliberately written as zero on save.
            // Only the captured material and direction are durable.
            let mut body = Animation {
                views: Views::new(tree.blocks.len()),
                tree,
                progress: 0.0,
            };
            body.draw(event.world, view.position);
            ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id, body);
            true
        }
        Phase::Tick => {
            let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(body) = active.get_mut(&id) else {
                return false;
            };
            if body.progress >= 1.0 {
                if let (Some(raw), Some(states)) = (
                    event.actor.data(),
                    landing(event.world, view.position, &body.tree),
                ) {
                    terrain_actor::queue_landing(id, event.actor.entity.id(), raw, states);
                }
            } else {
                body.progress = (body.progress + 0.05).min(1.0);
                if event
                    .world
                    .game_time()
                    .is_some_and(|time| time.rem_euclid(2) == 0)
                    || body.progress >= 1.0
                {
                    body.draw(event.world, view.position);
                }
            }
            true
        }
        Phase::Removed | Phase::Unloaded => {
            terrain_actor::cancel_landing(id);
            let body = ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            if let Some(body) = body {
                body.views.remove(event.world);
                return true;
            }
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_drop_coordinates_rotate_height_into_horizontal_distance() {
        let offset = [2, 6, -1];
        assert_eq!(loot_offset(offset, 0), [2, -6]);
        assert_eq!(loot_offset(offset, 1), [6, 2]);
        assert_eq!(loot_offset(offset, 2), [-2, 6]);
        assert_eq!(loot_offset(offset, 3), [-6, -2]);
    }
}
