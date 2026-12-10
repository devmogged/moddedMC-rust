use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{LazyLock, Mutex},
};

use moddedmc_api::abi::{self, PlayerRef};
use pumpkin_core::entity::player::Player;
use pumpkin_protocol::java::client::play::CCustomPayload;
use uuid::Uuid;

#[derive(Hash, PartialEq, Eq, Clone, Copy)]
enum ChannelKind {
    Fov,
    MountHint,
    MountChoices,
}

struct LeaseState {
    hash: u64,
    next_refresh_tick: i64,
    expires_at_tick: i64,
}

static LEASES: LazyLock<Mutex<HashMap<(Uuid, ChannelKind), LeaseState>>> =
    LazyLock::new(Mutex::default);

fn should_skip_lease(player: &Player, kind: ChannelKind, ticks: u16, hash: u64) -> bool {
    if ticks == 0 {
        return false;
    }
    let now = player.world().get_world_age();
    let expires = now + i64::from(ticks);
    crate::lock(&LEASES)
        .get(&(player.gameprofile.id, kind))
        .is_some_and(|state| {
            state.hash == hash && now < state.next_refresh_tick && expires <= state.expires_at_tick
        })
}

fn record_lease(player: &Player, kind: ChannelKind, ticks: u16, hash: u64) {
    let key = (player.gameprofile.id, kind);
    let mut leases = crate::lock(&LEASES);
    if ticks == 0 {
        leases.remove(&key);
        return;
    }
    let now = player.world().get_world_age();
    let ttl = i64::from(ticks);
    if leases.len() >= 256 && !leases.contains_key(&key) {
        leases.retain(|_, v| v.expires_at_tick >= now);
    }
    leases.insert(
        key,
        LeaseState {
            hash,
            next_refresh_tick: now + (ttl / 2).max(1),
            expires_at_tick: now + ttl,
        },
    );
}

pub static TABLE: abi::ClientPresentationV1 = abi::ClientPresentationV1 {
    size: size_of::<abi::ClientPresentationV1>(),
    set_fov,
    set_mob_overlay: crate::mob_presentation::set_overlay,
    update_moving_audio: crate::effects::update_entity_audio,
    set_mount_hint,
    set_mount_choices,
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
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    player.entity_id().hash(&mut hasher);
    scale.to_bits().hash(&mut hasher);
    let hash = hasher.finish();
    if should_skip_lease(player, ChannelKind::Fov, ticks, hash) {
        return true;
    }
    record_lease(player, ChannelKind::Fov, ticks, hash);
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
    if player.as_java().is_none() {
        return false;
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    mount.hash(&mut hasher);
    text.hash(&mut hasher);
    let hash = hasher.finish();
    if should_skip_lease(player, ChannelKind::MountHint, ticks, hash) {
        return mount >= 0
            && ticks <= 300
            && text.len() <= 128
            && !text.chars().any(char::is_control);
    }
    let Some(bytes) = mount_hint_payload(mount, ticks, text) else {
        return false;
    };
    record_lease(player, ChannelKind::MountHint, ticks, hash);
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:mount_hint", &bytes));
    true
}

fn valid_model(model: &str) -> bool {
    let Some((namespace, path)) = model.split_once(':') else {
        return false;
    };
    let ordinary =
        |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.');
    !namespace.is_empty()
        && !path.is_empty()
        && model.len() <= 128
        && namespace.bytes().all(ordinary)
        && path.bytes().all(|c| ordinary(c) || c == b'/')
}

fn mount_choices_payload<'a>(
    mount: i32,
    ticks: u16,
    choices: impl ExactSizeIterator<Item = (&'a str, u32, bool)>,
) -> Option<Vec<u8>> {
    if mount < 0 || ticks > 300 || choices.len() > 8 {
        return None;
    }
    let mut payload = vec![1];
    payload.extend_from_slice(&mount.to_be_bytes());
    payload.extend_from_slice(&ticks.to_be_bytes());
    payload.push(choices.len() as u8);
    let mut selected = false;
    for (model, count, choice) in choices {
        if !valid_model(model) || count > 99999 || (choice && selected) {
            return None;
        }
        selected |= choice;
        payload.push(model.len() as u8);
        payload.extend_from_slice(&count.to_be_bytes());
        payload.push(u8::from(choice));
        payload.extend_from_slice(model.as_bytes());
    }
    Some(payload)
}

unsafe extern "C" fn set_mount_choices(
    player: PlayerRef,
    mount: i32,
    ticks: u16,
    choices: *const abi::MountChoice,
    count: usize,
) -> bool {
    // SAFETY: player, bounded choices and their strings are borrowed during the call.
    let Some(player) = (unsafe { player.0.cast::<Player>().as_ref() }) else {
        return false;
    };
    if count > 8 || player.as_java().is_none() || (count != 0 && choices.is_null()) {
        return false;
    }
    let rows = if count == 0 {
        &[]
    } else {
        // SAFETY: the ABI caller supplies count initialized rows valid for this call;
        // the count is bounded and the pointer was checked above.
        unsafe { std::slice::from_raw_parts(choices, count) }
    };
    let Some(rows) = rows
        .iter()
        .map(|row| {
            // SAFETY: each row's model string is borrowed from the ABI caller for this call.
            let model = std::str::from_utf8(unsafe { row.model.bytes() }).ok()?;
            Some((model, row.count, row.selected))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    mount.hash(&mut hasher);
    rows.hash(&mut hasher);
    let hash = hasher.finish();
    if should_skip_lease(player, ChannelKind::MountChoices, ticks, hash) {
        return mount >= 0 && ticks <= 300;
    }
    let Some(payload) = mount_choices_payload(mount, ticks, rows.into_iter()) else {
        return false;
    };
    record_lease(player, ChannelKind::MountChoices, ticks, hash);
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:mount_choices", &payload));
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
    fn mount_choices_wire_is_bounded_and_has_at_most_one_selection() {
        assert_eq!(
            mount_choices_payload(12, 8, [("test:item", 7, true)].into_iter()),
            Some(b"\x01\x00\x00\x00\x0c\x00\x08\x01\x09\x00\x00\x00\x07\x01test:item".to_vec())
        );
        assert!(
            mount_choices_payload(
                12,
                8,
                [("test:item", 1, true), ("test:other", 2, true)].into_iter()
            )
            .is_none()
        );
        assert!(mount_choices_payload(12, 8, [("Invalid:model", 1, true)].into_iter()).is_none());
        assert!(mount_choices_payload(12, 8, [("test:item", 100000, true)].into_iter()).is_none());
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
