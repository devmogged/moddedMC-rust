//! Bounded viewer-private placement presentation leases.

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_protocol::java::client::play::CCustomPayload;
use uuid::Uuid;

const MAX_TTL: u8 = 40;
const MAX_KEY: usize = 256;
const MAX_TEXTURE: usize = 256;
const MAX_TARGET_DISTANCE_SQUARED: f64 = 256.0 * 256.0;

#[derive(Hash, PartialEq, Eq)]
struct LeaseKey {
    player: Uuid,
    key: Box<str>,
    dimension: &'static str,
}

struct LeaseState {
    hash: u64,
    next_refresh_tick: i64,
    expires_at_tick: i64,
}

static LEASES: LazyLock<Mutex<HashMap<LeaseKey, LeaseState>>> = LazyLock::new(Mutex::default);

pub static TABLE: abi::PlacementPresentationV1 = abi::PlacementPresentationV1 {
    size: size_of::<abi::PlacementPresentationV1>(),
    show,
};

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_KEY && id.contains(':') && crate::content_pack::valid_model(id)
}

#[allow(clippy::case_sensitive_file_extension_comparisons)] // Minecraft resource locations are case-sensitive.
fn valid_texture_path(path: &str) -> bool {
    path.starts_with("textures/") && path.ends_with(".png")
}

fn state_hash(
    target: [f64; 3],
    valid: bool,
    cue: u8,
    texture: &str,
    opacity: f32,
    pulse: bool,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for v in target {
        v.to_bits().hash(&mut hasher);
    }
    valid.hash(&mut hasher);
    cue.hash(&mut hasher);
    texture.hash(&mut hasher);
    opacity.to_bits().hash(&mut hasher);
    pulse.hash(&mut hasher);
    hasher.finish()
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
        let mut bytes = Vec::with_capacity(6 + key.len() + dimension.len());
        bytes.push(1);
        bytes.extend_from_slice(&(key.len() as u16).to_be_bytes());
        bytes.extend_from_slice(key.as_bytes());
        bytes.extend_from_slice(&(dimension.len() as u16).to_be_bytes());
        bytes.extend_from_slice(dimension.as_bytes());
        bytes.push(0);
        return Some(bytes);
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
                .is_some_and(|(_, path)| valid_texture_path(path))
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
    // SAFETY: ABI string pointers are borrowed for this call and their lengths were bounded above.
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
    let dimension = world.dimension.minecraft_name;
    let now = world.get_world_age();
    let player_uuid = player.gameprofile.id;
    let hash = if ttl == 0 {
        0
    } else {
        state_hash(target.0, valid, cue, texture, opacity, pulse)
    };
    if ttl > 0 {
        let ttl_ticks = i64::from(ttl);
        let expires = now + ttl_ticks;
        let leases = crate::lock(&LEASES);
        if let Some(existing) = leases.iter().find_map(|(k, v)| {
            (k.player == player_uuid && k.dimension == dimension && k.key.as_ref() == key)
                .then_some(v)
        }) && existing.hash == hash
            && now < existing.next_refresh_tick
            && expires <= existing.expires_at_tick
        {
            return true;
        }
    }

    let Some(payload) = encode(
        key, dimension, target.0, ttl, valid, cue, texture, opacity, pulse,
    ) else {
        return false;
    };

    {
        let mut leases = crate::lock(&LEASES);
        if ttl == 0 {
            leases.retain(|k, _| {
                !(k.player == player_uuid && k.dimension == dimension && k.key.as_ref() == key)
            });
        } else {
            let ttl_ticks = i64::from(ttl);
            let next_refresh_tick = now + (ttl_ticks / 2).max(1);
            let expires_at_tick = now + ttl_ticks;
            if let Some((_, existing)) = leases.iter_mut().find(|(k, _)| {
                k.player == player_uuid && k.dimension == dimension && k.key.as_ref() == key
            }) {
                existing.hash = hash;
                existing.next_refresh_tick = next_refresh_tick;
                existing.expires_at_tick = expires_at_tick;
            } else {
                if leases.len() >= 256 {
                    leases.retain(|_, v| v.expires_at_tick >= now);
                }
                leases.insert(
                    LeaseKey {
                        player: player_uuid,
                        key: key.into(),
                        dimension,
                    },
                    LeaseState {
                        hash,
                        next_refresh_tick,
                        expires_at_tick,
                    },
                );
            }
        }
    }

    player.try_send_client_packet(&CCustomPayload::new(
        "moddedmc:placement_presentation",
        &payload,
    ));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(target: [f64; 3], ttl: u8, cue: u8, texture: &str, opacity: f32) -> Option<Vec<u8>> {
        encode(
            "test:ghost",
            "minecraft:overworld",
            target,
            ttl,
            true,
            cue,
            texture,
            opacity,
            true,
        )
    }

    #[test]
    fn encodes_refresh_and_periodic_flag() {
        let encoded = update([1.0, 2.0, 3.0], 4, 2, "test:textures/placement.png", 0.75);
        assert!(encoded.is_some());
        let encoded = encoded.unwrap_or_default();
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
    }

    #[test]
    fn encodes_clear_without_live_fields() {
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
        );
        assert!(clear.is_some());
        let clear = clear.unwrap_or_default();
        assert_eq!(clear.last(), Some(&0));
        assert_eq!(
            clear.len(),
            1 + 2 + "test:ghost".len() + 2 + "minecraft:overworld".len() + 1
        );
    }

    #[test]
    fn rejects_invalid_targets_ttl_opacity_and_cue() {
        assert!(update([f64::NAN, 0.0, 0.0], 1, 0, "", 0.75).is_none());
        assert!(update([0.0; 3], 41, 0, "", 0.75).is_none());
        assert!(update([0.0; 3], 1, 0, "", 1.5).is_none());
        assert!(update([0.0; 3], 1, 0, "", f32::NAN).is_none());
        assert!(update([0.0; 3], 1, 3, "", 0.75).is_none());
    }

    #[test]
    fn rejects_texture_cue_without_a_textures_png_path() {
        assert!(update([0.0; 3], 1, 2, "test:foo.png", 0.75).is_none());
        assert!(update([0.0; 3], 1, 2, "test:textures/placement.jpg", 0.75).is_none());
        assert!(valid_texture_path("textures/placement.png"));
        assert!(!valid_texture_path("textures/placement.PNG"));
    }
}
