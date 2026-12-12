//! Public non-entity meshes, projected only to nearby chunk-tracking viewers.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::abi::{self, Pos, PrivateMeshQuad, Str, WorldMeshQuad, WorldRef};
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
pub static TABLE_V2: abi::WorldMeshV2 = abi::WorldMeshV2 {
    size: size_of::<abi::WorldMeshV2>(),
    publish: publish_v2,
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
static HAS_ACTIVE: AtomicBool = AtomicBool::new(false);

fn header(key: &str, dimension: &str, show: bool, version: u8) -> Option<Vec<u8>> {
    if !crate::private_mesh::valid_id(key) || !crate::private_mesh::valid_id(dimension) {
        return None;
    }
    let mut bytes = Vec::with_capacity(6 + key.len() + dimension.len());
    bytes.push(version);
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

enum Geometry<'a> {
    Weighted(u8, &'a [WorldMeshQuad]),
    Sampled(&'a [PrivateMeshQuad], &'a [[f64; 3]]),
}

impl Geometry<'_> {
    fn contract(&self) -> Option<(u8, u8, usize, usize)> {
        match self {
            Self::Weighted(lighting, quads) => (*lighting <= abi::WORLD_MESH_BLOCK_FULLBRIGHT
                && quads.iter().all(|q| {
                    crate::private_mesh::valid_quad(&q.quad)
                        && q.light_weights
                            .iter()
                            .all(|w| w.is_finite() && (0. ..=1.).contains(w))
                }))
            .then_some((1, *lighting, quads.len(), 96)),
            Self::Sampled(quads, samples) => (quads.len() == samples.len()
                && quads.iter().all(crate::private_mesh::valid_quad)
                && samples
                    .iter()
                    .flatten()
                    .all(|v| v.is_finite() && v.abs() <= MAX_LOCAL))
            .then_some((2, abi::WORLD_MESH_QUAD_LIGHT, quads.len(), 104)),
        }
    }
}

struct Mesh<'a> {
    key: &'a str,
    dimension: &'a str,
    anchors: [Pos; 2],
    distance: u16,
    texture: &'a str,
    origin: [f64; 3],
    color: u32,
    geometry: Geometry<'a>,
}

