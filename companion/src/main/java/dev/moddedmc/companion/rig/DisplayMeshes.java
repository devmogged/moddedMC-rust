package dev.moddedmc.companion.rig;

import com.mojang.math.Axis;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.ConcurrentHashMap;
import dev.moddedmc.companion.Companion;
import dev.moddedmc.companion.mixin.ItemRenderStateAccessor;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.special.SpecialModelRenderer;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.BlockPos;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.item.ItemStack;
import org.joml.Vector3f;
import org.joml.Vector3fc;
import org.slf4j.LoggerFactory;
import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.CameraRenderState;

/** Resource-pack meshes rendered in the existing item display's local transform. */
public final class DisplayMeshes {
    private static final String PREFIX = "moddedmc/meshes/";
    private static final int MAX_BYTES = 2 * 1024 * 1024;
    private static final int MAX_QUADS = 8192;
    private static volatile Map<Identifier, List<Layer>> definitions = Map.of();
    private static volatile Map<Identifier, ItemGeometry> itemDefinitions = Map.of();
    private static final Map<Identifier, RenderType> additiveTypes = new ConcurrentHashMap<>();

    private DisplayMeshes() {}

    record Vertex(float x, float y, float z, float u, float v) {}
    record Quad(List<Vertex> vertices, float nx, float ny, float nz) {}
    record Rotation(Axis axis, float x, float y, float z, float degreesPerTick) {
        float angle(double age) {
            return (float) ((age * degreesPerTick) % 360);
        }
    }
    record Scroll(float u, float v) {
        float offsetU(double age) { return offset(u, age); }
        float offsetV(double age) { return offset(v, age); }
        private static float offset(float rate, double age) {
            double value = rate * age;
            return (float) (value - Math.floor(value));
        }
    }

    /** Move a tile-sized UV window inside a repeating sheet, synchronized to world time. */
    record Sheet(float scaleU, float scaleV, Scroll scroll, double time) {
        static Sheet read(CompoundTag tag, double time) {
            float scale = tag.getFloatOr("scale", 1);
            float u = tag.getFloatOr("u", 0);
            float v = tag.getFloatOr("v", 0);
            float scaleV = tag.getFloatOr("scale_v", scale);
            if (!(scale > 0 && scale <= 1 && scaleV > 0 && scaleV <= 1
                    && Math.abs(u) <= 1 && Math.abs(v) <= 1)) return null;
            var clock = tag.getCompound("phase_clock").orElse(null);
            if (clock != null) {
                float span = clock.getFloatOr("span", 0);
                float phase = clock.getFloatOr("phase", Float.NaN);
                float step = clock.getFloatOr("step", Float.NaN);
                long tick = clock.getLongOr("tick", -1);
                if (!(span > 0 && span <= 65536 && Math.abs(phase) <= span
                        && Math.abs(step) <= 65536 && tick >= 0)) return null;
                // Preserve the driver's signed remainder, including a direction change.
                time = (phase + (time - tick) * step) % span;
            }
            return new Sheet(scale, scaleV, new Scroll(u, v), time);
        }
    }

    enum Blend {
        CUTOUT, TRANSLUCENT, ADDITIVE;

        static Blend parse(JsonObject layer) {
            if (!layer.has("blend")) return CUTOUT;
            return switch (layer.get("blend").getAsString()) {
                case "cutout" -> CUTOUT;
                case "translucent" -> TRANSLUCENT;
                case "additive" -> ADDITIVE;
                default -> throw new IllegalArgumentException("mesh blend");
            };
        }

        String id() {
            return name().toLowerCase(java.util.Locale.ROOT);
        }
    }
    record Layer(Identifier texture, boolean fullBright, List<Quad> quads, Rotation rotation, Scroll scroll,
                 Blend blend) {
        RenderType renderType() {
            return switch (blend) {
                case CUTOUT -> RenderTypes.entityCutout(texture);
                case TRANSLUCENT -> fullBright ? RenderTypes.entityTranslucentEmissive(texture)
                        : RenderTypes.entityTranslucent(texture);
                case ADDITIVE -> additiveTypes.computeIfAbsent(texture, id -> RenderTypes.energySwirl(id, 0, 0));
            };
        }
    }

