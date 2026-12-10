//! Public non-entity meshes, projected only to nearby chunk-tracking viewers.
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::abi::{self, Pos, Str, WorldMeshQuad, WorldRef};
use pumpkin_core::{server::Server, world::World};
use pumpkin_protocol::java::client::play::CCustomPayload;
use pumpkin_util::math::position::BlockPos;
use uuid::Uuid;

const CHANNEL: &str = "moddedmc:world_mesh";
const MAX_QUADS: usize = 128;
const MAX_DISTANCE: u16 = 128;
const MAX_LOCAL: f64 = 256.;

pub static TABLE: abi::WorldMeshV1 = abi::WorldMeshV1 {
    size: size_of::<abi::WorldMeshV1>(),
    publish,
    clear,
};

#[derive(PartialEq)]
struct Descriptor {
    anchors: [BlockPos; 2],
    distance: u16,
    packet: Box<[u8]>,
}

struct Entry {
    descriptor: Option<Descriptor>,
    clear_packet: Box<[u8]>,
    viewers: HashSet<i32>,
    dirty: bool,
}

type Meshes = HashMap<(Uuid, String), Entry>;
static ACTIVE: LazyLock<Mutex<Meshes>> = LazyLock::new(Mutex::default);

fn header(key: &str, dimension: &str, show: bool) -> Option<Vec<u8>> {
    if !crate::private_mesh::valid_id(key) || !crate::private_mesh::valid_id(dimension) {
        return None;
    }
    let mut bytes = Vec::with_capacity(6 + key.len() + dimension.len());
    bytes.push(1);
    put_id(&mut bytes, key)?;
    put_id(&mut bytes, dimension)?;
    bytes.push(u8::from(show));
    Some(bytes)
}

fn put_id(bytes: &mut Vec<u8>, id: &str) -> Option<()> {
    bytes.extend_from_slice(&u16::try_from(id.len()).ok()?.to_be_bytes());
    bytes.extend_from_slice(id.as_bytes());
    Some(())
}

struct Mesh<'a> {
    key: &'a str,
    dimension: &'a str,
    anchors: [Pos; 2],
    distance: u16,
    texture: &'a str,
    origin: [f64; 3],
    color: u32,
    lighting: u8,
    quads: &'a [WorldMeshQuad],
}

#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Minecraft resource identifiers are lowercase"
)]
fn encode(mesh: &Mesh<'_>) -> Option<Vec<u8>> {
    if !(1..=MAX_DISTANCE).contains(&mesh.distance)
        || mesh.quads.is_empty()
        || mesh.quads.len() > MAX_QUADS
        || !crate::private_mesh::valid_id(mesh.texture)
        || !mesh
            .texture
            .split_once(':')
            .is_some_and(|(_, path)| path.starts_with("textures/") && path.ends_with(".png"))
        || mesh.lighting > abi::WORLD_MESH_BLOCK_FULLBRIGHT
        || !mesh
            .origin
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 30_000_000.)
        || !mesh.anchors.iter().all(|p| {
            let a = [p.x, p.y, p.z];
            a.into_iter()
                .zip(mesh.origin)
                .all(|(a, o)| (f64::from(a) - o).abs() <= MAX_LOCAL)
        })
        || !mesh.quads.iter().all(|q| {
            crate::private_mesh::valid_quad(&q.quad)
                && q.light_weights
                    .iter()
                    .all(|w| w.is_finite() && (0. ..=1.).contains(w))
        })
    {
        return None;
    }
    let mut bytes = header(mesh.key, mesh.dimension, true)?;
    bytes.reserve(56 + mesh.texture.len() + mesh.quads.len() * 96);
    put_id(&mut bytes, mesh.texture)?;
    bytes.extend_from_slice(&mesh.color.to_be_bytes());
    for coord in mesh.origin {
        bytes.extend_from_slice(&coord.to_be_bytes());
    }
    bytes.push(mesh.lighting);
    for anchor in mesh.anchors {
        for coord in [anchor.x, anchor.y, anchor.z] {
            bytes.extend_from_slice(&coord.to_be_bytes());
        }
    }
    bytes.extend_from_slice(&u16::try_from(mesh.quads.len()).ok()?.to_be_bytes());
    for q in mesh.quads {
        for value in q.quad.vertices.iter().flatten().chain(&q.light_weights) {
            bytes.extend_from_slice(&value.to_be_bytes());
        }
    }
    Some(bytes)
}

