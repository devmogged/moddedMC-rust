package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Map;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

final class PositionalBlockAudioTest {
    private static final Identifier KIND = Identifier.parse("fixture:machine");
    private static final Identifier SOUND = Identifier.parse("fixture:loop");
    private static final Object CARRIER = new Object();
    private static final BlockPos A = new BlockPos(0, 80, 0);
    private static final BlockPos B = new BlockPos(16, 80, 0);
    private static final PositionalBlockAudio.Profile PROFILE =
            new PositionalBlockAudio.Profile(SOUND, .5f, 1f, 4, 4);
    private static final String DESCRIPTOR = """
            {"version":1,"incarnation":"entity-1","renewal":0,"active":true,
             "sound":"fixture:loop","gain":0.5,"pitch":1,"fade_in_ticks":4,"fade_out_ticks":4,"lease_ticks":20}
            """;

    private static final class FakeVoice {
        final BlockPos pos;
        final PositionalBlockAudio.Profile profile;
        float volume;
        int stops;

        FakeVoice(BlockPos pos, PositionalBlockAudio.Profile profile, float volume) {
            this.pos = pos;
            this.profile = profile;
            this.volume = volume;
        }
    }

    private static final class Backend implements PositionalBlockAudio.Output<FakeVoice> {
        final ArrayList<FakeVoice> starts = new ArrayList<>();

        @Override public FakeVoice start(BlockPos pos, PositionalBlockAudio.Profile profile, float volume) {
            var voice = new FakeVoice(pos, profile, volume);
            starts.add(voice);
            return voice;
        }

        @Override public void volume(FakeVoice voice, float volume) {
            assertEquals(0, voice.stops);
            assertTrue(Float.isFinite(volume) && volume >= 0 && volume <= voice.profile.gain());
            voice.volume = volume;
        }

        @Override public void stop(FakeVoice voice) {
            assertEquals(0, voice.stops);
            voice.stops++;
        }
    }

    private static PositionalBlockAudio.Spec spec(String incarnation, long renewal, boolean active, int lease) {
        return new PositionalBlockAudio.Spec(incarnation, renewal, active, PROFILE, lease);
    }

    private static PositionalBlockAudio.Spec spec(long renewal, boolean active, int lease) {
        return spec("entity-1", renewal, active, lease);
    }

    private static void tick(PositionalBlockAudio.Tracker<Object, FakeVoice> tracker, int count) {
        for (int i = 0; i < count; i++) tracker.tick((pos, carrier) -> true, true);
    }

    private static PositionalBlockAudio.Spec decode(String raw) {
        return PositionalBlockAudio.decode(JsonParser.parseString("{\"positional_loop\":" + raw + "}").getAsJsonObject());
    }

    private static BlockEntityPresentation.State packet(String snapshot) {
        var json = "{\"version\":1,\"x\":0,\"y\":80,\"z\":0,\"kind\":\"fixture:machine\",\"snapshot\":" + snapshot + "}";
        return BlockEntityPresentation.decode(json.getBytes(StandardCharsets.UTF_8));
    }

    @Test void exactTypedDeclarationAndBounds() {
        var valid = decode(DESCRIPTOR);
        assertNotNull(valid);
        assertEquals(spec(0, true, 20), valid);
        for (var raw : new String[]{"null", "[]", "true", "\"loop\"", "{}"}) assertNull(decode(raw), raw);

        for (var entry : Map.ofEntries(
                Map.entry("version", new String[]{"0", "2", "1.5", "\"1\""}),
                Map.entry("incarnation", new String[]{"null", "true", "\"\"", "\"bad space\"", "\"" + "a".repeat(65) + "\""}),
                Map.entry("renewal", new String[]{"-1", "4294967296", "0.5", "\"0\""}),
                Map.entry("active", new String[]{"null", "0", "\"true\""}),
                Map.entry("sound", new String[]{"\"loop\"", "\"fixture:Upper\"", "\"fixture:\"", "\":loop\"", "0", "\"fixture:" + "a".repeat(121) + "\""}),
                Map.entry("gain", new String[]{"0", "-0.1", "1.1", "1e400", "1e-300", "\"0.5\""}),
                Map.entry("pitch", new String[]{"0.49", "2.01", "1e400", "\"1\""}),
                Map.entry("fade_in_ticks", new String[]{"-1", "1201", "1.5", "\"4\""}),
                Map.entry("fade_out_ticks", new String[]{"-1", "1201", "1.5", "false"}),
                Map.entry("lease_ticks", new String[]{"0", "1201", "1.5", "\"20\""})).entrySet()) {
            for (var bad : entry.getValue()) {
                var fields = JsonParser.parseString(DESCRIPTOR).getAsJsonObject();
                fields.add(entry.getKey(), JsonParser.parseString(bad));
                assertNull(decode(fields.toString()), entry.getKey() + "=" + bad);
            }
            var fields = JsonParser.parseString(DESCRIPTOR).getAsJsonObject();
            fields.remove(entry.getKey());
            assertNull(decode(fields.toString()), "missing " + entry.getKey());
        }
        var extra = JsonParser.parseString(DESCRIPTOR).getAsJsonObject();
        extra.addProperty("unknown", 1);
        assertNull(decode(extra.toString()));
        var bounds = JsonParser.parseString(DESCRIPTOR).getAsJsonObject();
        bounds.addProperty("renewal", 0xffffffffL);
        bounds.addProperty("gain", 1);
        bounds.addProperty("pitch", .5);
        bounds.addProperty("fade_in_ticks", 0);
        bounds.addProperty("fade_out_ticks", 1200);
        bounds.addProperty("lease_ticks", 1200);
        assertNotNull(decode(bounds.toString()));
    }