#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Minecraft resource identifiers are lowercase"
)]
fn encode(mesh: &Mesh<'_>) -> Option<Vec<u8>> {
    let (version, lighting, count, stride) = mesh.geometry.contract()?;
    if !(1..=MAX_DISTANCE).contains(&mesh.distance)
        || count == 0
        || count > MAX_QUADS
        || !crate::private_mesh::valid_id(mesh.texture)
        || !mesh
            .texture
            .split_once(':')
            .is_some_and(|(_, path)| path.starts_with("textures/") && path.ends_with(".png"))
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
    {
        return None;
    }
    let mut bytes = header(mesh.key, mesh.dimension, true, version)?;
    bytes.reserve(56 + mesh.texture.len() + count * stride);
    put_id(&mut bytes, mesh.texture)?;
    bytes.extend_from_slice(&mesh.color.to_be_bytes());
    for coord in mesh.origin {
        bytes.extend_from_slice(&coord.to_be_bytes());
    }
    bytes.push(lighting);
    for anchor in mesh.anchors {
        for coord in [anchor.x, anchor.y, anchor.z] {
            bytes.extend_from_slice(&coord.to_be_bytes());
        }
    }
    bytes.extend_from_slice(&u16::try_from(count).ok()?.to_be_bytes());
    match &mesh.geometry {
        Geometry::Weighted(_, quads) => {
            for q in *quads {
                for value in q.quad.vertices.iter().flatten().chain(&q.light_weights) {
                    bytes.extend_from_slice(&value.to_be_bytes());
                }
            }
        }
        Geometry::Sampled(quads, samples) => {
            for (q, sample) in quads.iter().zip(*samples) {
                for value in q.vertices.iter().flatten() {
                    bytes.extend_from_slice(&value.to_be_bytes());
                }
                for value in sample {
                    bytes.extend_from_slice(&value.to_be_bytes());
                }
            }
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
    if count == 0 || count > MAX_QUADS || quads.is_null() {
        return false;
    }
    // SAFETY: the caller lends count quads for this synchronous call.
    let geometry = Geometry::Weighted(lighting, unsafe {
        std::slice::from_raw_parts(quads, count)
    });
    publish_geometry(
        raw,
        key,
        [first, second],
        distance,
        texture,
        origin,
        color,
        geometry,
    )
}

unsafe extern "C" fn publish_v2(
    raw: WorldRef,
    key: Str,
    first: Pos,
    second: Pos,
    distance: u16,
    texture: Str,
    origin: abi::Vec3,
    color: u32,
    quads: *const PrivateMeshQuad,
    samples: *const [f64; 3],
    count: usize,
) -> bool {
    if count == 0 || count > MAX_QUADS || quads.is_null() || samples.is_null() {
        return false;
    }
    // SAFETY: the caller lends two arrays of exactly count elements for this call.
    let geometry = unsafe {
        Geometry::Sampled(
            std::slice::from_raw_parts(quads, count),
            std::slice::from_raw_parts(samples, count),
        )
    };
    publish_geometry(
        raw,
        key,
        [first, second],
        distance,
        texture,
        origin,
        color,
        geometry,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "shared FFI publication parameters"
)]
fn publish_geometry(
    raw: WorldRef,
    key: Str,
    positions: [Pos; 2],
    distance: u16,
    texture: Str,
    origin: abi::Vec3,
    color: u32,
    geometry: Geometry<'_>,
) -> bool {
    if key.len == 0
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
    let (key, texture) = unsafe { (key.str(), texture.str()) };
    let anchors = positions.map(crate::content::block_pos);
    if !loaded(world, &anchors) {
        return false;
    }
    let dimension = world.dimension.minecraft_name;
    let Some(packet) = encode(&Mesh {
        key,
        dimension,
        anchors: positions,
        distance,
        texture,
        origin: origin.0,
        color,
        geometry,
    }) else {
        return false;
    };
    let Some(clear_packet) = header(key, dimension, false, 1) else {
        return false;
    };
    let descriptor = Descriptor {
        anchors,
        distance,
        packet: packet.into_boxed_slice(),
    };
    let mut active = crate::lock(&ACTIVE);
    HAS_ACTIVE.store(true, Ordering::Release);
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
    if !HAS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let mut active = crate::lock(&ACTIVE);
    if active.is_empty() {
        HAS_ACTIVE.store(false, Ordering::Release);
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
    if active.is_empty() {
        HAS_ACTIVE.store(false, Ordering::Release);
    }
    if active.capacity() > 64 && active.len().saturating_mul(4) < active.capacity() {
        active.shrink_to_fit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUAD: PrivateMeshQuad = PrivateMeshQuad {
        vertices: [
            [0., -0.1, 0., 0., 1.],
            [0., 0.1, 0., 0., 0.],
            [1., 0.1, 0., 1., 0.],
            [1., -0.1, 0., 1., 1.],
        ],
    };

    fn mesh(geometry: Geometry<'_>) -> Mesh<'_> {
        Mesh {
            key: "test:wire",
            dimension: "minecraft:overworld",
            anchors: [Pos { x: 0, y: 0, z: 0 }, Pos { x: 1, y: 0, z: 0 }],
            distance: 32,
            texture: "test:textures/wire.png",
            origin: [0.5, 0.5, 0.5],
            color: 0xffffffff,
            geometry,
        }
    }

    #[test]
    fn sampled_packet_has_exact_double_precision_coordinates() -> Result<(), &'static str> {
        let sample = [1.0 + f64::EPSILON, -0.2, 0.3];
        let packet =
            encode(&mesh(Geometry::Sampled(&[QUAD], &[sample]))).ok_or("valid sampled packet")?;
        assert_eq!(packet[0], 2);
        let suffix = &packet[packet.len() - 24..];
        for (encoded, value) in suffix.as_chunks::<8>().0.iter().zip(sample) {
            assert_eq!(*encoded, value.to_be_bytes());
        }
        let weighted = encode(&mesh(Geometry::Weighted(
            abi::WORLD_MESH_ANCHOR_LIGHT,
            &[WorldMeshQuad {
                quad: QUAD,
                light_weights: [0., 0., 1., 1.],
            }],
        )))
        .ok_or("valid weighted packet")?;
        assert_eq!(weighted[0], 1);
        assert_eq!(packet.len(), weighted.len() + 8);
        Ok(())
    }

    #[test]
    fn sampled_packet_rejects_malformed_or_unbounded_samples() {
        assert!(encode(&mesh(Geometry::Sampled(&[QUAD], &[]))).is_none());
        for sample in [[f64::NAN, 0., 0.], [0., f64::INFINITY, 0.], [0., 0., -257.]] {
            assert!(encode(&mesh(Geometry::Sampled(&[QUAD], &[sample]))).is_none());
        }
        assert!(
            encode(&mesh(Geometry::Weighted(
                abi::WORLD_MESH_QUAD_LIGHT,
                &[WorldMeshQuad {
                    quad: QUAD,
                    light_weights: [0.; 4]
                }],
            )))
            .is_none()
        );
    }
}
