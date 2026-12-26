package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.function.BiPredicate;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.resources.sounds.AbstractTickableSoundInstance;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.level.block.state.BlockState;

/** Independent, expiring positional sound-event leases on loaded block snapshots. */
final class PositionalBlockAudio {
    static final int LIMIT = 64;
    private static final int MAX_TICKS = 1200;
    private static final Set<String> FIELDS = Set.of(
            "version", "incarnation", "renewal", "active", "sound", "gain", "pitch",
            "fade_in_ticks", "fade_out_ticks", "lease_ticks");

    record Profile(Identifier sound, float gain, float pitch, int fadeIn, int fadeOut) {}
    record Spec(String incarnation, long renewal, boolean active, Profile profile, int leaseTicks) {}

    private PositionalBlockAudio() {}

    static Spec decode(JsonObject snapshot) {
        if (snapshot == null || !snapshot.has("positional_loop")) return null;
        try {
            var fields = snapshot.getAsJsonObject("positional_loop");
            if (!FIELDS.equals(fields.keySet()) || integer(fields.get("version")) != 1) return null;
            String incarnation = string(fields.get("incarnation"));
            if (!incarnation.matches("[A-Za-z0-9_-]{1,64}")) return null;
            long renewal = integer(fields.get("renewal"));
            if (renewal < 0 || renewal > 0xffffffffL) return null;
            var active = fields.get("active");
            if (!active.isJsonPrimitive() || !active.getAsJsonPrimitive().isBoolean()) return null;
            String text = string(fields.get("sound"));
            int colon = text.indexOf(':');
            if (text.length() > 128 || colon < 1 || colon == text.length() - 1) return null;
            var sound = Identifier.tryParse(text);
            if (sound == null || !sound.toString().equals(text)) return null;
            double gain = number(fields.get("gain"));
            double pitch = number(fields.get("pitch"));
            long fadeIn = integer(fields.get("fade_in_ticks"));
            long fadeOut = integer(fields.get("fade_out_ticks"));
            long lease = integer(fields.get("lease_ticks"));
            if (!Double.isFinite(gain) || gain <= 0 || gain > 1 || (float) gain == 0
                    || !Double.isFinite(pitch) || pitch < .5 || pitch > 2
                    || fadeIn < 0 || fadeIn > MAX_TICKS || fadeOut < 0 || fadeOut > MAX_TICKS
                    || lease < 1 || lease > MAX_TICKS) return null;
            return new Spec(incarnation, renewal, active.getAsBoolean(),
                    new Profile(sound, (float) gain, (float) pitch, (int) fadeIn, (int) fadeOut), (int) lease);
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    private static String string(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString()) throw new IllegalArgumentException();
        return value.getAsString();
    }

    private static long integer(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) throw new IllegalArgumentException();
        return value.getAsBigDecimal().longValueExact();
    }

