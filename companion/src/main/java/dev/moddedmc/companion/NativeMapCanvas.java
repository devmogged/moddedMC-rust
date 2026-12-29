package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Optional;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.MapRenderState;
import net.minecraft.client.renderer.texture.ExternalTextureProvider;
import net.minecraft.client.renderer.texture.TextureManager;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;
import net.minecraft.world.level.saveddata.maps.MapId;

/** Draws a stack's bounded canvas through the ordinary player and item frame map poses. */
public final class NativeMapCanvas {
    public static final MapId CANVAS_ID = new MapId(-1);
    private static final String KEY = "moddedmc:map_canvas";
    private static final int SIDE = 128;
    private static final int MAX_CACHED = 32;
    private static final int MAX_UPLOADS_PER_TICK = 4;
    private static final int MAX_LABELS = 32;
    private static final int MAX_PALETTE_TEXTURES = 32;
    private static final int MAX_PNG_BYTES = 64 * 1024;
    private static final IdentityHashMap<CustomData, Identifier> HELD_TEXTURES = new IdentityHashMap<>();
    private static final IdentityHashMap<CustomData, Identifier> FRAMED_TEXTURES = new IdentityHashMap<>();
    private static final LinkedHashMap<Identifier, Canvas> BY_TEXTURE = new LinkedHashMap<>(32, 0.75f, true);
    private static final ArrayDeque<Identifier> RETIRED = new ArrayDeque<>();
    // The texture manager does not own externally provided textures.
    private static final HashMap<Identifier, TextureResources> UPLOADED = new HashMap<>();
    private static int serial;
    private static int uploads;

    private record Label(int x, int y, float rotation, Component text) {}
    record Marker(int centerX, int centerZ, float scale, float yawOffset, Identifier dimension, Identifier texture) {}
    private record Canvas(CustomData data, boolean frame, List<Label> labels, int labelColor, int labelOutline, Marker marker) {}
    private record Tile(int width, int height, int[] pixels) {
        int color(int x, int y) {
            return pixels[x % width + y % height * width];
        }
    }

    private NativeMapCanvas() {}

