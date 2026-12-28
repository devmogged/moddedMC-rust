use std::{
    collections::{HashMap, HashSet},
    ptr,
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use moddedmc_api::{abi, effects::SOUND_RECORDS};
use pumpkin_core::{
    entity::{
        Entity, EntityBase,
        player::Player,
        vehicle::minecart::{AbstractMinecart, NativeMinecartHooks, install_native_minecart_hooks},
    },
    plugin::{
        BoxFuture, Cancellable, EventRwHandler,
        api::events::player::player_interact_entity_event::PlayerInteractEntityEvent,
    },
    server::Server,
    world::{World, game_event::GameEventContext},
};
use pumpkin_data::{
    Block,
    block_properties::JukeboxLikeProperties,
    damage::DamageType,
    data_component_impl::JukeboxPlayableImpl,
    entity::EntityType,
    game_event::GameEvent,
    item::Item,
    item_stack::ItemStack,
    statistic::{CustomStatistic, StatisticCategory},
    tag::{self, Taggable},
};
use pumpkin_inventory::{player::player_inventory::PlayerInventory, screen_handler::ScreenHandler};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_protocol::java::server::play::ActionType;
use pumpkin_util::Hand;
use pumpkin_world::block::BlockStateCodec;
use uuid::Uuid;

use super::{DATA_NAMESPACE, VARIANT_KEY, VARIANTS};
use crate::{effects, lock};

const RECORD_KEY: &str = "minecart_record";
const WORKBENCH_DISTANCE_SQUARED: f64 = 32.0;
const JUKEBOX_SONG_REGISTRY: &str = "minecraft:jukebox_song";
const RECORD_ACTIVATION_COOLDOWN: u64 = 100;

struct Workbench {
    player: Weak<Player>,
    screen: Weak<Mutex<dyn ScreenHandler>>,
}

static WORKBENCHES: LazyLock<Mutex<HashMap<Uuid, Workbench>>> = LazyLock::new(Mutex::default);
static HAS_WORKBENCHES: AtomicBool = AtomicBool::new(false);
static RECORD_USE: Mutex<()> = Mutex::new(());
type CartIdentity = (Uuid, i32, Uuid);
static ACTIVATORS: LazyLock<Mutex<HashSet<CartIdentity>>> = LazyLock::new(Mutex::default);
static HAS_ACTIVATORS: AtomicBool = AtomicBool::new(false);
static RECORD_COOLDOWNS: LazyLock<Mutex<HashMap<CartIdentity, u64>>> =
    LazyLock::new(Mutex::default);

pub fn install() {
    let _ = install_native_minecart_hooks(NativeMinecartHooks {
        activate,
        detector_output,
        drop_items,
    });
}

fn block_use_variant(entity: &Entity) -> Option<&'static Block> {
    let NbtTag::String(id) = entity.get_custom_data(DATA_NAMESPACE, VARIANT_KEY)? else {
        return None;
    };
    VARIANTS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(id.as_ref())
        .filter(|entry| entry.block_use)
        .map(|entry| entry.display.to_block())
}

fn activate(cart: &AbstractMinecart, powered: bool) -> bool {
    let entity = cart.get_entity();
    let Some(block) = block_use_variant(entity) else {
        return false;
    };
    if powered && block.id == Block::JUKEBOX.id {
        let mut activators = lock(&ACTIVATORS);
        activators.insert((
            entity.world.load().uuid,
            entity.entity_id,
            entity.entity_uuid,
        ));
        HAS_ACTIVATORS.store(true, Ordering::Release);
    }
    true
}

fn detector_output(cart: &AbstractMinecart) -> Option<u8> {
    (block_use_variant(cart.get_entity())?.id == Block::JUKEBOX.id).then(|| {
        saved_disc(cart)
            .and_then(|stack| {
                stack
                    .get_data_component::<JukeboxPlayableImpl>()?
                    .comparator_output()
            })
            .unwrap_or(0)
    })
}

fn drop_items(
    cart: &AbstractMinecart,
    damage: &DamageType,
    stack: &mut ItemStack,
) -> Option<ItemStack> {
    let NbtTag::String(id) = cart
        .get_entity()
        .get_custom_data(DATA_NAMESPACE, VARIANT_KEY)?
    else {
        return None;
    };
    let jukebox = {
        let variants = VARIANTS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let variant = variants.get(id.as_ref())?;
        variant.block_use && variant.display.to_block().id == Block::JUKEBOX.id
    };
    *stack = ItemStack::new(1, Item::from_registry_key(id.as_ref())?);
    if jukebox && !damage.has_tag(&tag::DamageType::MINECRAFT_IS_EXPLOSION) {
        saved_disc(cart)
    } else {
        None
    }
}

pub struct UseCart;

