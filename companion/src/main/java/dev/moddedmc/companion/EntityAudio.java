package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.resources.sounds.AbstractTickableSoundInstance;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.entity.Display;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.Player;

/** Timed positional sounds attached to tracked entities, independent of carrier audio. */
public final class EntityAudio {
    private record Key(UUID entity, Identifier sound) {}
    private static final Map<Key, Entry> ACTIVE = new HashMap<>();
    private static ClientLevel level;

    private static final class Entry {
        UUID playback;
        final int id;
        final SoundSource source;
        float volume, pitch;
        final boolean loop;
        long end;
        boolean triggered;
        boolean duplicateTrigger;
        // Only an authenticated existing Create cab playback update opts in.
        // Unupdated train/remote and all other Display loops keep old behavior.
        boolean trainEnvelope;
        MovingSound sound;

        Entry(UUID playback, int id, SoundSource source, float volume, float pitch, boolean loop, long end) {
            this.playback = playback;
            this.id = id;
            this.source = source;
            this.volume = volume;
            this.pitch = pitch;
            this.loop = loop;
            this.end = end;
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            updateLevel(client);
            if (!Companion.negotiated() || level == null) return;
            try {
                var data = JsonParser.parseString(new String(packet.bytes(), StandardCharsets.UTF_8)).getAsJsonObject();
                if (data.has("version") && data.get("version").getAsInt() != 1) return;
                var uuid = UUID.fromString(data.get("uuid").getAsString());
                var sound = Identifier.tryParse(data.get("key").getAsString());
                if (sound == null) return;
                var key = new Key(uuid, sound);
                if (data.has("stop") && data.get("stop").getAsBoolean()) {
                    finish(client, ACTIVE.remove(key));
                    return;
                }
                var playback = UUID.fromString(data.get("playback").getAsString());
                int id = data.get("entity").getAsInt();
                int duration = data.get("duration").getAsInt();
                float volume = data.get("volume").getAsFloat();
                float pitch = data.get("pitch").getAsFloat();
                if (duration <= 0
                        || !Float.isFinite(volume) || volume < 0 || !Float.isFinite(pitch) || pitch <= 0) return;
                var previous = ACTIVE.get(key);
                long end = level.getGameTime() + duration;
                if (data.has("update") && data.get("update").getAsBoolean()) {
                    if (previous != null && previous.id == id && previous.playback.equals(playback)) {
                        previous.volume = volume;
                        previous.pitch = pitch;
                        previous.end = end;
                        if (previous.loop && previous.source == SoundSource.NEUTRAL
                                && trainHorn(sound) && find(key, previous) instanceof Display.ItemDisplay) {
                            previous.trainEnvelope = true;
                        }
                    }
                    return;
                }
                int source = data.get("source").getAsInt();
                boolean loop = data.get("loop").getAsBoolean();
                if (source < 0 || source >= SoundSource.values().length) return;
                if (previous != null && previous.playback.equals(playback)
                        && (previous.sound == null || !previous.sound.isStopped())) {
                    // A leave/re-enter transition can arrive before the client tick
                    // discards the old sound. Consume its paired vanilla trigger.
                    previous.volume = volume;
                    previous.pitch = pitch;
                    previous.end = end;
                    previous.duplicateTrigger = true;
                    return;
                }
                var category = SoundSource.values()[source];
                if (previous != null && previous.sound != null && (previous.sound.displayLoop || previous.sound.diveLoop)
                        && !previous.sound.isStopped() && loop && previous.id == id && previous.source == category) {
                    previous.playback = playback;
                    previous.volume = volume;
                    previous.pitch = pitch;
                    previous.end = end;
                    // A different playback must independently supply its own
                    // valid envelope update; an old manual lease cannot opt in
                    // the ordinary remote or subsequent playback.
                    previous.trainEnvelope = false;
                    previous.duplicateTrigger = true;
                    return;
                }
                finish(client, previous);
                var entry = new Entry(playback, id, category, volume, pitch, loop, end);
                ACTIVE.put(key, entry);
            } catch (RuntimeException ignored) {}
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            updateLevel(client);
            if (level == null || client.isPaused()) return;
            ACTIVE.entrySet().removeIf(pair -> {
                var entry = pair.getValue();
                if (level.getGameTime() >= entry.end || (entry.sound != null && entry.sound.isStopped())) {
                    finish(client, entry);
                    return true;
                }
                if (entry.triggered && entry.sound == null) tryStart(client, pair.getKey(), entry);
                return false;
            });
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear(client));
    }

    private static boolean trainHorn(Identifier sound) {
        return sound.toString().equals("create:whistle_train_manual")
                || sound.toString().equals("create:whistle_train_manual_low");
    }

    private static void finish(Minecraft client, Entry entry) {
        if (entry == null || entry.sound == null) return;
        if (entry.sound.displayLoop && !entry.trainEnvelope) entry.sound.fading = true;
        else client.getSoundManager().stop(entry.sound);
    }

