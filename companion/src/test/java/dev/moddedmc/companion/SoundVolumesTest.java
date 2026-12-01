package dev.moddedmc.companion;

import org.junit.jupiter.api.Test;

import java.io.StringReader;
import java.util.Properties;

import static org.junit.jupiter.api.Assertions.*;

class SoundVolumesTest {
    private static final String SOUND = "minecraft:entity.villager.ambient";
    private static final String CATALOG = "{\"villager_volume\":[\"" + SOUND + "\"]}";

    @Test
    void localVolumeOnlyOverridesMatchingBlocksSounds() {
        var settings = new Properties();
        settings.setProperty("easy_villagers:villager_volume", "0.25");
        var volumes = SoundVolumes.parse(new StringReader(CATALOG), "easy_villagers", settings);
        assertEquals(0.25f, SoundVolumes.select(volumes, SOUND, true, 0.8f));
        assertEquals(0.8f, SoundVolumes.select(volumes, SOUND, false, 0.8f));
        assertEquals(0.8f, SoundVolumes.select(volumes, "minecraft:item.crop.plant", true, 0.8f));
    }

    @Test
    void invalidVolumeFallsBackAndZeroMutes() {
        var settings = new Properties();
        for (String invalid : new String[] {"NaN", "Infinity", "-0.1", "1.01", "bad"}) {
            settings.setProperty("easy_villagers:villager_volume", invalid);
            assertEquals(1f, SoundVolumes.parse(new StringReader(CATALOG), "easy_villagers", settings).get(SOUND));
        }
        settings.setProperty("easy_villagers:villager_volume", "0");
        assertEquals(0f, SoundVolumes.parse(new StringReader(CATALOG), "easy_villagers", settings).get(SOUND));
        assertThrows(IllegalArgumentException.class, () -> SoundVolumes.parse(
                new StringReader("{\"a\":[\"" + SOUND + "\"],\"b\":[\"" + SOUND + "\"]}"), "test", settings));
    }

    @Test
    void arbitraryPackNamespaceAndControlReadFromLocalProperties() throws Exception {
        var settings = new Properties();
        settings.load(new StringReader("example\\:machine_noise=0.4\nother\\:machine_noise=0.7\n"));
        String catalog = "{\"machine_noise\":[\"example:machine.loop\"]}";
        var volumes = SoundVolumes.parse(new StringReader(catalog), "example", settings);
        assertEquals(0.4f, SoundVolumes.select(volumes, "example:machine.loop", true, 0.9f));
        assertEquals(0.7f, SoundVolumes.parse(new StringReader(catalog), "other", settings).get("example:machine.loop"));
        assertEquals(1f, SoundVolumes.parse(new StringReader(catalog), "unknown", settings).get("example:machine.loop"));
        assertThrows(IllegalArgumentException.class, () -> SoundVolumes.parse(
                new StringReader("{\"noise\":[42]}"), "example", settings));
    }
}
