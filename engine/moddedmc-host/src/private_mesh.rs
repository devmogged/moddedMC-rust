//! Viewer-only leased presentation; no tracked or saved world entity.

use moddedmc_api::abi::{self, PrivateMeshQuad, Str, WorldRef};
use pumpkin_protocol::java::client::play::CCustomPayload;

const MAX_QUADS: usize = 128;
const MAX_TTL: u8 = 40;
const MAX_LOCAL: f32 = 256.0;

pub static TABLE: abi::PrivateMeshV1 = abi::PrivateMeshV1 {
    size: size_of::<abi::PrivateMeshV1>(),
    show,
};

fn valid_id(id: &str) -> bool {
    id.len() <= 256 && id.contains(':') && crate::content_pack::valid_model(id)
}

fn valid_quad(quad: &PrivateMeshQuad) -> bool {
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
    first_person_only: bool,
    quads: &'a [PrivateMeshQuad],
}

#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Minecraft resource identifiers are lowercase"
)]
fn encode(mesh: &Mesh<'_>) -> Option<Vec<u8>> {
    if !valid_id(mesh.key)
        || !valid_id(mesh.dimension)
        || mesh.ttl > MAX_TTL
        || mesh.quads.len() > MAX_QUADS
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
    let mut payload = Vec::with_capacity(810 + mesh.quads.len() * 80);
    payload.push(1); // format version
    payload.extend_from_slice(&u16::try_from(mesh.key.len()).ok()?.to_be_bytes());
    payload.extend_from_slice(mesh.key.as_bytes());
    payload.extend_from_slice(&u16::try_from(mesh.dimension.len()).ok()?.to_be_bytes());
    payload.extend_from_slice(mesh.dimension.as_bytes());
    payload.push(mesh.ttl);
    if mesh.ttl == 0 {
        return Some(payload);
    }
    payload.push(u8::from(mesh.first_person_only));
    payload.extend_from_slice(&u16::try_from(mesh.texture.len()).ok()?.to_be_bytes());
    payload.extend_from_slice(mesh.texture.as_bytes());
    payload.extend_from_slice(&mesh.color.to_be_bytes());
    for coordinate in mesh.origin {
        payload.extend_from_slice(&coordinate.to_be_bytes());
    }
    payload.extend_from_slice(&u16::try_from(mesh.quads.len()).ok()?.to_be_bytes());
    for quad in mesh.quads {
        for coordinate in quad.vertices.iter().flatten() {
            payload.extend_from_slice(&coordinate.to_be_bytes());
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
    if count > MAX_QUADS || (count != 0 && quads.is_null()) || key.len > 256 || texture.len > 256 {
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
    // SAFETY: string lengths were bounded and the ABI caller lends the bytes.
    let (key, texture) = unsafe { (key.str(), texture.str()) };
    let Some(payload) = encode(&Mesh {
        key,
        dimension: world.dimension.minecraft_name,
        texture,
        origin: origin.0,
        color,
        ttl,
        first_person_only,
        quads,
    }) else {
        return false;
    };
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:private_mesh", &payload));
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
            first_person_only: true,
            quads: &[quad],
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
