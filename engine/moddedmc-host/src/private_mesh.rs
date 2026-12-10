//! Viewer-only leased presentation; no tracked or saved world entity.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use moddedmc_api::abi::{self, PrivateMeshQuad, Str, WorldRef};
use pumpkin_protocol::java::client::play::CCustomPayload;

const MAX_QUADS: usize = 128;
const MAX_TTL: u8 = 40;
const MAX_LOCAL: f32 = 256.0;

pub static TABLE: abi::PrivateMeshV1 = abi::PrivateMeshV1 {
    size: size_of::<abi::PrivateMeshV1>(),
    show,
};
pub static TABLE_V2: abi::PrivateMeshV2 = abi::PrivateMeshV2 {
    size: size_of::<abi::PrivateMeshV2>(),
    show: show_v2,
};
pub static TABLE_V3: abi::PrivateMeshV3 = abi::PrivateMeshV3 {
    size: size_of::<abi::PrivateMeshV3>(),
    show: show_v3,
};

pub fn valid_id(id: &str) -> bool {
    id.len() <= 256 && id.contains(':') && crate::content_pack::valid_model(id)
}

pub fn valid_quad(quad: &PrivateMeshQuad) -> bool {
    if !quad
        .vertices
        .iter()
        .flatten()
        .all(|v| v.is_finite() && v.abs() <= MAX_LOCAL)
    {
        return false;
    }
    let [a, b, c, _] = quad.vertices;
    let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
    let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
    let normal = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    normal.iter().map(|x| x * x).sum::<f32>() >= 1e-12
}

struct Mesh<'a> {
    key: &'a str,
    dimension: &'a str,
    texture: &'a str,
    origin: [f64; 3],
    color: u32,
    ttl: u8,
    version: u8,
    flags: u8,
    quads: &'a [PrivateMeshQuad],
    samples: &'a [[f64; 3]],
}

#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Minecraft resource identifiers are lowercase"
)]
fn encode(mesh: &Mesh<'_>) -> Option<Vec<u8>> {
    let allowed = match mesh.version {
        1 => abi::PRIVATE_MESH_FIRST_PERSON,
        2 => {
            abi::PRIVATE_MESH_FIRST_PERSON
                | abi::PRIVATE_MESH_WORLD_LIGHT
                | abi::PRIVATE_MESH_INTERPOLATE
                | abi::PRIVATE_MESH_STRIP_LIGHT
        }
        3 => {
            abi::PRIVATE_MESH_FIRST_PERSON
                | abi::PRIVATE_MESH_WORLD_LIGHT
                | abi::PRIVATE_MESH_INTERPOLATE
        }
        _ => return None,
    };
    if !valid_id(mesh.key)
        || !valid_id(mesh.dimension)
        || mesh.ttl > MAX_TTL
        || mesh.quads.len() > MAX_QUADS
        || mesh.flags & !allowed != 0
        || (mesh.version == 3 && mesh.samples.len() != mesh.quads.len())
        || !mesh
            .samples
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() <= f64::from(MAX_LOCAL))
        || (mesh.flags & abi::PRIVATE_MESH_STRIP_LIGHT != 0
            && mesh.flags & abi::PRIVATE_MESH_WORLD_LIGHT == 0)
    {
        return None;
    }
    if mesh.ttl == 0 {
        if !mesh.quads.is_empty() {
            return None;
        }
    } else if !valid_id(mesh.texture)
        || !mesh
            .texture
            .split_once(':')
            .is_some_and(|(_, path)| path.starts_with("textures/") && path.ends_with(".png"))
        || mesh.quads.is_empty()
        || !mesh
            .origin
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 30_000_000.)
        || !mesh.quads.iter().all(valid_quad)
    {
        return None;
    }
    let mut payload = Vec::with_capacity(810 + mesh.quads.len() * 80 + mesh.samples.len() * 24);
    payload.push(mesh.version);
    payload.extend_from_slice(&u16::try_from(mesh.key.len()).ok()?.to_be_bytes());
    payload.extend_from_slice(mesh.key.as_bytes());
    payload.extend_from_slice(&u16::try_from(mesh.dimension.len()).ok()?.to_be_bytes());
    payload.extend_from_slice(mesh.dimension.as_bytes());
    payload.push(mesh.ttl);
    if mesh.ttl == 0 {
        return Some(payload);
    }
    payload.push(mesh.flags);
    payload.extend_from_slice(&u16::try_from(mesh.texture.len()).ok()?.to_be_bytes());
    payload.extend_from_slice(mesh.texture.as_bytes());
    payload.extend_from_slice(&mesh.color.to_be_bytes());
    for coordinate in mesh.origin {
        payload.extend_from_slice(&coordinate.to_be_bytes());
    }
    payload.extend_from_slice(&u16::try_from(mesh.quads.len()).ok()?.to_be_bytes());
    for (index, quad) in mesh.quads.iter().enumerate() {
        for coordinate in quad.vertices.iter().flatten() {
            payload.extend_from_slice(&coordinate.to_be_bytes());
        }
        if let Some(sample) = mesh.samples.get(index) {
            for coordinate in sample {
                payload.extend_from_slice(&coordinate.to_be_bytes());
            }
        }
    }
    Some(payload)
}

