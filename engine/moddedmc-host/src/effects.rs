//! `moddedmc:effects` v1: sounds, particles and mob effect admission.

use std::{
    collections::{HashMap, HashSet},
    ptr,
    sync::{Arc, LazyLock, Mutex, Weak},
};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    plugin::{
        BoxFuture, Cancellable, EventRwHandler,
        api::events::entity::entity_potion_effect::EntityPotionEffectEvent,
    },
    server::Server,
    world::{
        World,
        explosion::{BlockInteraction, Explosion, ExplosionDamageCalculator},
    },
};
use pumpkin_data::{
    Block, BlockStateId,
    data_component_impl::{IdOr, SoundEvent},
    effect::StatusEffect,
    item::Item,
    item_stack::ItemStack,
    particle::Particle,
    sound::{Sound, SoundCategory},
};
use pumpkin_protocol::{
    VarInt,
    codec::{
        data_component::data_to_proto_sound, item_stack_seralizer::ItemStackTemplateSerializer,
    },
    java::client::play::{
        BosseventAction, CBossEvent, CCustomPayload, CEntitySoundEffect, CParticle, CSoundEffect,
    },
};
use pumpkin_util::{
    math::{position::BlockPos, vector3::Vector3},
    random::get_seed,
    text::TextComponent,
};
use uuid::Uuid;

use crate::content::world;

struct Lease {
    player: Weak<Player>,
    world: Uuid,
    until: u64,
}

impl Lease {
    fn new(player: &Arc<Player>, ttl: u32) -> Self {
        Self {
            player: Arc::downgrade(player),
            world: player.world().uuid,
            until: now().saturating_add(u64::from(ttl)),
        }
    }

    fn matches(&self, player: &Arc<Player>) -> bool {
        self.world == player.world().uuid && self.player.ptr_eq(&Arc::downgrade(player))
    }

    fn expired(&self, player: &Player, time: u64) -> bool {
        time >= self.until || player.world().uuid != self.world
    }
}

struct Bar {
    lease: Lease,
    uuid: Uuid,
    title: TextComponent,
    progress: f32,
    color: u8,
    style: u8,
}

type Key = (i32, String);
static BARS: LazyLock<Mutex<HashMap<Key, Bar>>> = LazyLock::new(Mutex::default);
static MUSIC: LazyLock<Mutex<HashMap<Key, Lease>>> = LazyLock::new(Mutex::default);

type AudioKey = (Uuid, Uuid, String);
struct AudioLoop {
    entity: i32,
    source: u8,
    volume: f32,
    pitch: f32,
    looping: bool,
    until: u64,
    playback: Uuid,
    viewers: HashSet<i32>,
}
static AUDIO_LOOPS: LazyLock<Mutex<HashMap<AudioKey, AudioLoop>>> = LazyLock::new(Mutex::default);

struct Shake {
    entity: i32,
    radius: f32,
    amount: f32,
    held: f32,
    hold: u32,
    decay: f32,
    tick: u64,
    viewers: HashSet<i32>,
}

static SHAKES: LazyLock<Mutex<HashMap<(Uuid, Uuid), Shake>>> = LazyLock::new(Mutex::default);

impl Shake {
    // ScreenShakeComponent: hold expiry clears the amount instead of decaying it.
    fn advance(&mut self, time: u64) {
        let elapsed = time.saturating_sub(self.tick);
        if elapsed == 0 {
            return;
        }
        self.tick = time;
        if self.hold > 0 {
            if elapsed >= u64::from(self.hold) {
                self.hold = 0;
                self.held = 0.0;
                self.amount = 0.0;
            } else {
                self.hold -= elapsed as u32;
                self.amount = self.amount.max(self.held);
            }
        } else if self.decay > 0.0 {
            self.amount = (self.amount - self.decay * elapsed as f32).max(0.0);
        } else {
            self.amount = 0.0;
        }
    }

    fn payload(&self, uuid: Uuid) -> Option<Vec<u8>> {
        serde_json::to_vec(&serde_json::json!({
            "entity": self.entity, "uuid": uuid.to_string(),
            "radius": self.radius, "intensity": self.amount, "hold": self.hold,
            "held": self.held, "decay": self.decay, "snapshot": true,
        }))
        .ok()
    }
}

fn now() -> u64 {
    crate::native::SERVER.get().map_or(0, |s| {
        u64::try_from(s.tick_count.load(std::sync::atomic::Ordering::Relaxed)).unwrap_or(0)
    })
}

fn remove_bar(player: &Player, uuid: &Uuid) {
    player.try_send_client_packet(&CBossEvent::new(uuid, BosseventAction::Remove));
}

fn stop_track(player: &Player, key: &str) {
    player.stop_sound(Some(key.to_owned()), Some(SoundCategory::Records));
}

/// Leases also expire when the source block unloads or the player changes dimension.
pub fn tick_display(time: u64) {
    crate::lock(&BARS).retain(|_, bar| {
        let Some(player) = bar.lease.player.upgrade() else {
            return false;
        };
        if bar.lease.expired(&player, time) {
            remove_bar(&player, &bar.uuid);
            return false;
        }
        true
    });
    crate::lock(&MUSIC).retain(|(_, key), lease| {
        let Some(player) = lease.player.upgrade() else {
            return false;
        };
        if lease.expired(&player, time) {
            stop_track(&player, key);
            return false;
        }
        true
    });
    tick_audio_loops(time);
    tick_shakes(time);
}

/// Replay the current amount and remaining hold to new trackers only.
fn tick_shakes(time: u64) {
    let mut shakes = crate::lock(&SHAKES);
    if shakes.is_empty() {
        return;
    }
    let Some(server) = crate::native::SERVER.get() else {
        return;
    };
    let worlds = server.worlds.load();
    shakes.retain(|(world_id, uuid), shake| {
        shake.advance(time);
        if shake.amount <= 0.0 {
            return false;
        }
        let Some(world) = worlds.iter().find(|world| world.uuid == *world_id) else {
            return false;
        };
        let Some(entity) = world.get_entity_by_id(shake.entity) else {
            return false;
        };
        if entity.get_entity().entity_uuid != *uuid {
            return false;
        }
        let tracked = world.entity_tracker.get_tracked_entity(shake.entity);
        let players = world.players.load();
        let mut current = HashSet::new();
        for player in players.iter() {
            let id = player.entity_id();
            if id != shake.entity
                && !tracked
                    .as_ref()
                    .is_some_and(|t| t.is_seen_by(&player.gameprofile.id))
            {
                continue;
            }
            if !shake.viewers.contains(&id) {
                let Some(payload) = shake.payload(*uuid) else {
                    continue;
                };
                player.try_send_client_packet(&CCustomPayload::new(
                    "moddedmc:screen_shake",
                    &payload,
                ));
            }
            current.insert(id);
        }
        shake.viewers = current;
        true
    });
}

