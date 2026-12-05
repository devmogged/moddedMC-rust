package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import net.minecraft.client.KeyMapping;
import net.minecraft.resources.Identifier;

/** The dynamic mappings and categories owned by one advertised action set. */
final class ActionKeyMappings {
    private record Entry(KeyMapping mapping, String observedKey) {}
    private final Map<String, Entry> entries = new HashMap<>();
    private final Map<String, KeyMapping.Category> categories = new HashMap<>();

    KeyMapping add(String id, String translation, String keyName, Properties saved, List<KeyMapping> options) {
        if (entries.containsKey(id) || KeyMapping.get(translation) != null) return null;
        try {
            var key = keyName.equals("key.keyboard.unknown") ? InputConstants.UNKNOWN : InputConstants.getKey(keyName);
            String namespace = id.substring(0, id.indexOf(':'));
            var category = categories.computeIfAbsent(namespace, name ->
                    KeyMapping.Category.register(Identifier.fromNamespaceAndPath("moddedmc", "actions." + name)));
            var mapping = new KeyMapping(translation, key.getType(), key.getValue(), category);
            String previous = saved.getProperty(id);
            if (previous != null) {
                try { mapping.setKey(InputConstants.getKey(previous)); }
                catch (IllegalArgumentException ignored) {}
            }
            entries.put(id, new Entry(mapping, mapping.saveString()));
            options.add(mapping);
            return mapping;
        } catch (IllegalArgumentException invalid) { return null; }
    }

    boolean updatePreferences(Properties saved) {
        boolean dirty = false;
        for (var entry : entries.entrySet()) {
            var mapping = entry.getValue().mapping();
            String key = mapping.saveString();
            // A different server's default may equal an existing override. Merely
            // visiting that server must not erase the user's preference.
            if (key.equals(entry.getValue().observedKey())) continue;
            if (mapping.isDefault()) {
                dirty |= saved.remove(entry.getKey()) != null;
            } else if (!key.equals(saved.getProperty(entry.getKey()))) {
                saved.setProperty(entry.getKey(), key);
                dirty = true;
            }
            entry.setValue(new Entry(mapping, key));
        }
        return dirty;
    }

    boolean isEmpty() { return entries.isEmpty() && categories.isEmpty(); }

    void clear(List<KeyMapping> options, Map<String, KeyMapping> all, List<KeyMapping.Category> sortOrder) {
        for (var entry : entries.values()) {
            var mapping = entry.mapping();
            options.remove(mapping);
            all.remove(mapping.getName(), mapping);
        }
        sortOrder.removeAll(categories.values());
        entries.clear();
        categories.clear();
        KeyMapping.resetMapping();
    }
}
