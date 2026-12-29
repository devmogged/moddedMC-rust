package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class NamedActorPresentationTest {
    private static final String ENVELOPE = """
            {"version":1,"entity":4,"uuid":"00000000-0000-4000-8000-000000000001",
             "kind":"test:marker","pose":"active","variant":"","age":30%s}
            """;
    private static final String FALLBACK_UUID = "00000000-0000-4000-8000-000000000002";

    private static MobPresentation.State decodeEnvelope(String json) {
        return MobPresentation.decode(json.getBytes(StandardCharsets.UTF_8));
    }

    private static MobPresentation.State decode(String actor) {
        return decodeEnvelope(ENVELOPE.formatted(actor));
    }

    @Test
    void exactWireIntegerBoundariesRetainLegacyFieldsAndDistinctFallback() {
        var state = decodeEnvelope(ENVELOPE.formatted(",\"fallback\":[0,\"" + FALLBACK_UUID + "\"]")
                .replace("\"entity\":4", "\"entity\":2147483647")
                .replace("\"age\":30", "\"age\":4294967295"));
        assertNotNull(state);
        assertEquals(Integer.MAX_VALUE, state.entity());
        assertEquals(0xffffffffL, state.age());
        assertEquals("test:marker", state.kind().toString());
        assertEquals("active", state.pose());
        assertEquals(0, state.fallback().entity());
        assertEquals(FALLBACK_UUID, state.fallback().uuid().toString());
        assertEquals(MobPresentation.ActorStyle.LEGACY, state.actorStyle());
        assertNull(decode(",\"fallback\":null").fallback());

        var minimum = decodeEnvelope(ENVELOPE.formatted(",\"fallback\":[2147483647,\"" + FALLBACK_UUID + "\"]")
                .replace("\"entity\":4", "\"entity\":0")
                .replace("\"age\":30", "\"age\":0"));
        assertNotNull(minimum);
        assertEquals(0, minimum.entity());
        assertEquals(0L, minimum.age());
        assertEquals(Integer.MAX_VALUE, minimum.fallback().entity());
    }

    @Test
    void unsupportedVersionAndMalformedNumericEnvelopeNeverAliasAValidLease() {
        String ordinary = ENVELOPE.formatted("");
        for (String bad : new String[]{"0", "-1", "2", "1.5", "4294967297", "\"1\"", "true", "null"})
            assertNull(decodeEnvelope(ordinary.replace("\"version\":1", "\"version\":" + bad)), bad);
        for (String bad : new String[]{"-1", "4.5", "2147483648", "4294967300", "\"4\"", "true", "null"})
            assertNull(decodeEnvelope(ordinary.replace("\"entity\":4", "\"entity\":" + bad)), bad);
        for (String bad : new String[]{"-1", "30.5", "4294967296", "18446744073709551646", "\"30\"", "true", "null"})
            assertNull(decodeEnvelope(ordinary.replace("\"age\":30", "\"age\":" + bad)), bad);
    }

    @Test
    void fallbackMustBeAnExactNonnegativeDistinctNetworkId() {
        for (String bad : new String[]{"-1", "5.5", "2147483648", "4294967301", "\"5\"", "true", "null", "4"})
            assertNull(decode(",\"fallback\":[" + bad + ",\"" + FALLBACK_UUID + "\"]"), bad);
        var valid = decode(",\"fallback\":[5,\"" + FALLBACK_UUID + "\"]");
        assertNotNull(valid);
        assertEquals(5, valid.fallback().entity());
    }

    @Test
    void oldPacketAndConstructorKeepMotionCutoutAndOpaqueWhite() {
        var state = decode("");
        assertNotNull(state);
        assertEquals(MobPresentation.ActorStyle.LEGACY, state.actorStyle());
        var frame = new MobModels.ProjectileFrame(null, 45, -80);
        assertEquals(45f, frame.yaw());
        assertEquals(-80f, frame.pitch());
        assertEquals(MobModels.ActorPass.CUTOUT, frame.pass(false));
        assertEquals(-1, frame.color(false));
        assertEquals(MobModels.ActorPass.OUTLINE, frame.pass(true));
        assertEquals(-1, frame.color(true));
    }

    @Test
    void uprightTranslucentPoseKeepsAgeAndExactPackedTint() {
        var state = decode(",\"actor\":{\"version\":1,\"orientation\":\"upright\","
                + "\"material\":\"translucent\",\"argb\":2164228160}");
        assertNotNull(state);
        assertEquals("active", state.pose());
        assertEquals(30L, state.age());
        assertEquals(0x80ff8040, state.actorStyle().argb());
        var frame = new MobModels.ProjectileFrame(null, 45, -80, state.actorStyle());
        assertEquals(0f, frame.yaw());
        assertEquals(0f, frame.pitch());
        assertEquals(MobModels.ActorPass.TRANSLUCENT, frame.pass(false));
        assertEquals(0x80ff8040, frame.color(false));
        assertEquals(MobModels.ActorPass.OUTLINE, frame.pass(true));
        assertEquals(-1, frame.color(true));
    }

    @Test
    void motionAndOpaqueTintRemainAvailableIndependently() {
        var state = decode(",\"actor\":{\"version\":1,\"orientation\":\"motion\","
                + "\"material\":\"cutout\",\"argb\":4294954112}");
        assertNotNull(state);
        var frame = new MobModels.ProjectileFrame(null, 45, -80, state.actorStyle());
        assertEquals(45f, frame.yaw());
        assertEquals(-80f, frame.pitch());
        assertEquals(MobModels.ActorPass.CUTOUT, frame.pass(false));
        assertEquals((int) 4294954112L, frame.color(false));
    }

    @Test
    void invalidOptInDoesNotBecomeAnImplicitLegacyStyle() {
        for (String profile : new String[]{
                "{\"version\":2,\"orientation\":\"upright\",\"material\":\"translucent\",\"argb\":0}",
                "{\"version\":1,\"orientation\":\"unknown\",\"material\":\"translucent\",\"argb\":0}",
                "{\"version\":1,\"orientation\":true,\"material\":\"translucent\",\"argb\":0}",
                "{\"version\":1,\"orientation\":\"upright\",\"material\":\"invalid\",\"argb\":0}",
                "{\"version\":1,\"orientation\":\"upright\",\"material\":\"cutout\",\"argb\":0}",
                "{\"version\":1,\"orientation\":\"upright\",\"material\":\"translucent\",\"argb\":4294967296}",
                "{\"version\":1,\"orientation\":\"upright\",\"material\":\"translucent\",\"argb\":-1}",
                "{\"version\":1,\"orientation\":\"upright\",\"material\":\"translucent\",\"argb\":1.25}",
                "{\"version\":1,\"orientation\":\"upright\",\"material\":\"translucent\",\"argb\":\"0\"}",
                "{}",
                "null"}) {
            assertNull(decode(",\"actor\":" + profile), profile);
        }
        var transparent = decode(",\"actor\":{\"version\":1,\"orientation\":\"upright\","
                + "\"material\":\"translucent\",\"argb\":0}");
        assertNotNull(transparent);
        assertEquals(0, transparent.actorStyle().argb());
    }
}
