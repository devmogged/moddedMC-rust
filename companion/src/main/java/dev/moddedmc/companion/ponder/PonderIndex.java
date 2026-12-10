package dev.moddedmc.companion.ponder;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.platform.InputConstants;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.render.pip.PictureInPictureRenderer;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.resources.language.I18n;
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
import java.util.Comparator;
import java.util.HashMap;
import java.util.LinkedHashMap;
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
    record Group(Identifier id, String title, int order) {}
    record Navigation(List<Identifier> tags, Group group) {}
    record Entry(Identifier item, Group group) {}
    private static Map<Identifier, Navigation> navigation = Map.of();
    private static Map<Identifier, String> names = Map.of();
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

    static List<Identifier> tags(Identifier scene) {
        Navigation nav = navigation.get(scene);
        return nav == null ? List.of() : nav.tags();
    }

    static String tagKey(Identifier tag) {
        return tag.getNamespace() + ".ponder.tag." + tag.getPath();
    }

    static Component itemLabel(Identifier item) {
        String suffix = item.getNamespace() + "." + item.getPath().replace('/', '.');
        String itemKey = "item." + suffix;
        String blockKey = "block." + suffix;
        if (!I18n.get(itemKey).equals(itemKey)) return Component.translatable(itemKey);
        if (!I18n.get(blockKey).equals(blockKey)) return Component.translatable(blockKey);
        return Component.literal(names.getOrDefault(item, item.toString()));
    }

    /** Only indexed items can be opened; an item can be in more than one tag. */
    static List<Entry> entries(Identifier tag) {
        Map<Identifier, Entry> found = new LinkedHashMap<>();
        for (var item : scenes.entrySet()) {
            for (Identifier scene : item.getValue()) {
                Navigation nav = navigation.get(scene);
                if (nav != null && nav.tags().contains(tag)) {
                    found.putIfAbsent(item.getKey(), new Entry(item.getKey(), nav.group()));
                }
            }
        }
        return found.values().stream().sorted(Comparator
                .comparingInt((Entry e) -> e.group() == null ? 0 : e.group().order())
                .thenComparing(e -> e.item().toString())).toList();
    }

    static void open(Minecraft minecraft, Screen parent, ItemStack item, Identifier model) {
        var loaded = new ArrayList<PonderScene>();
        List<Identifier> ids = model == null ? scenesFor(item) : scenes.getOrDefault(model, List.of());
        for (Identifier id : ids) {
            PonderScene scene = PonderScene.load(minecraft.getResourceManager(), id);
            if (scene != null) loaded.add(scene);
        }
        if (!loaded.isEmpty()) minecraft.gui.setScreen(new PonderScreen(parent, item, loaded));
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
        open(minecraft, minecraft.gui.screen(), hovered.copy(), null);
    }

    private static void reload(ResourceManager resources) {
        Map<Identifier, List<Identifier>> next = new HashMap<>();
        Map<Identifier, Navigation> nextNavigation = new HashMap<>();
        Map<Identifier, String> nextNames = new HashMap<>();
        resources.getResource(INDEX).ifPresent(resource -> {
            try (var reader = resource.openAsReader()) {
                JsonObject root = JsonParser.parseReader(reader).getAsJsonObject();
                JsonObject items = root.getAsJsonObject("items");
                for (var entry : items.entrySet()) {
                    List<Identifier> ids = new ArrayList<>();
                    for (var id : entry.getValue().getAsJsonArray()) ids.add(Identifier.parse(id.getAsString()));
                    next.put(Identifier.parse(entry.getKey()), List.copyOf(ids));
                }
                if (root.get("names") instanceof JsonObject labels) {
                    for (var entry : labels.entrySet()) {
                        nextNames.put(Identifier.parse(entry.getKey()), entry.getValue().getAsString());
                    }
                }
                if (root.get("navigation") instanceof JsonObject metadata) {
                    for (var entry : metadata.entrySet()) {
                        var data = entry.getValue().getAsJsonObject();
                        List<Identifier> tags = new ArrayList<>();
                        for (var tag : data.getAsJsonArray("tags")) tags.add(Identifier.parse(tag.getAsString()));
                        Group group = null;
                        if (data.get("group") instanceof JsonObject g) {
                            group = new Group(Identifier.parse(g.get("id").getAsString()),
                                    g.get("title").getAsString(), PonderScene.integer(g, "order", 0));
                        }
                        nextNavigation.put(Identifier.parse(entry.getKey()), new Navigation(List.copyOf(tags), group));
                    }
                }
            } catch (Exception e) {
                LOG.warn("Invalid Ponder index {}", INDEX, e);
            }
        });
        scenes = Map.copyOf(next);
        navigation = Map.copyOf(nextNavigation);
        names = Map.copyOf(nextNames);
    }
}