impl EventRwHandler<PlayerInteractEntityEvent> for UseCart {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut PlayerInteractEntityEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled() || event.action != ActionType::InteractAt {
                return;
            }
            let Some(cart) = event.target.cast_any().downcast_ref::<AbstractMinecart>() else {
                return;
            };
            if super::cargo::on_click(&event.player, cart, event.hand)
                || super::portable::pickup(&event.player, cart, event.hand)
            {
                event.set_cancelled(true);
                return;
            }
            let Some(block) = block_use_variant(cart.get_entity()) else {
                return;
            };
            if event.player.is_spectator() {
                event.set_cancelled(true);
                return;
            }
            if block.id == Block::CRAFTING_TABLE.id {
                open_workbench(server, &event.player, &event.target);
            } else {
                use_record(server, &event.player, cart, event.hand);
            }
            event.set_cancelled(true);
        })
    }
}

fn open_workbench(server: &Server, player: &Arc<Player>, target: &Arc<dyn EntityBase>) {
    let world = player.world();
    let entity = target.get_entity();
    let pos = entity.pos.load();
    if player.get_entity().pos.load().squared_distance_to_vec(&pos) >= WORKBENCH_DISTANCE_SQUARED {
        return;
    }
    let Some(factory) = server.block_registry.get_screen_handler_factory(
        &Block::CRAFTING_TABLE,
        player,
        &pos.to_block_pos(),
        server,
        &world,
    ) else {
        return;
    };
    if player.open_handled_screen(factory.as_ref(), None).is_some() {
        let screen = Arc::downgrade(&lock(&player.current_screen_handler));
        {
            let mut workbenches = lock(&WORKBENCHES);
            workbenches.insert(
                player.gameprofile.id,
                Workbench {
                    player: Arc::downgrade(player),
                    screen,
                },
            );
            HAS_WORKBENCHES.store(true, Ordering::Release);
        };
        world.emit_game_event_with_context(
            GameEvent::ContainerOpen.name(),
            pos,
            &GameEventContext::new(Some(player.as_ref()), None),
        );
    }
}

pub fn tick(server: &Server, time: u64) {
    tick_activators(server, time);
    if !HAS_WORKBENCHES.load(Ordering::Acquire) {
        return;
    }
    let mut close = Vec::new();
    {
        let mut workbenches = lock(&WORKBENCHES);
        workbenches.retain(|_, bench| {
            let (Some(player), Some(screen)) = (bench.player.upgrade(), bench.screen.upgrade())
            else {
                return false;
            };
            if !Arc::ptr_eq(&lock(&player.current_screen_handler), &screen) {
                return false;
            }
            // Java keeps the screen valid while *any* living workbench cart is nearby.
            let valid = has_nearby_workbench(&player);
            if !valid {
                close.push((player, screen));
            }
            valid
        });
        if workbenches.is_empty() {
            HAS_WORKBENCHES.store(false, Ordering::Release);
        }
    }
    for (player, screen) in close {
        if Arc::ptr_eq(&lock(&player.current_screen_handler), &screen) {
            player.close_handled_screen();
        }
    }
}

fn has_nearby_workbench(player: &Player) -> bool {
    let entity = player.get_entity();
    let pos = entity.pos.load();
    let bounds = entity
        .bounding_box
        .load()
        .expand_all(WORKBENCH_DISTANCE_SQUARED.sqrt());
    player
        .world()
        .get_entities_of_type_at_box(&bounds, |kind| *kind == EntityType::MINECART)
        .into_iter()
        .any(|target| {
            let target = target.get_entity();
            if !target.is_alive()
                || pos.squared_distance_to_vec(&target.pos.load()) >= WORKBENCH_DISTANCE_SQUARED
            {
                return false;
            }
            block_use_variant(target).is_some_and(|block| block.id == Block::CRAFTING_TABLE.id)
        })
}

fn tick_activators(server: &Server, time: u64) {
    if !HAS_ACTIVATORS.load(Ordering::Acquire) {
        return;
    }
    let Ok(_record_use) = RECORD_USE.try_lock() else {
        return;
    };
    let activators = {
        let mut guard = lock(&ACTIVATORS);
        let taken = std::mem::take(&mut *guard);
        HAS_ACTIVATORS.store(false, Ordering::Release);
        taken
    };
    if activators.is_empty() {
        return;
    }
    let worlds = server.worlds.load();
    let mut cooldowns = lock(&RECORD_COOLDOWNS);
    cooldowns.retain(|_, until| time < *until);
    for identity @ (world_id, entity_id, uuid) in activators {
        let Some(world) = worlds.iter().find(|world| world.uuid == world_id) else {
            continue;
        };
        let Some(entity) = world
            .get_entity_by_id(entity_id)
            .filter(|cart| cart.get_entity().entity_uuid == uuid)
        else {
            continue;
        };
        let Some(cart) = entity.cast_any().downcast_ref::<AbstractMinecart>() else {
            continue;
        };
        let std::collections::hash_map::Entry::Vacant(cooldown) = cooldowns.entry(identity) else {
            continue;
        };
        cooldown.insert(time.saturating_add(RECORD_ACTIVATION_COOLDOWN));
        let Some((sound, duration)) = saved_disc(cart).and_then(|disc| record_sound(server, &disc))
        else {
            continue;
        };
        let raw = ptr::from_ref::<World>(world).cast();
        // SAFETY: world and sound are borrowed for the synchronous effects calls.
        unsafe {
            if effects::entity_audio_active(world_id, uuid, &sound) {
                effects::stop_entity_audio(raw, entity_id, abi::Str::from(sound.as_str()));
            } else {
                effects::start_entity_audio(
                    raw,
                    entity_id,
                    abi::Str::from(sound.as_str()),
                    SOUND_RECORDS,
                    4.0,
                    1.0,
                    duration,
                    false,
                );
            }
        }
    }
}

