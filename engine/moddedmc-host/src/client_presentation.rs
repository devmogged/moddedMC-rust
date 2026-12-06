use moddedmc_api::abi::{self, PlayerRef};
use pumpkin_core::entity::player::Player;
use pumpkin_protocol::java::client::play::CCustomPayload;

pub static TABLE: abi::ClientPresentationV1 = abi::ClientPresentationV1 {
    size: size_of::<abi::ClientPresentationV1>(),
    set_fov,
    set_mob_overlay: crate::mob_presentation::set_overlay,
    update_moving_audio: crate::effects::update_entity_audio,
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

#[cfg(test)]
mod tests {
    use super::*;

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
