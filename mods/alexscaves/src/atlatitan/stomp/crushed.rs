//! Saved, nonplacing 2.0.2 Crushed Block groups. Displays are never item owners.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError,
    abi::{BlockDisplay, NativeTerrainCell},
    content::{self, World},
    entities::Entity,
    native_entity::{self, ActorKind, Event, Phase},
    projectile_world::{self, ProjectileFactory},
};
use serde::{Deserialize, Serialize};

use crate::terrain_actor::{self, Component, Key, Views};

pub const ID: &str = "alexscaves:crushed_block";
static KIND: OnceLock<ActorKind> = OnceLock::new();
static ACTIVE: LazyLock<Mutex<HashMap<Key, Body>>> = LazyLock::new(Mutex::default);

#[derive(Serialize, Deserialize)]
struct Crushed {
    kind: String,
    blocks: Vec<Component>,
    progress: f32,
    vertical: f64,
}

impl Crushed {
    fn decode(raw: &[u8]) -> Option<Self> {
        let body: Self = serde_json::from_slice(raw).ok()?;
        (body.kind == ID
            && (0.0..=1.0).contains(&body.progress)
            && (-32.0..=0.0).contains(&body.vertical)
            && body.blocks.len() <= super::GROUP
            && body.blocks.iter().all(|block| {
                (-super::RADIUS..=super::RADIUS).contains(&block.offset[0])
                    && (0..=super::MAX_HEIGHT).contains(&block.offset[1])
                    && (-super::RADIUS..=super::RADIUS).contains(&block.offset[2])
            }))
        .then_some(body)
    }
}

struct Body {
    data: Crushed,
    views: Views,
}

pub struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        if kind != ID {
            return None;
        }
        serde_json::to_vec(&Crushed {
            kind: ID.to_owned(),
            blocks: Vec::new(),
            progress: 0.0,
            vertical: 0.0,
        })
        .ok()
    }
}

pub fn register_kind(kind: ActorKind) -> Result<(), RegistrationError> {
    KIND.set(kind).map_err(|_| RegistrationError::DuplicateId)
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    native_entity::require()?.require_terrain_capture()?;
    projectile_world::require_named_actors()?;
    moddedmc_api::block_displays::require()?;
    Ok(())
}

pub(super) fn capture(
    world: World<'_>,
    source: Entity<'_>,
    base: Pos,
    height: i32,
    cells: &[NativeTerrainCell],
    require_mob_griefing: bool,
) -> Option<bool> {
    let blocks = terrain_actor::snapshot(world, base, cells)?;
    let data = serde_json::to_vec(&Crushed {
        kind: ID.to_owned(),
        blocks,
        progress: 0.0,
        vertical: 0.0,
    })
    .ok()?;
    let position = [base.x, base.y + height, base.z].map(|axis| f64::from(axis) + 0.5);
    terrain_actor::takeoff(
        world,
        source,
        *KIND.get()?,
        position,
        &data,
        cells,
        require_mob_griefing,
    )
}

impl Body {
    fn draw(&mut self, world: World<'_>, origin: [f64; 3]) {
        let scale_y = (1.0 - self.data.progress).max(0.01);
        self.views
            .draw(world, &self.data.blocks, |block| BlockDisplay {
                position: std::array::from_fn(|i| origin[i] + f64::from(block.offset[i])),
                translation: [-0.5; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0, scale_y, 1.0],
                transform_interpolation: 1,
                position_interpolation: 1,
                brightness: -1,
            });
    }

    fn tick(&mut self, event: &Event<'_>, key: Key, origin: [f64; 3]) {
        let world = event.world;
        if self.data.progress >= 1.0 {
            if let (Some(raw), Some(states)) = (
                event.actor.data(),
                landing(world, origin, &self.data.blocks),
            ) {
                terrain_actor::queue_landing(key, event.actor.entity.id(), raw, states);
            }
            return;
        }
        let speed = self.data.vertical;
        let Some(stop) = floor(world, origin, speed, &self.data.blocks) else {
            return; // unloaded boundaries are never guessed across
        };
        let (next_y, vertical, progress) = if let Some(stop) = stop {
            (stop, 0.0, (self.data.progress + 0.334).min(1.0))
        } else {
            (
                origin[1] + speed,
                (speed * 0.98 - 1.0).max(-32.0),
                self.data.progress,
            )
        };
        let old = (self.data.vertical, self.data.progress);
        self.data.vertical = vertical;
        self.data.progress = progress;
        if let Ok(bytes) = serde_json::to_vec(&self.data)
            && event.actor.set_data(&bytes)
        {
            let next = [origin[0], next_y, origin[2]];
            event.actor.entity.set_position(next);
            self.draw(world, next);
        } else {
            (self.data.vertical, self.data.progress) = old;
        }
    }
}

