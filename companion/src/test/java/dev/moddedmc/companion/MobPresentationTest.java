package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class MobPresentationTest {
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
        assertNull(decode("x".repeat(1025)));
        assertNull(decode("{}"));
    }
}