fn saved_disc(cart: &AbstractMinecart) -> Option<ItemStack> {
    let nbt = cart
        .get_entity()
        .get_custom_data(DATA_NAMESPACE, RECORD_KEY)?;
    ItemStack::read_item_stack(nbt.extract_compound()?)
}

fn update_record_display(cart: &AbstractMinecart, has_record: bool) {
    let display = JukeboxLikeProperties {
        has_record,
        playlist_mode: false,
    }
    .to_state_id(&Block::JUKEBOX);
    let mut nbt = NbtCompound::new();
    cart.write_custom_nbt(&mut nbt);
    nbt.put_compound("DisplayState", BlockStateCodec::state_to_nbt(display));
    cart.read_custom_nbt(&nbt);
}

fn use_record(server: &Server, player: &Player, cart: &AbstractMinecart, hand: Hand) {
    let world = player.world();
    let entity = cart.get_entity();
    if !Arc::ptr_eq(&world, &entity.world.load()) || entity.is_removed() {
        return;
    }
    let Ok(_record_use) = RECORD_USE.try_lock() else {
        return;
    };
    let raw = ptr::from_ref::<World>(&world).cast();
    if let Some(disc) = saved_disc(cart) {
        if let Some((sound, _)) = record_sound(server, &disc) {
            // SAFETY: world and sound remain live through this synchronous audio call.
            unsafe {
                effects::stop_entity_audio(raw, entity.entity_id, abi::Str::from(sound.as_str()));
            }
        }
        entity.remove_custom_data(DATA_NAMESPACE, RECORD_KEY);
        update_record_display(cart, false);
        world.drop_stack(&entity.pos.load().to_block_pos().up(), disc);
        return;
    }
    let inventory = player.inventory();
    let Some(_selection) = inventory.try_selection_gate() else {
        return;
    };
    let mut hand_stack = inventory.get_stack_in_hand(hand);
    let Some((sound, duration)) = record_sound(server, &hand_stack) else {
        return;
    };
    let disc = hand_stack.copy_with_count(1);
    let Some(nbt) = disc.to_nbt() else { return };
    if !player.is_creative() {
        let slot = match hand {
            Hand::Right => usize::from(inventory.get_selected_slot()),
            Hand::Left => PlayerInventory::OFF_HAND_SLOT,
        };
        hand_stack.decrement(1);
        inventory.set_stack_in_hand(hand, hand_stack.clone());
        player.sync_hand_slot(slot, hand_stack);
    }
    entity.set_custom_data(DATA_NAMESPACE, RECORD_KEY, NbtTag::Compound(nbt));
    update_record_display(cart, true);
    player.increment_stat(
        StatisticCategory::Custom,
        CustomStatistic::PlayRecord as i32,
        1,
    );
    // SAFETY: world and sound remain live through this synchronous audio call.
    unsafe {
        effects::start_entity_audio(
            raw,
            entity.entity_id,
            abi::Str::from(sound.as_str()),
            SOUND_RECORDS,
            4.0,
            1.0,
            duration,
            false,
        );
    }
}

fn record_sound(server: &Server, stack: &ItemStack) -> Option<(String, u32)> {
    let record = stack.get_data_component::<JukeboxPlayableImpl>()?;
    let duration = u32::try_from(record.length_in_ticks()?).ok()?;
    let sound = match record {
        JukeboxPlayableImpl::Named(name) => {
            format!("minecraft:music_disc.{}", name.strip_prefix("minecraft:")?)
        }
        JukeboxPlayableImpl::Inline { sound, .. } => sound.clone(),
        JukeboxPlayableImpl::DynamicNamed(id) => {
            let entry = server
                .datapack_manager
                .get_custom_registry_entries(JUKEBOX_SONG_REGISTRY)
                .into_iter()
                .find(|entry| entry.entry_id == *id)?;
            let mut input = std::io::Cursor::new(entry.data?);
            let nbt = pumpkin_nbt::Nbt::read_unnamed(
                &mut pumpkin_nbt::deserializer::NbtReadHelperJava::new(
                    pumpkin_nbt::deserializer::NbtStreamReader(&mut input),
                ),
            )
            .ok()?;
            let JukeboxPlayableImpl::Inline { sound, .. } =
                JukeboxPlayableImpl::read_data(&NbtTag::Compound(nbt.root_tag))?
            else {
                return None;
            };
            sound
        }
    };
    Some((sound, duration))
}
