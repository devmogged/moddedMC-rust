package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.state.level.BlockOutlineRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.ItemOwner;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.slf4j.LoggerFactory;

/** Local presentation for an opt-in item with a three-coordinate custom-data anchor. */
public final class MeasurementTools {
    private static final String DIRECTORY = "/moddedmc/measurement_tools/";
    private static final int MAX_DESCRIPTOR_BYTES = 4096;
    private static final int DEFAULT_COLOR = 0x66000000;
    // A zero count limit retains the version 1 raw-distance model indices.
    record Tool(Identifier item, String anchorKey, int unsetY, int maxDistance, int countLimit, int highlightColor) {
        int reading(BlockPos anchor, BlockPos target) {
            if (countLimit == 0) return distance(anchor, target, maxDistance);
            return distance(anchor, target, countLimit - 1) + 1;
        }

        int modelIndex(int reading) {
            return countLimit == 0 ? reading : 1 + (reading - 1) % maxDistance;
        }

        String label(int reading) {
            int limit = countLimit == 0 ? maxDistance : countLimit;
            return reading == limit ? limit + "+" : Integer.toString(countLimit == 0 ? reading + 1 : reading);
        }

        Identifier variant(int distance) {
            return Identifier.fromNamespaceAndPath(item.getNamespace(),
                    "moddedmc/measurement/" + item.getPath() + "/" + distance);
        }
    }
    private record Measurement(Tool tool, Identifier dimension, BlockPos anchor, BlockPos target, int reading) {
        String label() {
            return tool.label(reading);
        }
    }
    private record Drawn(Measurement measurement, String label, Identifier model) {}
    private static Drawn drawn;
    private static Measurement outlined;
    private static Integer submittedColor;

    private MeasurementTools() {}