/// Replays active loops and records only to new trackers, with the original
/// playback identity and remaining lifetime. Other one-shot effects stay one-shot.
fn tick_audio_loops(time: u64) {
    let mut loops = crate::lock(&AUDIO_LOOPS);
    if loops.is_empty() {
        return;
    }
    let Some(server) = crate::native::SERVER.get() else {
        return;
    };
    let worlds = server.worlds.load();
    loops.retain(|(world_id, uuid, key), audio| {
        if time >= audio.until {
            return false;
        }
        let Some(world) = worlds.iter().find(|world| world.uuid == *world_id) else {
            return false;
        };
        let Some(entity) = world.get_entity_by_id(audio.entity) else {
            return false;
        };
        if entity.get_entity().entity_uuid != *uuid {
            return false;
        }
        let tracked = world.entity_tracker.get_tracked_entity(audio.entity);
        let players = world.players.load();
        let mut current = HashSet::new();
        for player in players.iter() {
            let id = player.entity_id();
            if id != audio.entity
                && !tracked
                    .as_ref()
                    .is_some_and(|t| t.is_seen_by(&player.gameprofile.id))
            {
                continue;
            }
            current.insert(id);
            if audio.viewers.contains(&id) {
                continue;
            }
            let duration = u32::try_from(audio.until - time).unwrap_or(u32::MAX);
            let Ok(payload) = serde_json::to_vec(&serde_json::json!({
                "entity": audio.entity, "uuid": uuid.to_string(), "key": key,
                "source": audio.source, "volume": audio.volume, "pitch": audio.pitch,
                "duration": duration, "loop": audio.looping, "playback": audio.playback.to_string(),
            })) else {
                continue;
            };
            player.try_send_client_packet(&CCustomPayload::new("moddedmc:entity_audio", &payload));
            player.try_send_client_packet(&CEntitySoundEffect::new(
                data_to_proto_sound(&sound_event(key)),
                SOURCES[usize::from(audio.source)],
                VarInt(audio.entity),
                audio.volume,
                audio.pitch,
                get_seed() as i64,
            ));
        }
        audio.viewers = current;
        true
    });
}

fn valid_key(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id.split_once(':').is_some_and(|(ns, path)| {
            !ns.is_empty()
                && !path.is_empty()
                && ns
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
                && path
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
        })
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn boss_bar(
    raw: WorldRef,
    player: i32,
    id: Str,
    title: Str,
    progress: f32,
    color: u8,
    style: u8,
    ttl: u32,
) -> bool {
    // SAFETY: all ABI arguments are borrowed for this synchronous call.
    let (Some(world), id, title) = (unsafe { world(raw) }, unsafe { id.str() }, unsafe {
        title.str()
    }) else {
        return false;
    };
    if !valid_key(id)
        || title.len() > 8192
        || !progress.is_finite()
        || color > 6
        || style > 4
        || ttl == 0
    {
        return false;
    }
    let (Some(player_ref), Ok(title)) = (
        world.get_player_by_id(player),
        serde_json::from_str::<TextComponent>(title),
    ) else {
        return false;
    };
    let progress = progress.clamp(0.0, 1.0);
    let mut bars = crate::lock(&BARS);
    let key = (player, id.to_owned());
    if let Some(bar) = bars.get_mut(&key) {
        if bar.lease.matches(&player_ref) {
            bar.lease = Lease::new(&player_ref, ttl);
            if bar.title != title {
                player_ref.try_send_client_packet(&CBossEvent::new(
                    &bar.uuid,
                    BosseventAction::UpdateTile(title.clone()),
                ));
                bar.title = title;
            }
            if bar.progress != progress {
                player_ref.try_send_client_packet(&CBossEvent::new(
                    &bar.uuid,
                    BosseventAction::UpdateHealth(progress),
                ));
                bar.progress = progress;
            }
            if bar.color != color || bar.style != style {
                player_ref.try_send_client_packet(&CBossEvent::new(
                    &bar.uuid,
                    BosseventAction::UpdateStyle {
                        color: VarInt(i32::from(color)),
                        dividers: VarInt(i32::from(style)),
                    },
                ));
                bar.color = color;
                bar.style = style;
            }
            return true;
        }
        if let Some(old) = bar.lease.player.upgrade() {
            remove_bar(&old, &bar.uuid);
        }
    }
    let uuid = Uuid::new_v4();
    player_ref.try_send_client_packet(&CBossEvent::new(
        &uuid,
        BosseventAction::Add {
            title: title.clone(),
            health: progress,
            color: VarInt(i32::from(color)),
            division: VarInt(i32::from(style)),
            flags: 0,
        },
    ));
    bars.insert(
        key,
        Bar {
            lease: Lease::new(&player_ref, ttl),
            uuid,
            title,
            progress,
            color,
            style,
        },
    );
    true
}

unsafe extern "C" fn remove_boss_bar(raw: WorldRef, player: i32, id: Str) -> bool {
    // SAFETY: the world and id are borrowed for this call.
    let (Some(world), id) = (unsafe { world(raw) }, unsafe { id.str() }) else {
        return false;
    };
    let Some(player_ref) = world.get_player_by_id(player) else {
        return false;
    };
    let mut bars = crate::lock(&BARS);
    let key = (player, id.to_owned());
    if bars
        .get(&key)
        .is_some_and(|bar| bar.lease.matches(&player_ref))
        && let Some(bar) = bars.remove(&key)
    {
        remove_bar(&player_ref, &bar.uuid);
    }
    true
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn loop_music(
    raw: WorldRef,
    player: i32,
    key: Str,
    volume: f32,
    fade_in: f32,
    fade_out: f32,
    ttl: u32,
) -> bool {
    // SAFETY: the world and key are borrowed for this call.
    let (Some(world), key) = (unsafe { world(raw) }, unsafe { key.str() }) else {
        return false;
    };
    if !valid_key(key)
        || !(0.0..=1.0).contains(&volume)
        || !(0.0..=1.0).contains(&fade_in)
        || !(0.0..=1.0).contains(&fade_out)
        || ttl == 0
    {
        return false;
    }
    let Some(player_ref) = world.get_player_by_id(player) else {
        return false;
    };
    let mut music = crate::lock(&MUSIC);
    let map_key = (player, key.to_owned());
    let refresh = music
        .get(&map_key)
        .is_some_and(|lease| lease.matches(&player_ref));
    if !refresh && let Some(old) = music.get(&map_key).and_then(|lease| lease.player.upgrade()) {
        stop_track(&old, key);
    }
    // Companion supplies the loop, relative position and gain ramp that vanilla SOUND
    // cannot express. The following vanilla SOUND is the actual start trigger.
    let Ok(metadata) = serde_json::to_vec(&serde_json::json!({
        "key": key, "volume": volume, "fadeIn": fade_in, "fadeOut": fade_out, "ttl": ttl,
    })) else {
        return false;
    };
    player_ref.try_send_client_packet(&CCustomPayload::new("moddedmc:loop_music", &metadata));
    if !refresh {
        player_ref.play_custom_sound(
            key,
            SoundCategory::Records,
            &player_ref.position(),
            volume,
            1.0,
        );
    }
    let mut lease = Lease::new(&player_ref, ttl);
    if refresh && let Some(previous) = music.get(&map_key) {
        lease.until = lease.until.max(previous.until);
    }
    music.insert(map_key, lease);
    true
}

unsafe extern "C" fn stop_music(raw: WorldRef, player: i32, key: Str) -> bool {
    // SAFETY: the world and key are borrowed for this call.
    let (Some(world), key) = (unsafe { world(raw) }, unsafe { key.str() }) else {
        return false;
    };
    let Some(player_ref) = world.get_player_by_id(player) else {
        return false;
    };
    let mut music = crate::lock(&MUSIC);
    let map_key = (player, key.to_owned());
    if music
        .get(&map_key)
        .is_some_and(|lease| lease.matches(&player_ref))
    {
        music.remove(&map_key);
        stop_track(&player_ref, key);
    }
    true
}

pub struct EffectVetoHandler;

impl EventRwHandler<EntityPotionEffectEvent> for EffectVetoHandler {
    fn handle<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut EntityPotionEffectEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if event.cancelled() {
                return;
            }
            let Some(effect) = event
                .effect_name
                .strip_prefix("effect.minecraft.")
                .and_then(StatusEffect::from_name)
            else {
                return;
            };
            let Some((world, entity)) = server.worlds.load().iter().find_map(|world| {
                world
                    .get_entity_by_id(event.entity_id)
                    .map(|entity| (world.clone(), entity))
            }) else {
                return;
            };
            let base: &dyn EntityBase = entity.as_ref();
            let Some(callback) = crate::mobs::effect_veto(base) else {
                return;
            };
            // SAFETY: the world, mob and effect id remain live for this synchronous callback.
            let allowed = unsafe {
                callback(
                    ptr::from_ref(world.as_ref()).cast(),
                    ptr::from_ref(&base).cast(),
                    Str::new(effect.minecraft_name.as_bytes()),
                    event.duration,
                    event.amplifier,
                )
            };
            if !allowed {
                event.set_cancelled(true);
            }
        })
    }
}

