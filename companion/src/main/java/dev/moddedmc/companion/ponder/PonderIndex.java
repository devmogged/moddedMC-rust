package dev.moddedmc.companion.ponder;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.platform.InputConstants;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.render.pip.PictureInPictureRenderer;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.item.ItemStack;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** Items with Ponder scenes in the server pack, and the hold-to-open tooltip entry point. */
public final class PonderIndex {
    static final Logger LOG = LoggerFactory.getLogger("moddedmc");
    private static final Identifier INDEX = Identifier.fromNamespaceAndPath("moddedmc", "moddedmc/ponder_index.json");
    /** Ponder's hold time before the player opens. */
    private static final int HOLD_TICKS = 14;
    /** How long a drawn tooltip counts as hovered; tooltips redraw every frame while the cursor stays. */
    private static final int HOVER_TICKS = 5;

    private static Map<Identifier, List<Identifier>> scenes = Map.of();
    private static ItemStack hovered = ItemStack.EMPTY;
    private static long hoveredAt = Long.MIN_VALUE;
    private static long ticks;
    private static int held;

    private PonderIndex() {}

    public static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "ponder"),
                (ResourceManagerReloadListener) PonderIndex::reload);
        ClientTickEvents.END_CLIENT_TICK.register(PonderIndex::tick);
    }

    /** Vanilla's picture-in-picture renderers plus the Ponder scene renderer. */
    public static List<PictureInPictureRenderer<?>> renderers(List<PictureInPictureRenderer<?>> vanilla) {
        List<PictureInPictureRenderer<?>> all = new ArrayList<>(vanilla);
        all.add(new PonderRenderer());
        return List.copyOf(all);
    }

    /** The tooltip with the hold-to-Ponder line, or null when the item has no scenes. */
    public static List<Component> tooltip(ItemStack stack, List<Component> lines) {
        if (scenesFor(stack).isEmpty()) return null;
        hovered = stack;
        hoveredAt = ticks;
        List<Component> withHint = new ArrayList<>(lines);
        withHint.add(hint());
        return withHint;
    }

    static List<Identifier> scenesFor(ItemStack stack) {
        if (stack.isEmpty() || scenes.isEmpty()) return List.of();
        Identifier model = stack.get(DataComponents.ITEM_MODEL);
        List<Identifier> found = model == null ? null : scenes.get(model);
        if (found == null) found = scenes.get(BuiltInRegistries.ITEM.getKey(stack.getItem()));
        return found == null ? List.of() : found;
    }

    private static Component hint() {
        if (held <= 0) {
            return Component.literal("Hold [W] to Ponder").withStyle(ChatFormatting.DARK_GRAY);
        }
        int filled = Math.min(12, held * 12 / HOLD_TICKS);
        return Component.literal("Pondering ").withStyle(ChatFormatting.GRAY)
                .append(Component.literal("|".repeat(filled)).withStyle(ChatFormatting.WHITE))
                .append(Component.literal("|".repeat(12 - filled)).withStyle(ChatFormatting.DARK_GRAY));
    }

    private static void tick(Minecraft minecraft) {
        ticks++;
        boolean hovering = minecraft.gui.screen() != null && ticks - hoveredAt <= HOVER_TICKS && !hovered.isEmpty();
        boolean pressing = hovering && InputConstants.isKeyDown(InputConstants.KEY_W);
        if (!pressing) {
            held = 0;
            return;
        }
        if (++held < HOLD_TICKS) return;
        held = 0;
        List<PonderScene> loaded = new ArrayList<>();
        for (Identifier id : scenesFor(hovered)) {
            PonderScene scene = PonderScene.load(minecraft.getResourceManager(), id);
            if (scene != null) loaded.add(scene);
        }
        if (!loaded.isEmpty()) minecraft.gui.setScreen(new PonderScreen(minecraft.gui.screen(), hovered.copy(), loaded));
    }

    private static void reload(ResourceManager resources) {
        Map<Identifier, List<Identifier>> next = new HashMap<>();
        resources.getResource(INDEX).ifPresent(resource -> {
            try (var reader = resource.openAsReader()) {
                JsonObject items = JsonParser.parseReader(reader).getAsJsonObject().getAsJsonObject("items");
                for (var entry : items.entrySet()) {
                    List<Identifier> ids = new ArrayList<>();
                    for (var id : entry.getValue().getAsJsonArray()) ids.add(Identifier.parse(id.getAsString()));
                    next.put(Identifier.parse(entry.getKey()), List.copyOf(ids));
                }
            } catch (Exception e) {
                LOG.warn("Invalid Ponder index {}", INDEX, e);
            }
        });
        scenes = Map.copyOf(next);
    }
}
