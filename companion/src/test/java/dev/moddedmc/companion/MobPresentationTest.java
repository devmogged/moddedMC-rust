package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import java.util.Map;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class MobPresentationTest {
    @Test void validatesAndSamplesCompactScatter() {
        var packet = VALID.replace("\"age\":20", """
                "age":20,"scatter":{"part":"head","first":56,"last":4294967295,
                "previous_last":55,"seed":123,"ticks":1,"progress":0,"spread":2,"bob":0,
                "basis":[1,0,0,0,1,0,0,0,1],"origin":[1,2,3],"scale":[1,2,3]}
                """);
        var state = decode(packet);
        assertNotNull(state);
        var sample = new float[6];
        var scratch = new float[6];
        var zeros = new float[3];
        state.sampledScatter(0).sample(100, zeros, zeros, sample, scratch);
        assertArrayEquals(new float[]{1,2,3,1,2,3}, sample, 0.00001f);
        var current = decode(packet.replace("\"progress\":0", "\"progress\":1")).scatter();
        var full = new float[6];
        current.sample(100, zeros, zeros, full);
        assertNotEquals(1f, full[0]);
        new MobPresentation.ScatterFrame(current, state.scatter(), 0.5f)
                .sample(100, zeros, zeros, sample, scratch);
        assertEquals((1f + full[0]) / 2, sample[0], 0.00001f);
        assertNull(decode(packet.replace("\"first\":56", "\"first\":0")));
        assertNull(decode(packet.replace("4294967295", "4294967296")));
        assertNull(decode(packet.replace("4294967295", "55")));
        assertNull(decode(packet.replace("\"spread\":2", "\"spread\":17")));
        assertNull(decode(packet.replace("\"seed\":123", "\"seed\":1.5")));
    }
    private static final String VALID = """
            {"version":1,"entity":42,"uuid":"12345678-1234-1234-1234-123456789abc",
             "kind":"alexsmobs:rattlesnake","pose":"rattle","variant":"adult","age":20}
            """;

    private static MobPresentation.State decode(String json) {
        return MobPresentation.decode(json.getBytes(StandardCharsets.UTF_8));
    }

    @Test
    void decodesBoundedPublicState() {
        var state = decode(VALID);
        assertNotNull(state);
        assertEquals(42, state.entity());
        assertEquals("alexsmobs:rattlesnake", state.kind().toString());
        assertEquals("rattle", state.pose());
        assertEquals("adult", state.variant());
        assertEquals("", state.overlay());
        assertEquals("spots", decode(VALID.replace("\"age\":20", "\"overlay\":\"spots\",\"age\":20")).overlay());
        assertEquals(20, state.age());
    }

    @Test
    void registryIdentityUsesNamedCarrierAndIgnoresInternalVisualMarker() {
        var carrier = Identifier.parse("minecraft:interaction");
        var vehicle = decode(VALID.replace("alexsmobs:rattlesnake", "siegeweapons:catapult"));
        var marker = decode(VALID.replace("alexsmobs:rattlesnake", "moddedmc:actor_visual"));
        assertEquals(Identifier.parse("siegeweapons:catapult"), MobPresentation.registryIdentity(vehicle, carrier));
        assertEquals(carrier, MobPresentation.registryIdentity(marker, carrier));
        assertEquals(carrier, MobPresentation.registryIdentity(null, carrier));
    }

    @Test
    void decodesTheFallbackIdentityAndRejectsASelfLink() {
        var extended = VALID.replace("\"age\":20", "\"age\":20,\"fallback\":[43,\"00000000-0000-0000-0000-000000000001\"]");
        var state = decode(extended);
        assertNotNull(state);
        assertEquals(43, state.fallback().entity());
        assertEquals("00000000-0000-0000-0000-000000000001", state.fallback().uuid().toString());
        assertNull(decode(extended.replace("[43,", "[42,")));
        assertNull(decode(VALID).fallback());
    }

    @Test
    void rejectsInvalidPayloads() {
        assertNull(decode(VALID.replace("\"version\":1", "\"version\":2")));
        assertNull(decode(VALID.replace("\"entity\":42", "\"entity\":-1")));
        assertNull(decode(VALID.replace("\"rattle\"", "\"bad/pose\"")));
        assertNull(decode(VALID.replace("\"age\":20", "\"overlay\":\"bad/layer\",\"age\":20")));
        assertNull(decode(VALID.replace("\"age\":20", "\"age\":-1")));
        assertNull(decode(VALID.replace("\"adult\"", "\"" + "x".repeat(65) + "\"")));
        assertNull(decode("x".repeat(32769)));
        assertNull(decode("{}"));
    }

    @Test void validatesAndInterpolatesDynamicSamples() {
        var extended = VALID.replace("\"age\":20", """
                "age":20,"parts":{"head":{"translation":[2,4,6],"rotation":[0,1,0],
                "scale":[2,1,0.5],"visible":true}}
                """);
        var state = decode(extended);
        assertNotNull(state);
        assertTrue(decode(VALID).parts().isEmpty());
        var current = state.parts().get("head");
        assertEquals(4, current.translation().y());
        var previous = new MobPresentation.PartTransform(
                new MobPresentation.Vector(0, 0, 0), new MobPresentation.Vector(0, 0, 0),
                new MobPresentation.Vector(1, 1, 1), false);
        var interpolated = new MobPresentation.State(state.entity(), state.uuid(), state.kind(),
                state.pose(), state.variant(), state.overlay(), state.age(), state.fallback(),
                state.parts(), Map.of("head", previous), 0);
        var halfway = interpolated.sampledParts(0.5f).get("head");
        assertEquals(2, halfway.translation().y());
        assertEquals(0.5f, halfway.rotation().y());
        assertEquals(1.5f, halfway.scale().x());
        assertTrue(halfway.visible());
        assertEquals(current, interpolated.sampledParts(1).get("head"));
        assertNull(decode(extended.replace("[2,4,6]", "[2,4097,6]")));
        assertNull(decode(extended.replace("[2,1,0.5]", "[2,-1,0.5]")));
        assertNull(decode(extended.replace("[0,1,0]", "[0,1e100,0]")));
        assertNull(decode(extended.replace("\"head\"", "\"bad/name\"")));
        assertNull(decode(extended.replace("\"visible\":true", "\"visible\":\"true\"")));
        var uv = extended.replace("\"visible\":true", "\"uv_scale\":[2,3],\"visible\":true");
        assertEquals(new MobPresentation.Vector(2, 3, 1), decode(uv).parts().get("head").uvScale());
        assertNull(decode(uv.replace("[2,3]", "[2,17]")));
    }
}