/// Find the first native support met by any captured column on this vertical
/// step. Fixed half-cell X/Z follows the released cohort's spawn position.
fn floor(world: World<'_>, origin: [f64; 3], dy: f64, blocks: &[Component]) -> Option<Option<f64>> {
    let min_y = world.min_y()?;
    let [x, _, z] = origin.map(|axis| axis.floor() as i32);
    let mut first: Option<f64> = None;
    for block in blocks {
        let [dx, dy_offset, dz] = block.offset;
        let before = origin[1] - 0.5 + f64::from(dy_offset);
        let after = before + dy;
        let bottom = (after.floor() as i32 - 1).max(min_y);
        let top = before.floor() as i32;
        let mut candidate = (after < f64::from(min_y)).then_some(f64::from(min_y));
        for y in bottom..=top {
            let pos = Pos {
                x: x + dx,
                y,
                z: z + dz,
            };
            for shape in world.collision_shape(pos)? {
                let cap = f64::from(y) + shape.max[1];
                if cap <= before + 1.0e-5 && cap >= after - 1.0e-5 {
                    candidate = Some(candidate.map_or(cap, |best| best.max(cap)));
                }
            }
        }
        if let Some(candidate) = candidate {
            let stop = candidate + 0.5 - f64::from(dy_offset);
            first = Some(first.map_or(stop, |best| best.max(stop)));
        }
    }
    Some(first)
}

fn landing(
    world: World<'_>,
    origin: [f64; 3],
    blocks: &[Component],
) -> Option<Vec<NativeTerrainCell>> {
    let content = content::require().ok()?;
    let floor = world.min_y()?;
    let [x, y, z] = [origin[0], origin[1] - 0.5, origin[2]].map(|axis| axis.floor() as i32);
    let air =
        ["minecraft:air", "minecraft:cave_air", "minecraft:void_air"].map(|id| content.state(id));
    blocks
        .iter()
        .map(|block| {
            let [dx, dy, dz] = block.offset;
            let mut position = Pos {
                x: x + dx,
                y: y + dy,
                z: z + dz,
            };
            while position.y > floor && air.contains(&Some(world.block_state(position)?)) {
                position.y -= 1;
            }
            position.y += 1;
            Some(NativeTerrainCell {
                position,
                state: content.state(&block.state)?,
            })
        })
        .collect()
}

pub fn actor_event(event: &Event<'_>) -> bool {
    let (Some(dimension), Some(pose)) = (event.world.dimension_id(), event.actor.entity.view())
    else {
        return false;
    };
    let key = (dimension, event.actor.uuid);
    match event.phase {
        Phase::Loaded => {
            let Some(data) = event.actor.data().and_then(|raw| Crushed::decode(&raw)) else {
                return false;
            };
            if data.blocks.is_empty() {
                event.actor.entity.discard();
                return true;
            }
            if !projectile_world::require_named_actors()
                .is_ok_and(|types| types.assign(event.actor.entity, ID))
            {
                return false;
            }
            let mut body = Body {
                views: Views::new(data.blocks.len()),
                data,
            };
            body.draw(event.world, pose.position);
            ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(key, body);
            true
        }
        Phase::Tick => {
            let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(body) = active.get_mut(&key) else {
                return false;
            };
            body.tick(event, key, pose.position);
            true
        }
        Phase::Unloaded | Phase::Removed => {
            let body = ACTIVE
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key);
            if let Some(body) = body {
                terrain_actor::cancel_landing(key);
                body.views.remove(event.world);
                return true;
            }
            false
        }
        _ => false,
    }
}
