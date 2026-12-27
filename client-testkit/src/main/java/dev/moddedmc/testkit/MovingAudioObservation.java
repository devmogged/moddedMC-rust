package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import dev.moddedmc.testkit.mixin.SoundChannelHandleAccess;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.Executor;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.client.sounds.ChannelAccess.ChannelHandle;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;
import org.lwjgl.openal.AL10;

/** Watches one playback case. Game state belongs to the client thread. */
public final class MovingAudioObservation {
    private static final Identifier PAYLOAD = Identifier.fromNamespaceAndPath("moddedmc", "entity_audio");
    private static MovingAudioObservation watch;

    private final ClientLevel level;
    private final Identifier id;
    private final UUID entity;
    private final Vec3 initialVehicle;
    private UUID playback;
    private int entityId, starts, wireStarts, updates, stops, lease;
    private long deadline;
    private long firstStop = -1;
    private boolean badPacket, stoppedAfterWire;
    private SoundInstance firstSound;
    private ChannelHandle firstHandle;
    private Map<SoundInstance, ChannelHandle> channels;
    private Executor mixer;
    private MixerChannel firstMixerChannel; // Used only on the sound engine executor.

    private MovingAudioObservation(ClientLevel level, Identifier id, UUID entity, Vec3 initialVehicle) {
        this.level = level;
        this.id = id;
        this.entity = entity;
        this.initialVehicle = initialVehicle;
    }

    static void arm(Minecraft client, Identifier id, UUID entity) {
        var vehicle = client.player == null ? null : client.player.getVehicle();
        Vec3 initial = vehicle != null && entity.equals(vehicle.getUUID()) ? vehicle.position() : null;
        watch = new MovingAudioObservation(client.level, id, entity, initial);
    }

    static void clear() { watch = null; }

    public static void started(SoundInstance sound, Map<SoundInstance, ChannelHandle> channels, Executor mixer) {
        var current = watch;
        if (current == null || !current.id.equals(sound.getIdentifier())) return;
        if (++current.starts == 1) {
            current.firstSound = sound;
            current.firstHandle = channels.get(sound);
            current.channels = channels;
            current.mixer = mixer;
        }
    }

    public static void stopped(SoundInstance sound) {
        var current = watch;
        if (current != null && sound == current.firstSound && current.firstStop < 0) {
            current.firstStop = current.level.getGameTime();
            current.stoppedAfterWire = current.stops != 0;
        }
    }

    public static void payload(CustomPacketPayload packet) {
        var current = watch;
        if (current == null || !PAYLOAD.equals(packet.type().id())) return;
        try {
            // The companion is supplied at runtime. Read its decoded payload without registering another receiver.
            var bytes = packet.getClass().getDeclaredMethod("bytes");
            if (!bytes.trySetAccessible()) throw new IllegalAccessException();
            byte[] data = (byte[]) bytes.invoke(packet);
            if (data.length > 1024) throw new IllegalArgumentException();
            current.packet(JsonParser.parseString(new String(data, StandardCharsets.UTF_8)).getAsJsonObject());
        } catch (ReflectiveOperationException | RuntimeException e) {
            current.badPacket = true;
        }
    }

    private void packet(JsonObject packet) {
        if (!id.toString().equals(Wire.string(packet, "key"))
                || !entity.equals(UUID.fromString(Wire.string(packet, "uuid")))) return;
        if (packet.get("version").getAsInt() != 1) throw new IllegalArgumentException();
        int target = packet.get("entity").getAsInt();
        if (packet.has("stop") && packet.get("stop").getAsBoolean()) {
            stops++;
            badPacket |= playback == null || target != entityId;
            return;
        }
        UUID token = UUID.fromString(Wire.string(packet, "playback"));
        if (packet.has("update") && packet.get("update").getAsBoolean()) {
            updates++;
            badPacket |= !token.equals(playback) || target != entityId;
        } else {
            wireStarts++;
            playback = token;
            entityId = target;
        }
        lease = Wire.integer(packet, "duration", 1, Integer.MAX_VALUE);
        deadline = level.getGameTime() + lease;
    }

