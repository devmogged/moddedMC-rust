package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class NamedActorPresentationTest {
    private static MobPresentation.State decode(String actor) {
        return MobPresentation.decode(("""
                {"version":1,"entity":4,"uuid":"00000000-0000-4000-8000-000000000001",
                 "kind":"test:marker","pose":"active","variant":"","age":30%s}
                """.formatted(actor)).getBytes(StandardCharsets.UTF_8));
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
