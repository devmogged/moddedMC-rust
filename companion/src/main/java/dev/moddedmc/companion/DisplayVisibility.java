package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import dev.moddedmc.companion.rig.RigFrame;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.zip.ZipFile;
import net.minecraft.client.Minecraft;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;
import org.slf4j.LoggerFactory;

/** Per-view display gates supplied by the negotiated pack. */
public record DisplayVisibility(Map<Identifier, Set<Identifier>> revealItems) {
    public static final RigFrame HIDDEN = (pose, collector, camera) -> {};
    static final DisplayVisibility EMPTY = new DisplayVisibility(Map.of());
    private static final int MAX_BYTES = 1024 * 1024;

    static DisplayVisibility load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            var entry = zip.getEntry("assets/moddedmc/moddedmc/display_visibility.json");
            if (entry == null) return EMPTY;
            try (var stream = zip.getInputStream(entry)) {
                var bytes = stream.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Display visibility catalog too large");
                var rules = new HashMap<Identifier, Set<Identifier>>();
                var json = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                for (var rule : json.entrySet()) {
                    var items = new HashSet<Identifier>();
                    for (var item : rule.getValue().getAsJsonArray()) items.add(Identifier.parse(item.getAsString()));
                    if (!items.isEmpty()) rules.put(Identifier.parse(rule.getKey()), Set.copyOf(items));
                }
                return new DisplayVisibility(Map.copyOf(rules));
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read display visibility catalog", error);
            return EMPTY;
        }
    }

    boolean hidden(ItemStack display) {
        var model = display.get(DataComponents.ITEM_MODEL);
        var items = model == null ? null : revealItems.get(model);
        if (items == null) return false;
        var player = Minecraft.getInstance().player;
        return player == null || (!matches(items, player.getMainHandItem()) && !matches(items, player.getOffhandItem()));
    }

    private static boolean matches(Set<Identifier> items, ItemStack stack) {
        if (stack.isEmpty()) return false;
        var model = stack.get(DataComponents.ITEM_MODEL);
        return items.contains(model == null ? BuiltInRegistries.ITEM.getKey(stack.getItem()) : model);
    }
}