    public static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "meshes"),
                (ResourceManagerReloadListener) DisplayMeshes::reload);
    }

    private static void reload(ResourceManager manager) {
        var next = new HashMap<Identifier, List<Layer>>();
        for (var entry : manager.listResources("moddedmc/meshes",
                id -> id.getPath().endsWith(".json")).entrySet()) {
            var id = entry.getKey();
            try (var stream = entry.getValue().open()) {
                var bytes = stream.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IllegalArgumentException("mesh size");
                var layers = parse(JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject());
                if (layers.stream().allMatch(layer -> manager.getResource(layer.texture()).isPresent())) {
                    next.put(Identifier.fromNamespaceAndPath(id.getNamespace(),
                            id.getPath().substring(PREFIX.length(), id.getPath().length() - 5)), layers);
                }
            } catch (Exception error) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid display mesh {}", id, error);
            }
        }
        definitions = Map.copyOf(next);
        itemDefinitions = inventoryMeshes(manager, next);
        additiveTypes.clear();
    }

    private static Map<Identifier, ItemGeometry> inventoryMeshes(
            ResourceManager manager, Map<Identifier, List<Layer>> meshes) {
        var items = new HashMap<Identifier, ItemGeometry>();
        String partPrefix = "moddedmc/parts/";
        for (var entry : meshes.entrySet()) {
            var id = entry.getKey();
            if (!id.getPath().startsWith(partPrefix)
                    || entry.getValue().stream().anyMatch(layer -> layer.rotation() != null || layer.scroll() != null))
                continue;
            String namespace = id.getNamespace();
            String itemPath = id.getPath().substring(partPrefix.length());
            String fallbackPath = "block/moddedmc/mesh_item/" + itemPath;
            var fallback = Identifier.fromNamespaceAndPath(namespace, "models/" + fallbackPath + ".json");
            if (manager.getResource(fallback).isEmpty()) continue;
            var itemFile = Identifier.fromNamespaceAndPath(namespace, "items/" + itemPath + ".json");
            var resource = manager.getResource(itemFile);
            if (resource.isEmpty()) continue;
            try (var stream = resource.orElseThrow().open()) {
                var bytes = stream.readNBytes(4097);
                if (bytes.length > 4096) continue;
                var item = Identifier.fromNamespaceAndPath(namespace, itemPath);
                var json = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                if (meshItemModel(json, namespace + ":" + fallbackPath)) {
                    items.put(item, new ItemGeometry(id, entry.getValue(), itemBounds(entry.getValue())));
                }
            } catch (Exception error) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid mesh item model {}", itemFile, error);
            }
        }
        return Map.copyOf(items);
    }

    static boolean meshItemModel(JsonObject root, String fallback) {
        if (root.size() != 1 || !(root.get("model") instanceof JsonObject model) || model.size() != 2)
            return false;
        return new com.google.gson.JsonPrimitive("minecraft:model").equals(model.get("type"))
                && new com.google.gson.JsonPrimitive(fallback).equals(model.get("model"));
    }

    static Vector3fc[] itemBounds(List<Layer> layers) {
        var min = new Vector3f(Float.POSITIVE_INFINITY);
        var max = new Vector3f(Float.NEGATIVE_INFINITY);
        for (var layer : layers) {
            for (var quad : layer.quads()) {
                for (var vertex : quad.vertices()) {
                    var pos = new Vector3f(vertex.x() - .5f, vertex.y() - .5f, vertex.z() - .5f);
                    min.min(pos);
                    max.max(pos);
                }
            }
        }
        var bounds = new Vector3fc[8];
        for (int i = 0; i < bounds.length; i++) {
            bounds[i] = new Vector3f((i & 1) == 0 ? min.x : max.x,
                    (i & 2) == 0 ? min.y : max.y, (i & 4) == 0 ? min.z : max.z);
        }
        return bounds;
    }

    record ItemGeometry(Identifier model, List<Layer> layers, Vector3fc[] bounds) {}

    /** Replace only an explicitly opted-in fallback layer; retain its vanilla context transform. */
    public static void decorateItem(ItemStackRenderState state, ItemStack stack) {
        if (!Companion.negotiated() || stack.hasFoil()) return;
        var id = stack.get(DataComponents.ITEM_MODEL);
        var geometry = id == null ? null : itemDefinitions.get(id);
        if (geometry == null) return;
        var access = (ItemRenderStateAccessor) state;
        if (access.moddedmc$layerCount() != 1) return;
        var layer = access.moddedmc$layers()[0];
        layer.setUsesBlockLight(true);
        layer.setExtents(geometry::bounds);
        layer.setupSpecialModel(MeshItemRenderer.INSTANCE, geometry);
        state.appendModelIdentityElement(geometry);
    }

    private enum MeshItemRenderer implements SpecialModelRenderer<ItemGeometry> {
        INSTANCE;

        @Override
        public ItemGeometry extractArgument(ItemStack stack) {
            var id = stack.get(DataComponents.ITEM_MODEL);
            return id == null ? null : itemDefinitions.get(id);
        }

        @Override
        public void getExtents(java.util.function.Consumer<Vector3fc> output) {
            // Actual item-layer extents are provided with the resolved geometry.
        }

        @Override
        public void submit(ItemGeometry geometry, PoseStack pose, SubmitNodeCollector collector,
                           int light, int overlay, boolean foil, int outline) {
            if (geometry == null) return;
            pose.pushPose();
            // The OBJ starts at the block origin; item transforms are centered.
            pose.translate(-.5f, -.5f, -.5f);
            for (var layer : geometry.layers()) {
                submitLayer(pose, collector, layer, layer.fullBright() ? 0xF000F0 : light, overlay, 1, 1, 0, 0);
            }
            pose.popPose();
        }
    }

    static List<Layer> parse(JsonObject json) {
        if (json.get("version").getAsInt() != 1) throw new IllegalArgumentException("mesh version");
        var layers = json.getAsJsonArray("layers");
        if (layers.isEmpty() || layers.size() > 32) throw new IllegalArgumentException("mesh layers");
        var result = new ArrayList<Layer>();
        int count = 0;
        for (var value : layers) {
            var layer = value.getAsJsonObject();
            String path = layer.get("texture").getAsString();
            var texture = Identifier.parse(path);
            if (!path.contains(":") || !texture.getPath().startsWith("textures/")
                    || !texture.getPath().endsWith(".png") || path.length() > 256
                    || List.of(texture.getPath().split("/", -1)).stream()
                            .anyMatch(part -> part.isEmpty() || part.equals(".") || part.equals("..")))
                throw new IllegalArgumentException("mesh texture");
            var faces = layer.getAsJsonArray("quads");
            count += faces.size();
            if (faces.isEmpty() || count > MAX_QUADS) throw new IllegalArgumentException("mesh faces");
            var quads = new ArrayList<Quad>();
            for (var face : faces) {
                var points = face.getAsJsonArray();
                if (points.size() != 4) throw new IllegalArgumentException("mesh quad");
                var vertices = new ArrayList<Vertex>(4);
                for (var point : points) {
                    JsonArray a = point.getAsJsonArray();
                    if (a.size() != 5) throw new IllegalArgumentException("mesh vertex");
                    vertices.add(new Vertex(number(a, 0, 256), number(a, 1, 256), number(a, 2, 256),
                            number(a, 3, 64), number(a, 4, 64)));
                }
                var a = vertices.get(0);
                var b = vertices.get(1);
                var c = vertices.get(2);
                var n = new Vector3f(b.x() - a.x(), b.y() - a.y(), b.z() - a.z())
                        .cross(c.x() - a.x(), c.y() - a.y(), c.z() - a.z());
                if (n.lengthSquared() < 1e-12f) throw new IllegalArgumentException("degenerate mesh face");
                n.normalize();
                quads.add(new Quad(List.copyOf(vertices), n.x(), n.y(), n.z()));
            }
            result.add(new Layer(texture, layer.has("full_bright") && layer.get("full_bright").getAsBoolean(),
                    List.copyOf(quads), rotation(layer), scroll(layer), Blend.parse(layer)));
        }
        return List.copyOf(result);
    }

    private static float number(JsonArray array, int i, float limit) {
        return number(array.get(i), limit);
    }

    private static float number(JsonElement value, float limit) {
        if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("mesh number");
        float number = value.getAsFloat();
        if (!Float.isFinite(number) || Math.abs(number) > limit)
            throw new IllegalArgumentException("mesh coordinate");
        return number;
    }

    private static Rotation rotation(JsonObject layer) {
        if (!layer.has("rotation")) return null;
        var rotation = layer.getAsJsonObject("rotation");
        Axis axis = switch (rotation.get("axis").getAsString()) {
            case "x" -> Axis.XP;
            case "y" -> Axis.YP;
            case "z" -> Axis.ZP;
            default -> throw new IllegalArgumentException("mesh rotation axis");
        };
        var pivot = rotation.getAsJsonArray("pivot");
        if (pivot.size() != 3) throw new IllegalArgumentException("mesh rotation pivot");
        return new Rotation(axis, number(pivot, 0, 256), number(pivot, 1, 256), number(pivot, 2, 256),
                number(rotation.get("degrees_per_tick"), 360));
    }

    private static Scroll scroll(JsonObject layer) {
        if (!layer.has("uv_scroll")) return null;
        var rates = layer.getAsJsonArray("uv_scroll");
        if (rates.size() != 2) throw new IllegalArgumentException("mesh UV scroll");
        return new Scroll(number(rates, 0, 1), number(rates, 1, 1));
    }

    public static RigFrame staticSpan(ItemDisplay display, ItemStack stack, int light) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        if (id == null || !id.getPath().startsWith("moddedmc/parts/") || !id.getPath().endsWith("/span")) return null;
        return DisplaySpan.extract(display, id, stack, definitions, light);
    }

    public static RigFrame extract(ItemDisplay display, int light, float delta, CompoundTag data) {
        var state = display.itemRenderState();
        if (state == null) return null;
        var id = state.itemStack().get(DataComponents.ITEM_MODEL);
        if (id == null) return null;
        var layers = definitions.get(id);
        if (layers == null) return null;
        // The server can offer a different mesh to the actual mounted viewer.
        // Other viewers (including the rider in third person) retain the normal model.
        var client = net.minecraft.client.Minecraft.getInstance();
        var vehicle = client.player == null ? null : client.player.getVehicle();
        if (data != null && vehicle != null && !vehicle.isRemoved() && client.options.getCameraType().isFirstPerson()) {
            var mounted = data.getCompound("moddedmc:mounted_mesh").orElse(null);
            if (mounted != null && mounted.getIntOr("mount", -1) == vehicle.getId()) {
                var alternative = Identifier.tryParse(mounted.getStringOr("model", ""));
                var alternateLayers = alternative == null ? null : definitions.get(alternative);
                if (alternateLayers != null) {
                    id = alternative;
                    layers = alternateLayers;
                }
            }
        }
        var sheet = data == null ? null : data.getCompound("moddedmc:display_sheet")
                        .map(tag -> Sheet.read(tag, display.level().getGameTime() + (double) delta)).orElse(null);
        return new Frame(id, display.blockPosition(), display.getUUID(), layers, light,
                display.tickCount + (double) delta, DisplayGlyphs.read(state.itemStack()), sheet);
    }

    /** The immutable data used by the actual custom-geometry submission. */
    public record Frame(Identifier model, BlockPos pos, UUID entity, List<Layer> layers,
                        int light, double age, List<DisplayGlyphs.Glyph> glyphs, Sheet sheet) implements RigFrame {
        private int packedLight(Layer layer) { return layer.fullBright() ? 0xF000F0 : light; }
        private float offsetU(Layer layer) {
            if (sheet != null) return sheet.scaleU() * sheet.scroll().offsetU(sheet.time());
            return layer.scroll() == null ? 0 : layer.scroll().offsetU(age);
        }
        private float offsetV(Layer layer) {
            if (sheet != null) return sheet.scaleV() * sheet.scroll().offsetV(sheet.time());
            return layer.scroll() == null ? 0 : layer.scroll().offsetV(age);
        }

        /** Read-only diagnostic of the inputs to submit; called only by the test adapter. */
        public List<Map<String, Object>> submittedLayers() {
            return layers.stream().map(layer -> Map.<String, Object>of(
                    "texture", layer.texture().toString(), "quads", layer.quads().size(),
                    "full_bright", layer.fullBright(), "packed_light", packedLight(layer),
                    "blend", layer.blend().id(),
                    "uv", List.of(offsetU(layer), offsetV(layer)))).toList();
        }

        @Override public void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
            for (var layer : layers) {
                int packedLight = packedLight(layer);
                var rotation = layer.rotation();
                float u = offsetU(layer);
                float v = offsetV(layer);
                float scaleU = sheet == null ? 1 : sheet.scaleU();
                float scaleV = sheet == null ? 1 : sheet.scaleV();
                if (rotation != null) {
                    pose.pushPose();
                    pose.translate(rotation.x(), rotation.y(), rotation.z());
                    pose.rotate(rotation.axis().rotationDegrees(rotation.angle(age)));
                    pose.translate(-rotation.x(), -rotation.y(), -rotation.z());
                }
                submitLayer(pose, collector, layer, packedLight, OverlayTexture.NO_OVERLAY, scaleU, scaleV, u, v);
                if (rotation != null) pose.popPose();
            }
            DisplayGlyphs.submit(glyphs, pose, collector, age);
        }
    }

    private static void submitLayer(PoseStack pose, SubmitNodeCollector collector, Layer layer,
                                    int light, int overlay, float scaleU, float scaleV, float u, float v) {
        collector.submitCustomGeometry(pose, layer.renderType(), (matrix, out) -> {
            for (var quad : layer.quads()) {
                for (var vertex : quad.vertices()) {
                    out.addVertex(matrix, vertex.x(), vertex.y(), vertex.z())
                            .setColor(255, 255, 255, 255).setUv(vertex.u() * scaleU + u, vertex.v() * scaleV + v)
                            .setOverlay(overlay).setLight(light).setNormal(matrix, quad.nx(), quad.ny(), quad.nz());
                }
            }
        });
    }
}
