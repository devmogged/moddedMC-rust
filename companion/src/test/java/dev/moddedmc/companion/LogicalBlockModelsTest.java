package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.math.Quadrant;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

class LogicalBlockModelsTest {
    @Test
    void parsesValidCatalogAndRejectsMalformedEntries() throws IOException {
        String json = """
                {
                  "models": [
                    ["quark:block/limestone", 0, 90, false],
                    ["create:block/brass_casing", 180, 270, true]
                  ],
                  "states": {
                    "42001": [123, 0],
                    "42002": [124, 1]
                  }
                }
                """;
        var parsed = LogicalBlockModels.parse(json.getBytes(StandardCharsets.UTF_8));
        assertEquals(2, parsed.specs().length);
        assertEquals(Identifier.parse("quark:block/limestone"), parsed.specs()[0].model());
        assertEquals(0, parsed.specs()[0].x());
        assertEquals(90, parsed.specs()[0].y());
        assertFalse(parsed.specs()[0].uvLock());
        assertTrue(parsed.specs()[1].uvLock());
        assertEquals(123, parsed.rawCarriers().get(42001));
        assertEquals(1, parsed.modelIndices().get(42002));
        assertEquals(Quadrant.R0, LogicalBlockModels.quadrant(0));
        assertEquals(Quadrant.R90, LogicalBlockModels.quadrant(90));
        assertEquals(Quadrant.R180, LogicalBlockModels.quadrant(180));
        assertEquals(Quadrant.R270, LogicalBlockModels.quadrant(270));

        assertThrows(IOException.class, () -> LogicalBlockModels.parse(
                "{\"models\":[[\"quark:block/limestone\",45,0,false]],\"states\":{\"1\":[0,0]}}"
                        .getBytes(StandardCharsets.UTF_8)));
        assertThrows(IOException.class, () -> LogicalBlockModels.parse(
                "{\"models\":[[\"quark:block/limestone\",0,0,false]],\"states\":{\"1\":[0,1]}}"
                        .getBytes(StandardCharsets.UTF_8)));
    }
}