/// Vanilla `SoundSource` in declaration order, which the ABI ids follow.
const SOURCES: [SoundCategory; 11] = [
    SoundCategory::Master,
    SoundCategory::Music,
    SoundCategory::Records,
    SoundCategory::Weather,
    SoundCategory::Blocks,
    SoundCategory::Hostile,
    SoundCategory::Neutral,
    SoundCategory::Players,
    SoundCategory::Ambient,
    SoundCategory::Voice,
    SoundCategory::Ui,
];

fn finite(abi::Vec3([x, y, z]): abi::Vec3) -> Option<Vector3<f64>> {
    (x.is_finite() && y.is_finite() && z.is_finite()).then(|| Vector3::new(x, y, z))
}

fn particle_spread(abi::Vec3([x, y, z]): abi::Vec3) -> Option<Vector3<f32>> {
    let spread = Vector3::new(x as f32, y as f32, z as f32);
    (spread.x.is_finite() && spread.y.is_finite() && spread.z.is_finite()).then_some(spread)
}

fn sound_event(name: &str) -> IdOr<SoundEvent> {
    let vanilla = name
        .strip_prefix("minecraft:")
        .or_else(|| (!name.contains(':')).then_some(name))
        .and_then(Sound::from_name);
    vanilla.map_or_else(
        || {
            IdOr::Value(SoundEvent {
                sound_name: name.to_owned(),
                range: None,
            })
        },
        IdOr::Id,
    )
}

unsafe extern "C" fn emit_game_event(
    raw: WorldRef,
    event: Str,
    position: abi::Vec3,
    source: i32,
) -> bool {
    // SAFETY: world and event key are borrowed for this call.
    let (Some(world), Some(kind), Some(position)) = (
        unsafe { world(raw) },
        pumpkin_data::game_event::GameEvent::from_name(unsafe { event.str() }),
        finite(position),
    ) else {
        return false;
    };
    let source = if source == -1 {
        None
    } else {
        let Some(entity) = world.get_entity_by_id(source) else {
            return false;
        };
        Some(entity)
    };
    world.emit_game_event_with_context(
        kind.name(),
        position,
        &pumpkin_core::world::game_event::GameEventContext {
            source_entity: source.as_deref(),
        },
    );
    true
}

unsafe extern "C" fn play_sound(
    raw: WorldRef,
    position: abi::Vec3,
    sound: Str,
    source: u8,
    volume: f32,
    pitch: f32,
) -> bool {
    // SAFETY: the world and id are borrowed for this call.
    let (Some(world), name) = (unsafe { world(raw) }, unsafe { sound.str() }) else {
        return false;
    };
    let (Some(&category), Some(position), true, false) = (
        SOURCES.get(usize::from(source)),
        finite(position),
        volume.is_finite() && pitch.is_finite(),
        name.is_empty(),
    ) else {
        return false;
    };
    world.play_sound_event_fine(&sound_event(name), category, &position, volume, pitch);
    true
}

unsafe extern "C" fn play_entity_sound(
    raw: WorldRef,
    entity: i32,
    sound: Str,
    source: u8,
    volume: f32,
    pitch: f32,
) -> bool {
    // SAFETY: the world and ID are borrowed for this call.
    let (Some(world), name) = (unsafe { world(raw) }, unsafe { sound.str() }) else {
        return false;
    };
    let (Some(&category), Some(entity)) = (
        SOURCES.get(usize::from(source)),
        world.get_entity_by_id(entity),
    ) else {
        return false;
    };
    if name.is_empty() || !volume.is_finite() || !pitch.is_finite() {
        return false;
    }
    let source = entity.get_entity();
    if entity.get_player().is_none() && !world.is_tracked_by_any_player(source) {
        return false;
    }
    let packet = CEntitySoundEffect::new(
        data_to_proto_sound(&sound_event(name)),
        category,
        VarInt(source.entity_id),
        volume,
        pitch,
        get_seed() as i64,
    );
    world.send_to_tracking_players_and_self(source, &packet);
    true
}

