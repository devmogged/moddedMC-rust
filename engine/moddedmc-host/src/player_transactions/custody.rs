//! One-use player custody snapshots for guarded external transfers.
use super::{Image, Target, TransferEdit, direct_player_checkpoint, emit_snapshot, prepare, same};
use crate::{content, interaction, menu_checkpoint, saved_data};
use moddedmc_api::abi::{EntityRef, Sink, Str};
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    world::World,
};
use pumpkin_inventory::screen_handler::ScreenHandler;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, Weak, atomic::Ordering},
};
use uuid::Uuid;

struct Snapshot {
    token: Uuid,
    player: Weak<Player>,
    world: Weak<World>,
    screen: Weak<Mutex<dyn ScreenHandler>>,
    screen_id: u8,
    image: [u8; 32],
}

static SNAPSHOTS: LazyLock<Mutex<HashMap<Uuid, Snapshot>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn live_player(world: &World, player: &Player) -> Option<Arc<Player>> {
    if player.get_entity().is_removed()
        || !player.living_entity.is_alive()
        || !std::ptr::eq(world, player.world().as_ref())
        || interaction::has_staged_hand_use(player)
    {
        return None;
    }
    world
        .get_player_by_uuid(player.gameprofile.id)
        .filter(|live| std::ptr::eq(live.as_ref(), player))
}

pub unsafe extern "C" fn snapshot(raw: EntityRef, out: Sink) -> bool {
    // SAFETY: the player handle is borrowed for this call.
    let Some(player) = (unsafe { content::entity(raw) }).and_then(EntityBase::get_player) else {
        return false;
    };
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    let result = server
        .player_data_storage
        .with_transfer_cursor(player, |save, cursor, _| {
            let live = live_player(&world, player)?;
            let prepared = prepare(player.inventory(), &[])?;
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            if !prepared.matches_image(&image)
                || !same(cursor, &image.cursor)
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
            {
                return None;
            }
            let screen = player.current_screen_handler.try_lock().ok()?;
            let token = Uuid::new_v4();
            let entry = Snapshot {
                token,
                player: Arc::downgrade(&live),
                world: Arc::downgrade(&world),
                screen: Arc::downgrade(&screen),
                screen_id: player.screen_handler_sync_id.load(Ordering::Relaxed),
                image: menu_checkpoint::digest(&image.encode()?),
            };
            let mut snapshots = SNAPSHOTS.try_lock().ok()?;
            snapshots.retain(|_, entry| entry.player.strong_count() > 0);
            snapshots.insert(player.gameprofile.id, entry);
            Some((image, token))
        });
    let Some((image, token)) = result else {
        return false;
    };
    if !emit_snapshot(&image, &out) {
        return false;
    }
    // SAFETY: the output sink copies the token during this call.
    unsafe { (out.put)(out.ctx, 43, Str::new(token.as_bytes())) };
    true
}

