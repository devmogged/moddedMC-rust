package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import static org.junit.jupiter.api.Assertions.*;

class HeldRangeOutlinesTest {
    private static final Identifier KIND = Identifier.parse("fixture:marker");
    private static final Identifier A = Identifier.parse("fixture:wand");
    private static final Identifier B = Identifier.parse("minecraft:stick");
    private static final BlockPos P = new BlockPos(1, 80, 0), Q = new BlockPos(17, 80, 0);

    private static final String PROFILE = """
            {"version":1,"incarnation":"live-1","held_items":["fixture:wand"],"fade_ticks":5,"boxes":[
              {"bounds":[-2,-1,-3,3,2,4],"argb":4294901760},
              {"bounds":[-3,-1,-4,4,2,5],"argb":2147483903}
            ]}
            """;

    private static HeldRangeOutlines.Spec spec(String raw) {
        return HeldRangeOutlines.decode(JsonParser.parseString("{\"range_outline\":" + raw + "}").getAsJsonObject());
    }

    private static int alpha(HeldRangeOutlines.Box box) { return box.argb() >>> 24; }

    @Test void validatesExactIdentifiersGeometryColorsAndBudgets() {
        var profile = spec(PROFILE);
        assertNotNull(profile);
        assertTrue(profile.matches(A, null));
        assertTrue(profile.matches(null, A));
        assertFalse(profile.matches(B, null));
        assertFalse(profile.matches(null, null));
        assertEquals(5, profile.fadeTicks());
        assertEquals(2, profile.boxes().size());
        assertEquals(new HeldRangeOutlines.Bounds(-2,-1,-3,3,2,4), profile.boxes().getFirst().bounds());
        assertEquals(0xffff0000, profile.boxes().getFirst().argb());
        assertEquals(0x800000ff, profile.boxes().getLast().argb());
        assertThrows(UnsupportedOperationException.class, () -> profile.held().clear());
        assertThrows(UnsupportedOperationException.class, () -> profile.boxes().clear());

        for (String invalid : new String[]{
                "null", "[]", "{}", PROFILE.replace("\"version\":1", "\"version\":2"),
                PROFILE.replace("\"version\":1", "\"version\":1.1"),
                PROFILE.replace("\"incarnation\":\"live-1\"", "\"incarnation\":\"\""),
                PROFILE.replace("\"incarnation\":\"live-1\"", "\"incarnation\":12"),
                PROFILE.replace("\"fade_ticks\":5", "\"fade_ticks\":0"),
                PROFILE.replace("\"fade_ticks\":5", "\"fade_ticks\":41"),
                PROFILE.replace("\"fade_ticks\":5", "\"fade_ticks\":\"5\""),
                PROFILE.replace("\"fixture:wand\"", "\"wand\""),
                PROFILE.replace("\"fixture:wand\"", "\"fixture:wand\",\"fixture:wand\""),
                PROFILE.replace("\"fixture:wand\"", "\"fixture:INVALID\""),
                PROFILE.replace("[-2,-1,-3,3,2,4]", "[-2,-1,-3,3,2]"),
                PROFILE.replace("[-2,-1,-3,3,2,4]", "[-2,-1,-3,-2,2,4]"),
                PROFILE.replace("[-2,-1,-3,3,2,4]", "[-2,-1,-3,129,2,4]"),
                PROFILE.replace("[-2,-1,-3,3,2,4]", "[-2,-1,-3,1e400,2,4]"),
                PROFILE.replace("4294901760", "4294967296"),
                PROFILE.replace("4294901760", "16711680"),
                PROFILE.replace("4294901760", "4294901760.5"),
                PROFILE.replace("4294901760", "\"4294901760\"")
        }) assertNull(spec(invalid), invalid);
        var tooMany = JsonParser.parseString(PROFILE).getAsJsonObject();
        var items = tooMany.getAsJsonArray("held_items");
        for (int i = 0; i < 16; i++) items.add("fixture:item" + i);
        assertNull(spec(tooMany.toString()));
        tooMany = JsonParser.parseString(PROFILE).getAsJsonObject();
        tooMany.getAsJsonArray("boxes").add(tooMany.getAsJsonArray("boxes").get(0).deepCopy());
        assertNull(spec(tooMany.toString()));
    }