unsafe extern "C" fn play_player_sound(
    raw: abi::EntityRef,
    position: abi::Vec3,
    sound: Str,
    source: u8,
    volume: f32,
    pitch: f32,
) -> bool {
    // SAFETY: the entity and sound ID are borrowed for this call.
    let (Some(player), name) = (
        (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player),
        unsafe { sound.str() },
    ) else {
        return false;
    };
    let (Some(&category), Some(position)) = (SOURCES.get(usize::from(source)), finite(position))
    else {
        return false;
    };
    if name.is_empty() || !volume.is_finite() || !pitch.is_finite() {
        return false;
    }
    player.try_send_client_packet(&CSoundEffect::new(
        data_to_proto_sound(&sound_event(name)),
        category,
        &position,
        volume,
        pitch,
        get_seed() as i64,
    ));
    true
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn start_entity_audio(
    raw: WorldRef,
    entity: i32,
    key: Str,
    source: u8,
    volume: f32,
    pitch: f32,
    duration: u32,
    looping: bool,
) -> bool {
    // SAFETY: the world and key are borrowed for this call.
    let (Some(world), key) = (unsafe { world(raw) }, unsafe { key.str() }) else {
        return false;
    };
    let Some(&category) = SOURCES.get(usize::from(source)) else {
        return false;
    };
    if !valid_key(key)
        || !volume.is_finite()
        || volume < 0.0
        || !pitch.is_finite()
        || pitch <= 0.0
        || duration == 0
        || duration > i32::MAX as u32
    {
        return false;
    }
    let Some(entity) = world.get_entity_by_id(entity) else {
        return false;
    };
    let emitter = entity.get_entity();
    let playback = Uuid::new_v4();
    let Ok(payload) = serde_json::to_vec(&serde_json::json!({
        "entity": emitter.entity_id, "uuid": emitter.entity_uuid.to_string(),
        "key": key, "source": source, "volume": volume, "pitch": pitch,
        "duration": duration, "loop": looping, "playback": playback.to_string(),
    })) else {
        return false;
    };
    let metadata = CCustomPayload::new("moddedmc:entity_audio", &payload);
    // The following entity sound is the start trigger, as with loop_music.
    let packet = CEntitySoundEffect::new(
        data_to_proto_sound(&sound_event(key)),
        category,
        VarInt(emitter.entity_id),
        volume,
        pitch,
        get_seed() as i64,
    );
    let audio_key = (world.uuid, emitter.entity_uuid, key.to_owned());
    let mut loops = crate::lock(&AUDIO_LOOPS);
    if looping || source == abi::SOUND_RECORDS {
        let tracked = world.entity_tracker.get_tracked_entity(emitter.entity_id);
        let viewers = world
            .players
            .load()
            .iter()
            .filter_map(|player| {
                let id = player.entity_id();
                if id != emitter.entity_id
                    && !tracked
                        .as_ref()
                        .is_some_and(|t| t.is_seen_by(&player.gameprofile.id))
                {
                    return None;
                }
                player.try_send_client_packet(&metadata);
                player.try_send_client_packet(&packet);
                Some(id)
            })
            .collect();
        loops.insert(
            audio_key,
            AudioLoop {
                entity: emitter.entity_id,
                source,
                volume,
                pitch,
                looping,
                until: now().saturating_add(u64::from(duration)),
                playback,
                viewers,
            },
        );
    } else {
        loops.remove(&audio_key);
        world.send_to_tracking_players_and_self(emitter, &metadata);
        world.send_to_tracking_players_and_self(emitter, &packet);
    }
    true
}

unsafe extern "C" fn stop_entity_audio(raw: WorldRef, entity: i32, key: Str) -> bool {
    // SAFETY: the world and key are borrowed for this call.
    let (Some(world), key) = (unsafe { world(raw) }, unsafe { key.str() }) else {
        return false;
    };
    if !valid_key(key) {
        return false;
    }
    let Some(entity) = world.get_entity_by_id(entity) else {
        return false;
    };
    let emitter = entity.get_entity();
    crate::lock(&AUDIO_LOOPS).remove(&(world.uuid, emitter.entity_uuid, key.to_owned()));
    let Ok(payload) = serde_json::to_vec(&serde_json::json!({
        "entity": emitter.entity_id, "uuid": emitter.entity_uuid.to_string(),
        "key": key, "stop": true,
    })) else {
        return false;
    };
    world.send_to_tracking_players_and_self(
        emitter,
        &CCustomPayload::new("moddedmc:entity_audio", &payload),
    );
    true
}

unsafe extern "C" fn set_entity_silent(raw: WorldRef, entity: i32, silent: bool) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(entity) = (unsafe { world(raw) }).and_then(|world| world.get_entity_by_id(entity))
    else {
        return false;
    };
    let emitter = entity.get_entity();
    if emitter.is_silent() != silent {
        emitter.set_silent(silent);
    }
    true
}

unsafe extern "C" fn particles(
    raw: WorldRef,
    particle: Str,
    position: abi::Vec3,
    spread: abi::Vec3,
    speed: f32,
    count: u32,
) -> bool {
    // SAFETY: the world and id are borrowed for this call.
    let (Some(world), name) = (unsafe { world(raw) }, unsafe { particle.str() }) else {
        return false;
    };
    let (Some(particle), Some(position), Some(spread), true) = (
        Particle::from_name(name.strip_prefix("minecraft:").unwrap_or(name)),
        finite(position),
        particle_spread(spread),
        speed.is_finite(),
    ) else {
        return false;
    };
    if !simple_particle(particle) {
        return false;
    }
    world.spawn_particle(
        position,
        spread,
        speed,
        i32::try_from(count).unwrap_or(i32::MAX),
        particle,
    );
    true
}

// Option-bearing particles cannot be sent with the legacy option-free API.
const fn simple_particle(particle: Particle) -> bool {
    !matches!(
        particle,
        Particle::Block
            | Particle::BlockMarker
            | Particle::Geyser
            | Particle::GeyserBase
            | Particle::GeyserPoof
            | Particle::GeyserPlume
            | Particle::DragonBreath
            | Particle::Dust
            | Particle::DustColorTransition
            | Particle::Effect
            | Particle::EntityEffect
            | Particle::FallingDust
            | Particle::TintedLeaves
            | Particle::SculkCharge
            | Particle::Flash
            | Particle::InstantEffect
            | Particle::Item
            | Particle::Vibration
            | Particle::Trail
            | Particle::Shriek
            | Particle::DustPillar
            | Particle::BlockCrumble
    )
}

fn particle_payload(particle: Particle, options: abi::ParticleOptions) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    match (particle, options.kind) {
        (Particle::Item, abi::PARTICLE_ITEM) => {
            // SAFETY: the caller keeps the item id borrowed for this call.
            let item = Item::from_registry_key(unsafe { options.item.str() })?;
            if item.id == Item::AIR.id {
                return None;
            }
            // 26.3 ItemParticleOption uses ItemStackTemplate.STREAM_CODEC.
            ItemStackTemplateSerializer::from(ItemStack::new(1, item))
                .write(&mut data)
                .ok()?;
        }
        (Particle::Block | Particle::FallingDust, abi::PARTICLE_BLOCK) => {
            let state = BlockStateId::from_runtime_id(options.block_state)?;
            VarInt(i32::from(state.vanilla_view().as_u16()))
                .encode(&mut data)
                .ok()?;
        }
        (Particle::Dust, abi::PARTICLE_DUST) => {
            if options.rgb > 0x00ff_ffff || !options.scale.is_finite() {
                return None;
            }
            data.extend_from_slice(&options.rgb.to_be_bytes());
            data.extend_from_slice(&options.scale.clamp(0.01, 4.0).to_be_bytes());
        }
        // 26.3 ParticleTypes registers these as option-bearing particle types.
        // Never send an empty payload for them.
        (_, abi::PARTICLE_SIMPLE) if simple_particle(particle) => {}
        _ => return None,
    }
    Some(data)
}

unsafe extern "C" fn particles_with_options(
    raw: WorldRef,
    particle: Str,
    position: abi::Vec3,
    spread: abi::Vec3,
    speed: f32,
    count: u32,
    options: abi::ParticleOptions,
    viewer: i32,
) -> bool {
    // SAFETY: the world and particle id are borrowed for this call.
    let (Some(world), name) = (unsafe { world(raw) }, unsafe { particle.str() }) else {
        return false;
    };
    let (Some(particle), Some(position), Some(spread), true) = (
        Particle::from_name(name.strip_prefix("minecraft:").unwrap_or(name)),
        finite(position),
        particle_spread(spread),
        speed.is_finite(),
    ) else {
        return false;
    };
    let Some(data) = particle_payload(particle, options) else {
        return false;
    };
    let packet = CParticle::new(
        false,
        false,
        position,
        spread,
        speed,
        i32::try_from(count).unwrap_or(i32::MAX),
        VarInt(i32::from(particle.to_id())),
        &data,
    );
    if viewer == -1 {
        world.broadcast_packet_all(&packet);
    } else {
        let Some(entity) = world.get_entity_by_id(viewer) else {
            return false;
        };
        let Some(player) = entity.get_player() else {
            return false;
        };
        if !std::ptr::eq(world, player.world().as_ref()) {
            return false;
        }
        player.try_send_client_packet(&packet);
    }
    true
}

unsafe extern "C" fn active_effects(raw: abi::EntityRef, out: abi::Sink) -> bool {
    use pumpkin_data::effect::MobEffectCategory;
    // SAFETY: entity and sink are borrowed for this call.
    let Some(living) =
        (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_living_entity)
    else {
        return false;
    };
    let effects: Vec<_> = crate::lock(&living.active_effects)
        .keys()
        .copied()
        .collect();
    for effect in effects {
        let category = match effect.category {
            MobEffectCategory::Beneficial => 0,
            MobEffectCategory::Harmful => 1,
            MobEffectCategory::Neutral => 2,
        };
        // SAFETY: the sink copies these bytes before returning.
        unsafe {
            (out.put)(
                out.ctx,
                category,
                Str::new(effect.minecraft_name.as_bytes()),
            );
        };
    }
    true
}