    @Test void snapshotProjectionKeepsLegacyDataAndDisplayComparison() {
        var base = "{\"ambient_loop\":{\"sound\":\"fixture:other\",\"pitch\":1,\"gain\":0.2},\"item_model\":\"fixture:display\"}";
        var ordinary = packet(base);
        assertNotNull(ordinary.nativeData());
        assertNull(ordinary.positionalLoop());
        var withLease = base.substring(0, base.length() - 1) + ",\"positional_loop\":" + DESCRIPTOR + "}";
        var first = packet(withLease);
        var next = packet(withLease.replace("\"renewal\":0", "\"renewal\":1"));
        assertEquals(spec(0, true, 20), first.positionalLoop());
        assertEquals(spec(1, true, 20), next.positionalLoop());
        assertEquals(ordinary.nativeData(), first.nativeData());
        assertEquals(ordinary, first.displayState());
        assertEquals(first.displayState(), next.displayState());
        assertEquals(ordinary, packet(withLease.replace("\"active\":true", "\"active\":1")).displayState());
        var only = packet("{\"positional_loop\":" + DESCRIPTOR + "}");
        assertNull(only.nativeData());
        assertNotNull(only.positionalLoop());
        assertNull(packet("null").positionalLoop());
    }

    @Test void twoIdenticalEventsHaveIndependentVoicesAndFades() {
        var backend = new Backend();
        var tracker = new PositionalBlockAudio.Tracker<Object, FakeVoice>(backend);
        tracker.update(A, KIND, CARRIER, spec(0, true, 20));
        tracker.update(B, KIND, CARRIER, spec(0, true, 20));
        assertEquals(2, backend.starts.size());
        var a = backend.starts.get(0);
        var b = backend.starts.get(1);
        assertEquals(A, a.pos);
        assertEquals(B, b.pos);
        assertEquals(a.profile, b.profile);
        assertEquals(0f, a.volume);
        tick(tracker, 2);
        assertEquals(.25f, a.volume);
        assertEquals(.25f, b.volume);
        // Renewal with a new token and repeat of the same token both retain one voice and fade age.
        tracker.update(A, KIND, CARRIER, spec(1, true, 20));
        tracker.update(A, KIND, CARRIER, spec(1, true, 20));
        tick(tracker, 2);
        assertEquals(.5f, a.volume);
        assertEquals(.5f, b.volume);
        tracker.update(A, KIND, CARRIER, spec(2, false, 20));
        tick(tracker, 2);
        assertEquals(.25f, a.volume);
        assertEquals(.5f, b.volume);
        tracker.update(A, KIND, CARRIER, spec(3, false, 20));
        tick(tracker, 2);
        assertEquals(0f, a.volume);
        assertEquals(1, a.stops);
        assertEquals(0, b.stops);
        assertEquals(.5f, b.volume);
        assertEquals(2, backend.starts.size());
        tracker.update(A, KIND, CARRIER, spec(4, false, 20));
        assertEquals(2, backend.starts.size());
    }

    @Test void partialFadeReversesFromCurrentGainAndZeroDurationIsImmediate() {
        var backend = new Backend();
        var tracker = new PositionalBlockAudio.Tracker<Object, FakeVoice>(backend);
        tracker.update(A, KIND, CARRIER, spec(0, true, 20));
        tick(tracker, 2);
        var voice = backend.starts.getFirst();
        tracker.update(A, KIND, CARRIER, spec(1, false, 20));
        tick(tracker, 2);
        assertEquals(.125f, voice.volume);
        tracker.update(A, KIND, CARRIER, spec(2, true, 20));
        tick(tracker, 2);
        assertEquals(.3125f, voice.volume);
        tick(tracker, 2);
        assertEquals(.5f, voice.volume);
        assertEquals(1, backend.starts.size());
        var instant = new PositionalBlockAudio.Profile(SOUND, .5f, 1f, 0, 0);
        tracker.update(A, KIND, CARRIER, new PositionalBlockAudio.Spec("entity-1", 3, true, instant, 20));
        assertEquals(1, voice.stops);
        var second = backend.starts.getLast();
        assertEquals(.5f, second.volume);
        tracker.update(A, KIND, CARRIER, new PositionalBlockAudio.Spec("entity-1", 4, false, instant, 20));
        assertEquals(0f, second.volume);
        assertEquals(1, second.stops);
    }

