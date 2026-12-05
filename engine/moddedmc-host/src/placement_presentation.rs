//! Bounded viewer-private placement presentation leases.

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_protocol::java::client::play::CCustomPayload;

const MAX_TTL: u8 = 40;
const MAX_KEY: usize = 256;
const MAX_TEXTURE: usize = 256;
const MAX_TARGET_DISTANCE_SQUARED: f64 = 256.0 * 256.0;

pub static TABLE: abi::PlacementPresentationV1 = abi::PlacementPresentationV1 {
    size: size_of::<abi::PlacementPresentationV1>(),
    show,
};

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_KEY && id.contains(':') && crate::content_pack::valid_model(id)
}

#[allow(clippy::too_many_arguments)] // Mirrors the wire payload fields in protocol order.
fn encode(
    key: &str,
    dimension: &str,
    target: [f64; 3],
    ttl: u8,
    valid: bool,
    cue: u8,
    texture: &str,
    opacity: f32,
    pulse: bool,
) -> Option<Vec<u8>> {
    if !valid_id(key) || !valid_id(dimension) || ttl > MAX_TTL || cue > 2 {
        return None;
    }
    if ttl == 0 {
        return Some(
            [
                vec![1],
                (key.len() as u16).to_be_bytes().to_vec(),
                key.as_bytes().to_vec(),
                (dimension.len() as u16).to_be_bytes().to_vec(),
                dimension.as_bytes().to_vec(),
                vec![0],
            ]
            .concat(),
        );
    }
    if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
        return None;
    }
    if !target
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 30_000_000.0)
    {
        return None;
    }
    if cue == 2 {
        if texture.len() > MAX_TEXTURE
            || !valid_id(texture)
            || !texture
                .split_once(':')
                .is_some_and(|(_, path)| path.starts_with("textures/") && path.ends_with(".png"))
        {
            return None;
        }
    } else if !texture.is_empty() {
        return None;
    }
    let mut payload = Vec::with_capacity(32 + key.len() + dimension.len() + texture.len());
    payload.push(1);
    payload.extend_from_slice(&(key.len() as u16).to_be_bytes());
    payload.extend_from_slice(key.as_bytes());
    payload.extend_from_slice(&(dimension.len() as u16).to_be_bytes());
    payload.extend_from_slice(dimension.as_bytes());
    payload.extend_from_slice(&[ttl, u8::from(valid), cue]);
    payload.extend_from_slice(&opacity.to_be_bytes());
    payload.push(u8::from(pulse));
    if cue == 2 {
        payload.extend_from_slice(&(texture.len() as u16).to_be_bytes());
        payload.extend_from_slice(texture.as_bytes());
    }
    for value in target {
        payload.extend_from_slice(&value.to_be_bytes());
    }
    Some(payload)
}

#[allow(clippy::too_many_arguments)] // Stable C ABI callback; field order is part of v1.
unsafe extern "C" fn show(
    raw: WorldRef,
    player_id: i32,
    key: Str,
    target: abi::Vec3,
    ttl: u8,
    valid: bool,
    cue: u8,
    texture: Str,
    opacity: f32,
    pulse: bool,
) -> bool {
    if key.len > MAX_KEY || texture.len > MAX_TEXTURE {
        return false;
    }
    // SAFETY: the world and strings are borrowed for this call.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let Some(player) = world.get_player_by_id(player_id) else {
        return false;
    };
    let (key, texture) = unsafe { (key.str(), texture.str()) };
    if ttl != 0 {
        let pos = player.position();
        if (target.0[0] - pos.x).powi(2)
            + (target.0[1] - pos.y).powi(2)
            + (target.0[2] - pos.z).powi(2)
            > MAX_TARGET_DISTANCE_SQUARED
        {
            return false;
        }
    }
    let Some(payload) = encode(
        key,
        world.dimension.minecraft_name,
        target.0,
        ttl,
        valid,
        cue,
        texture,
        opacity,
        pulse,
    ) else {
        return false;
    };
    player.try_send_client_packet(&CCustomPayload::new(
        "moddedmc:placement_presentation",
        &payload,
    ));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_refresh_and_clear_and_rejects_invalid_contracts() {
        let encoded = encode(
            "test:ghost",
            "minecraft:overworld",
            [1.0, 2.0, 3.0],
            4,
            true,
            2,
            "test:textures/placement.png",
            0.75,
            true,
        )
        .expect("valid placement update");
        assert_eq!(encoded[0], 1);
        let pulse_offset = 1 + 2 + "test:ghost".len() + 2 + "minecraft:overworld".len() + 3 + 4;
        assert_eq!(encoded[pulse_offset], 1);
        assert_eq!(
            encoded[encoded.len() - 24..],
            [
                0x3f, 0xf0, 0, 0, 0, 0, 0, 0, 0x40, 0, 0, 0, 0, 0, 0, 0, 0x40, 0x08, 0, 0, 0, 0, 0,
                0,
            ]
        );
        let clear = encode(
            "test:ghost",
            "minecraft:overworld",
            [0.0; 3],
            0,
            false,
            0,
            "",
            0.0,
            false,
        )
        .expect("clear packet");
        assert_eq!(clear.last(), Some(&0));
        assert!(
            encode(
                "test:ghost",
                "minecraft:overworld",
                [f64::NAN, 0.0, 0.0],
                1,
                true,
                0,
                "",
                1.5,
                true
            )
            .is_none()
        );
        assert!(
            encode(
                "test:ghost",
                "minecraft:overworld",
                [0.0; 3],
                41,
                true,
                0,
                "",
                0.75,
                true
            )
            .is_none()
        );
        assert!(
            encode(
                "test:ghost",
                "minecraft:overworld",
                [0.0; 3],
                1,
                true,
                2,
                "test:foo.png",
                0.75,
                true
            )
            .is_none()
        );
        assert!(
            encode(
                "test:ghost",
                "minecraft:overworld",
                [0.0; 3],
                1,
                true,
                0,
                "",
                f32::NAN,
                true
            )
            .is_none()
        );
        assert!(
            encode(
                "test:ghost",
                "minecraft:overworld",
                [0.0; 3],
                1,
                true,
                3,
                "",
                0.75,
                true
            )
            .is_none()
        );
    }
}