unsafe extern "C" fn fall_distance(raw: abi::EntityRef) -> f32 {
    // SAFETY: entity is borrowed for this call.
    unsafe { crate::content::entity(raw) }
        .and_then(EntityBase::get_living_entity)
        .map_or(f32::NAN, |living| living.entity.fall_distance.load() as f32)
}

unsafe extern "C" fn entity_chatter(
    raw: WorldRef,
    entity: i32,
    key: Str,
    name: Str,
    sound: Str,
    ttl: u32,
) -> bool {
    // SAFETY: the world and strings are borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(entity) = world.get_entity_by_id(entity) else {
        return false;
    };
    // SAFETY: the three strings are borrowed for this call.
    let (key, name, sound) = unsafe { (key.str(), name.str(), sound.str()) };
    if key.len() > 256 || name.len() > 256 || sound.len() > 256 || ttl > 1800 {
        return false;
    }
    let source = entity.get_entity();
    let Ok(metadata) = serde_json::to_vec(&serde_json::json!({
        "entity": source.entity_id, "key": key, "name": name, "sound": sound, "ttl": ttl
    })) else {
        return false;
    };
    world.send_to_tracking_players_and_self(
        source,
        &CCustomPayload::new("moddedmc:entity_chatter", &metadata),
    );
    true
}

unsafe extern "C" fn camera_impulse(
    raw: WorldRef,
    entity: i32,
    origin: abi::Vec3,
    radius: f32,
    intensity: f32,
    duration: u32,
) -> bool {
    // SAFETY: the caller borrows the world handle for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(source) = world.get_entity_by_id(entity) else {
        return false;
    };
    if finite(origin).is_none()
        || !radius.is_finite()
        || radius <= 0.0
        || !intensity.is_finite()
        || intensity <= 0.0
        || duration == 0
        || duration > 1800
    {
        return false;
    }
    let Ok(payload) = serde_json::to_vec(&serde_json::json!({
        "origin": origin.0, "radius": radius, "intensity": intensity, "duration": duration
    })) else {
        return false;
    };
    world.send_to_tracking_players_and_self(
        source.get_entity(),
        &CCustomPayload::new("moddedmc:camera_impulse", &payload),
    );
    true
}

unsafe extern "C" fn screen_shake(
    raw: WorldRef,
    entity: i32,
    radius: f32,
    intensity: f32,
    hold: u32,
    decay: f32,
) -> bool {
    // SAFETY: the caller borrows the world handle for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(source) = world.get_entity_by_id(entity) else {
        return false;
    };
    if !radius.is_finite()
        || radius <= 0.0
        || radius > 64.0
        || !intensity.is_finite()
        || intensity < 0.0
        || intensity > 16.0
        || !decay.is_finite()
        || decay < 0.0
        || hold > 1800
    {
        return false;
    }
    let source = source.get_entity();
    let key = (world.uuid, source.entity_uuid);
    let time = now();
    let mut shakes = crate::lock(&SHAKES);
    let shake = shakes.entry(key).or_insert_with(|| Shake {
        entity,
        radius,
        amount: 0.0,
        held: 0.0,
        hold: 0,
        decay,
        tick: time,
        viewers: HashSet::new(),
    });
    shake.advance(time);
    shake.radius = radius;
    shake.decay = decay;
    if intensity == 0.0 {
        shake.amount = 0.0;
        shake.held = 0.0;
        shake.hold = 0;
    } else {
        shake.amount = shake.amount.max(intensity);
        if hold > 0 {
            shake.hold = shake.hold.max(hold);
            shake.held = shake.held.max(intensity);
        }
    }
    let tracked = world.entity_tracker.get_tracked_entity(entity);
    shake.viewers = world
        .players
        .load()
        .iter()
        .filter(|player| {
            player.entity_id() == entity
                || tracked
                    .as_ref()
                    .is_some_and(|t| t.is_seen_by(&player.gameprofile.id))
        })
        .map(|player| player.entity_id())
        .collect();
    let Some(payload) = shake.payload(source.entity_uuid) else {
        return false;
    };
    if intensity == 0.0 {
        shakes.remove(&key);
    }
    drop(shakes);
    world.send_to_tracking_players_and_self(
        source,
        &CCustomPayload::new("moddedmc:screen_shake", &payload),
    );
    true
}

unsafe extern "C" fn player_afterimage(
    raw: WorldRef,
    entity: i32,
    profile: u8,
    origin: abi::Vec3,
    destination: abi::Vec3,
) -> bool {
    // SAFETY: the caller borrows the world handle for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(source) = world.get_entity_by_id(entity) else {
        return false;
    };
    if profile > 1 || finite(origin).is_none() || finite(destination).is_none() {
        return false;
    }
    let Ok(payload) = serde_json::to_vec(&serde_json::json!({
        "entity": entity, "profile": profile, "origin": origin.0, "destination": destination.0
    })) else {
        return false;
    };
    world.send_to_tracking_players_and_self(
        source.get_entity(),
        &CCustomPayload::new("moddedmc:player_afterimage", &payload),
    );
    true
}

unsafe extern "C" fn debug_overlay(raw: WorldRef, player: i32, payload: Str) -> bool {
    if payload.len > 65536 {
        return false;
    }
    // SAFETY: borrowed ABI handles and bytes.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(player) = world.get_player_by_id(player) else {
        return false;
    };
    // SAFETY: the caller lends the payload bytes for the duration of this call.
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:debug_overlay", unsafe {
        payload.bytes()
    }));
    true
}

unsafe extern "C" fn debug_allowed(raw: abi::EntityRef) -> bool {
    // SAFETY: entity is borrowed for this call.
    unsafe { crate::content::entity(raw) }
        .and_then(EntityBase::get_player)
        .is_some_and(Player::can_use_game_master_blocks)
}