    public static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "map_canvas"),
                (ResourceManagerReloadListener) resources -> invalidate());
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            releaseRetired(client.getTextureManager());
            uploads = 0;
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> {
            invalidate();
            releaseRetired(client.getTextureManager());
        });
    }

    private static void releaseRetired(TextureManager textures) {
        while (!RETIRED.isEmpty()) {
            var id = RETIRED.removeFirst();
            textures.release(id);
            UPLOADED.remove(id).close();
        }
    }

    private static void invalidate() {
        RETIRED.addAll(BY_TEXTURE.keySet());
        HELD_TEXTURES.clear();
        FRAMED_TEXTURES.clear();
        BY_TEXTURE.clear();
        uploads = 0;
    }

    public static boolean install(ItemStack stack, MapRenderState state, boolean frame) {
        if (!CANVAS_ID.equals(stack.get(DataComponents.MAP_ID))) return false;
        var data = stack.get(DataComponents.CUSTOM_DATA);
        if (data == null) return false;
        Identifier texture = (frame ? FRAMED_TEXTURES : HELD_TEXTURES).get(data);
        if (texture == null) {
            if (uploads >= MAX_UPLOADS_PER_TICK) return false;
            uploads++;
            texture = upload(data, frame);
            if (texture == null) return false;
        }
        state.texture = texture;
        state.decorations.clear();
        return true;
    }

    // Pure admission of the existing stack canvas before any texture work.
    record Raster(CompoundTag root, int[] colors, byte[] indices) {}

    static Raster readRaster(CompoundTag data) {
        var root = data.getCompound(KEY).orElse(null);
        if (root == null || root.getDoubleOr("version", 0.0) != 1.0) return null;
        var colors = root.getIntArray("palette").orElse(null);
        var indices = root.getByteArray("indices").orElse(null);
        if (colors == null || colors.length == 0 || colors.length > 256
                || indices == null || indices.length != SIDE * SIDE) return null;
        for (byte index : indices) {
            if (Byte.toUnsignedInt(index) >= colors.length) return null;
        }
        return new Raster(root, colors, indices);
    }

    private static Identifier upload(CustomData data, boolean frame) {
        var raster = readRaster(data.copyTag());
        if (raster == null) return null;
        var root = raster.root();
        var colors = raster.colors();
        var indices = raster.indices();
        var client = Minecraft.getInstance();
        var resources = client.getResourceManager();
        var tiles = tiles(root, colors.length, resources);
        boolean fade = !frame && root.getBooleanOr("hand_fade", false);
        var image = new NativeImage(SIDE, SIDE, false);
        for (int i = 0; i < indices.length; i++) {
            int x = i % SIDE;
            int y = i / SIDE;
            int colorIndex = Byte.toUnsignedInt(indices[i]);
            Tile tile = tiles[colorIndex];
            int color = tile == null ? colors[colorIndex] : tile.color(x, y) | 0xFF000000;
            image.setPixel(x, y, fade ? fadeEdge(color, x, y) : color);
        }
        var id = Identifier.fromNamespaceAndPath("moddedmc", "map_canvas/" + Integer.toUnsignedString(serial++));
        TextureResources texture;
        try (image) {
            texture = TextureResources.from2dImage(id::toString, image);
        }
        client.getTextureManager().registerProvider(id, new ExternalTextureProvider(texture));
        UPLOADED.put(id, texture);
        if (BY_TEXTURE.size() == MAX_CACHED) {
            var removed = BY_TEXTURE.pollFirstEntry();
            Canvas canvas = removed.getValue();
            (canvas.frame() ? FRAMED_TEXTURES : HELD_TEXTURES).remove(canvas.data());
            RETIRED.addLast(removed.getKey());
        }
        (frame ? FRAMED_TEXTURES : HELD_TEXTURES).put(data, id);
        var marker = root.getCompound("marker").map(NativeMapCanvas::marker).orElse(null);
        if (marker != null && resources.getResource(marker.texture()).isEmpty()) marker = null;
        BY_TEXTURE.put(id, new Canvas(data, frame, labels(root), root.getIntOr("label_color", 0xFF2E2930),
                root.getIntOr("label_outline", 0), marker));
        return id;
    }

    static int fadeEdge(int color, int x, int y) {
        int dx = x - SIDE / 2;
        int dy = y - SIDE / 2;
        int alpha = (color >>> 24) * (255 - 255 * (dx * dx + dy * dy) / (SIDE * SIDE)) / 255;
        return (color & 0xFFFFFF) | (alpha << 24);
    }

    private static Tile[] tiles(CompoundTag root, int count, ResourceManager resources) {
        var result = new Tile[count];
        var ids = root.getListOrEmpty("textures");
        if (ids.size() != count) return result;
        var loaded = new HashMap<Identifier, Optional<Tile>>();
        for (int i = 0; i < count; i++) {
            var id = pngResource(ids.getStringOr(i, ""));
            if (id == null || loaded.size() >= MAX_PALETTE_TEXTURES && !loaded.containsKey(id)) continue;
            result[i] = loaded.computeIfAbsent(id, key -> readTile(resources, key)).orElse(null);
        }
        return result;
    }

    private static Identifier pngResource(String name) {
        if (name.length() > 256) return null;
        var id = Identifier.tryParse(name);
        return id != null && id.getPath().startsWith("textures/") && id.getPath().endsWith(".png") ? id : null;
    }

    private static Optional<Tile> readTile(ResourceManager resources, Identifier id) {
        var resource = resources.getResource(id);
        if (resource.isEmpty()) return Optional.empty();
        try (var input = resource.get().open()) {
            byte[] bytes = input.readNBytes(MAX_PNG_BYTES + 1);
            if (bytes.length < 24 || bytes.length > MAX_PNG_BYTES) return Optional.empty();
            var header = ByteBuffer.wrap(bytes);
            if (header.getLong() != 0x89504e470d0a1a0aL || header.getInt() != 13 || header.getInt() != 0x49484452) {
                return Optional.empty();
            }
            int width = header.getInt();
            int height = header.getInt();
            if (width <= 0 || width > SIDE || height <= 0 || height > SIDE) return Optional.empty();
            try (var image = NativeImage.read(bytes)) {
                if (image.getWidth() != width || image.getHeight() != height) return Optional.empty();
                var pixels = new int[width * height];
                for (int y = 0; y < height; y++) {
                    for (int x = 0; x < width; x++) {
                        pixels[x + y * width] = image.getPixel(x, y);
                    }
                }
                return Optional.of(new Tile(width, height, pixels));
            }
        } catch (IOException e) {
            return Optional.empty();
        }
    }

    private static List<Label> labels(CompoundTag root) {
        var list = root.getListOrEmpty("labels");
        if (list.size() > MAX_LABELS) return List.of();
        var labels = new ArrayList<Label>(list.size());
        for (int i = 0; i < list.size(); i++) {
            var tag = list.getCompound(i).orElse(null);
            if (tag == null) continue;
            int x = tag.getIntOr("x", -1);
            int y = tag.getIntOr("y", -1);
            var translation = tag.getStringOr("translation", "");
            float rotation = tag.getFloatOr("rotation", 0);
            if (x >= 0 && x < SIDE && y >= 0 && y < SIDE && Float.isFinite(rotation)
                    && !translation.isEmpty() && translation.length() <= 128) {
                labels.add(new Label(x, y, rotation % 360, Component.translatable(translation)));
            }
        }
        return List.copyOf(labels);
    }

    // Marker centers are required signed coordinates, not optional defaults.
    // Keep mathematically exact numeric encodings without truncation or wrapping.
    static Marker marker(CompoundTag tag) {
        var dimension = Identifier.tryParse(tag.getStringOr("dimension", ""));
        var texture = pngResource(tag.getStringOr("texture", ""));
        float scale = tag.getFloatOr("blocks_per_pixel", 0);
        float yawOffset = tag.getFloatOr("yaw_offset", 0);
        double centerX = tag.getDoubleOr("center_x", Double.NaN);
        double centerZ = tag.getDoubleOr("center_z", Double.NaN);
        if (dimension == null || texture == null || !Float.isFinite(yawOffset)
                || !Float.isFinite(scale) || scale < 0.25f || scale > 4096
                || !validCenter(centerX) || !validCenter(centerZ)) {
            return null;
        }
        return new Marker((int) centerX, (int) centerZ, scale, yawOffset % 360, dimension, texture);
    }

    private static boolean validCenter(double coordinate) {
        return coordinate >= Integer.MIN_VALUE && coordinate <= Integer.MAX_VALUE
                && coordinate == Math.rint(coordinate);
    }

    public static void submit(MapRenderState state, PoseStack pose, SubmitNodeCollector collector, boolean frame, int light) {
        var canvas = BY_TEXTURE.get(state.texture);
        if (canvas == null) return;
        var client = Minecraft.getInstance();
        var font = client.font;
        for (var label : canvas.labels()) {
            float width = Math.max(1, font.width(label.text()));
            float distance = (float) Math.hypot(label.x() - SIDE / 2, label.y() - SIDE / 2);
            float taper = Math.clamp(1 - distance / SIDE, 0.5f, 1.0f);
            float margin = Math.min(label.x(), SIDE - label.x());
            float size = Math.min(taper, Math.min(100 * taper, margin * 2) / width);
            if (size <= 0) continue;
            pose.pushPose();
            pose.translate(label.x(), label.y(), -0.025);
            pose.rotateDegrees(Axis.ZP, label.rotation());
            pose.scale(size, size, 1);
            collector.submitText(pose, -width / 2, 0, label.text().getVisualOrderText(),
                    false, Font.DisplayMode.NORMAL, light, canvas.labelColor(), 0, canvas.labelOutline());
            pose.popPose();
        }
        var marker = canvas.marker();
        var player = client.player;
        if (frame || marker == null || player == null || !marker.dimension().equals(player.level().dimension().identifier())) {
            return;
        }
        var x = Math.clamp(64 + (player.getX() - marker.centerX()) / marker.scale(), 0, SIDE);
        var y = Math.clamp(64 + (player.getZ() - marker.centerZ()) / marker.scale(), 0, SIDE);
        pose.pushPose();
        pose.translate(x, y, -0.05);
        pose.rotateDegrees(Axis.ZP, player.getYRot() + marker.yawOffset());
        collector.submitCustomGeometry(pose, RenderTypes.text(marker.texture()), (p, vertices) -> {
            var mat = p.pose();
            vertices.addVertex(mat, -4, 4, 0).setColor(-1).setUv(0, 1).setLight(light);
            vertices.addVertex(mat, 4, 4, 0).setColor(-1).setUv(1, 1).setLight(light);
            vertices.addVertex(mat, 4, -4, 0).setColor(-1).setUv(1, 0).setLight(light);
            vertices.addVertex(mat, -4, -4, 0).setColor(-1).setUv(0, 0).setLight(light);
        });
        pose.popPose();
    }
}
