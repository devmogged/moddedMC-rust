//! Project logical item tag membership to clients without aliasing native item carriers.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock},
};

use pumpkin_core::{entity::player::Player, server::Server};
use pumpkin_protocol::java::client::play::CCustomPayload;

const CHANNEL: &str = "moddedmc:display_visibility_tags";
const MAX_BYTES: usize = 1024 * 1024;
static TAGS: OnceLock<BTreeSet<String>> = OnceLock::new();
static LAST: Mutex<Option<Vec<u8>>> = Mutex::new(None);

pub fn register_tags<'a>(rules: impl Iterator<Item = &'a String>) {
    let _ = TAGS.set(
        rules
            .filter_map(|rule| rule.strip_prefix('#').map(str::to_owned))
            .collect(),
    );
}

fn projection(server: &Server) -> Option<Vec<u8>> {
    let tags = TAGS.get().filter(|tags| !tags.is_empty())?;
    let members: BTreeMap<_, _> = tags
        .iter()
        .map(|tag| {
            (
                tag,
                crate::tags::resolve_with_manager(&server.datapack_manager, "item", tag)
                    .unwrap_or_default(),
            )
        })
        .collect();
    let bytes = serde_json::to_vec(&members).ok()?;
    // An oversized projection fails closed rather than keeping stale memberships.
    Some(if bytes.len() <= MAX_BYTES {
        bytes
    } else {
        b"{}".to_vec()
    })
}

pub fn join(server: &Server, player: &Player) {
    if let Some(bytes) = projection(server) {
        player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
    }
}

pub fn project(server: &Server, tick: u64) {
    if !tick.is_multiple_of(20) {
        return;
    }
    let Some(bytes) = projection(server) else {
        return;
    };
    let mut last = crate::lock(&LAST);
    if last.as_ref() == Some(&bytes) {
        return;
    }
    for world in server.worlds.load().iter() {
        for player in world.players.load().iter() {
            player.try_send_client_packet(&CCustomPayload::new(CHANNEL, &bytes));
        }
    }
    *last = Some(bytes);
}