pub fn with_guarded_player(
    world: &World,
    player: &Player,
    token: [u8; 16],
    operation: impl FnOnce(TransferEdit) -> Option<()>,
) -> Option<()> {
    let id = player.gameprofile.id;
    let entry = {
        let mut snapshots = SNAPSHOTS.try_lock().ok()?;
        if snapshots.get(&id)?.token.as_bytes() != &token {
            return None;
        }
        snapshots.remove(&id)?
    };
    if saved_data::external_checkpoint().is_some()
        || !entry
            .world
            .upgrade()
            .is_some_and(|original| std::ptr::eq(original.as_ref(), world))
    {
        return None;
    }
    let server = world.server.upgrade()?;
    if server.player_data_storage.save_root()? != world.level.level_folder.root_folder {
        return None;
    }
    server
        .player_data_storage
        .with_transfer_cursor(player, |save, cursor, _| {
            let _mutation = player.get_entity().try_checkpoint_mutation()?;
            let live = live_player(world, player)?;
            if !entry.player.ptr_eq(&Arc::downgrade(&live)) {
                return None;
            }
            {
                let screen = player.current_screen_handler.try_lock().ok()?;
                if !entry.screen.ptr_eq(&Arc::downgrade(&screen))
                    || entry.screen_id != player.screen_handler_sync_id.load(Ordering::Relaxed)
                {
                    return None;
                }
            }
            let prepared = prepare(player.inventory(), &[])?;
            let image = Image::from_nbt(id, &save.nbt)?;
            if !same(cursor, &image.cursor)
                || menu_checkpoint::digest(&image.encode()?) != entry.image
            {
                return None;
            }
            // The unchanged inventory still advances its revision, making the
            // custody participant a replayable checkpoint rather than a no-op.
            let (checkpoint, metadata) = direct_player_checkpoint(
                player,
                &prepared,
                save,
                &[],
                saved_data::world_save_path(world),
            )?;
            let persisted = server
                .player_data_storage
                .save_menu_preimage(&id, checkpoint.before_order, checkpoint.before_nbt)
                .ok()?;
            if Image::from_nbt(id, &persisted)?.encode()? != checkpoint.before {
                return None;
            }
            operation(TransferEdit {
                target: Target::Player(id),
                before: Some(checkpoint.before),
                after: Some(checkpoint.after),
            })?;
            player.menu_checkpoint.store(metadata);
            drop(prepared);
            Some(())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
    use pumpkin_core::{data::VanillaData, server::Server};
    use pumpkin_data::{item::Item, item_stack::ItemStack};
    use pumpkin_inventory::player::player_screen_handler::PlayerScreenHandler;
    use pumpkin_util::{GameMode, math::vector3::Vector3};

    unsafe extern "C" fn token_sink(ctx: *mut std::ffi::c_void, field: u64, bytes: Str) {
        if field == 43 {
            // SAFETY: capture provides a live token destination and a borrowed slice.
            let output = unsafe { &mut *ctx.cast::<[u8; 16]>() };
            // SAFETY: the snapshot emitter keeps its token bytes alive for this call.
            output.copy_from_slice(unsafe { bytes.bytes() });
        }
    }

    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn set_cursor(player: &Player, stack: ItemStack) {
        let screen = player.current_screen_handler.lock().unwrap().clone();
        let screen = screen.lock().unwrap();
        *screen.get_behaviour().cursor_stack.lock().unwrap() = stack;
    }

    #[tokio::test(flavor = "multi_thread")]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    #[allow(clippy::too_many_lines)]
    async fn custody_rejects_changed_slots_cursor_menu_and_reused_token()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("mmc-custody-{}", Uuid::new_v4()));
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("No world")?;
        let simulated = server
            .spawn_simulated_player_with_persistence(
                &world,
                "CustodyTest",
                Vector3::new(0.0, 64.0, 0.0),
                GameMode::Survival,
                true,
            )
            .await?;
        let player = simulated.player();
        let entity: &dyn EntityBase = player.as_ref();
        let capture = || {
            let mut token = [0; 16];
            let sink = Sink {
                ctx: (&raw mut token).cast(),
                put: token_sink,
            };
            // SAFETY: the entity reference and sink live through the synchronous call.
            assert!(unsafe { snapshot((&raw const entity).cast(), sink) });
            assert_ne!(token, [0; 16]);
            token
        };
        let reject = |token| {
            let mut called = false;
            assert!(
                with_guarded_player(&world, player, token, |_| {
                    called = true;
                    Some(())
                })
                .is_none()
            );
            assert!(!called);
        };
        let token = capture();
        player
            .inventory()
            .set_held_item(ItemStack::new(1, &Item::DIAMOND));
        reject(token);
        let token = capture();
        set_cursor(player, ItemStack::new(2, &Item::GOLD_INGOT));
        reject(token);
        let token = capture();
        let previous = player.current_screen_handler.lock().unwrap().clone();
        let cursor = previous
            .lock()
            .unwrap()
            .get_behaviour()
            .cursor_stack
            .lock()
            .unwrap()
            .clone();
        let replacement = PlayerScreenHandler::new(player.inventory(), None, 0, None);
        *replacement.get_behaviour().cursor_stack.lock().unwrap() = cursor;
        *player.current_screen_handler.lock().unwrap() = Arc::new(Mutex::new(replacement));
        drop(previous);
        reject(token);
        let superseded = capture();
        let fresh = capture();
        reject(superseded);
        // A successful guard runs the operation once; deliberately decline the
        // decision so this fixture need not implement an external participant.
        let mut called = false;
        assert!(
            with_guarded_player(&world, player, fresh, |edit| {
                called = true;
                let id = player.gameprofile.id;
                let before = Image::decode(id, edit.before.as_deref().unwrap()).unwrap();
                let after = Image::decode(id, edit.after.as_deref().unwrap()).unwrap();
                assert_eq!(after.revision, before.revision + 1);
                assert!(same(&before.cursor, &after.cursor));
                assert!(
                    before
                        .slots
                        .iter()
                        .zip(after.slots.iter())
                        .all(|(a, b)| same(a, b))
                );
                None
            })
            .is_none()
        );
        assert!(called);
        reject(fresh);
        simulated.disconnect().await?;
        drop(simulated);
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