    @Test void expiryRenewalAndPausedValidityDoNotRecreateVoice() {
        var backend = new Backend();
        var tracker = new PositionalBlockAudio.Tracker<Object, FakeVoice>(backend);
        tracker.update(A, KIND, CARRIER, spec(0, true, 5));
        tick(tracker, 3);
        var a = backend.starts.getFirst();
        assertEquals(.375f, a.volume);
        tracker.update(A, KIND, CARRIER, spec(1, true, 5));
        for (int i = 0; i < 100; i++) tracker.tick((pos, carrier) -> true, false);
        assertEquals(.375f, a.volume);
        tick(tracker, 4);
        assertEquals(.5f, a.volume);
        assertEquals(0, a.stops);
        tick(tracker, 1);
        assertEquals(1, a.stops);
        tick(tracker, 10);
        assertEquals(1, backend.starts.size());
        tracker.update(A, KIND, CARRIER, spec(2, true, 5));
        var b = backend.starts.getLast();
        tracker.tick((pos, carrier) -> false, false);
        assertEquals(1, b.stops);
    }

    @Test void sourceIdentityChangesClearUnloadAndReconnectStopOnlyOwnedVoice() {
        var backend = new Backend();
        var tracker = new PositionalBlockAudio.Tracker<Object, FakeVoice>(backend);
        tracker.update(A, KIND, CARRIER, spec(0, true, 20));
        tracker.update(B, KIND, CARRIER, spec(0, true, 20));
        var first = backend.starts.getFirst();
        var other = backend.starts.getLast();
        tracker.update(A, KIND, CARRIER, spec("entity-2", 0, true, 20));
        assertEquals(1, first.stops);
        var second = backend.starts.getLast();
        var newCarrier = new Object();
        tracker.update(A, KIND, newCarrier, spec("entity-2", 1, true, 20));
        assertEquals(1, second.stops);
        var third = backend.starts.getLast();
        var newKind = Identifier.parse("fixture:another_machine");
        tracker.update(A, newKind, newCarrier, spec("entity-2", 2, true, 20));
        assertEquals(1, third.stops);
        var fourth = backend.starts.getLast();
        // A changed physical carrier cannot inherit the old fade on a power-off snapshot.
        tracker.update(A, newKind, CARRIER, spec("entity-2", 3, false, 20));
        assertEquals(1, fourth.stops);
        assertEquals(5, backend.starts.size());
        assertEquals(0, other.stops);
        tracker.update(A, KIND, CARRIER, spec(4, true, 20));
        var fifth = backend.starts.getLast();
        tracker.update(A, KIND, CARRIER, null);
        assertEquals(1, fifth.stops);
        tracker.update(A, KIND, CARRIER, spec(5, true, 20));
        var sixth = backend.starts.getLast();
        tracker.unload(0, 0);
        assertEquals(1, sixth.stops);
        assertEquals(0, other.stops);
        // World/connection clear; a later same position starts with a fresh fade.
        tracker.clear();
        assertEquals(1, other.stops);
        tracker.clear();
        tracker.update(A, KIND, CARRIER, spec(5, true, 20));
        var rejoined = backend.starts.getLast();
        assertEquals(0f, rejoined.volume);
        tick(tracker, 1);
        assertEquals(.125f, rejoined.volume);
        tracker.update(A, KIND, null, spec(6, true, 20));
        assertEquals(1, rejoined.stops);
    }

    @Test void admissionIsBoundedWithoutEvictingExistingCells() {
        var backend = new Backend();
        var tracker = new PositionalBlockAudio.Tracker<Object, FakeVoice>(backend);
        for (int i = 0; i <= PositionalBlockAudio.LIMIT; i++) {
            tracker.update(new BlockPos(i, 80, 0), KIND, CARRIER, spec(0, true, 20));
        }
        assertEquals(PositionalBlockAudio.LIMIT, backend.starts.size());
        var first = backend.starts.getFirst();
        tracker.update(A, KIND, CARRIER, spec(1, true, 20));
        assertEquals(0, first.stops);
        assertEquals(PositionalBlockAudio.LIMIT, backend.starts.size());
        tracker.update(A, KIND, CARRIER, null);
        var extra = new BlockPos(PositionalBlockAudio.LIMIT, 80, 0);
        tracker.update(extra, KIND, CARRIER, spec(1, true, 20));
        assertEquals(PositionalBlockAudio.LIMIT + 1, backend.starts.size());
        assertEquals(extra, backend.starts.getLast().pos);
        assertEquals(1, first.stops);
        tracker.clear();
        assertTrue(backend.starts.stream().allMatch(voice -> voice.stops == 1));
    }
}