    @Test void independentMainOffhandFadesAndImmediateBoundChange() {
        var tracker = new HeldRangeOutlines.Tracker<Object>();
        Object first = new Object(), second = new Object();
        var a = spec(PROFILE);
        var b = spec(PROFILE.replace("fixture:wand", "minecraft:stick"));
        tracker.update(P, KIND, first, a);
        tracker.update(Q, KIND, second, b);
        assertTrue(tracker.frames(P, 1).isEmpty());
        tracker.tick(A, null, (pos, carrier) -> true);
        assertEquals(26, alpha(tracker.frames(P, .5f).getFirst()));
        assertEquals(13, alpha(tracker.frames(P, .5f).getLast()));
        assertTrue(tracker.frames(Q, 1).isEmpty());

        for (int i = 0; i < 4; i++) tracker.tick(A, B, (pos, carrier) -> true);
        assertEquals(255, alpha(tracker.frames(P, 1).getFirst()));
        assertEquals(128, alpha(tracker.frames(P, 1).getLast()));
        assertEquals(204, alpha(tracker.frames(Q, 1).getFirst()));

        var expanded = spec(PROFILE.replace("[-2,-1,-3,3,2,4]", "[-6,-1,-3,7,2,4]"));
        tracker.update(P, KIND, first, expanded);
        assertEquals(255, alpha(tracker.frames(P, 1).getFirst()));
        assertEquals(-6, tracker.frames(P, 1).getFirst().bounds().minX());
        assertEquals(7, tracker.frames(P, 1).getFirst().bounds().maxX());
        assertEquals(-2, tracker.frames(Q, 1).getFirst().bounds().minX());
        // Repeating the same snapshot must neither reset nor increase the fade.
        tracker.update(P, KIND, first, expanded);
        assertEquals(255, alpha(tracker.frames(P, 1).getFirst()));

        tracker.tick(null, B, (pos, carrier) -> true);
        assertEquals(204, alpha(tracker.frames(P, 1).getFirst()));
        assertEquals(255, alpha(tracker.frames(Q, 1).getFirst()));
        for (int i = 0; i < 4; i++) tracker.tick(null, B, (pos, carrier) -> true);
        // Last fading interval retains the previous step but ends at precisely zero.
        assertEquals(26, alpha(tracker.frames(P, .5f).getFirst()));
        assertTrue(tracker.frames(P, 1).isEmpty());
        assertEquals(255, alpha(tracker.frames(Q, 1).getFirst()));

        for (int i = 0; i < 5; i++) tracker.tick(null, null, (pos, carrier) -> true);
        assertTrue(tracker.frames(Q, 1).isEmpty());
        // No inferred visibility from an unrelated item after complete fade-out.
        tracker.tick(B, null, (pos, carrier) -> true);
        assertTrue(tracker.frames(P, 1).isEmpty());
        assertEquals(51, alpha(tracker.frames(Q, 1).getFirst()));
    }

    @Test void replacementClearUnloadAndCapacityNeverKeepStaleFrames() {
        var tracker = new HeldRangeOutlines.Tracker<Object>();
        var a = spec(PROFILE);
        Object first = new Object(), second = new Object();
        tracker.update(P, KIND, first, a);
        tracker.update(Q, KIND, second, a);
        tracker.tick(A, null, (pos, carrier) -> true);
        tracker.update(P, KIND, new Object(), a);
        assertTrue(tracker.frames(P, 1).isEmpty());
        assertFalse(tracker.frames(Q, 1).isEmpty());

        tracker.tick(A, null, (pos, carrier) -> true);
        tracker.update(Q, KIND, second, spec(PROFILE.replace("live-1", "live-2")));
        assertTrue(tracker.frames(Q, 1).isEmpty());
        tracker.tick(A, null, (pos, carrier) -> true);
        tracker.update(Q, Identifier.parse("fixture:other"), second, a);
        assertTrue(tracker.frames(Q, 1).isEmpty());
        tracker.tick(A, null, (pos, carrier) -> pos.equals(Q) && carrier == second);
        assertTrue(tracker.frames(P, 1).isEmpty());
        assertFalse(tracker.frames(Q, 1).isEmpty());

        tracker.update(Q, KIND, second, a);
        tracker.tick(A, null, (pos, carrier) -> true);
        tracker.update(P, KIND, first, a);
        tracker.tick(A, null, (pos, carrier) -> true);
        tracker.unload(0, 0);
        assertTrue(tracker.frames(P, 1).isEmpty());
        assertFalse(tracker.frames(Q, 1).isEmpty());
        tracker.update(Q, KIND, second, null);
        assertTrue(tracker.frames(Q, 1).isEmpty());

        tracker.update(Q, KIND, second, a);
        tracker.tick(A, null, (pos, carrier) -> true);
        tracker.clear();
        assertTrue(tracker.frames(Q, 1).isEmpty());

        for (int i = 0; i <= HeldRangeOutlines.LIMIT; i++)
            tracker.update(new BlockPos(i, 80, 0), KIND, first, a);
        tracker.tick(A, null, (pos, carrier) -> true);
        assertFalse(tracker.frames(new BlockPos(0,80,0), 1).isEmpty());
        assertFalse(tracker.frames(new BlockPos(HeldRangeOutlines.LIMIT - 1,80,0), 1).isEmpty());
        assertTrue(tracker.frames(new BlockPos(HeldRangeOutlines.LIMIT,80,0), 1).isEmpty());
    }

    private static BlockEntityPresentation.State packet(String snapshot) {
        var json = "{\"version\":1,\"x\":1,\"y\":80,\"z\":0,\"kind\":\"fixture:marker\",\"snapshot\":"
                + snapshot + "}";
        return BlockEntityPresentation.decode(json.getBytes(StandardCharsets.UTF_8));
    }

    @Test void oldSnapshotRetainsExactDisplayAndOtherNativeData() {
        String legacy = "{\"crop_age\":2,\"timed_model\":{\"model\":\"fixture:ordinary\"}}";
        var old = packet(legacy);
        assertNotNull(old);
        assertNull(old.rangeOutline());
        assertNotNull(old.nativeData());
        assertEquals(old, old.displayState());
        var with = packet(legacy.substring(0, legacy.length() - 1) + ",\"range_outline\":" + PROFILE + "}");
        assertNotNull(with.rangeOutline());
        assertEquals(old.nativeData(), with.nativeData());
        assertEquals(old, with.displayState());
        var malformed = packet(legacy.substring(0, legacy.length() - 1) + ",\"range_outline\":[]}");
        assertNotNull(malformed);
        assertNull(malformed.rangeOutline());
        assertEquals(old, malformed.displayState());
        var sole = packet("{\"range_outline\":" + PROFILE + "}");
        assertNotNull(sole.rangeOutline());
        assertNull(sole.nativeData());
        assertEquals(packet("{}"), sole.displayState());
        var cleared = packet("null");
        assertNotNull(cleared);
        assertNull(cleared.rangeOutline());
    }
}
