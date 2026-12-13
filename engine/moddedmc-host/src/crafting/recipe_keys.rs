//! Optional name index for the recipe displays already sent to Java players.
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use pumpkin_core::{
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        player::{player_custom_payload::PlayerCustomPayloadEvent, player_leave::PlayerLeaveEvent},
    },
    server::Server,
};
use pumpkin_data::recipes::RECIPES_COOKING;
use pumpkin_inventory::crafting::recipe_provider::RecipeProvider;
use pumpkin_protocol::codec::recipe::DynamicRecipe;
use pumpkin_protocol::java::client::play::{
    CCustomPayload, dynamic_recipe_displays, vanilla_crafting_displays,
};

const CHANNEL: &str = "moddedmc:recipe_keys";
const VERSION: u8 = 1;
const FIRST: u8 = 1;
const LAST: u8 = 2;
const UNCHANGED: u8 = 4;
// A complete, empty index retires stale entries and finishes one client request.
const EMPTY: [u8; 6] = [VERSION, FIRST | LAST, 0, 0, 0, 0];
const PAGE_BYTES: usize = 256 * 1024;
const MAX_KEYS: usize = 65_536;
const MAX_KEY_BYTES: usize = 512;

#[derive(Default)]
struct Index {
    revision: Option<u64>,
    pages: Arc<[Vec<u8>]>,
    sent: HashSet<i32>,
}

#[derive(Default)]
struct Requests(Mutex<Index>);

pub fn attach(server: &Server) {
    let requests = Arc::new(Requests::default());
    server
        .plugin_manager
        .register_blocking::<PlayerCustomPayloadEvent, _>(
            requests.clone(),
            EventPriority::Normal,
            None,
        );
    server
        .plugin_manager
        .register_blocking::<PlayerLeaveEvent, _>(requests, EventPriority::Normal, None);
}

fn encode<'a>(first: u32, keys: impl Iterator<Item = Option<&'a str>>) -> Option<Vec<Vec<u8>>> {
    // Each page starts with its absolute display index. A zero length reserves
    // an anonymous entry without shifting any following recipe's identity.
    let header = |start: u32| {
        let mut page = vec![VERSION, 0];
        page.extend_from_slice(&start.to_be_bytes());
        page
    };
    let mut page = header(first);
    page[1] = FIRST;
    let mut pages = Vec::new();
    for (index, key) in keys.enumerate() {
        if index >= MAX_KEYS {
            return None;
        }
        let key = key
            .filter(|s| s.len() <= MAX_KEY_BYTES)
            .unwrap_or_default()
            .as_bytes();
        if page.len() + 2 + key.len() > PAGE_BYTES {
            pages.push(page);
            page = header(first.checked_add(u32::try_from(index).ok()?)?);
        }
        page.extend_from_slice(&u16::try_from(key.len()).ok()?.to_be_bytes());
        page.extend_from_slice(key);
    }
    page[1] |= LAST;
    pages.push(page);
    Some(pages)
}

impl Requests {
    fn pages(&self, server: &Server, player: i32) -> Option<Arc<[Vec<u8>]>> {
        let mut index = crate::lock(&self.0);
        let recipes = server.recipe_manager.as_ref();
        let revision = recipes.recipe_revision()?;
        if index.revision != Some(revision) {
            let dynamic = recipes.get_dynamic_recipes();
            let first =
                u32::try_from(vanilla_crafting_displays().count() + RECIPES_COOKING.len()).ok()?;
            let keys = dynamic_recipe_displays(&dynamic).map(DynamicRecipe::recipe_id);
            // Cache oversize rejections too, so every station refresh doesn't
            // try to rebuild a pack that cannot fit in the index.
            let pages = encode(first, keys).unwrap_or_else(|| vec![EMPTY.to_vec()]);
            if recipes.recipe_revision() != Some(revision) {
                return None;
            }
            index.pages = pages.into();
            index.revision = Some(revision);
            index.sent.clear();
        }
        // JEI also restarts for targeted station refreshes. Confirm that its
        // existing index still applies without resending the whole pack.
        Some(if index.sent.insert(player) {
            Arc::clone(&index.pages)
        } else {
            Arc::from([vec![VERSION, UNCHANGED]])
        })
    }
}

impl EventRwHandler<PlayerCustomPayloadEvent> for Requests {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut PlayerCustomPayloadEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.channel != CHANNEL || event.data.as_ref() != [VERSION] {
                return;
            }
            let player = event.player.entity_id();
            if server.advanced_config.recipe.send_recipes
                && let Some(pages) = self.pages(server, player)
            {
                for page in pages.iter() {
                    event
                        .player
                        .try_send_client_packet(&CCustomPayload::new(CHANNEL, page));
                }
            } else {
                crate::lock(&self.0).sent.remove(&player);
                event
                    .player
                    .try_send_client_packet(&CCustomPayload::new(CHANNEL, &EMPTY));
            }
        })
    }
}

impl EventRwHandler<PlayerLeaveEvent> for Requests {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut PlayerLeaveEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            crate::lock(&self.0).sent.remove(&event.player.entity_id());
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipe_key_pages_keep_absolute_positions_and_anonymous_entries() -> Result<(), &'static str>
    {
        let key = "a".repeat(MAX_KEY_BYTES);
        let oversized = "b".repeat(MAX_KEY_BYTES + 1);
        let per_page = (PAGE_BYTES - 6) / (2 + MAX_KEY_BYTES);
        let keys = std::iter::repeat_n(Some(key.as_str()), per_page).chain([
            Some(key.as_str()),
            None,
            Some(oversized.as_str()),
            Some("p:x"),
        ]);
        let pages = encode(42, keys).ok_or("pages")?;
        assert_eq!(pages.len(), 2);
        assert!(pages.iter().all(|p| p.len() <= PAGE_BYTES));
        assert_eq!(&pages[0][..6], &[1, 1, 0, 0, 0, 42]);
        assert_eq!(&pages[1][..2], &[1, 2]);
        assert_eq!(
            &pages[1][2..6],
            &u32::try_from(42 + per_page)
                .map_err(|_| "start")?
                .to_be_bytes()
        );
        assert_eq!(&pages[1][8 + MAX_KEY_BYTES..], b"\0\0\0\0\0\x03p:x");
        assert!(encode(42, std::iter::repeat_n(None, MAX_KEYS + 1)).is_none());
        assert_eq!(encode(0, std::iter::empty()), Some(vec![EMPTY.to_vec()]));
        Ok(())
    }
}