unsafe extern "C" fn show(
    raw: WorldRef,
    player: i32,
    key: Str,
    texture: Str,
    origin: abi::Vec3,
    color: u32,
    ttl: u8,
    first_person_only: bool,
    quads: *const PrivateMeshQuad,
    count: usize,
) -> bool {
    // SAFETY: forwarded unchanged from the v1 caller.
    unsafe {
        send(
            raw,
            player,
            key,
            texture,
            origin,
            color,
            ttl,
            1,
            u8::from(first_person_only),
            quads,
            std::ptr::null(),
            count,
        )
    }
}

unsafe extern "C" fn show_v2(
    raw: WorldRef,
    player: i32,
    key: Str,
    texture: Str,
    origin: abi::Vec3,
    color: u32,
    ttl: u8,
    flags: u8,
    quads: *const PrivateMeshQuad,
    count: usize,
) -> bool {
    // SAFETY: forwarded unchanged from the v2 caller.
    unsafe {
        send(
            raw,
            player,
            key,
            texture,
            origin,
            color,
            ttl,
            2,
            flags,
            quads,
            std::ptr::null(),
            count,
        )
    }
}

unsafe extern "C" fn show_v3(
    raw: WorldRef,
    player: i32,
    key: Str,
    texture: Str,
    origin: abi::Vec3,
    color: u32,
    ttl: u8,
    flags: u8,
    quads: *const PrivateMeshQuad,
    samples: *const [f64; 3],
    count: usize,
) -> bool {
    // SAFETY: forwarded unchanged from the v3 caller.
    unsafe {
        send(
            raw,
            player,
            key,
            texture,
            origin,
            color,
            ttl,
            3,
            flags | abi::PRIVATE_MESH_WORLD_LIGHT,
            quads,
            samples,
            count,
        )
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "shared private mesh ABI arguments"
)]
unsafe fn send(
    raw: WorldRef,
    player: i32,
    key: Str,
    texture: Str,
    origin: abi::Vec3,
    color: u32,
    ttl: u8,
    version: u8,
    flags: u8,
    quads: *const PrivateMeshQuad,
    samples: *const [f64; 3],
    count: usize,
) -> bool {
    if count > MAX_QUADS
        || (count != 0 && (quads.is_null() || (version == 3 && samples.is_null())))
        || key.len > 256
        || texture.len > 256
    {
        return false;
    }
    // SAFETY: the world and argument buffers are borrowed for this call.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let Some(player) = world.get_player_by_id(player) else {
        return false;
    };
    if ttl != 0 {
        let pos = player.position();
        if !origin.0.iter().all(|v| v.is_finite())
            || (origin.0[0] - pos.x).powi(2)
                + (origin.0[1] - pos.y).powi(2)
                + (origin.0[2] - pos.z).powi(2)
                > 256.0f64.powi(2)
        {
            return false;
        }
    }
    let quads = if count == 0 {
        &[]
    } else {
        // SAFETY: the ABI caller lends count readable quads; nonzero count requires a pointer.
        unsafe { std::slice::from_raw_parts(quads, count) }
    };
    let samples = if version == 3 && count != 0 {
        // SAFETY: the v3 caller lends exactly count sample positions, checked non-null above.
        unsafe { std::slice::from_raw_parts(samples, count) }
    } else {
        &[]
    };
    // SAFETY: string lengths were bounded and the ABI caller lends the bytes.
    let (key, texture) = unsafe { (key.str(), texture.str()) };
    let Some(payload) = encode(&Mesh {
        key,
        dimension: world.dimension.minecraft_name,
        texture,
        origin: origin.0,
        color,
        ttl,
        version,
        flags,
        quads,
        samples,
    }) else {
        return false;
    };
    let tick = world.get_world_age();
    if should_send(player.entity_id(), key, ttl, tick, &payload) {
        player.try_send_client_packet(&CCustomPayload::new("moddedmc:private_mesh", &payload));
    }
    true
}

