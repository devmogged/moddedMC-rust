package dev.moddedmc.companion;

import java.util.HashMap;
import java.util.Map;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.util.Mth;
import net.minecraft.util.RandomSource;
import net.minecraft.world.entity.player.Player;

/** Opt-in heart overlays supplied by the accepted resource pack for custom effects. */
public final class CustomEffectHeartOverlays {
    private static final String PREFIX = "textures/mob_effect/heart_overlay/";
    private static volatile Map<Identifier, Identifier> atlases = Map.of();

    private CustomEffectHeartOverlays() {}

    static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "custom_effect_heart_overlays"),
                (ResourceManagerReloadListener) CustomEffectHeartOverlays::reload);
    }

    private static void reload(ResourceManager resources) {
        var next = new HashMap<Identifier, Identifier>();
        for (var atlas : resources.listResources(PREFIX.substring(0, PREFIX.length() - 1),
                id -> id.getPath().endsWith(".png")).keySet()) {
            String path = atlas.getPath();
            if (!path.startsWith(PREFIX) || path.length() <= PREFIX.length() + 4) continue;
            var effect = Identifier.tryParse(atlas.getNamespace() + ":"
                    + path.substring(PREFIX.length(), path.length() - 4));
            if (effect != null) next.put(effect, atlas);
        }
        atlases = Map.copyOf(next);
    }

    public static void draw(GuiGraphicsExtractor graphics, Player player, int left, int top,
                            int rowHeight, int regenerationIndex, float maxHealth,
                            int health, int absorption, int guiTicks) {
        if (atlases.isEmpty() || !Companion.customEffectsNegotiated()
                || Minecraft.getInstance().player != player) return;
        Identifier atlas = null;
        // Sorted effect IDs make simultaneous overlays deterministic; draw one complete style.
        for (var effect : CustomEffects.active(player.level().getGameTime())) {
            atlas = atlases.get(effect.id());
            if (atlas != null) break;
        }
        if (atlas == null) return;

        int regularHearts = Mth.ceil(maxHealth / 2.0);
        int totalHearts = regularHearts + Mth.ceil(absorption / 2.0);
        int v = player.level().getLevelData().isHardcore() ? 9 : 0;
        // Reproduce the native HUD's descending order, jitter and regeneration offset.
        // Use its integer seed multiplication as well, including the overflow semantics.
        var random = health + absorption <= 4 ? RandomSource.create(guiTicks * 312871) : null;
        for (int i = totalHearts - 1; i >= 0; i--) {
            int x = left + (i % 10) * 8;
            int y = top - (i / 10) * rowHeight;
            if (random != null) y += random.nextInt(2);
            if (i < regularHearts && i == regenerationIndex) y -= 2;
            // The legacy hardcore container starts at row 27 of a 32px atlas.
            // Its missing rows are transparent, not wrapped from the full-heart row.
            int containerV = v + 18;
            graphics.blit(RenderPipelines.GUI_TEXTURED, atlas, x, y, 0, containerV,
                    9, Math.min(9, 32 - containerV), 32, 32);
            int halves = heartHalves(i, regularHearts, health, absorption);
            if (halves > 0) {
                graphics.blit(RenderPipelines.GUI_TEXTURED, atlas, x, y,
                        halves == 1 ? 9 : 0, v, 9, 9, 32, 32);
            }
        }
    }

    static int heartHalves(int index, int regularHearts, int health, int absorption) {
        return index < regularHearts
                ? Math.clamp(health - 2 * index, 0, 2)
                : Math.clamp(absorption - 2 * (index - regularHearts), 0, 2);
    }
}