fn loaded(world: &World, anchors: &[BlockPos; 2]) -> bool {
    anchors
        .iter()
        .all(|p| world.get_block_state_id_if_loaded(p).is_some())
}

unsafe extern "C" fn publish(
    raw: WorldRef,
    key: Str,
    first: Pos,
    second: Pos,
    distance: u16,
    texture: Str,
    origin: abi::Vec3,
    color: u32,
    lighting: u8,
    quads: *const WorldMeshQuad,
    count: usize,
) -> bool {
    if count == 0
        || count > MAX_QUADS
        || quads.is_null()
        || key.len == 0
        || key.len > 256
        || key.ptr.is_null()
        || texture.len == 0
        || texture.len > 256
        || texture.ptr.is_null()
    {
        return false;
    }
    // SAFETY: the caller lends the live world and bounded input buffers.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    // SAFETY: the caller lends the buffers and their lengths were bounded above.
    let (key, texture, quads) = unsafe {
        (
            key.str(),
            texture.str(),
            std::slice::from_raw_parts(quads, count),
        )
    };
    let anchors = [first, second].map(crate::content::block_pos);
    if !loaded(world, &anchors) {
        return false;
    }
    let dimension = world.dimension.minecraft_name;
    let Some(packet) = encode(&Mesh {
        key,
        dimension,
        anchors: [first, second],
        distance,
        texture,
        origin: origin.0,
        color,
        lighting,
        quads,
    }) else {
        return false;
    };
    let Some(clear_packet) = header(key, dimension, false) else {
        return false;
    };
    let descriptor = Descriptor {
        anchors,
        distance,
        packet: packet.into_boxed_slice(),
    };
    let mut active = crate::lock(&ACTIVE);
    let entry = active
        .entry((world.uuid, key.to_owned()))
        .or_insert_with(|| Entry {
            descriptor: None,
            clear_packet: clear_packet.into_boxed_slice(),
            viewers: HashSet::new(),
            dirty: false,
        });
    if entry.descriptor.as_ref() != Some(&descriptor) {
        entry.descriptor = Some(descriptor);
        entry.dirty = true;
    }
    true
}

unsafe extern "C" fn clear(raw: WorldRef, key: Str) -> bool {
    if key.len == 0 || key.len > 256 || key.ptr.is_null() {
        return false;
    }
    // SAFETY: the caller lends the world and identifier for this call.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    // SAFETY: the caller lends the bounded key bytes.
    let key = unsafe { key.str() };
    if !crate::private_mesh::valid_id(key) {
        return false;
    }
    if let Some(entry) = crate::lock(&ACTIVE).get_mut(&(world.uuid, key.to_owned())) {
        entry.descriptor = None;
    }
    true
}

const fn delivery(was_visible: bool, visible: bool, dirty: bool) -> Option<bool> {
    if visible && (!was_visible || dirty) {
        Some(true)
    } else if was_visible && !visible {
        Some(false)
    } else {
        None
    }
}