    static Map<Identifier, Tool> load(Path pack) {
        var tools = new HashMap<Identifier, Tool>();
        try (var zip = new ZipFile(pack.toFile())) {
            var entries = zip.entries();
            while (entries.hasMoreElements()) {
                var entry = entries.nextElement();
                String name = entry.getName();
                int split = name.indexOf(DIRECTORY);
                if (!name.startsWith("assets/") || split < 7 || !name.endsWith(".json")) continue;
                String namespace = name.substring(7, split);
                String path = name.substring(split + DIRECTORY.length(), name.length() - 5);
                var item = Identifier.tryParse(namespace + ":" + path);
                if (item == null || tools.size() >= 128) continue;
                try (var input = zip.getInputStream(entry)) {
                    byte[] bytes = input.readNBytes(MAX_DESCRIPTOR_BYTES + 1);
                    if (bytes.length > MAX_DESCRIPTOR_BYTES) continue;
                    Tool tool = parse(item, new String(bytes, StandardCharsets.UTF_8));
                    if (tool == null) continue;
                    boolean complete = true;
                    for (int i = tool.countLimit() == 0 ? 0 : 1; i <= tool.maxDistance(); i++) {
                        var variant = tool.variant(i);
                        if (zip.getEntry("assets/" + variant.getNamespace() + "/items/"
                                + variant.getPath() + ".json") == null) {
                            complete = false;
                            break;
                        }
                    }
                    if (complete) {
                        int color = rgba(ClientVisualPreferences.value(item.getNamespace(),
                                item.getPath() + ".highlightColor"), DEFAULT_COLOR);
                        int limit = tool.countLimit();
                        if (limit > 0) {
                            String value = ClientVisualPreferences.value(item.getNamespace(),
                                    item.getPath() + ".maxCountingRange");
                            limit = countingRange(value, limit);
                        }
                        tools.put(item, new Tool(item, tool.anchorKey(), tool.unsetY(), tool.maxDistance(), limit, color));
                    }
                }
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read measurement tools", error);
            return Map.of();
        }
        return Map.copyOf(tools);
    }

    static int countingRange(String value, int fallback) {
        if (value == null) return fallback;
        try {
            int count = Integer.parseInt(value.trim());
            return count > 0 ? count : fallback;
        } catch (NumberFormatException invalid) {
            return fallback;
        }
    }

    static Tool parse(Identifier item, String json) {
        try {
            var root = JsonParser.parseString(json).getAsJsonObject();
            int max = root.get("max_distance").getAsBigDecimal().intValueExact();
            int unset = root.get("unset_y").getAsBigDecimal().intValueExact();
            String key = root.get("anchor_key").getAsString();
            var anchor = Identifier.tryParse(key);
            int version = root.get("version").getAsBigDecimal().intValueExact();
            if ((version != 1 && version != 2) || max < 1 || max > 128
                    || anchor == null || !anchor.getNamespace().equals(item.getNamespace())) return null;
            return new Tool(item, key, unset, max, version == 2 ? max : 0, DEFAULT_COLOR);
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    static int distance(BlockPos anchor, BlockPos target, int max) {
        long raw = Math.abs((long)anchor.getX() - target.getX())
                + Math.abs((long)anchor.getY() - target.getY())
                + Math.abs((long)anchor.getZ() - target.getZ());
        return (int)Math.min(max, raw);
    }

    private static Tool tool(ItemStack stack) {
        return stack.isEmpty() ? null : Companion.measurementTool(stack.get(DataComponents.ITEM_MODEL));
    }

    private static Measurement measure(Minecraft client, ItemStack stack, Tool tool) {
        if (tool == null || client.player == null || client.level == null
                || !client.player.isAlive() || client.player.isSpectator()
                || !(client.hitResult instanceof BlockHitResult hit)
                || hit.getType() != HitResult.Type.BLOCK) return null;
        BlockPos target = hit.getBlockPos();
        if (!client.level.hasChunkAt(target) || client.level.getBlockState(target).isAir()) return null;
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        if (custom == null) return null;
        int[] coordinates = custom.copyTag().getIntArray(tool.anchorKey()).orElse(null);
        if (coordinates == null || coordinates.length != 3 || coordinates[1] == tool.unsetY()) return null;
        BlockPos anchor = new BlockPos(coordinates[0], coordinates[1], coordinates[2]);
        return new Measurement(tool, client.level.dimension().identifier(), anchor, target,
                tool.reading(anchor, target));
    }

    private static ItemStack held(Minecraft client) {
        if (client.player == null) return ItemStack.EMPTY;
        var main = client.player.getMainHandItem();
        return tool(main) != null ? main : client.player.getOffhandItem();
    }

    private static Measurement active(Minecraft client) {
        ItemStack stack = held(client);
        return measure(client, stack, tool(stack));
    }

    /** Resolve a different model only for the local player's render, never mutate the stack. */
    public static ItemStack renderStack(ItemStack stack, ItemOwner owner) {
        var client = Minecraft.getInstance();
        if (client.player == null || owner != client.player) return stack;
        var measurement = measure(client, stack, tool(stack));
        return measurement == null ? stack : variantStack(stack, measurement);
    }

    private static ItemStack variantStack(ItemStack stack, Measurement measurement) {
        ItemStack copy = stack.copy();
        Tool tool = measurement.tool();
        copy.set(DataComponents.ITEM_MODEL, tool.variant(tool.modelIndex(measurement.reading())));
        return copy;
    }

    public static void drawHud(GuiGraphicsExtractor graphics) {
        drawn = null;
        var client = Minecraft.getInstance();
        if (client.gui.screen() != null || client.gui.hud.isHidden()
                || !client.options.getCameraType().isFirstPerson()) return;
        ItemStack stack = held(client);
        var measurement = measure(client, stack, tool(stack));
        if (measurement == null) return;
        int x = graphics.guiWidth() / 2 + 10, y = graphics.guiHeight() / 2 - 7;
        ItemStack icon = variantStack(stack, measurement);
        graphics.item(icon, x, y);
        graphics.text(client.font, measurement.label(), x + 17, y + 5, 0xffffffff, true);
        drawn = new Drawn(measurement, measurement.label(), icon.get(DataComponents.ITEM_MODEL));
    }

    /** Joined X, Y, Z cuboids, in coordinates relative to the anchor. */
    static VoxelShape path(BlockPos anchor, BlockPos target) {
        double dx = (double)target.getX() - anchor.getX();
        double dy = (double)target.getY() - anchor.getY();
        double dz = (double)target.getZ() - anchor.getZ();
        var start = new AABB(0, 0, 0, 1, 1, 1);
        VoxelShape shape = Shapes.create(start.expandTowards(dx, 0, 0));
        if (dy != 0) shape = Shapes.or(shape, Shapes.create(start.move(dx, 0, 0).expandTowards(0, dy, 0)));
        if (dz != 0) shape = Shapes.or(shape, Shapes.create(start.move(dx, dy, 0).expandTowards(0, 0, dz)));
        return shape;
    }

    public static BlockOutlineRenderState outline(BlockOutlineRenderState original) {
        outlined = null;
        submittedColor = null;
        if (original == null) return null;
        var measurement = active(Minecraft.getInstance());
        if (measurement == null || !measurement.target().equals(original.pos())) return original;
        outlined = measurement;
        return new BlockOutlineRenderState(measurement.anchor(), original.isTranslucent(),
                false, path(measurement.anchor(), measurement.target()));
    }

    /** Override only the measurement outline's actual submitted vertex color. */
    public static int outlineColor(int vanilla) {
        if (outlined == null) return vanilla;
        submittedColor = outlined.tool().highlightColor();
        return submittedColor;
    }

    static int rgba(String value, int fallback) {
        if (value == null) return fallback;
        String[] parts = value.split(",", -1);
        if (parts.length != 4) return fallback;
        int[] channels = new int[4];
        try {
            for (int i = 0; i < channels.length; i++) {
                double component = Double.parseDouble(parts[i].trim());
                if (!Double.isFinite(component) || component < 0 || component > 1) return fallback;
                channels[i] = (int)Math.round(component * 255);
            }
        } catch (NumberFormatException invalid) {
            return fallback;
        }
        return channels[3] << 24 | channels[0] << 16 | channels[1] << 8 | channels[2];
    }

    /** Observations of the actual HUD and outline extraction for the real-client harness. */
    public static Map<String, Object> observation() {
        var current = active(Minecraft.getInstance());
        if (current == null) return Map.of("label", "", "model", "", "outline", false);
        boolean hud = drawn != null && drawn.measurement().equals(current);
        boolean outline = current.equals(outlined) && submittedColor != null;
        return Map.of("label", hud ? drawn.label() : "", "model", hud ? drawn.model().toString() : "",
                "outline", outline, "outline_argb", outline ? Integer.toUnsignedLong(submittedColor) : 0L);
    }

    static void clear() {
        drawn = null;
        outlined = null;
        submittedColor = null;
    }
}
