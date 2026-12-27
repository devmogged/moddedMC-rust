package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class StandaloneLayoutTest {
    /** A rejected layout is silent in game: the screen just never opens. */
    @Test void everyShippedStandaloneScreenIsAccepted() throws Exception {
        var rejected = new ArrayList<String>();
        int checked = 0;
        try (var files = Files.find(Path.of("..", "mods"), 8,
                (path, info) -> path.endsWith(Path.of("moddedmc", "screens.json")))) {
            for (var file : (Iterable<Path>) files::iterator) {
                String json = Files.readString(file);
                var root = JsonParser.parseString(json).getAsJsonObject();
                var screens = root.has("screens") ? root.getAsJsonObject("screens") : root;
                for (var entry : screens.entrySet()) {
                    var version = entry.getValue().getAsJsonObject().get("version");
                    if (version == null || version.getAsInt() != 2) continue;
                    checked++;
                    if (StandaloneLayout.parse(json, entry.getKey()) == null) rejected.add(file + ": " + entry.getKey());
                }
            }
        }
        assertTrue(checked > 0, "found no standalone screens");
        assertEquals(java.util.List.of(), rejected);
    }
}
