use moddedmc_api::abi::{self, PlayerRef};
use pumpkin_core::entity::player::Player;
use pumpkin_protocol::java::client::play::CCustomPayload;

pub static TABLE: abi::ClientPresentationV1 = abi::ClientPresentationV1 {
    size: size_of::<abi::ClientPresentationV1>(),
    set_fov,
    set_mob_overlay: crate::mob_presentation::set_overlay,
    update_moving_audio: crate::effects::update_entity_audio,
    set_mount_hint,
};

fn fov_payload(entity: i32, scale: f32, ticks: u16) -> Option<[u8; 11]> {
    if !(0.05..=4.0).contains(&scale) || ticks > 1200 {
        return None;
    }
    let mut bytes = [1; 11];
    bytes[1..5].copy_from_slice(&entity.to_be_bytes());
    bytes[5..9].copy_from_slice(&scale.to_be_bytes());
    bytes[9..].copy_from_slice(&ticks.to_be_bytes());
    Some(bytes)
}

unsafe extern "C" fn set_fov(player: PlayerRef, scale: f32, ticks: u16) -> bool {
    // SAFETY: the player handle is borrowed for this synchronous call.
    let Some(player) = (unsafe { player.0.cast::<Player>().as_ref() }) else {
        return false;
    };
    let Some(payload) = fov_payload(player.entity_id(), scale, ticks) else {
        return false;
    };
    if player.as_java().is_none() {
        return false;
    }
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:local_fov", &payload));
    true
}

fn mount_hint_payload(mount: i32, ticks: u16, text: &str) -> Option<Vec<u8>> {
    if mount < 0 || ticks > 300 || text.len() > 128 || text.chars().any(char::is_control) {
        return None;
    }
    let mut bytes = Vec::with_capacity(7 + text.len());
    bytes.push(1);
    bytes.extend_from_slice(&mount.to_be_bytes());
    bytes.extend_from_slice(&ticks.to_be_bytes());
    bytes.extend_from_slice(text.as_bytes());
    Some(bytes)
}

unsafe extern "C" fn set_mount_hint(
    player: PlayerRef,
    mount: i32,
    ticks: u16,
    text: abi::Str,
) -> bool {
    // SAFETY: the caller borrows the player and text during this call.
    let (Some(player), Ok(text)) = (
        unsafe { player.0.cast::<Player>().as_ref() },
        std::str::from_utf8(unsafe { text.bytes() }),
    ) else {
        return false;
    };
    let Some(bytes) = mount_hint_payload(mount, ticks, text) else {
        return false;
    };
    if player.as_java().is_none() {
        return false;
    }
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:mount_hint", &bytes));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_hint_is_bounded_plain_utf8() {
        assert_eq!(
            mount_hint_payload(12, 8, "Ready"),
            Some(b"\x01\x00\x00\x00\x0c\x00\x08Ready".to_vec())
        );
        assert!(mount_hint_payload(12, 301, "").is_none());
        assert!(mount_hint_payload(12, 8, "Control\nReady").is_none());
        assert!(mount_hint_payload(12, 8, &"x".repeat(129)).is_none());
    }

    #[test]
    fn fov_lease_matches_wire_contract() {
        assert_eq!(
            fov_payload(12, 0.25, 40),
            Some([1, 0, 0, 0, 12, 62, 128, 0, 0, 0, 40]),
        );
        assert!(fov_payload(12, f32::NAN, 0).is_none());
        assert!(fov_payload(12, 1.0, 1201).is_none());
    }
}