unsafe extern "C" fn debug_ground_path(raw: abi::EntityRef, out: abi::Sink) -> bool {
    // SAFETY: entity and sink are borrowed for this call.
    let Some(mob) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    let mut nav = mob
        .get_mob_entity()
        .navigator
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let point = |pos: pumpkin_util::math::position::BlockPos| {
        let p = pos.0;
        [f64::from(p.x) + 0.5, f64::from(p.y), f64::from(p.z) + 0.5]
    };
    let mut snapshot = serde_json::json!({"mode":"ground","stuck":nav.is_stuck()});
    if let Some(path) = nav.get_path() {
        snapshot["route"] = serde_json::json!(
            path.get_remaining_nodes()
                .iter()
                .take(512)
                .map(|node| point(node.pos))
                .collect::<Vec<_>>()
        );
        snapshot["target"] = serde_json::json!(point(path.get_target()));
        snapshot["reached"] = serde_json::json!(path.can_reach());
        snapshot["index"] = serde_json::json!(path.get_next_node_index());
        snapshot["total"] = serde_json::json!(path.get_node_count());
    }
    if let Some(search) = nav.debug_search() {
        snapshot["open"] =
            serde_json::json!(search.open.iter().copied().map(point).collect::<Vec<_>>());
        snapshot["closed"] =
            serde_json::json!(search.closed.iter().copied().map(point).collect::<Vec<_>>());
        snapshot["visited"] = serde_json::json!(search.visited);
        snapshot["candidateCount"] = serde_json::json!(search.candidates);
        snapshot["elapsedMicros"] = serde_json::json!(search.elapsed_micros);
    }
    drop(nav);
    let Ok(bytes) = serde_json::to_vec(&snapshot) else {
        return false;
    };
    // SAFETY: the sink copies the borrowed bytes synchronously.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn debug_goals(raw: abi::EntityRef, out: abi::Sink) -> bool {
    use pumpkin_core::entity::ai::goal::Controls;
    // SAFETY: entity and sink are borrowed for this call.
    let Some(mob) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_mob) else {
        return false;
    };
    let mob = mob.get_mob_entity();
    let goals: Vec<_> = mob
        .goals_selector
        .debug_goals()
        .into_iter()
        .chain(mob.target_selector.debug_goals())
        .map(|(key, priority, running, controls)| {
            serde_json::json!({
                "key":key, "priority":priority, "running":running,
                "move":controls.get(Controls::MOVE), "look":controls.get(Controls::LOOK),
                "jump":controls.get(Controls::JUMP), "target":controls.get(Controls::TARGET)
            })
        })
        .collect();
    let Ok(bytes) = serde_json::to_vec(&goals) else {
        return false;
    };
    // SAFETY: the sink copies the borrowed bytes synchronously.
    unsafe { (out.put)(out.ctx, 0, Str::new(&bytes)) };
    true
}

unsafe extern "C" fn mob_experience_reward(raw: abi::EntityRef) -> u32 {
    // SAFETY: entity is borrowed for this call.
    unsafe { crate::content::entity(raw) }
        .filter(|entity| entity.get_mob().is_some())
        .map_or(0, |entity| entity.get_experience_reward(None))
}

unsafe extern "C" fn experience_orb_value(raw: abi::EntityRef) -> u32 {
    use pumpkin_core::entity::experience_orb::ExperienceOrbEntity;
    // SAFETY: entity is borrowed for this call.
    unsafe { crate::content::entity(raw) }
        .and_then(|entity| entity.cast_any().downcast_ref::<ExperienceOrbEntity>())
        .map_or(0, ExperienceOrbEntity::pickup_value)
}

unsafe extern "C" fn absorb_experience_orb(raw: abi::EntityRef, expected: u32) -> bool {
    use pumpkin_core::entity::experience_orb::ExperienceOrbEntity;
    // SAFETY: entity is borrowed for this call.
    unsafe { crate::content::entity(raw) }
        .and_then(|entity| entity.cast_any().downcast_ref::<ExperienceOrbEntity>())
        .is_some_and(|orb| orb.try_absorb(expected))
}

unsafe extern "C" fn experience_orb_snapshot(
    raw: abi::EntityRef,
    out: *mut abi::ExperienceOrbSnapshot,
) -> bool {
    use pumpkin_core::entity::experience_orb::ExperienceOrbEntity;
    if out.is_null() {
        return false;
    }
    // SAFETY: entity is borrowed for this call.
    let Some((value, count)) = (unsafe { crate::content::entity(raw) })
        .and_then(|entity| entity.cast_any().downcast_ref::<ExperienceOrbEntity>())
        .and_then(ExperienceOrbEntity::experience_snapshot)
    else {
        return false;
    };
    // SAFETY: the caller supplies writable storage for the snapshot.
    unsafe {
        out.write(abi::ExperienceOrbSnapshot {
            value,
            count,
            total: u64::from(value) * u64::from(count),
        });
    }
    true
}

unsafe extern "C" fn debit_experience_orb(
    raw: abi::EntityRef,
    expected: abi::ExperienceOrbSnapshot,
    amount: u64,
) -> bool {
    use pumpkin_core::entity::experience_orb::ExperienceOrbEntity;
    if expected.total != u64::from(expected.value) * u64::from(expected.count) {
        return false;
    }
    // SAFETY: entity is borrowed for this call.
    unsafe { crate::content::entity(raw) }
        .and_then(|entity| entity.cast_any().downcast_ref::<ExperienceOrbEntity>())
        .is_some_and(|orb| orb.try_debit_experience((expected.value, expected.count), amount))
}

struct CustomExplosion {
    immune: HashSet<u32>,
    protected: HashSet<i32>,
}

impl ExplosionDamageCalculator for CustomExplosion {
    fn get_block_explosion_resistance(
        &self,
        _: &Explosion,
        _: &World,
        _: &BlockPos,
        block: &Block,
        _: &pumpkin_data::fluid::FluidState,
    ) -> Option<f32> {
        Some(
            if self
                .immune
                .contains(&u32::from(block.default_state.id.as_u16()))
            {
                f32::MAX
            } else {
                0.0
            },
        )
    }

    fn should_block_explode(
        &self,
        _: &Explosion,
        _: &World,
        _: &BlockPos,
        block: &Block,
        _: f32,
    ) -> bool {
        !self
            .immune
            .contains(&u32::from(block.default_state.id.as_u16()))
    }

    fn should_damage_entity(&self, _: &Explosion, entity: &dyn EntityBase) -> bool {
        !self.protected.contains(&entity.get_entity().entity_id)
    }
}

unsafe extern "C" fn custom_explosion(
    source: abi::EntityRef,
    position: abi::Vec3,
    power: f32,
    destroy: bool,
    immune_states: *const u32,
    immune_count: usize,
    protected: *const i32,
    protected_count: usize,
) -> bool {
    if !power.is_finite()
        || power <= 0.0
        || power > 64.0
        || !position.0.iter().all(|v| v.is_finite())
        || immune_count > 4096
        || protected_count > 65536
        || immune_states.is_null()
        || protected.is_null()
    {
        return false;
    }
    // SAFETY: caller supplies a borrowed entity and valid slices for this call.
    let Some(source) = (unsafe { crate::content::entity(source) }) else {
        return false;
    };
    let calculator = CustomExplosion {
        // SAFETY: the caller guarantees the validated, borrowed slice for this call.
        immune: unsafe { std::slice::from_raw_parts(immune_states, immune_count) }
            .iter()
            .copied()
            .collect(),
        // SAFETY: the caller guarantees the validated, borrowed slice for this call.
        protected: unsafe { std::slice::from_raw_parts(protected, protected_count) }
            .iter()
            .copied()
            .collect(),
    };
    let world = source.get_entity().world.load_full();
    let [x, y, z] = position.0;
    let explosion = Explosion::new(
        power,
        Vector3::new(x, y, z),
        if destroy {
            BlockInteraction::Destroy
        } else {
            BlockInteraction::Keep
        },
    )
    .with_source(source)
    .with_damage_calculator(Arc::new(calculator));
    world.run_explosion(&explosion);
    true
}

fn valid_mob_explosion_power(power: f32) -> bool {
    power.is_finite() && power > 0.0 && power <= 64.0
}

unsafe extern "C" fn mob_explosion(
    raw: WorldRef,
    position: abi::Vec3,
    power: f32,
    fire: bool,
    source: i32,
) -> bool {
    use pumpkin_core::world::explosion::ExplosionInteraction;
    if !valid_mob_explosion_power(power) {
        return false;
    }
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(position)) = (
        (unsafe { world(raw) }).and_then(crate::content::shared),
        finite(position),
    ) else {
        return false;
    };
    if !world.is_loaded(&BlockPos::floored(position.x, position.y, position.z)) {
        return false;
    }
    let source = if source == -1 {
        None
    } else {
        let Some(entity) = world.get_entity_by_id(source) else {
            return false;
        };
        Some(entity)
    };
    let blast = Explosion::new(
        power,
        position,
        world.get_block_interaction(ExplosionInteraction::Mob),
    )
    .with_fire(fire);
    let blast = match source.as_deref() {
        Some(source) => blast.with_source(source),
        None => blast,
    };
    world.run_explosion(&blast);
    true
}