    record ClientSample(int starts, int wireStarts, int updates, int stops, int lease, String playback,
                        long gameTime, long deadline, long firstStop, boolean stoppedAfterWire,
                        boolean tracked, boolean localVehicle, Vec3 entityPosition, double vehicleMotion,
                        boolean badPacket, int mapped,
                        boolean sameInstance, boolean sameHandle, Vec3 position, float volume, float pitch) {
        JsonObject result(Mixer mixer) {
            return Wire.object("starts", starts, "wire_starts", wireStarts, "updates", updates,
                    "wire_stops", stops, "lease_ticks", lease, "playback", playback, "game_time", gameTime,
                    "lease_end", deadline, "first_stop", firstStop, "stopped_after_wire", stoppedAfterWire,
                    "entity_tracked", tracked, "invalid_packet", badPacket, "mapped", mapped,
                    "same_instance", sameInstance, "same_channel", sameHandle, "instance_pos", coords(position),
                    "instance_volume", volume, "instance_pitch", pitch, "mixer",
                    Wire.object("source", mixer.source, "playing", mixer.playing,
                            "pos", coords(mixer.position), "gain", mixer.gain, "pitch", mixer.pitch,
                            "starts", mixer.starts));
        }

        private static double[] coords(Vec3 pos) {
            return pos == null ? null : new double[] {pos.x(), pos.y(), pos.z()};
        }
    }

    record Sample(ClientSample client, Mixer mixer) {
        JsonObject result() { return client.result(mixer); }
    }

    public interface MixerChannel {
        int testkitSource();
        int testkitPlays();
    }

    record Mixer(Integer source, boolean playing, Vec3 position, float gain, float pitch, int starts) {}

    private Mixer readMixer(ChannelHandle handle) {
        var channel = ((SoundChannelHandleAccess) handle).testkitChannel();
        if (channel == null)
            return new Mixer(null, false, null, 0, 0, firstMixerChannel == null ? 0 : firstMixerChannel.testkitPlays());
        var access = (MixerChannel) channel;
        if (firstMixerChannel == null) firstMixerChannel = access;
        int source = access.testkitSource();
        float[] pos = new float[3];
        AL10.alGetSourcefv(source, AL10.AL_POSITION, pos);
        return new Mixer(source, channel.playing(), new Vec3(pos[0], pos[1], pos[2]),
                AL10.alGetSourcef(source, AL10.AL_GAIN), AL10.alGetSourcef(source, AL10.AL_PITCH), access.testkitPlays());
    }

    static CompletableFuture<Sample> sample(Minecraft client) {
        var current = watch;
        if (current == null || current.level != client.level) return null;
        return current.sampleCurrent(client);
    }

    private CompletableFuture<Sample> sampleCurrent(Minecraft client) {
        int mapped = 0;
        boolean sameInstance = false, sameHandle = false;
        if (channels != null) {
            for (var pair : channels.entrySet()) {
                if (!id.equals(pair.getKey().getIdentifier())) continue;
                mapped++;
                sameInstance |= pair.getKey() == firstSound;
                sameHandle |= pair.getKey() == firstSound && pair.getValue() == firstHandle;
            }
        }
        var emitter = playback == null ? null : level.getEntity(entityId);
        boolean tracked = emitter != null && emitter.isAlive() && entity.equals(emitter.getUUID());
        var sample = new ClientSample(starts, wireStarts, updates, stops, lease, playback == null ? null : playback.toString(),
                level.getGameTime(), deadline, firstStop, stoppedAfterWire, tracked,
                tracked && client.player != null && client.player.getVehicle() == emitter,
                tracked ? emitter.position() : null,
                tracked && initialVehicle != null ? emitter.position().distanceTo(initialVehicle) : -1.0,
                badPacket, mapped, sameInstance, sameHandle,
                firstSound == null ? null : new Vec3(firstSound.getX(), firstSound.getY(), firstSound.getZ()),
                firstSound == null ? 0 : firstSound.getVolume(), firstSound == null ? 0 : firstSound.getPitch());
        var handle = firstHandle;
        if (handle == null) return CompletableFuture.completedFuture(new Sample(sample, new Mixer(null, false, null, 0, 0, 0)));
        // Use the channel's executor even after release, when ChannelHandle.execute would skip the callback.
        return CompletableFuture.supplyAsync(() -> new Sample(sample, readMixer(handle)), mixer);
    }
}
