package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.HashMap;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.resources.sounds.AbstractTickableSoundInstance;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;
import net.minecraft.util.Mth;
import net.minecraft.world.phys.Vec3;

/** Positional ambient loops grouped by sound and pitch band. */
final class GroupedBlockAudio {
    private static final int RANGE = 16;
    private static final int UPDATE_INTERVAL = 5;
    private static final float MIN_VOLUME = 0.025f;
    private static final float AMBIENT_VOLUME_CAP = 0.1f;
    private static final float SOURCES_AT_FULL_VOLUME = 150f;
    private static final Map<BlockPos, Source> SOURCES = new HashMap<>();
    private static final Map<Group, Voice> PLAYING = new HashMap<>();
    private static int ticks;

    private record Source(Identifier sound, float pitch, float gain) {}
    private record Group(Identifier sound, float gain, int pitchBand) {}

    static void update(BlockPos pos, JsonObject data) {
        var source = decode(data);
        if (source == null) SOURCES.remove(pos);
        else SOURCES.put(pos, source);
    }

    private static Source decode(JsonObject data) {
        if (data == null || !data.has("ambient_loop")) return null;
        try {
            var loop = data.getAsJsonObject("ambient_loop");
            var sound = Identifier.tryParse(loop.get("sound").getAsString());
            float pitch = loop.get("pitch").getAsFloat();
            float gain = loop.get("gain").getAsFloat();
            if (sound == null || !Float.isFinite(pitch) || pitch < 0.5f || pitch > 2f
                    || !Float.isFinite(gain) || gain <= 0f || gain > 1f) return null;
            return new Source(sound, pitch, gain);
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    static void unload(int chunkX, int chunkZ) {
        SOURCES.keySet().removeIf(pos -> (pos.getX() >> 4) == chunkX && (pos.getZ() >> 4) == chunkZ);
    }

    static void clear(Minecraft client) {
        SOURCES.clear();
        PLAYING.values().forEach(client.getSoundManager()::stop);
        PLAYING.clear();
        ticks = 0;
    }

    static void tick(Minecraft client) {
        if (SOURCES.isEmpty() && PLAYING.isEmpty() || ++ticks % UPDATE_INTERVAL != 0) return;
        var camera = client.getCameraEntity();
        if (camera == null) return;
        var groups = new HashMap<Group, Mix>();
        SOURCES.forEach((pos, source) -> {
            if (camera.blockPosition().distSqr(pos) >= RANGE * RANGE) return;
            var group = new Group(source.sound(), source.gain(), pitchBand(source.pitch()));
            var mix = groups.computeIfAbsent(group, ignored -> new Mix(source.pitch()));
            mix.center = mix.center.add(Vec3.atCenterOf(pos));
            mix.count++;
        });
        PLAYING.entrySet().removeIf(entry -> {
            if (groups.containsKey(entry.getKey())) return false;
            client.getSoundManager().stop(entry.getValue());
            return true;
        });
        groups.forEach((group, mix) -> {
            var voice = PLAYING.get(group);
            boolean start = voice == null || voice.isStopped();
            if (start) {
                voice = new Voice(group.sound(), mix.pitch);
                PLAYING.put(group, voice);
            }
            var pos = mix.center.scale(1.0 / mix.count);
            float distanceGain = (float) Math.max(0, 2 - 2 * camera.position().distanceTo(pos) / RANGE);
            float gain = Mth.clamp(mix.count / SOURCES_AT_FULL_VOLUME, MIN_VOLUME, AMBIENT_VOLUME_CAP);
            voice.update(pos, gain * distanceGain * group.gain());
            if (start) client.getSoundManager().play(voice);
        });
    }

    private static int pitchBand(float pitch) {
        if (pitch < 0.70f) return 0;
        if (pitch < 0.90f) return 1;
        if (pitch < 1.10f) return 2;
        if (pitch < 1.30f) return 3;
        return 4;
    }

    private static final class Mix {
        final float pitch;
        Vec3 center = Vec3.ZERO;
        int count;

        Mix(float pitch) { this.pitch = pitch; }
    }

    private static final class Voice extends AbstractTickableSoundInstance {
        Voice(Identifier sound, float pitch) {
            super(SoundEvent.createVariableRangeEvent(sound), SoundSource.AMBIENT, SoundInstance.createUnseededRandom());
            this.pitch = pitch;
            looping = true;
        }

        void update(Vec3 pos, float gain) {
            x = pos.x;
            y = pos.y;
            z = pos.z;
            volume = gain;
        }

        @Override public boolean canStartSilent() { return true; }
        @Override public void tick() {}
    }
}