unsafe extern "C" fn teams_allow_damage(raw: WorldRef, owner: i32, target: i32) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let (Some(owner), Some(target)) = (
        world.get_entity_by_id(owner),
        world.get_entity_by_id(target),
    ) else {
        return false;
    };
    owner.do_teams_allow_damage(target.as_ref())
}

unsafe extern "C" fn projectile_left_owner(
    raw: WorldRef,
    owner: i32,
    min: abi::Vec3,
    max: abi::Vec3,
) -> bool {
    use pumpkin_core::entity::projectile::owner::ProjectileOwner;
    use pumpkin_util::math::boundingbox::BoundingBox;
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(min), Some(max)) = (unsafe { world(raw) }, finite(min), finite(max))
    else {
        return false;
    };
    if min.x > max.x || min.y > max.y || min.z > max.z {
        return false;
    }
    world.get_entity_by_id(owner).is_none_or(|owner| {
        ProjectileOwner::outside_owner_collision_box(&BoundingBox::new(min, max), owner.as_ref())
    })
}

unsafe extern "C" fn projectile_can_hit(
    raw: WorldRef,
    owner: i32,
    target: i32,
    left_owner: bool,
) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    let Some(target) = world.get_entity_by_id(target) else {
        return false;
    };
    target.can_be_hit_by_projectile()
        && (left_owner
            || world
                .get_entity_by_id(owner)
                .is_none_or(|owner| !owner.is_passenger_of_same_vehicle(target.as_ref())))
}

unsafe extern "C" fn ignite_at(raw: WorldRef, pos: abi::Pos, volume: f32) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(crate::content::shared) else {
        return false;
    };
    pumpkin_core::item::items::ignite::ignition::Ignition::ignite_at(
        &world,
        crate::content::block_pos(pos),
        volume,
    )
}

