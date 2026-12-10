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
        bossbar::BossbarFlags,
        entity_tracker::TrackedEntity,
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
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
struct CustomParticlePacket<'a> {
    particle: &'a str,
    position: [f64; 3],
    spread: [f32; 3],
    speed: f32,
    count: u32,
}

#[derive(Serialize)]
struct EntityAudioStartPacket<'a> {
    version: u8,
    entity: i32,
    uuid: &'a str,
    key: &'a str,
    source: u8,
    volume: f32,
    pitch: f32,
    duration: u32,
    #[serde(rename = "loop")]
    looping: bool,
    playback: &'a str,
}

#[derive(Serialize)]
struct EntityAudioUpdatePacket<'a> {
    version: u8,
    entity: i32,
    uuid: &'a str,
    key: &'a str,
    volume: f32,
    pitch: f32,
    duration: u32,
    update: bool,
    playback: &'a str,
}

#[derive(Serialize)]
struct EntityAudioStopPacket<'a> {
    version: u8,
    entity: i32,
    uuid: &'a str,
    key: &'a str,
    stop: bool,
}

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
    tracker: Option<Weak<TrackedEntity>>,
    uuid: Uuid,
    title: TextComponent,
    progress: f32,
    color: u8,
    style: u8,
    flags: u8,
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
    {
        let mut bars = crate::lock(&BARS);
        bars.retain(|_, bar| {
            let Some(player) = bar.lease.player.upgrade() else {
                return false;
            };
            if bar.lease.expired(&player, time)
                || bar.tracker.as_ref().is_some_and(|tracker| {
                    !tracker
                        .upgrade()
                        .is_some_and(|tracked| tracked.is_seen_by(&player.gameprofile.id))
                })
            {
                remove_bar(&player, &bar.uuid);
                return false;
            }
            true
        });
        if bars.capacity() > 64 && bars.len().saturating_mul(4) < bars.capacity() {
            bars.shrink_to_fit();
        }
    }
    {
        let mut music = crate::lock(&MUSIC);
        music.retain(|(_, key), lease| {
            let Some(player) = lease.player.upgrade() else {
                return false;
            };
            if lease.expired(&player, time) {
                stop_track(&player, key);
                return false;
            }
            true
        });
        if music.capacity() > 64 && music.len().saturating_mul(4) < music.capacity() {
            music.shrink_to_fit();
        }
    }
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
    let mut current = HashSet::new();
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
        current.clear();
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
        std::mem::swap(&mut shake.viewers, &mut current);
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
    let mut current = HashSet::new();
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
        current.clear();
        let mut payload = None;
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
            let Some(payload) = payload
                .get_or_insert_with(|| {
                    let duration = u32::try_from(audio.until - time).unwrap_or(u32::MAX);
                    let mut uuid_buf = Uuid::encode_buffer();
                    let mut playback_buf = Uuid::encode_buffer();
                    serde_json::to_vec(&EntityAudioStartPacket {
                        version: 1,
                        entity: audio.entity,
                        uuid: uuid.hyphenated().encode_lower(&mut uuid_buf),
                        key,
                        source: audio.source,
                        volume: audio.volume,
                        pitch: audio.pitch,
                        duration,
                        looping: audio.looping,
                        playback: audio.playback.hyphenated().encode_lower(&mut playback_buf),
                    })
                    .ok()
                })
                .as_deref()
            else {
                continue;
            };
            player.try_send_client_packet(&CCustomPayload::new("moddedmc:entity_audio", payload));
            player.try_send_client_packet(&CEntitySoundEffect::new(
                data_to_proto_sound(&sound_event(key)),
                SOURCES[usize::from(audio.source)],
                VarInt(audio.entity),
                audio.volume,
                audio.pitch,
                get_seed() as i64,
            ));
        }
        std::mem::swap(&mut audio.viewers, &mut current);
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
    upsert_boss_bar(
        &mut bars,
        &player_ref,
        id,
        &title,
        progress,
        color,
        style,
        0,
        ttl,
        None,
    );
    true
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn tracked_boss_bar(
    raw: WorldRef,
    source: abi::EntityRef,
    id: Str,
    default_title: Str,
    progress: f32,
    color: u8,
    style: u8,
    flags: u8,
) -> bool {
    // SAFETY: the world, entity and strings are borrowed for this call.
    let (Some(world), Some(source), id, default_title) = (
        unsafe { world(raw) },
        unsafe { crate::content::entity(source) },
        unsafe { id.str() },
        unsafe { default_title.str() },
    ) else {
        return false;
    };
    if !valid_key(id)
        || default_title.len() > 8192
        || !progress.is_finite()
        || color > 6
        || style > 4
        || BossbarFlags::from_bits(flags).is_none()
    {
        return false;
    }
    let source = source.get_entity();
    let Some(tracked) = world.entity_tracker.get_tracked_entity(source.entity_id) else {
        return false;
    };
    if tracked.entity.get_entity().entity_uuid != source.entity_uuid || !tracked.has_viewers() {
        return false;
    }
    let title = source.custom_name.load();
    let title = title
        .as_ref()
        .clone()
        .or_else(|| serde_json::from_str::<TextComponent>(default_title).ok());
    let Some(title) = title else {
        return false;
    };
    let progress = progress.clamp(0.0, 1.0);
    let players = world.players.load();
    let mut bars = crate::lock(&BARS);
    for player in players.iter() {
        if tracked.is_seen_by(&player.gameprofile.id) {
            upsert_boss_bar(
                &mut bars,
                player,
                id,
                &title,
                progress,
                color,
                style,
                flags,
                2,
                Some(Arc::downgrade(&tracked)),
            );
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn upsert_boss_bar(
    bars: &mut HashMap<Key, Bar>,
    player: &Arc<Player>,
    id: &str,
    title: &TextComponent,
    progress: f32,
    color: u8,
    style: u8,
    flags: u8,
    ttl: u32,
    tracker: Option<Weak<TrackedEntity>>,
) {
    let key = (player.entity_id(), id.to_owned());
    if let Some(bar) = bars.get_mut(&key) {
        if bar.lease.matches(player) {
            bar.lease = Lease::new(player, ttl);
            bar.tracker = tracker;
            if bar.title != *title {
                player.try_send_client_packet(&CBossEvent::new(
                    &bar.uuid,
                    BosseventAction::UpdateTile(title.clone()),
                ));
                bar.title.clone_from(title);
            }
            if bar.progress != progress {
                player.try_send_client_packet(&CBossEvent::new(
                    &bar.uuid,
                    BosseventAction::UpdateHealth(progress),
                ));
                bar.progress = progress;
            }
            if bar.color != color || bar.style != style {
                player.try_send_client_packet(&CBossEvent::new(
                    &bar.uuid,
                    BosseventAction::UpdateStyle {
                        color: VarInt(i32::from(color)),
                        dividers: VarInt(i32::from(style)),
                    },
                ));
                bar.color = color;
                bar.style = style;
            }
            if bar.flags != flags {
                player.try_send_client_packet(&CBossEvent::new(
                    &bar.uuid,
                    BosseventAction::UpdateFlags(flags),
                ));
                bar.flags = flags;
            }
            return;
        }
        if let Some(old) = bar.lease.player.upgrade() {
            remove_bar(&old, &bar.uuid);
        }
    }
    let uuid = Uuid::new_v4();
    player.try_send_client_packet(&CBossEvent::new(
        &uuid,
        BosseventAction::Add {
            title: title.clone(),
            health: progress,
            color: VarInt(i32::from(color)),
            division: VarInt(i32::from(style)),
            flags,
        },
    ));
    bars.insert(
        key,
        Bar {
            lease: Lease::new(player, ttl),
            tracker,
            uuid,
            title: title.clone(),
            progress,
            color,
            style,
            flags,
        },
    );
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

unsafe extern "C" fn play_block_break_sound(
    raw: WorldRef,
    position: abi::Vec3,
    state: u32,
    source: u8,
    volume: f32,
    pitch: f32,
) -> bool {
    // SAFETY: the world is borrowed for the active callback.
    unsafe { play_block_material_sound(raw, position, state, source, volume, pitch, false) }
}

unsafe extern "C" fn play_block_hit_sound(
    raw: WorldRef,
    position: abi::Vec3,
    state: u32,
    source: u8,
    volume: f32,
    pitch: f32,
) -> bool {
    // SAFETY: the world is borrowed for the active callback.
    unsafe { play_block_material_sound(raw, position, state, source, volume, pitch, true) }
}

unsafe fn play_block_material_sound(
    raw: WorldRef,
    position: abi::Vec3,
    state: u32,
    source: u8,
    volume: f32,
    pitch: f32,
    hit: bool,
) -> bool {
    // SAFETY: the world is borrowed for the active callback.
    let (Some(world), Some(position), Some(state), Some(&category)) = (
        unsafe { world(raw) },
        finite(position),
        BlockStateId::from_runtime_id(state),
        SOURCES.get(usize::from(source)),
    ) else {
        return false;
    };
    if !volume.is_finite() || !pitch.is_finite() {
        return false;
    }
    let state = state.to_state();
    let sound = match state.custom_sound_profile() {
        Some(profile) if hit => profile.hit_sound,
        Some(profile) => profile.break_sound,
        None if hit => state.get_sound_type().hit_sound,
        None => state.get_sound_type().break_sound,
    };
    world.play_sound_fine(sound, category, &position, volume, pitch);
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
pub unsafe extern "C" fn start_entity_audio(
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
    if !valid_key(key) || !valid_audio_parameters(volume, pitch, duration) {
        return false;
    }
    let Some(entity) = world.get_entity_by_id(entity) else {
        return false;
    };
    let emitter = entity.get_entity();
    let playback = Uuid::new_v4();
    let mut uuid_buf = Uuid::encode_buffer();
    let mut playback_buf = Uuid::encode_buffer();
    let Ok(payload) = serde_json::to_vec(&EntityAudioStartPacket {
        version: 1,
        entity: emitter.entity_id,
        uuid: emitter.entity_uuid.hyphenated().encode_lower(&mut uuid_buf),
        key,
        source,
        volume,
        pitch,
        duration,
        looping,
        playback: playback.hyphenated().encode_lower(&mut playback_buf),
    }) else {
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

fn valid_audio_parameters(volume: f32, pitch: f32, duration: u32) -> bool {
    volume.is_finite()
        && volume >= 0.0
        && pitch.is_finite()
        && pitch > 0.0
        && (1..=i32::MAX as u32).contains(&duration)
}

pub unsafe extern "C" fn update_entity_audio(
    raw: WorldRef,
    entity: i32,
    key: Str,
    volume: f32,
    pitch: f32,
    duration: u32,
) -> bool {
    // SAFETY: the world and key are borrowed for this call.
    let (Some(world), key) = (unsafe { world(raw) }, unsafe { key.str() }) else {
        return false;
    };
    if !valid_key(key) || !valid_audio_parameters(volume, pitch, duration) {
        return false;
    }
    let Some(entity) = world.get_entity_by_id(entity) else {
        return false;
    };
    let emitter = entity.get_entity();
    let audio_key = (world.uuid, emitter.entity_uuid, key.to_owned());
    let time = now();
    let mut loops = crate::lock(&AUDIO_LOOPS);
    let Some(audio) = loops
        .get_mut(&audio_key)
        .filter(|audio| audio.entity == emitter.entity_id && audio.until > time)
    else {
        return false;
    };
    let mut uuid_buf = Uuid::encode_buffer();
    let mut playback_buf = Uuid::encode_buffer();
    let Ok(payload) = serde_json::to_vec(&EntityAudioUpdatePacket {
        version: 1,
        entity: emitter.entity_id,
        uuid: emitter.entity_uuid.hyphenated().encode_lower(&mut uuid_buf),
        key,
        volume,
        pitch,
        duration,
        update: true,
        playback: audio.playback.hyphenated().encode_lower(&mut playback_buf),
    }) else {
        return false;
    };
    audio.volume = volume;
    audio.pitch = pitch;
    audio.until = time.saturating_add(u64::from(duration));
    world.send_to_tracking_players_and_self(
        emitter,
        &CCustomPayload::new("moddedmc:entity_audio", &payload),
    );
    true
}

pub fn entity_audio_active(world: Uuid, entity: Uuid, key: &str) -> bool {
    crate::lock(&AUDIO_LOOPS)
        .get(&(world, entity, key.to_owned()))
        .is_some_and(|audio| audio.until > now())
}

pub unsafe extern "C" fn stop_entity_audio(raw: WorldRef, entity: i32, key: Str) -> bool {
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
    let mut uuid_buf = Uuid::encode_buffer();
    let Ok(payload) = serde_json::to_vec(&EntityAudioStopPacket {
        version: 1,
        entity: emitter.entity_id,
        uuid: emitter.entity_uuid.hyphenated().encode_lower(&mut uuid_buf),
        key,
        stop: true,
    }) else {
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
        (Particle::EntityEffect, abi::PARTICLE_ENTITY_EFFECT) => {
            data.extend_from_slice(&options.rgb.to_be_bytes());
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
    send_particle(
        world, particle, position, spread, speed, count, &data, viewer,
    )
}

fn item_stack_particle_payload(stack: Str) -> Option<Vec<u8>> {
    if stack.len == 0 || stack.ptr.is_null() {
        return None;
    }
    let stack = crate::stacks::read_stack(stack)?;
    if stack.is_empty() {
        return None;
    }
    let mut data = Vec::new();
    // The template serializer applies the same native item projection as inventories.
    ItemStackTemplateSerializer::from(stack)
        .write(&mut data)
        .ok()?;
    Some(data)
}

unsafe extern "C" fn item_stack_particles(
    raw: WorldRef,
    stack: Str,
    position: abi::Vec3,
    spread: abi::Vec3,
    speed: f32,
    count: u32,
    viewer: i32,
) -> bool {
    // SAFETY: world is borrowed for this call.
    let (Some(world), Some(position), Some(spread), true) = (
        unsafe { world(raw) },
        finite(position),
        particle_spread(spread),
        speed.is_finite() && viewer >= -1,
    ) else {
        return false;
    };
    let Some(data) = item_stack_particle_payload(stack) else {
        return false;
    };
    send_particle(
        world,
        Particle::Item,
        position,
        spread,
        speed,
        count,
        &data,
        viewer,
    )
}

#[allow(clippy::too_many_arguments)]
fn send_particle(
    world: &World,
    particle: Particle,
    position: Vector3<f64>,
    spread: Vector3<f32>,
    speed: f32,
    count: u32,
    data: &[u8],
    viewer: i32,
) -> bool {
    let packet = CParticle::new(
        false,
        false,
        position,
        spread,
        speed,
        i32::try_from(count).unwrap_or(i32::MAX),
        VarInt(i32::from(particle.to_id())),
        data,
    );
    if viewer == -1 {
        for player in world.players.load().iter() {
            if (player.position() - position).length_squared() <= 32.0 * 32.0 {
                player.try_send_client_packet(&packet);
            }
        }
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

unsafe extern "C" fn custom_particles(
    raw: WorldRef,
    particle: Str,
    position: abi::Vec3,
    spread: abi::Vec3,
    speed: f32,
    count: u32,
    radius: f32,
) -> bool {
    // SAFETY: the world and particle id are borrowed for this call.
    let (Some(world), name) = (unsafe { world(raw) }, unsafe { particle.str() }) else {
        return false;
    };
    let (Some(at), Some(spread)) = (finite(position), particle_spread(spread)) else {
        return false;
    };
    if !crate::content_pack::valid_model(name)
        || !name.contains(':')
        || name.len() > 256
        || !speed.is_finite()
        || !radius.is_finite()
        || !(0.0..=512.0).contains(&radius)
        || count > 4096
    {
        return false;
    }
    let players = world.players.load();
    if players.is_empty() {
        return true;
    }
    let radius_sq = f64::from(radius).powi(2);
    let mut payload: Option<Vec<u8>> = None;
    for player in players.iter() {
        let pos = player.position();
        if (pos.x - at.x).powi(2) + (pos.y - at.y).powi(2) + (pos.z - at.z).powi(2) <= radius_sq {
            let bytes = payload.get_or_insert_with(|| {
                serde_json::to_vec(&CustomParticlePacket {
                    particle: name,
                    position: position.0,
                    spread: [spread.x, spread.y, spread.z],
                    speed,
                    count,
                })
                .unwrap_or_default()
            });
            if bytes.is_empty() {
                return false;
            }
            player.try_send_client_packet(&CCustomPayload::new("moddedmc:custom_particles", bytes));
        }
    }
    true
}

unsafe extern "C" fn private_custom_particle(
    raw: abi::EntityRef,
    particle: Str,
    position: abi::Vec3,
    velocity: abi::Vec3,
) -> bool {
    // SAFETY: the entity and particle ID are borrowed for the call.
    let (Some(player), name) = (
        unsafe { crate::content::entity(raw) }.and_then(EntityBase::get_player),
        unsafe { particle.str() },
    ) else {
        return false;
    };
    let (Some(at), Some(velocity)) = (finite(position), particle_spread(velocity)) else {
        return false;
    };
    if !crate::content_pack::valid_model(name)
        || !name.contains(':')
        || name.len() > 256
        || (player.position() - at).length_squared() > 128. * 128.
    {
        return false;
    }
    let Ok(bytes) = serde_json::to_vec(&CustomParticlePacket {
        particle: name,
        position: position.0,
        spread: [velocity.x, velocity.y, velocity.z],
        speed: 1.0,
        count: 0,
    }) else {
        return false;
    };
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:custom_particles", &bytes));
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

unsafe extern "C" fn held_item_animation(
    raw: abi::EntityRef,
    animation: Str,
    main_hand: bool,
) -> bool {
    const MAX_ANIMATION_ID: usize = 256;
    // SAFETY: the player and animation ID are borrowed for the call.
    let (Some(player), animation) = (
        unsafe { crate::content::entity(raw) }.and_then(EntityBase::get_player),
        unsafe { animation.str() },
    ) else {
        return false;
    };
    if animation.len() > MAX_ANIMATION_ID || !crate::valid_id(animation) {
        return false;
    }
    let mut payload = [0; MAX_ANIMATION_ID + 1];
    payload[0] = u8::from(main_hand);
    let len = 1 + animation.len();
    payload[1..len].copy_from_slice(animation.as_bytes());
    player.try_send_client_packet(&CCustomPayload::new(
        "moddedmc:held_item_animation",
        &payload[..len],
    ));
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

fn boat_acceleration_payload(mount: i32, uuid: Uuid, factor: f32) -> Option<[u8; 25]> {
    if !(0.05..=1.0).contains(&factor) {
        return None;
    }
    let mut data = [1; 25];
    data[1..5].copy_from_slice(&mount.to_be_bytes());
    data[5..21].copy_from_slice(uuid.as_bytes());
    data[21..25].copy_from_slice(&factor.to_be_bytes());
    Some(data)
}

unsafe extern "C" fn boat_acceleration(raw: abi::EntityRef, factor: f32) -> bool {
    // SAFETY: the caller borrows the entity handle for this call.
    let Some(player) = (unsafe { crate::content::entity(raw) }).and_then(EntityBase::get_player)
    else {
        return false;
    };
    let Some(mount) = player.get_entity().get_vehicle() else {
        return false;
    };
    let entity = mount.get_entity();
    if entity.entity_type.boat.is_none()
        || crate::mobs::registered_kind(mount.as_ref()).is_some()
        || mount
            .get_controlling_passenger()
            .is_none_or(|driver| driver.get_entity().entity_id != player.entity_id())
    {
        return false;
    }
    let Some(payload) = boat_acceleration_payload(entity.entity_id, entity.entity_uuid, factor)
    else {
        return false;
    };
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:boat_acceleration", &payload));
    true
}

#[test]
fn boat_acceleration_encodes_a_bounded_versioned_lease() -> Result<(), &'static str> {
    let uuid = Uuid::from_bytes([0x12; 16]);
    let data = boat_acceleration_payload(42, uuid, 0.25).ok_or("valid boat lease rejected")?;
    assert_eq!(&data[..5], &[1, 0, 0, 0, 42]);
    assert_eq!(&data[5..21], uuid.as_bytes());
    assert_eq!(&data[21..], &[0x3e, 0x80, 0, 0]);
    assert!(boat_acceleration_payload(42, uuid, f32::NAN).is_none());
    assert!(boat_acceleration_payload(42, uuid, 0.04).is_none());
    Ok(())
}

fn mounted_view_payload(
    mount: i32,
    uuid: Uuid,
    action: &str,
    pose: abi::MountedView,
) -> Option<Vec<u8>> {
    if action.is_empty()
        || action.len() > 128
        || !crate::content_pack::valid_model(action)
        || !pose
            .offset
            .into_iter()
            .all(|value| (-32.0..=32.0).contains(&value))
        || !(-180.0..=180.0).contains(&pose.yaw)
        || !(-90.0..=90.0).contains(&pose.pitch)
        || !(-8.0..=8.0).contains(&pose.forward)
    {
        return None;
    }
    let mut data = Vec::with_capacity(46 + action.len());
    data.push(1);
    data.extend_from_slice(&mount.to_be_bytes());
    data.extend_from_slice(uuid.as_bytes());
    for value in pose
        .offset
        .into_iter()
        .chain([pose.yaw, pose.pitch, pose.forward])
    {
        data.extend_from_slice(&value.to_be_bytes());
    }
    data.push(action.len() as u8);
    data.extend_from_slice(action.as_bytes());
    Some(data)
}

unsafe extern "C" fn mounted_view(
    raw: abi::EntityRef,
    action: Str,
    pose: *const abi::MountedView,
) -> bool {
    // SAFETY: all arguments are borrowed for the synchronous call.
    let (Some(player), action, Some(&pose)) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            action.str(),
            pose.as_ref(),
        )
    }) else {
        return false;
    };
    let Some(mount) = player.get_entity().get_vehicle() else {
        return false;
    };
    let entity = mount.get_entity();
    let Some(mut payload) =
        mounted_view_payload(entity.entity_id, entity.entity_uuid, action, pose)
    else {
        return false;
    };
    if crate::player_actions::mounted_pointer_lease(
        player,
        entity.entity_id,
        entity.entity_uuid,
        action,
    ) {
        payload[0] = 2;
    }
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:mounted_view", &payload));
    true
}

unsafe extern "C" fn offer_mounted_use(raw: abi::EntityRef, action: Str) -> bool {
    // SAFETY: the entity and action ID are borrowed for the call.
    let (Some(player), action) = (
        unsafe { crate::content::entity(raw) }.and_then(EntityBase::get_player),
        unsafe { action.str() },
    ) else {
        return false;
    };
    let Some(mount) = player.get_entity().get_vehicle() else {
        return false;
    };
    let entity = mount.get_entity();
    let Some(mut payload) = mounted_view_payload(
        entity.entity_id,
        entity.entity_uuid,
        action,
        abi::MountedView {
            offset: [0.; 3],
            yaw: 0.,
            pitch: 0.,
            forward: 0.,
        },
    ) else {
        return false;
    };
    payload[0] = 3;
    player.try_send_client_packet(&CCustomPayload::new("moddedmc:mounted_view", &payload));
    true
}

#[test]
fn mounted_view_rejects_unbounded_or_invalid_values() -> Result<(), &'static str> {
    let id = Uuid::from_bytes([0x12; 16]);
    let mut pose = abi::MountedView {
        offset: [1., 2., 3.],
        yaw: 90.,
        pitch: 15.,
        forward: 0.75,
    };
    let payload =
        mounted_view_payload(42, id, "test:aim", pose).ok_or("valid mounted view rejected")?;
    assert_eq!(&payload[..5], &[1, 0, 0, 0, 42]);
    assert_eq!(&payload[5..21], id.as_bytes());
    assert_eq!(&payload[45..], b"\x08test:aim");
    assert!(mounted_view_payload(42, id, "", pose).is_none());
    assert!(mounted_view_payload(42, id, "test:bad key", pose).is_none());
    pose.pitch = 91.;
    assert!(mounted_view_payload(42, id, "test:aim", pose).is_none());
    Ok(())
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
    let snapshot = abi::ExperienceOrbSnapshot {
        value,
        count,
        total: u64::from(value) * u64::from(count),
    };
    // SAFETY: the caller supplies writable storage for the snapshot.
    unsafe { out.write(snapshot) };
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
    // SAFETY: the same borrowed source and slices are forwarded unchanged.
    unsafe {
        custom_explosion_with_fire(
            source,
            position,
            power,
            destroy,
            false,
            immune_states,
            immune_count,
            protected,
            protected_count,
        )
    }
}

unsafe extern "C" fn custom_explosion_with_fire(
    source: abi::EntityRef,
    position: abi::Vec3,
    power: f32,
    destroy: bool,
    fire: bool,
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
    .with_fire(fire)
    .with_source(source)
    .with_damage_calculator(Arc::new(calculator));
    world.run_explosion(&explosion);
    true
}

unsafe extern "C" fn entity_explosion_keep(
    source: abi::EntityRef,
    position: abi::Vec3,
    power: f32,
    damage_type: Str,
) -> bool {
    if !valid_explosion_power(power) {
        return false;
    }
    // SAFETY: the source is borrowed synchronously.
    let (Some(source), Some(position)) =
        (unsafe { crate::content::entity(source) }, finite(position))
    else {
        return false;
    };
    let world = source.get_entity().world.load_full();
    let Some(damage_type) = explosion_damage_type(&world, damage_type) else {
        return false;
    };
    if !world.is_loaded(&BlockPos::floored(position.x, position.y, position.z)) {
        return false;
    }
    let explosion = Explosion::new(power, position, BlockInteraction::Keep)
        .with_source(source)
        .with_damage_type(damage_type);
    world.run_explosion(&explosion);
    true
}

fn explosion_damage_type(world: &World, damage: Str) -> Option<pumpkin_data::damage::DamageType> {
    use pumpkin_data::damage::DamageType;
    if damage.len == 0 || damage.len > 256 || damage.ptr.is_null() {
        return None;
    }
    // SAFETY: the callers lend the validated damage key for the synchronous call.
    let key = std::str::from_utf8(unsafe { damage.bytes() }).ok()?;
    world
        .server
        .upgrade()?
        .datapack_manager
        .get_damage_type(key)
        .or_else(|| DamageType::from_name(key.strip_prefix("minecraft:").unwrap_or(key)))
}

fn valid_explosion_power(power: f32) -> bool {
    power.is_finite() && power > 0.0 && power <= 64.0
}

pub static WORLD_EXPLOSION: abi::WorldExplosionV1 = abi::WorldExplosionV1 {
    size: size_of::<abi::WorldExplosionV1>(),
    explode_keep: world_explosion_keep,
};

unsafe extern "C" fn world_explosion_keep(raw: WorldRef, position: abi::Vec3, power: f32) -> bool {
    // SAFETY: the world is borrowed for this call.
    let (Some(world), Some(position)) = (
        (unsafe { world(raw) }).and_then(crate::content::shared),
        finite(position),
    ) else {
        return false;
    };
    explode_keep(&world, position, power)
}

fn explode_keep(world: &Arc<World>, position: Vector3<f64>, power: f32) -> bool {
    use pumpkin_core::world::explosion::ExplosionInteraction;

    let cell = BlockPos::floored_v(position);
    if !valid_explosion_power(power) || !world.is_in_build_limit(cell) || !world.is_loaded(&cell) {
        return false;
    }
    world.explode(position, power, ExplosionInteraction::None);
    true
}

unsafe extern "C" fn mob_explosion(
    raw: WorldRef,
    position: abi::Vec3,
    power: f32,
    fire: bool,
    source: i32,
) -> bool {
    use pumpkin_core::world::explosion::ExplosionInteraction;
    if !(0.0..=1453.0).contains(&power) {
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
    if power > 64.0 {
        return world.queue_mob_explosion(position, power, fire, source.as_ref());
    }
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

unsafe extern "C" fn queue_mob_explosion(
    raw: WorldRef,
    id: *const [u8; 16],
    position: abi::Vec3,
    power: f32,
    fire: bool,
    owner: *const [u8; 16],
) -> bool {
    // SAFETY: the world and both UUID arrays are borrowed for this call.
    let (world, id, owner) = unsafe { (world(raw), id.as_ref(), owner.as_ref()) };
    let (Some(world), Some(&id), Some(&owner), Some(position)) =
        (world, id, owner, finite(position))
    else {
        return false;
    };
    if !world.is_loaded(&BlockPos::floored(position.x, position.y, position.z)) {
        return false;
    }
    world.queue_mob_explosion_job(
        uuid::Uuid::from_bytes(id),
        position,
        power,
        fire,
        (owner != [0; 16]).then(|| uuid::Uuid::from_bytes(owner)),
    )
}

unsafe extern "C" fn block_explosion(
    raw: WorldRef,
    position: abi::Vec3,
    power: f32,
    fire: bool,
    damage_type: Str,
) -> bool {
    use pumpkin_core::world::explosion::ExplosionInteraction;
    if !valid_explosion_power(power) {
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
    let Some(damage_type) = explosion_damage_type(&world, damage_type) else {
        return false;
    };
    let blast = Explosion::new(
        power,
        position,
        world.get_block_interaction(ExplosionInteraction::Block),
    )
    .with_fire(fire)
    .with_damage_type(damage_type);
    world.run_explosion(&blast);
    true
}

unsafe extern "C" fn teams_allow_collision(entity: abi::EntityRef, target: abi::EntityRef) -> bool {
    // SAFETY: the two entity handles are borrowed for the call.
    let (Some(entity), Some(target)) = (unsafe { crate::content::entity(entity) }, unsafe {
        crate::content::entity(target)
    }) else {
        return false;
    };
    pumpkin_core::entity::living::is_allowed_by_team_rules(
        entity.get_team().as_ref(),
        target.get_team().as_ref(),
    )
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

fn world_pvp_allowed(world: &World) -> bool {
    world.level_info.load().game_rules.pvp
        && world
            .server
            .upgrade()
            .is_some_and(|server| server.advanced_config.pvp.enabled)
}

unsafe extern "C" fn pvp_allowed(raw: WorldRef) -> bool {
    // SAFETY: the world is borrowed for this call.
    (unsafe { world(raw) }).is_some_and(world_pvp_allowed)
}

unsafe extern "C" fn can_harm_player(raw: WorldRef, attacker: i32, target: i32) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if !world_pvp_allowed(world) {
        return false;
    }
    let (Some(attacker), Some(target)) = (
        world.get_entity_by_id(attacker),
        world.get_entity_by_id(target),
    ) else {
        return false;
    };
    attacker.get_player().is_some()
        && target.get_player().is_some()
        && attacker.do_teams_allow_damage(target.as_ref())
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

unsafe extern "C" fn spawn_visual_lightning(raw: WorldRef, position: abi::Vec3) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(crate::content::shared) else {
        return false;
    };
    let Some(position) = finite(position) else {
        return false;
    };
    let lightning = pumpkin_core::entity::r#type::from_type(
        &pumpkin_data::entity::EntityType::LIGHTNING_BOLT,
        position,
        &world,
        Uuid::new_v4(),
    );
    let Some(bolt) = lightning
        .cast_any()
        .downcast_ref::<pumpkin_core::entity::lightning::LightningBoltEntity>()
    else {
        return false;
    };
    bolt.set_visual_only(true);
    world.spawn_entity(lightning)
}

unsafe extern "C" fn status_effect_in_tag(raw: abi::EntityRef, effect: Str, tag: Str) -> bool {
    // SAFETY: the host borrows the entity and the two identifiers synchronously.
    let (Some(entity), Some(effect), tag) = (unsafe {
        (
            crate::content::entity(raw),
            pumpkin_core::entity::effect::resolve_status_effect(effect.str()),
            tag.str(),
        )
    }) else {
        return false;
    };
    entity
        .get_entity()
        .world
        .load()
        .server
        .upgrade()
        .is_some_and(|server| {
            server
                .datapack_manager
                .status_effect_tag_contains(tag, effect)
        })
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
    custom_explosion_with_fire,
    spawn_visual_lightning,
    custom_particles,
    pvp_allowed,
    experience_orb_snapshot,
    debit_experience_orb,
    can_harm_player,
    item_stack_particles,
    block_explosion,
    enable_full_hunger_food_use: crate::custom_effects::allow_full_hunger_food,
    natural_regeneration: crate::custom_effects::natural_regeneration,
    set_food_exhaustion: crate::custom_effects::set_food_exhaustion,
    boat_acceleration,
    mounted_view,
    play_block_break_sound,
    status_effect_in_tag,
    private_custom_particle,
    offer_mounted_use,
    teams_allow_collision,
    queue_mob_explosion,
    mob_sound_profile: crate::mobs::mob_sound_profile,
    tracked_boss_bar,
    alternate_mob_sounds: crate::mobs::alternate_mob_sounds,
    entity_explosion_keep,
    play_block_hit_sound,
    held_item_animation,
    custom_effect_policy: crate::custom_effects::policy,
    set_living_health: crate::custom_effects::set_living_health,
};

pub static LIGHTNING: abi::LightningV1 = abi::LightningV1 {
    size: size_of::<abi::LightningV1>(),
    dimension_flags,
    rods,
    spawn: spawn_lightning,
    on_first_strike,
};

unsafe extern "C" fn dimension_flags(raw: WorldRef) -> u8 {
    // SAFETY: the world is borrowed for this call.
    (unsafe { world(raw) }).map_or(0, |world| {
        u8::from(world.dimension.has_skylight) | (u8::from(world.dimension.has_ceiling) << 1)
    })
}

unsafe extern "C" fn rods(
    raw: WorldRef,
    center: abi::Pos,
    radius: u32,
    ctx: *mut std::ffi::c_void,
    visit: abi::RodVisit,
) -> bool {
    use pumpkin_data::poi_type::PoiType;
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }) else {
        return false;
    };
    if radius > 128 || center.x.unsigned_abs() > 30_000_000 || center.z.unsigned_abs() > 30_000_000
    {
        return false;
    }
    let candidates = world
        .portal_poi
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_in_square(
            crate::content::block_pos(center),
            radius as i32,
            Some("minecraft:lightning_rod"),
        );
    let radius = i64::from(radius);
    for pos in candidates {
        let dx = i64::from(pos.0.x) - i64::from(center.x);
        let dy = i64::from(pos.0.y) - i64::from(center.y);
        let dz = i64::from(pos.0.z) - i64::from(center.z);
        if dx.abs() > radius
            || dy.abs() > radius
            || dz.abs() > radius
            || dx * dx + dy * dy + dz * dz > radius * radius
        {
            continue;
        }
        if !world
            .get_block_state_id_if_loaded(&pos)
            .is_some_and(|state| {
                state.is_vanilla()
                    && PoiType::from_state_id(state.as_u16()) == Some(PoiType::LightningRod)
            })
        {
            continue;
        }
        // SAFETY: the caller lends the visitor and context throughout this synchronous query.
        unsafe {
            visit(
                ctx,
                abi::Pos {
                    x: pos.0.x,
                    y: pos.0.y,
                    z: pos.0.z,
                },
            );
        }
    }
    true
}

unsafe extern "C" fn spawn_lightning(raw: WorldRef, position: abi::Vec3, marker: u64) -> bool {
    // SAFETY: the world is borrowed for this call.
    let Some(world) = (unsafe { world(raw) }).and_then(crate::content::shared) else {
        return false;
    };
    let Some(position) = finite(position) else {
        return false;
    };
    if position.x.abs() > 30_000_000.0
        || position.z.abs() > 30_000_000.0
        || position.y.abs() > 30_000_000.0
    {
        return false;
    }
    let pos = BlockPos::floored(position.x, position.y, position.z);
    if !world.has_chunks_at(pos.0.x, pos.0.z, pos.0.x, pos.0.z) {
        return false;
    }
    let lightning = pumpkin_core::entity::r#type::from_type(
        &pumpkin_data::entity::EntityType::LIGHTNING_BOLT,
        position,
        &world,
        Uuid::new_v4(),
    );
    let Some(bolt) = lightning
        .cast_any()
        .downcast_ref::<pumpkin_core::entity::lightning::LightningBoltEntity>()
    else {
        return false;
    };
    bolt.set_origin(marker) && world.spawn_entity(lightning)
}

static STRIKE_CALLBACKS: crate::native::HookList<abi::FirstStrikeFn> =
    crate::native::HookList::new();

unsafe extern "C" fn on_first_strike(reg: abi::Reg, callback: abi::FirstStrikeFn) -> i32 {
    // SAFETY: live staging for this registration.
    let slot = &mut unsafe { crate::native::staging(reg) }.on_first_strike;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

pub fn register_first_strike(callback: abi::FirstStrikeFn) {
    STRIKE_CALLBACKS.push(callback);
}

pub fn first_strike(world: &World, pos: Vector3<f64>, marker: Option<u64>) {
    let Some(callbacks) = STRIKE_CALLBACKS.snapshot() else {
        return;
    };
    for &callback in callbacks.iter() {
        // SAFETY: the world lives throughout the synchronous callback; the mod stays loaded.
        unsafe {
            callback(
                ptr::from_ref(world).cast(),
                abi::Vec3([pos.x, pos.y, pos.z]),
                marker.is_some(),
                marker.unwrap_or_default(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_audio_lease_requires_finite_values_and_positive_duration() {
        assert!(valid_audio_parameters(0.0, 1.0, 20));
        assert!(!valid_audio_parameters(f32::INFINITY, 1.0, 20));
        assert!(!valid_audio_parameters(1.0, 0.0, 20));
        assert!(!valid_audio_parameters(1.0, 1.0, 0));
        assert!(!valid_audio_parameters(1.0, 1.0, u32::MAX));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn player_harm_respects_live_pvp_and_friendly_fire()
    -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{
            data::VanillaData,
            net::{ClientPlatform, GameProfile, PlayerConfig, SimulatedPlayerClient},
            world::scoreboard::{CollisionRule, NameTagVisibility, Team},
        };
        use pumpkin_data::game_rules::{GameRule, GameRuleValue};
        use pumpkin_util::{GameMode, text::color::NamedColor};

        let root = std::env::temp_dir().join(format!("mmc-pvp-{}", Uuid::new_v4()));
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
        let make_player = |name: &str| {
            Arc::new(Player::new(
                Arc::new(ClientPlatform::SimulatedPlayer(
                    SimulatedPlayerClient::default(),
                )),
                GameProfile {
                    id: Uuid::new_v4(),
                    name: name.into(),
                    properties: Arc::new(Vec::new()).into(),
                    profile_actions: None,
                },
                PlayerConfig::default(),
                &world,
                GameMode::Survival,
            ))
        };
        let attacker = make_player("PvpAttacker");
        let target = make_player("PvpTarget");
        world.add_player(&attacker)?;
        world.add_player(&target)?;
        let raw = Arc::as_ptr(&world).cast();
        let query = || {
            // SAFETY: the world remains alive for both queries.
            unsafe {
                (
                    pvp_allowed(raw),
                    can_harm_player(raw, attacker.entity_id(), target.entity_id()),
                )
            }
        };
        assert_eq!(query(), (true, true));
        assert!(world.set_game_rule(&GameRule::Pvp, GameRuleValue::Bool(false)));
        assert_eq!(query(), (false, false));
        assert!(world.set_game_rule(&GameRule::Pvp, GameRuleValue::Bool(true)));
        let mut team = Team {
            name: "test".into(),
            display_name: TextComponent::empty(),
            options: 0,
            nametag_visibility: NameTagVisibility::Always,
            collision_rule: CollisionRule::Always,
            color: NamedColor::White,
            player_prefix: TextComponent::empty(),
            player_suffix: TextComponent::empty(),
            players: vec!["PvpAttacker".into(), "PvpTarget".into()],
        };
        world
            .scoreboard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .add_team(&world, team.clone());
        assert_eq!(query(), (true, false));
        team.options = 1; // Native scoreboard friendly-fire flag.
        world
            .scoreboard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .update_team(&world, team);
        assert_eq!(query(), (true, true));
        // SAFETY: the world remains alive for the query.
        let missing = unsafe { can_harm_player(raw, attacker.entity_id(), -1) };
        assert!(!missing);
        server.shutdown().await;
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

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

    fn orb_snapshot(orb: &dyn EntityBase) -> Option<abi::ExperienceOrbSnapshot> {
        let mut value = abi::ExperienceOrbSnapshot::default();
        // SAFETY: the entity and writable output are borrowed for this call.
        unsafe { (EFFECTS.experience_orb_snapshot)((&raw const orb).cast(), &raw mut value) }
            .then_some(value)
    }

    fn debit_orb(orb: &dyn EntityBase, expected: abi::ExperienceOrbSnapshot, amount: u64) -> bool {
        // SAFETY: the entity is borrowed for this call.
        unsafe { (EFFECTS.debit_experience_orb)((&raw const orb).cast(), expected, amount) }
    }

    const fn orb_state(value: u32, count: u32, total: u64) -> abi::ExperienceOrbSnapshot {
        abi::ExperienceOrbSnapshot {
            value,
            count,
            total,
        }
    }

    fn new_test_orb(
        world: &Arc<World>,
        amount: u32,
    ) -> Arc<pumpkin_core::entity::experience_orb::ExperienceOrbEntity> {
        use pumpkin_core::entity::{Entity, experience_orb::ExperienceOrbEntity};
        use pumpkin_data::entity::EntityType;
        use pumpkin_util::math::vector3::Vector3;

        Arc::new(ExperienceOrbEntity::new(
            Entity::new(
                world.clone(),
                Vector3::new(0.0, 64.0, 0.0),
                &EntityType::EXPERIENCE_ORB,
            ),
            amount,
        ))
    }

    fn verify_single_orb_debit(world: &Arc<World>) -> Result<(), Box<dyn std::error::Error>> {
        let single = new_test_orb(world, 7);
        assert!(world.add_entity_silent(single.clone()));
        let initial = orb_snapshot(single.as_ref()).ok_or("No single orb snapshot")?;
        assert_eq!(initial, orb_state(7, 1, 7));
        assert!(!debit_orb(single.as_ref(), initial, 0));
        assert!(!debit_orb(single.as_ref(), initial, 8));
        assert!(!debit_orb(single.as_ref(), orb_state(7, 1, 8), 1));
        assert!(debit_orb(single.as_ref(), initial, 3));
        let remainder = orb_snapshot(single.as_ref()).ok_or("No partial orb snapshot")?;
        assert_eq!(remainder, orb_state(4, 1, 4));
        assert!(!debit_orb(single.as_ref(), initial, 1));
        assert_eq!(orb_snapshot(single.as_ref()), Some(remainder));
        assert!(debit_orb(single.as_ref(), remainder, 4));
        assert!(single.get_entity().is_removed());
        assert_eq!(orb_snapshot(single.as_ref()), None);
        assert!(!debit_orb(single.as_ref(), remainder, 1));
        Ok(())
    }

    fn verify_stacked_orb_debit(world: &Arc<World>) -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_nbt::compound::NbtCompound;

        let stack = new_test_orb(world, 1);
        let mut saved = NbtCompound::new();
        saved.put_short("Value", 7);
        saved.put_int("Count", 4);
        stack.read_custom_nbt(&saved);
        assert!(world.add_entity_silent(stack.clone()));
        let initial = orb_snapshot(stack.as_ref()).ok_or("No stacked orb snapshot")?;
        assert_eq!(initial, orb_state(7, 4, 28));
        // Same total, different denomination and count: still stale.
        assert!(!debit_orb(stack.as_ref(), orb_state(14, 2, 28), 9));
        assert!(debit_orb(stack.as_ref(), initial, 9));
        assert!(!debit_orb(stack.as_ref(), initial, 1));
        let whole = orb_snapshot(stack.as_ref()).ok_or("No whole units left")?;
        assert_eq!(whole, orb_state(7, 2, 14));
        let orbs: Vec<_> = world
            .entities
            .load()
            .iter()
            .filter_map(|entity| orb_snapshot(entity.as_ref()).map(|value| (entity.clone(), value)))
            .collect();
        assert_eq!(orbs.len(), 2);
        assert_eq!(orbs.iter().map(|(_, value)| value.total).sum::<u64>(), 19);
        let (split, tail) = orbs
            .iter()
            .find(|(orb, _)| orb.get_entity().entity_id != stack.get_entity().entity_id)
            .ok_or("No fractional remainder orb")?;
        assert_eq!(*tail, orb_state(5, 1, 5));
        let mut saved = NbtCompound::new();
        stack.write_custom_nbt(&mut saved);
        assert_eq!(saved.get_short("Value"), Some(7));
        assert_eq!(saved.get_int("Count"), Some(2));
        assert!(debit_orb(stack.as_ref(), whole, 7));
        let last = orb_snapshot(stack.as_ref()).ok_or("No final whole unit")?;
        assert_eq!(last, orb_state(7, 1, 7));
        assert!(debit_orb(stack.as_ref(), last, 7));
        assert!(debit_orb(split.as_ref(), *tail, 5));
        assert!(stack.get_entity().is_removed());
        assert!(split.get_entity().is_removed());
        assert_eq!(orb_snapshot(stack.as_ref()), None);
        assert_eq!(orb_snapshot(split.as_ref()), None);
        Ok(())
    }

    #[test]
    fn guarded_experience_orb_debit_conserves_single_and_stacked_values()
    -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::data::VanillaData;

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
            verify_single_orb_debit(&world)?;
            verify_stacked_orb_debit(&world)?;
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
            assert!(!valid_explosion_power(invalid));
        }
        for valid in [0.01, 2.5, 3.5, 64.0] {
            assert!(valid_explosion_power(valid));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn source_free_world_explosion_damages_entities_and_preserves_blocks()
    -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{data::VanillaData, entity::r#type::from_type};
        use pumpkin_data::entity::EntityType;
        use pumpkin_util::math::vector2::Vector2;
        use pumpkin_world::chunk::ChunkData;

        let root = std::env::temp_dir().join(format!("mmc-world-explosion-{}", Uuid::new_v4()));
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
        let glass = Block::GLASS.default_state.id;
        let chunk = ChunkData::empty_sync(0, 0);
        chunk.set_block_absolute_y(6, 64, 8, glass);
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        let pig = from_type(
            &EntityType::PIG,
            Vector3::new(9.5, 64.0, 8.5),
            &world,
            Uuid::new_v4(),
        );
        let living = pig.get_living_entity().ok_or("Expected a living pig")?;
        assert!(world.spawn_entity(pig.clone()));
        let before = living.health.load();
        let initial_velocity = pig.get_entity().velocity.load();
        let center = Vector3::new(8.5, 64.5, 8.5);
        assert!(!explode_keep(&world, center, f32::NAN));
        assert!(!explode_keep(&world, Vector3::new(160.5, 64.5, 8.5), 3.0));
        assert_eq!(living.health.load(), before);
        assert!(explode_keep(&world, center, 3.0));
        assert!(living.health.load() < before);
        assert!(pig.get_entity().velocity.load().x > initial_velocity.x);
        assert_eq!(world.get_block_state(&BlockPos::new(6, 64, 8)).id, glass);
        server.shutdown().await;
        std::fs::remove_dir_all(root)?;
        Ok(())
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
    fn entity_effect_payload_preserves_alpha_and_color() {
        let mut effect = options(abi::PARTICLE_ENTITY_EFFECT);
        effect.rgb = 0xffab_1200;
        assert_eq!(
            particle_payload(Particle::EntityEffect, effect),
            Some(vec![0xff, 0xab, 0x12, 0])
        );
        assert!(particle_payload(Particle::Dust, effect).is_none());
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

    #[test]
    fn stack_particle_payload_preserves_count_and_components()
    -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_data::data_component_impl::DamageImpl;
        use pumpkin_nbt::Nbt;
        use pumpkin_protocol::codec::item_stack_seralizer::ItemStackSerializer;
        use pumpkin_util::version::JavaMinecraftVersion;

        let mut stack = ItemStack::new(3, &Item::IRON_PICKAXE);
        stack.set_data_component(DamageImpl { damage: 17 });
        stack.set_custom_name("Particle fixture".to_owned());
        let saved = Nbt::from(stack.to_nbt().ok_or("missing stack NBT")?)
            .write_canonical()
            .to_vec();
        let data = item_stack_particle_payload(Str::new(&saved)).ok_or("missing payload")?;
        let mut wire = data.as_slice();
        let decoded = ItemStackSerializer::read_template_with_version(
            &mut wire,
            &JavaMinecraftVersion::V_26_3,
        )?
        .to_stack();
        assert!(wire.is_empty());
        assert_eq!(decoded.item, stack.item);
        assert_eq!(decoded.item_count, 3);
        assert_eq!(
            decoded.get_data_component::<DamageImpl>().map(|d| d.damage),
            Some(17)
        );
        assert_eq!(decoded.to_nbt(), stack.to_nbt());

        let mut trailing = saved;
        trailing.push(0);
        assert!(item_stack_particle_payload(Str::new(&trailing)).is_none());
        assert!(item_stack_particle_payload(Str::EMPTY).is_none());
        assert!(item_stack_particle_payload(Str::new(b"invalid")).is_none());
        Ok(())
    }
}