pub fn tick(server: &Server) {
    let mut active = crate::lock(&ACTIVE);
    if active.is_empty() {
        return;
    }
    let worlds = server.worlds.load();
    let mut current = HashSet::new();
    active.retain(|(world_id, _), entry| {
        let Some(world) = worlds.iter().find(|world| world.uuid == *world_id) else {
            return false;
        };
        let descriptor = entry
            .descriptor
            .as_ref()
            .filter(|d| loaded(world, &d.anchors));
        let players = world.players.load();
        current.clear();
        for player in players.iter().filter(|p| p.as_java().is_some()) {
            let id = player.entity_id();
            let visible = descriptor.is_some_and(|d| {
                let at = player.position();
                let distance_sq = f64::from(d.distance).powi(2);
                let watched = player.watched_section.load();
                d.anchors.iter().any(|p| {
                    let dx = at.x - (f64::from(p.0.x) + 0.5);
                    let dy = at.y - (f64::from(p.0.y) + 0.5);
                    let dz = at.z - (f64::from(p.0.z) + 0.5);
                    let chunk = p.chunk_position();
                    dx.mul_add(dx, dy.mul_add(dy, dz * dz)) <= distance_sq
                        && watched.is_within_distance(chunk.x, chunk.y)
                        && crate::lock(&player.chunk_sender).is_chunk_ready(&chunk)
                })
            });
            if visible {
                current.insert(id);
            }
            if let Some(show) = delivery(entry.viewers.contains(&id), visible, entry.dirty) {
                let bytes = if show {
                    let Some(d) = descriptor else {
                        continue;
                    };
                    &d.packet
                } else {
                    &entry.clear_packet
                };
                player.try_send_client_packet(&CCustomPayload::new(CHANNEL, bytes));
            }
        }
        std::mem::swap(&mut entry.viewers, &mut current);
        entry.dirty = false;
        descriptor.is_some()
    });
    if active.capacity() > 64 && active.len().saturating_mul(4) < active.capacity() {
        active.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_changed_geometry_and_clears_departed_viewers() {
        assert_eq!(delivery(false, false, true), None);
        assert_eq!(delivery(false, true, false), Some(true));
        assert_eq!(delivery(true, true, false), None);
        assert_eq!(delivery(true, true, true), Some(true));
        assert_eq!(delivery(true, false, false), Some(false));
    }

    #[test]
    fn encodes_gradient_and_rejects_invalid_descriptors() -> Result<(), &'static str> {
        let quad = WorldMeshQuad {
            quad: abi::PrivateMeshQuad {
                vertices: [
                    [0., 0., 0., 0., 0.],
                    [0., 1., 0., 0., 1.],
                    [1., 1., 0., 1., 1.],
                    [1., 0., 0., 1., 0.],
                ],
            },
            light_weights: [0., 0., 1., 1.],
        };
        let anchors = [Pos { x: 3, y: 64, z: 5 }, Pos { x: 4, y: 64, z: 5 }];
        let mut mesh = Mesh {
            key: "test:wire/1",
            dimension: "minecraft:overworld",
            anchors,
            distance: 64,
            texture: "test:textures/strip.png",
            origin: [3.5, 64.5, 5.5],
            color: 0xffffffff,
            lighting: abi::WORLD_MESH_ANCHOR_LIGHT,
            quads: std::slice::from_ref(&quad),
        };
        let packet = encode(&mesh).ok_or("valid mesh rejected")?;
        let head = header(mesh.key, mesh.dimension, true).ok_or("valid key rejected")?;
        assert!(packet.starts_with(&head));
        assert_eq!(
            packet.len(),
            head.len() + 2 + mesh.texture.len() + 4 + 24 + 1 + 24 + 2 + 96
        );
        assert_eq!(
            &packet[packet.len() - 16..],
            &quad.light_weights.map(f32::to_be_bytes).concat()
        );
        let mut bad = quad;
        bad.light_weights[2] = f32::NAN;
        mesh.quads = std::slice::from_ref(&bad);
        assert!(encode(&mesh).is_none());
        mesh.quads = std::slice::from_ref(&quad);
        mesh.anchors[0].x = 1000;
        assert!(encode(&mesh).is_none());
        assert!(header("test:../escape", mesh.dimension, false).is_none());
        Ok(())
    }
}