pub static EFFECTS: abi::EffectsV1 = abi::EffectsV1 {
    size: size_of::<abi::EffectsV1>(),
    play_sound,
    particles,
    play_entity_sound,
    particles_with_options,
    on_effect: crate::mobs::on_effect,
    boss_bar,
    remove_boss_bar,
    loop_music,
    stop_music,
    block_animation: crate::content::block_animation,
    start_entity_audio,
    stop_entity_audio,
    set_entity_silent,
    active_effects,
    fall_distance,
    entity_chatter,
    add_effect_with_flags: crate::entities::add_effect_with_flags,
    has_effect: crate::entities::has_effect,
    camera_impulse,
    screen_shake,
    debug_overlay,
    debug_allowed,
    debug_ground_path,
    debug_goals,
    mob_experience_reward,
    experience_orb_value,
    arrow_lifecycle: crate::content::bind_arrow_lifecycle,
    player_afterimage,
    custom_explosion,
    register_custom_effect: crate::custom_effects::register,
    effect_instance: crate::custom_effects::instance,
    emit_game_event,
    mob_sounds: crate::mobs::mob_sounds,
    play_player_sound,
    mob_explosion,
    teams_allow_damage,
    projectile_left_owner,
    projectile_can_hit,
    ignite_at,
    absorb_experience_orb,
    experience_orb_snapshot,
    debit_experience_orb,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absorb_experience_orb_rejects_stale_and_mismatched_values()
    -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{
            data::VanillaData,
            entity::{Entity, experience_orb::ExperienceOrbEntity},
        };
        use pumpkin_data::entity::EntityType;
        use pumpkin_util::math::vector3::Vector3;

        let root = std::env::temp_dir().join(format!("mmc-orb-absorb-{}", uuid::Uuid::new_v4()));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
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
            let orb = Arc::new(ExperienceOrbEntity::new(
                Entity::new(
                    world.clone(),
                    Vector3::new(0.0, 64.0, 0.0),
                    &EntityType::EXPERIENCE_ORB,
                ),
                7,
            ));
            assert!(world.add_entity_silent(orb.clone()));
            let base: &dyn EntityBase = orb.as_ref();
            let raw = (&raw const base).cast();
            // SAFETY: the borrowed orb stays alive for each call.
            assert!(!unsafe { absorb_experience_orb(raw, 7) });
            // SAFETY: null is an accepted invalid entity reference.
            assert!(!unsafe { absorb_experience_orb(std::ptr::null(), 7) });
            for _ in 0..3 {
                orb.tick(orb.as_ref(), &server);
            }
            // SAFETY: the Arc retains the entity even after removal.
            assert_eq!(unsafe { experience_orb_value(raw) }, 7);
            // SAFETY: raw borrows the retained entity for the call.
            assert!(!unsafe { absorb_experience_orb(raw, 6) });
            // SAFETY: raw borrows the retained entity for the call.
            assert!(unsafe { absorb_experience_orb(raw, 7) });
            // SAFETY: the Arc retains the removed entity.
            assert_eq!(unsafe { experience_orb_value(raw) }, 0);
            // SAFETY: the Arc retains the removed entity.
            assert!(!unsafe { absorb_experience_orb(raw, 7) });
            assert!(orb.get_entity().is_removed());
            assert!(world.get_entity_by_id(orb.get_entity().entity_id).is_none());
            drop(orb);
            server.shutdown().await;
            Ok::<_, Box<dyn std::error::Error>>(())
        })?;
        drop(runtime);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn guarded_experience_orb_debit_conserves_single_and_stacked_values()
    -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{
            data::VanillaData,
            entity::{Entity, experience_orb::ExperienceOrbEntity},
        };
        use pumpkin_data::entity::EntityType;
        use pumpkin_nbt::compound::NbtCompound;
        use pumpkin_util::math::vector3::Vector3;

        let root = std::env::temp_dir().join(format!("mmc-orb-debit-{}", uuid::Uuid::new_v4()));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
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
            let snapshot = |orb: &dyn EntityBase| {
                let mut value = abi::ExperienceOrbSnapshot::default();
                // SAFETY: the entity and writable output are borrowed for this call.
                unsafe { experience_orb_snapshot((&raw const orb).cast(), &mut value) }
                    .then_some(value)
            };
            let debit = |orb: &dyn EntityBase, expected, amount| {
                // SAFETY: the entity is borrowed for this call.
                unsafe { debit_experience_orb((&raw const orb).cast(), expected, amount) }
            };
            let single = Arc::new(ExperienceOrbEntity::new(
                Entity::new(
                    world.clone(),
                    Vector3::new(0.0, 64.0, 0.0),
                    &EntityType::EXPERIENCE_ORB,
                ),
                7,
            ));
            assert!(world.add_entity_silent(single.clone()));
            let initial = snapshot(single.as_ref()).ok_or("No single orb snapshot")?;
            assert_eq!(
                initial,
                abi::ExperienceOrbSnapshot {
                    value: 7,
                    count: 1,
                    total: 7,
                }
            );
            assert!(!debit(single.as_ref(), initial, 0));
            assert!(!debit(single.as_ref(), initial, 8));
            assert!(!debit(
                single.as_ref(),
                abi::ExperienceOrbSnapshot {
                    total: 8,
                    ..initial
                },
                1
            ));
            assert!(debit(single.as_ref(), initial, 3));
            let remainder = snapshot(single.as_ref()).ok_or("No partial orb snapshot")?;
            assert_eq!(
                remainder,
                abi::ExperienceOrbSnapshot {
                    value: 4,
                    count: 1,
                    total: 4,
                }
            );
            assert!(!debit(single.as_ref(), initial, 1));
            assert_eq!(snapshot(single.as_ref()), Some(remainder));
            assert!(debit(single.as_ref(), remainder, 4));
            assert!(single.get_entity().is_removed());
            assert_eq!(snapshot(single.as_ref()), None);
            assert!(!debit(single.as_ref(), remainder, 1));

            let stack = Arc::new(ExperienceOrbEntity::new(
                Entity::new(
                    world.clone(),
                    Vector3::new(0.0, 64.0, 0.0),
                    &EntityType::EXPERIENCE_ORB,
                ),
                1,
            ));
            let mut saved = NbtCompound::new();
            saved.put_short("Value", 7);
            saved.put_int("Count", 4);
            stack.read_custom_nbt(&saved);
            assert!(world.add_entity_silent(stack.clone()));
            let initial = snapshot(stack.as_ref()).ok_or("No stacked orb snapshot")?;
            assert_eq!(
                initial,
                abi::ExperienceOrbSnapshot {
                    value: 7,
                    count: 4,
                    total: 28,
                }
            );
            // Same total, different denomination and count: still stale.
            assert!(!debit(
                stack.as_ref(),
                abi::ExperienceOrbSnapshot {
                    value: 14,
                    count: 2,
                    total: 28,
                },
                9
            ));
            assert!(debit(stack.as_ref(), initial, 9));
            assert!(!debit(stack.as_ref(), initial, 1));
            let whole = snapshot(stack.as_ref()).ok_or("No whole units left")?;
            assert_eq!(
                whole,
                abi::ExperienceOrbSnapshot {
                    value: 7,
                    count: 2,
                    total: 14,
                }
            );
            let orbs: Vec<_> = world
                .entities
                .load()
                .iter()
                .filter_map(|entity| snapshot(entity.as_ref()).map(|value| (entity.clone(), value)))
                .collect();
            assert_eq!(orbs.len(), 2);
            assert_eq!(orbs.iter().map(|(_, value)| value.total).sum::<u64>(), 19);
            let (split, tail) = orbs
                .iter()
                .find(|(orb, _)| orb.get_entity().entity_id != stack.get_entity().entity_id)
                .ok_or("No fractional remainder orb")?;
            assert_eq!(
                *tail,
                abi::ExperienceOrbSnapshot {
                    value: 5,
                    count: 1,
                    total: 5,
                }
            );
            let mut saved = NbtCompound::new();
            stack.write_custom_nbt(&mut saved);
            assert_eq!(saved.get_short("Value"), Some(7));
            assert_eq!(saved.get_int("Count"), Some(2));
            assert!(debit(stack.as_ref(), whole, 7));
            let last = snapshot(stack.as_ref()).ok_or("No final whole unit")?;
            assert_eq!(
                last,
                abi::ExperienceOrbSnapshot {
                    value: 7,
                    count: 1,
                    total: 7,
                }
            );
            assert!(debit(stack.as_ref(), last, 7));
            assert!(debit(split.as_ref(), *tail, 5));
            assert!(stack.get_entity().is_removed());
            assert!(split.get_entity().is_removed());
            assert_eq!(snapshot(stack.as_ref()), None);
            assert_eq!(snapshot(split.as_ref()), None);
            drop(orbs);
            drop(stack);
            drop(single);
            server.shutdown().await;
            Ok::<_, Box<dyn std::error::Error>>(())
        })?;
        drop(runtime);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn mob_explosions_reject_unbounded_or_nonfinite_power() {
        for invalid in [0.0, -1.0, 64.01, f32::NAN, f32::INFINITY] {
            assert!(!valid_mob_explosion_power(invalid));
        }
        for valid in [0.01, 2.5, 3.5, 64.0] {
            assert!(valid_mob_explosion_power(valid));
        }
    }

    #[test]
    fn shake_snapshot_keeps_remaining_hold_and_clears_on_expiry() {
        let mut shake = Shake {
            entity: 1,
            radius: 20.0,
            amount: 1.5,
            held: 0.75,
            hold: 10,
            decay: 0.2,
            tick: 100,
            viewers: HashSet::new(),
        };
        shake.advance(104);
        assert_eq!(shake.hold, 6);
        assert_eq!(shake.amount, 1.5);
        shake.advance(110);
        assert_eq!(shake.amount, 0.0);
        assert_eq!(shake.hold, 0);
        shake.amount = 1.0;
        shake.advance(112);
        assert!((shake.amount - 0.6).abs() < 1e-6);
    }

    fn options(kind: u32) -> abi::ParticleOptions {
        abi::ParticleOptions {
            item: Str::new(b"minecraft:salmon"),
            kind,
            block_state: 1,
            rgb: 0x0012_3456,
            scale: 0.5,
        }
    }

    #[test]
    fn dust_payload_is_packed_rgb_then_scale() {
        assert_eq!(
            particle_payload(Particle::Dust, options(abi::PARTICLE_DUST)),
            Some(vec![0, 0x12, 0x34, 0x56, 0x3f, 0, 0, 0])
        );
        let mut invalid = options(abi::PARTICLE_DUST);
        invalid.scale = f32::NAN;
        assert!(particle_payload(Particle::Dust, invalid).is_none());
    }

    #[test]
    fn particle_options_must_match_the_particle_type() {
        assert!(particle_payload(Particle::Dust, options(abi::PARTICLE_ITEM)).is_none());
        assert!(particle_payload(Particle::Item, options(abi::PARTICLE_SIMPLE)).is_none());
        assert_eq!(
            particle_payload(Particle::Heart, options(abi::PARTICLE_SIMPLE)),
            Some(vec![])
        );
        assert_eq!(
            particle_payload(Particle::FallingDust, options(abi::PARTICLE_BLOCK)),
            Some(vec![1])
        );
    }

    #[test]
    fn legacy_particles_accept_only_option_free_types() {
        assert!(simple_particle(Particle::Heart));
        assert!(!simple_particle(Particle::Item));
        assert!(!simple_particle(Particle::Dust));
        assert!(!simple_particle(Particle::Block));
    }

    #[test]
    fn particle_spread_must_fit_packet_floats() {
        assert_eq!(
            particle_spread(abi::Vec3([0.25, 1.0, -0.5]))
                .map(|spread| (spread.x, spread.y, spread.z)),
            Some((0.25, 1.0, -0.5))
        );
        assert!(particle_spread(abi::Vec3([f64::MAX, 0.0, 0.0])).is_none());
        assert!(particle_spread(abi::Vec3([0.0, f64::NAN, 0.0])).is_none());
        assert!(particle_spread(abi::Vec3([0.0, 0.0, f64::NEG_INFINITY])).is_none());
    }

    #[test]
    fn item_payload_is_a_26_3_stack_template() {
        let mut expected = Vec::new();
        assert!(
            VarInt(i32::from(Item::SALMON.id))
                .encode(&mut expected)
                .is_ok()
        );
        expected.extend_from_slice(&[1, 0, 0]);
        assert_eq!(
            particle_payload(Particle::Item, options(abi::PARTICLE_ITEM)),
            Some(expected)
        );
    }
}