    private static double number(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) throw new IllegalArgumentException();
        return value.getAsDouble();
    }

    /** The state machine owns its voices; tests substitute a backend that emits no sound. */
    interface Output<V> {
        V start(BlockPos pos, Profile profile, float volume);
        void volume(V voice, float volume);
        void stop(V voice);
    }

    private static final class Lease<C, V> {
        final Identifier kind;
        final C carrier;
        final String incarnation;
        final Profile profile;
        final V voice;
        int remaining;
        boolean active = true;
        float volume;
        float fadeFrom;
        int fadeAge;

        Lease(Identifier kind, C carrier, Spec spec, BlockPos pos, Output<V> output) {
            this.kind = kind;
            this.carrier = carrier;
            incarnation = spec.incarnation();
            profile = spec.profile();
            remaining = spec.leaseTicks();
            volume = profile.fadeIn() == 0 ? profile.gain() : 0;
            voice = output.start(pos, profile, volume);
        }

        boolean matches(Identifier nextKind, C nextCarrier, Spec spec) {
            return carrier == nextCarrier && kind.equals(nextKind)
                    && incarnation.equals(spec.incarnation()) && profile.equals(spec.profile());
        }

        void setVolume(float next, Output<V> output) {
            if (volume != next) {
                volume = next;
                output.volume(voice, next);
            }
        }

        int fadeDuration() { return active ? profile.fadeIn() : profile.fadeOut(); }
        float target() { return active ? profile.gain() : 0; }

        void renew(Spec spec, Output<V> output) {
            // The heartbeat field makes otherwise identical server snapshots dirty. It
            // is not a new voice identity, and an unchanged power state never resets a fade.
            remaining = spec.leaseTicks();
            if (active == spec.active()) return;
            active = spec.active();
            fadeAge = 0;
            fadeFrom = volume;
            if (fadeDuration() == 0) setVolume(target(), output);
        }

        void advance(Output<V> output) {
            int duration = fadeDuration();
            if (fadeAge >= duration) return;
            fadeAge++;
            float next = fadeAge == duration ? target()
                    : fadeFrom + (target() - fadeFrom) * fadeAge / duration;
            setVolume(next, output);
        }

        boolean finished() { return !active && volume == 0; }
    }

    static final class Tracker<C, V> {
        private final Map<BlockPos, Lease<C, V>> leases = new HashMap<>();
        private final Output<V> output;

        Tracker(Output<V> output) { this.output = output; }

        void update(BlockPos pos, Identifier kind, C carrier, Spec spec) {
            if (carrier == null || spec == null) {
                remove(pos);
                return;
            }
            var previous = leases.get(pos);
            if (previous != null && previous.matches(kind, carrier, spec)) {
                previous.renew(spec, output);
                if (previous.finished()) remove(pos);
                return;
            }
            // A different carrier, kind, incarnation or profile cannot inherit a voice.
            remove(pos);
            if (!spec.active() || leases.size() >= LIMIT) return;
            var key = pos.immutable();
            leases.put(key, new Lease<>(kind, carrier, spec, key, output));
        }

        private void remove(BlockPos pos) {
            var lease = leases.remove(pos);
            if (lease != null) output.stop(lease.voice);
        }

        void tick(BiPredicate<BlockPos, C> live, boolean advance) {
            leases.entrySet().removeIf(entry -> {
                var lease = entry.getValue();
                if (!live.test(entry.getKey(), lease.carrier) || (advance && --lease.remaining <= 0)) {
                    output.stop(lease.voice);
                    return true;
                }
                if (advance) lease.advance(output);
                if (!lease.finished()) return false;
                output.stop(lease.voice);
                return true;
            });
        }

        void unload(int x, int z) {
            leases.entrySet().removeIf(entry -> {
                var pos = entry.getKey();
                if (pos.getX() >> 4 != x || pos.getZ() >> 4 != z) return false;
                output.stop(entry.getValue().voice);
                return true;
            });
        }

        void clear() {
            leases.values().forEach(lease -> output.stop(lease.voice));
            leases.clear();
        }
    }

    private static final Tracker<BlockState, Voice> ACTIVE = new Tracker<>(new Output<Voice>() {
        @Override public Voice start(BlockPos pos, Profile profile, float volume) {
            var voice = new Voice(pos, profile, volume);
            Minecraft.getInstance().getSoundManager().play(voice);
            return voice;
        }

        @Override public void volume(Voice voice, float volume) { voice.setGain(volume); }

        @Override public void stop(Voice voice) { Minecraft.getInstance().getSoundManager().stop(voice); }
    });

    static void update(ClientLevel world, BlockPos pos, Identifier kind, Spec spec) {
        // No added world lookup for an ordinary snapshot or its clear.
        var carrier = spec != null && world != null && world.hasChunkAt(pos) ? world.getBlockState(pos) : null;
        ACTIVE.update(pos, kind, carrier != null && !carrier.isAir() ? carrier : null, spec);
    }

    static void tick(Minecraft client) {
        var world = client.level;
        if (world == null || !Companion.negotiated()) {
            clear();
            return;
        }
        ACTIVE.tick((pos, carrier) -> world.hasChunkAt(pos) && world.getBlockState(pos) == carrier, !client.isPaused());
    }

    static void unload(int x, int z) { ACTIVE.unload(x, z); }
    static void clear() { ACTIVE.clear(); }

    private static final class Voice extends AbstractTickableSoundInstance {
        Voice(BlockPos pos, Profile profile, float gain) {
            super(SoundEvent.createVariableRangeEvent(profile.sound()), SoundSource.BLOCKS, SoundInstance.createUnseededRandom());
            looping = true;
            relative = false;
            attenuation = Attenuation.LINEAR;
            delay = 0;
            pitch = profile.pitch();
            volume = gain;
            x = pos.getX() + .5;
            y = pos.getY() + .5;
            z = pos.getZ() + .5;
        }

        void setGain(float gain) { volume = gain; }

        @Override public boolean canStartSilent() { return true; }
        @Override public void tick() {}
    }
}