    private static void clear(Minecraft client) {
        for (var entry : ACTIVE.values()) {
            if (entry.sound != null) client.getSoundManager().stop(entry.sound);
        }
        ACTIVE.clear();
        level = null;
    }

    private static void updateLevel(Minecraft client) {
        if (level != client.level) {
            clear(client);
            level = client.level;
        }
    }

    private static Entity find(Key key, Entry entry) {
        var entity = level == null ? null : level.getEntity(entry.id);
        return entity != null && entity.getUUID().equals(key.entity) && entity.isAlive() && !entity.isRemoved()
                ? entity : null;
    }

    private static void tryStart(Minecraft client, Key key, Entry entry) {
        var entity = find(key, entry);
        if (entity == null) return;
        entry.sound = new MovingSound(key, entry, entity);
        client.getSoundManager().play(entry.sound);
    }

    /** Consume only the vanilla packet immediately following a prepared playback. */
    public static boolean start(int id, Identifier sound, SoundSource source) {
        var client = Minecraft.getInstance();
        updateLevel(client);
        for (var pair : ACTIVE.entrySet()) {
            var entry = pair.getValue();
            if (entry.duplicateTrigger && entry.id == id && entry.source == source
                    && pair.getKey().sound.equals(sound)) {
                entry.duplicateTrigger = false;
                return true;
            }
            if (!entry.triggered && entry.id == id && entry.source == source
                    && pair.getKey().sound.equals(sound) && level.getGameTime() < entry.end) {
                entry.triggered = true;
                tryStart(client, pair.getKey(), entry);
                return true;
            }
        }
        return false;
    }

    private static final class MovingSound extends AbstractTickableSoundInstance {
        private final Key key;
        private final Entry entry;
        private final boolean direct;
        private final boolean displayLoop;
        private final boolean diveLoop;
        private final ClientLevel soundLevel;
        private float gain;
        private boolean fading;

        MovingSound(Key key, Entry entry, Entity entity) {
            super(SoundEvent.createVariableRangeEvent(key.sound), entry.source, SoundInstance.createUnseededRandom());
            this.key = key;
            this.entry = entry;
            soundLevel = level;
            displayLoop = entry.loop && entity instanceof Display;
            diveLoop = entry.loop && key.sound.toString().equals("saintsdragons:raevyx_dive_loop");
            gain = diveLoop ? 0.0f : displayLoop && !entry.trainEnvelope ? 0.05f : 1.0f;
            direct = entry.source == SoundSource.RECORDS && entity == Minecraft.getInstance().player;
            looping = entry.loop;
            relative = direct;
            attenuation = direct ? Attenuation.NONE : Attenuation.LINEAR;
            delay = 0;
            volume = gain * entry.volume;
            pitch = entry.pitch;
            move(entity);
        }

        private void move(Entity entity) {
            if (direct) {
                x = y = z = 0;
                return;
            }
            if (entry.source == SoundSource.RECORDS && entity instanceof Player player) {
                var look = player.getLookAngle();
                x = player.getX() + look.x;
                y = player.getEyeY() + look.y;
                z = player.getZ() + look.z;
                return;
            }
            if (displayLoop && !entry.trainEnvelope) {
                var at = entity.blockPosition();
                x = at.getX() + 0.5;
                y = at.getY() + 0.5;
                z = at.getZ() + 0.5;
            } else {
                x = entity.getX();
                y = entity.getY() + (diveLoop ? entity.getBbHeight() * 0.55 : 0.0);
                z = entity.getZ();
            }
        }

        @Override public boolean canStartSilent() {
            return diveLoop || (displayLoop && entry.trainEnvelope) || super.canStartSilent();
        }

        @Override public void tick() {
            if (Minecraft.getInstance().level != soundLevel) {
                stop();
                return;
            }
            var entity = find(key, entry);
            boolean ended = entity == null || soundLevel.getGameTime() >= entry.end;
            if (diveLoop) {
                if (ended) {
                    stop();
                    return;
                }
                float target = Math.min(1.0f, entry.volume / 1.35f);
                gain = target > 0.0f ? Math.min(target, gain + 0.14f) : Math.max(0.0f, gain - 0.09f);
                volume = gain * 1.35f;
                pitch = 0.92f + gain * 0.18f;
                if (target == 0.0f && gain == 0.0f) stop();
                else move(entity);
                return;
            }
            // The exact train horn counter already supplies its gain. Do not
            // multiply by the generic placed Display's independent fade.
            if (!displayLoop || entry.trainEnvelope) {
                if (ended) stop();
                else {
                    volume = entry.volume;
                    pitch = entry.pitch;
                    move(entity);
                }
                return;
            }
            fading |= ended;
            gain = fading ? Math.max(0, gain - 0.25f) : Math.min(1, gain + 0.25f);
            volume = gain * entry.volume;
            pitch = entry.pitch;
            if (gain == 0) stop();
            else if (entity != null) move(entity);
        }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "entity_audio"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > 1024) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
