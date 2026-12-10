package dev.moddedmc.companion;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.util.HashMap;
import java.util.Map;
import java.util.Properties;
import net.fabricmc.loader.api.FabricLoader;

/** Per-client, bounded settings for negotiated content presentation. */
final class ClientVisualPreferences {
    private static final Map<String, Properties> CONFIGS = new HashMap<>();

    private ClientVisualPreferences() {}

    static boolean enabled(String namespace, String option) {
        return !"false".equalsIgnoreCase(value(namespace, option));
    }

    static String value(String namespace, String option) {
        // Callers validate the namespace and option before consulting local files.
        if (!CONFIGS.containsKey(namespace) && CONFIGS.size() >= 64) return null;
        var config = CONFIGS.computeIfAbsent(namespace, name -> {
            var properties = new Properties();
            var path = FabricLoader.getInstance().getConfigDir().resolve(name + "-client.properties");
            try (var stream = Files.newInputStream(path)) {
                byte[] bytes = stream.readNBytes(65537);
                if (bytes.length <= 65536) properties.load(new ByteArrayInputStream(bytes));
            } catch (IOException | IllegalArgumentException ignored) {
                properties.clear();
            }
            return properties;
        });
        return config.getProperty(option);
    }
}
