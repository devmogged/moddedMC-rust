package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.sounds.SoundSource;
import org.slf4j.LoggerFactory;

import java.io.IOException;
import java.io.Reader;
import java.nio.file.Files;
import java.util.HashMap;
import java.util.Map;
import java.util.Properties;

/** Per-client volume overrides for resource-pack-declared block sounds. */
public final class SoundVolumes {
    private static final String PATH = "moddedmc/sound_volumes.json";
    private static final String FILE = "moddedmc-sound-volumes.properties";
    private static volatile Map<String, Float> volumes = Map.of();

    private SoundVolumes() {}

    public static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "sound_volumes"),
                (ResourceManagerReloadListener) SoundVolumes::reload);
    }

    private static void reload(ResourceManager resources) {
        var settings = new Properties();
        try (var input = Files.newBufferedReader(FabricLoader.getInstance().getConfigDir().resolve(FILE))) {
            settings.load(input);
        } catch (java.nio.file.NoSuchFileException ignored) {
            // Missing local configuration means source defaults.
        } catch (IOException | IllegalArgumentException error) {
            LoggerFactory.getLogger("moddedmc").warn("Cannot read {}", FILE, error);
            settings.clear();
        }
        var next = new HashMap<String, Float>();
        var catalogs = resources.listResources("moddedmc", id -> id.getPath().equals(PATH));
        for (var id : catalogs.keySet().stream().sorted().toList()) {
            try (var reader = catalogs.get(id).openAsReader()) {
                parse(reader, id.getNamespace(), settings).forEach(next::putIfAbsent);
            } catch (Exception error) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid sound volume catalog {}", id, error);
            }
        }
        volumes = Map.copyOf(next);
    }

    // The resource namespace owns its control names. The server describes
    // which sounds belong to each control; only the client's file sets volume.
    static Map<String, Float> parse(Reader reader, String namespace, Properties settings) {
        var result = new HashMap<String, Float>();
        for (var group : JsonParser.parseReader(reader).getAsJsonObject().entrySet()) {
            String control = group.getKey();
            if (!control.matches("[a-z0-9_.-]+")) throw new IllegalArgumentException("invalid control name");
            float volume = localVolume(settings.getProperty(namespace + ":" + control));
            for (var entry : group.getValue().getAsJsonArray()) {
                if (!entry.isJsonPrimitive() || !entry.getAsJsonPrimitive().isString()) {
                    throw new IllegalArgumentException("sound must be a string");
                }
                String sound = entry.getAsString();
                if (!sound.matches("[a-z0-9_.-]+:[a-z0-9_./-]+") || result.putIfAbsent(sound, volume) != null) {
                    throw new IllegalArgumentException("invalid or duplicate sound " + sound);
                }
            }
        }
        return Map.copyOf(result);
    }

    private static float localVolume(String value) {
        if (value != null) {
            try {
                float volume = Float.parseFloat(value);
                if (Float.isFinite(volume) && volume >= 0 && volume <= 1) return volume;
            } catch (NumberFormatException ignored) {}
        }
        return 1;
    }

    static float select(Map<String, Float> controls, String sound, boolean blocks, float original) {
        return blocks ? controls.getOrDefault(sound, original) : original;
    }

    public static float volume(Identifier sound, SoundSource source, float original) {
        if (!Companion.negotiated()) return original;
        return select(volumes, sound.toString(), source == SoundSource.BLOCKS, original);
    }
}
