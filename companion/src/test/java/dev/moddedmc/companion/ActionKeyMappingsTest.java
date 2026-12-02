package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import net.minecraft.client.KeyMapping;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ActionKeyMappingsTest {
    // Plain JUnit does not apply the mixins. Read the same Minecraft registries
    // exposed by the production accessors, so the tests exercise real mappings.
    @SuppressWarnings("unchecked")
    private static <T> T registry(Class<?> owner, String name) throws ReflectiveOperationException {
        var field = owner.getDeclaredField(name);
        field.setAccessible(true);
        return (T) field.get(null);
    }

    @Test void switchingServersReleasesOptionsAndRegistries() throws Exception {
        Map<String, KeyMapping> all = registry(KeyMapping.class, "ALL");
        List<KeyMapping.Category> order = registry(KeyMapping.Category.class, "SORT_ORDER");
        int initialMappings = all.size(), initialCategories = order.size();
        var session = new ActionKeyMappings();
        var saved = new Properties();
        var vanilla = new KeyMapping("key.test.vanilla", 65, KeyMapping.Category.MOVEMENT);
        var options = new ArrayList<>(List.of(vanilla));
        try {
            for (int server = 0; server < 6; server++) {
                for (int i = 0; i < 128; i++) {
                    String id = "test" + server + "_" + i;
                    assertNotNull(session.add(id + ":action", "key." + id, "key.keyboard.b", saved, options));
                }
                assertEquals(129, options.size());
                assertEquals(initialMappings + 129, all.size());
                assertEquals(initialCategories + 128, order.size());
                assertFalse(session.updatePreferences(saved));
                assertTrue(saved.isEmpty());
                var obsolete = options.getLast();
                KeyMapping.resetMapping();
                session.clear(options, all, order);
                assertEquals(List.of(vanilla), options);
                assertEquals(initialMappings + 1, all.size());
                assertEquals(initialCategories, order.size());
                assertNull(KeyMapping.get(obsolete.getName()));
                KeyMapping.click(InputConstants.getKey("key.keyboard.b"));
                assertFalse(obsolete.consumeClick());
                assertTrue(session.isEmpty());
            }
        } finally {
            session.clear(options, all, order);
            all.remove(vanilla.getName(), vanilla);
            KeyMapping.resetMapping();
        }
    }

    @Test void reconnectRestoresPreferenceEvenWhenAnotherServerUsesItAsDefault() throws Exception {
        Map<String, KeyMapping> all = registry(KeyMapping.class, "ALL");
        List<KeyMapping.Category> order = registry(KeyMapping.Category.class, "SORT_ORDER");
        var session = new ActionKeyMappings();
        var options = new ArrayList<KeyMapping>();
        var saved = new Properties();
        String id = "test:action";
        try {
            var original = session.add(id, "key.test.old", "key.keyboard.a", saved, options);
            assertNotNull(original);
            original.setKey(InputConstants.getKey("key.keyboard.c"));
            assertTrue(session.updatePreferences(saved));
            assertEquals("key.keyboard.c", saved.getProperty(id));
            session.clear(options, all, order);

            var matchingDefault = session.add(id, "key.test.new", "key.keyboard.c", saved, options);
            assertNotNull(matchingDefault);
            assertTrue(matchingDefault.isDefault());
            assertFalse(session.updatePreferences(saved));
            assertEquals("key.keyboard.c", saved.getProperty(id));
            session.clear(options, all, order);

            var reconnected = session.add(id, "key.test.old", "key.keyboard.a", saved, options);
            assertNotNull(reconnected);
            assertNotSame(original, reconnected);
            assertNull(KeyMapping.get("key.test.new"));
            assertEquals("key.keyboard.c", reconnected.saveString());
            reconnected.setKey(InputConstants.getKey("key.keyboard.a"));
            assertTrue(session.updatePreferences(saved));
            assertFalse(saved.containsKey(id));
            session.clear(options, all, order);
            var reset = session.add(id, "key.test.old", "key.keyboard.b", saved, options);
            assertNotNull(reset);
            assertEquals("key.keyboard.b", reset.saveString());
        } finally {
            session.clear(options, all, order);
        }
    }
}
