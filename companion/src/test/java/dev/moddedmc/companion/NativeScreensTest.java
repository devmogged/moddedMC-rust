package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

final class NativeScreensTest {
    private static final String OPEN = """
        {"menu":4,"token":123,"layout":{"width":176,"height":182,"inventory":[8,101,159],
          "slots":[{"index":0,"role":7,"x":52,"y":69},{"index":1,"role":4,"x":70,"y":69}]},
          "state":{"text":"Working","progress":40,"disabled":2}}
        """;

    private static NativeScreens.Message packet(int version, int opcode, String json) {
        var data = json.getBytes(StandardCharsets.UTF_8);
        var bytes = new byte[data.length + 2];
        bytes[0] = (byte)version;
        bytes[1] = (byte)opcode;
        System.arraycopy(data, 0, bytes, 2, data.length);
        return NativeScreens.decode(bytes);
    }

    @Test void acceptsOnlyLayoutForTheOpenOpcode() {
        var open = packet(1, 1, OPEN);
        assertNotNull(open);
        assertEquals(123, open.token());
        assertTrue(open.layout().valid(18));
        assertTrue(open.state().valid(open.layout().controls()));
        assertNull(packet(2, 1, OPEN));
        assertNull(packet(1, 3, OPEN));
        assertNull(packet(1, 1, OPEN.replace("\"menu\":4", "\"menu\":0")));
    }

    @Test void validatesOptionalTextureRegions() {
        var textured = OPEN.replace("\"slots\":", """
            "texture":{"resource":"sample:textures/gui/menu.png","width":256,"height":256,
                       "regions":[[0,0,0,0,176,182]]},"slots":
            """);
        assertTrue(packet(1, 1, textured).layout().valid(18));
        assertFalse(packet(1, 1, textured.replace("0,0,0,0,176,182", "0,0,90,0,176,182")).layout().valid(18));
        assertFalse(packet(1, 1, textured.replace("0,0,0,0,176,182", "1,0,0,0,176,182")).layout().valid(18));
        assertFalse(packet(1, 1, textured.replace("gui/menu.png", "../menu.png")).layout().valid(18));
    }

    @Test void validatesSlotBoundsAndRejectsDuplicatePositionsAndUnknownControls() {
        assertFalse(packet(1, 1, OPEN.replace("\"index\":1", "\"index\":0")).layout().valid(18));
        assertFalse(packet(1, 1, OPEN.replace("\"x\":70", "\"x\":-1")).layout().valid(18));
        assertFalse(packet(1, 1, OPEN.replace("\"index\":1", "\"index\":18")).layout().valid(18));
        var wrongState = packet(1, 1, OPEN.replace("\"disabled\":2", "\"disabled\":1"));
        assertFalse(wrongState.state().valid(wrongState.layout().controls()));
        assertNotNull(packet(1, 3, """
            {"menu":4,"token":123,"state":{"text":"","progress":-1,"disabled":0}}
            """));
    }
}