struct SentMesh {
    hash: u64,
    len: usize,
    tick: i64,
}

type SentMeshes = HashMap<(i32, Box<str>), SentMesh>;
static SENT: LazyLock<Mutex<SentMeshes>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn should_send(player_id: i32, key: &str, ttl: u8, tick: i64, payload: &[u8]) -> bool {
    let mut sent = crate::lock(&SENT);
    if ttl == 0 {
        sent.retain(|(pid, k), _| !(*pid == player_id && &**k == key));
        if sent.capacity() > 64 && sent.len().saturating_mul(4) < sent.capacity() {
            sent.shrink_to_fit();
        }
        return true;
    }
    if ttl < 4 {
        return true;
    }
    let len = payload.len();
    let hash = fnv1a_64(payload);
    let refresh = i64::from(ttl / 2);
    if let Some(entry) = sent
        .iter_mut()
        .find(|((pid, k), _)| *pid == player_id && &**k == key)
        .map(|(_, v)| v)
    {
        if entry.hash == hash
            && entry.len == len
            && tick >= entry.tick
            && tick - entry.tick < refresh
        {
            return false;
        }
        entry.hash = hash;
        entry.len = len;
        entry.tick = tick;
        return true;
    }
    if sent.len() >= 1024 {
        sent.retain(|_, v| tick >= v.tick && tick - v.tick <= i64::from(MAX_TTL));
    }
    sent.insert((player_id, key.into()), SentMesh { hash, len, tick });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_bounded_geometry_and_clear() -> Result<(), &'static str> {
        let quad = PrivateMeshQuad {
            vertices: [
                [0., 0., 0., 0., 0.],
                [1., 0., 0., 1., 0.],
                [1., 1., 0., 1., 1.],
                [0., 1., 0., 0., 1.],
            ],
        };
        let mut mesh = Mesh {
            key: "test:preview",
            dimension: "minecraft:overworld",
            texture: "test:textures/wire.png",
            origin: [10., 20., 30.],
            color: 0xffaabbcc,
            ttl: 3,
            version: 1,
            flags: abi::PRIVATE_MESH_FIRST_PERSON,
            quads: &[quad],
            samples: &[],
        };
        let packet = encode(&mesh).ok_or("valid mesh rejected")?;
        assert_eq!(
            &packet[..37],
            b"\x01\x00\x0ctest:preview\x00\x13minecraft:overworld\x03"
        );
        assert_eq!(
            packet.len(),
            1 + 2 + 12 + 2 + 19 + 1 + 1 + 2 + 22 + 4 + 24 + 2 + 80
        );
        mesh.version = 2;
        mesh.flags = abi::PRIVATE_MESH_WORLD_LIGHT | abi::PRIVATE_MESH_STRIP_LIGHT;
        let v2 = encode(&mesh).ok_or("valid v2 mesh rejected")?;
        assert_eq!(v2[0], 2);
        assert_eq!(v2[37], 10);
        assert_eq!(v2.len(), packet.len());
        mesh.flags = abi::PRIVATE_MESH_STRIP_LIGHT;
        assert!(encode(&mesh).is_none());
        mesh.version = 3;
        mesh.flags = abi::PRIVATE_MESH_WORLD_LIGHT;
        assert!(encode(&mesh).is_none());
        mesh.samples = &[[0.5, 0.25, -0.5]];
        let sampled = encode(&mesh).ok_or("valid sampled mesh rejected")?;
        assert_eq!(sampled[0], 3);
        assert_eq!(
            &sampled[v2.len()..],
            &[0.5f64, 0.25, -0.5].map(f64::to_be_bytes).concat()
        );
        mesh.samples = &[[f64::NAN, 0., 0.]];
        assert!(encode(&mesh).is_none());
        mesh.version = 1;
        mesh.samples = &[];
        mesh.flags = abi::PRIVATE_MESH_FIRST_PERSON;
        let invalid = PrivateMeshQuad {
            vertices: [[0.; 5]; 4],
        };
        assert!(!valid_quad(&invalid));
        let mut invalid = quad;
        invalid.vertices[0][0] = f32::NAN;
        assert!(!valid_quad(&invalid));
        mesh.ttl = 41;
        assert!(encode(&mesh).is_none());
        mesh.ttl = 0;
        assert!(encode(&mesh).is_none());
        mesh.quads = &[];
        assert_eq!(
            encode(&mesh).ok_or("valid clear rejected")?,
            b"\x01\x00\x0ctest:preview\x00\x13minecraft:overworld\x00"
        );
        mesh.key = "test:../escape";
        assert!(encode(&mesh).is_none());
        Ok(())
    }
}
