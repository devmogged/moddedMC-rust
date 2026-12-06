package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.player.Player;
import org.slf4j.LoggerFactory;

public final class GlidingIndicator {
    private static final String PATH = "moddedmc/gliding_indicator.json";
    private static final int ICON_SIZE = 9;
    private static final int MAX_ATLAS_SIZE = 4096;
    private static final Identifier FULL = Identifier.withDefaultNamespace("hud/armor_full");
    private static final Identifier HALF = Identifier.withDefaultNamespace("hud/armor_half");
    private static final Identifier EMPTY = Identifier.withDefaultNamespace("hud/armor_empty");
    private record Sprite(Identifier texture, int u, int v, int width, int height) {}

    private static volatile Sprite sprite;

    private GlidingIndicator() {}

    static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "gliding_indicator"),
                (ResourceManagerReloadListener) GlidingIndicator::reload);
    }

    private static void reload(ResourceManager resources) {
        var definitions = resources.listResources("moddedmc", id -> id.getPath().equals(PATH));
        for (var id : definitions.keySet().stream().sorted().toList()) {
            try (var reader = definitions.get(id).openAsReader()) {
                var json = JsonParser.parseReader(reader).getAsJsonObject();
                var texture = Identifier.fromNamespaceAndPath(id.getNamespace(), json.get("texture").getAsString());
                var origin = json.getAsJsonArray("origin");
                var size = json.getAsJsonArray("atlas_size");
                int u = origin.get(0).getAsInt();
                int v = origin.get(1).getAsInt();
                int width = size.get(0).getAsInt();
                int height = size.get(1).getAsInt();
                if (width < ICON_SIZE || width > MAX_ATLAS_SIZE || height < ICON_SIZE || height > MAX_ATLAS_SIZE
                        || u < 0 || u > width - ICON_SIZE || v < 0 || v > height - ICON_SIZE
                        || !texture.getPath().startsWith("textures/gui/") || resources.getResource(texture).isEmpty()) {
                    throw new IllegalArgumentException("invalid gliding indicator sprite");
                }
                sprite = new Sprite(texture, u, v, width, height);
                return;
            } catch (Exception error) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid gliding indicator {}", id, error);
            }
        }
        sprite = null;
    }

    public static boolean draw(GuiGraphicsExtractor graphics, Player player, int heartY,
                               int rows, int rowSpacing, int left) {
        var icon = sprite;
        if (icon == null || !Companion.negotiated()
                || !LivingEntity.canGlideUsing(player.getItemBySlot(EquipmentSlot.CHEST), EquipmentSlot.CHEST)) {
            return false;
        }
        int armor = player.getArmorValue();
        int y = heartY - (rows - 1) * rowSpacing - 10;
        int x = armor >= 20 ? left - 8 : left;
        graphics.blit(RenderPipelines.GUI_TEXTURED, icon.texture(), x, y, icon.u(), icon.v(),
                ICON_SIZE, ICON_SIZE, icon.width(), icon.height());
        if (armor == 0 || armor >= 20) return false;

        // Leave the first slot for the elytra and draw the nine remaining armor slots.
        for (int slot = 0; slot < 9; slot++) {
            int half = 2 * slot + 1;
            Identifier sprite = half < armor ? FULL : half == armor ? HALF : EMPTY;
            graphics.blitSprite(RenderPipelines.GUI_TEXTURED, sprite, left + 8 * (slot + 1), y, 9, 9);
        }
        return true;
    }
}
