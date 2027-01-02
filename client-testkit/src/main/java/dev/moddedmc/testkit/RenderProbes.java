package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.renderer.block.dispatch.BlockStateModel;
import net.minecraft.client.renderer.entity.state.DisplayEntityRenderState;
import net.minecraft.client.renderer.entity.state.ItemDisplayEntityRenderState;
import net.minecraft.client.renderer.item.MissingItemModel;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.resources.model.geometry.ItemQuads;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.util.RandomSource;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.entity.Display;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.block.state.BlockState;
import java.util.*;

/** Queries the real renderer's extracted state. No companion changes or server NBT reads. */
final class RenderProbes {
    private RenderProbes() {}

    // ConnectedTexturesMixin selects this model at tessellation time. The shared
    // vanilla carrier alone cannot identify the block at the sampled position.
    static BlockStateModel logicalModel(Minecraft mc, BlockPos pos, BlockState state)
            throws ReflectiveOperationException {
        var catalog = Class.forName("dev.moddedmc.companion.LogicalBlockModels");
        return (BlockStateModel) catalog.getMethod("model", BlockAndTintGetter.class, BlockPos.class, BlockState.class)
            .invoke(null, mc.level, pos, state);
    }

    private static Object field(Class<?> type, Object owner, String name) throws ReflectiveOperationException {
        var field = type.getDeclaredField(name);
        field.setAccessible(true);
        return field.get(owner);
    }

    static int renderedSurfaces(net.minecraft.resources.Identifier model) throws ReflectiveOperationException {
        var displays = Class.forName("dev.moddedmc.companion.rig.DisplayRigs");
        var rigs = (Map<?, ?>) field(displays, null, "rigs");
        var rig = rigs.get(model);
        if (rig == null) return 0;
        var mesh = field(rig.getClass(), rig, "membrane");
        return mesh == null ? 0 : (Integer) field(mesh.getClass(), mesh, "renderedSurfaces");
    }

    static int itemLayerCount(ItemStackRenderState state) throws ReflectiveOperationException {
        return (Integer) field(ItemStackRenderState.class, state, "activeLayerCount");
    }

    static Set<String> itemSprites(ItemStackRenderState state) throws ReflectiveOperationException {
        var sprites = new TreeSet<String>();
        var layers = (ItemStackRenderState.LayerRenderState[]) field(ItemStackRenderState.class, state, "layers");
        int count = itemLayerCount(state);
        for (int i = 0; i < count; i++) {
            var quads = (ItemQuads) field(ItemStackRenderState.LayerRenderState.class, layers[i], "quads");
            if (quads == null) continue;
            for (var quad : quads.all()) sprites.add(quad.materialInfo().sprite().contents().name().toString());
        }
        return sprites;
    }

    static List<Integer> bodyRotation(ItemStackRenderState state) throws ReflectiveOperationException {
        if (itemLayerCount(state) == 0) return List.of();
        var layers = (ItemStackRenderState.LayerRenderState[]) field(ItemStackRenderState.class, state, "layers");
        var transform = (net.minecraft.client.resources.model.cuboid.ItemTransform)
                field(ItemStackRenderState.LayerRenderState.class, layers[0], "itemTransform");
        var rotation = transform.rotation();
        return List.of(Math.round(rotation.x()), Math.round(rotation.y()), Math.round(rotation.z()));
    }

    static List<Integer> attachmentCenter(ItemStackRenderState state) throws ReflectiveOperationException {
        int count = itemLayerCount(state);
        if (count < 2) return List.of();
        var layers = (ItemStackRenderState.LayerRenderState[]) field(ItemStackRenderState.class, state, "layers");
        var transform = (org.joml.Matrix4fc) field(ItemStackRenderState.LayerRenderState.class,
                layers[count - 1], "localTransform");
        var center = transform.transformPosition(new org.joml.Vector3f(0.5f));
        return List.of(Math.round(16 * center.x), Math.round(16 * center.y), Math.round(16 * center.z));
    }

    static List<Float> lastItemLayerRotation(ItemStackRenderState state, int expectedLayers, String axis)
            throws ReflectiveOperationException {
        int active = itemLayerCount(state);
        if (active != expectedLayers) return List.of();
        var layers = (ItemStackRenderState.LayerRenderState[]) field(ItemStackRenderState.class, state, "layers");
        var transform = (org.joml.Matrix4fc) field(ItemStackRenderState.LayerRenderState.class,
                layers[active - 1], "localTransform");
        float x, y;
        switch (axis) {
            case "x" -> { x = transform.m11(); y = transform.m12(); }
            case "y" -> { x = transform.m00(); y = transform.m02(); }
            case "z" -> { x = transform.m00(); y = transform.m01(); }
            default -> throw new IllegalArgumentException("Unknown rotation axis " + axis);
        }
        float length = (float) Math.hypot(x, y);
        return length > 0.000001f ? List.of(x / length, y / length) : List.of();
    }

    /** Inspect the extracted model's actual foil materials, not the item's requested rune. */
    static Set<String> glintTextures(ItemStackRenderState state) throws ReflectiveOperationException {
        var textures = new TreeSet<String>();
        var layers = (ItemStackRenderState.LayerRenderState[]) field(ItemStackRenderState.class, state, "layers");
        int active = (Integer) field(ItemStackRenderState.class, state, "activeLayerCount");
        for (int i = 0; i < active; i++) {
            var layer = layers[i];
            var foil = (ItemStackRenderState.FoilType) field(ItemStackRenderState.LayerRenderState.class, layer, "foilType");
            if (foil == ItemStackRenderState.FoilType.NONE) continue;
            var quads = (ItemQuads) field(ItemStackRenderState.LayerRenderState.class, layer, "quads");
            for (var quad : quads.all()) {
                var info = quad.materialInfo();
                RenderType type = foil == ItemStackRenderState.FoilType.SPECIAL
                        ? info.itemGlintSpecialRenderType() : info.itemGlintRenderType();
                if (type == null) continue;
                var setup = field(RenderType.class, type, "state");
                var bindings = (Map<?, ?>) field(setup.getClass(), setup, "textures");
                var binding = bindings.get("GlintSampler");
                if (binding != null) textures.add(field(binding.getClass(), binding, "location").toString());
            }
        }
        return textures;
    }

    private static boolean matchesDisplayPosition(Entity entity, BlockPos pos, int radius) {
        return radius == 0 ? entity.blockPosition().equals(pos)
            : entity.distanceToSqr(pos.getX() + 0.5, pos.getY() + 0.5, pos.getZ() + 0.5) <= radius * radius;
    }

    static Set<String> displayGlints(Minecraft mc, BlockPos pos, int radius, String model) throws ReflectiveOperationException {
        var textures = new TreeSet<String>();
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (!(entity instanceof Display.ItemDisplay display) || !matchesDisplayPosition(entity, pos, radius)) continue;
            var item = display.itemRenderState();
            if (item == null || !model.equals(String.valueOf(item.itemStack().get(DataComponents.ITEM_MODEL)))) continue;
            if (mc.getEntityRenderDispatcher().extractEntity(entity, 1f) instanceof ItemDisplayEntityRenderState state)
                textures.addAll(glintTextures(state.item));
        }
        return textures;
    }

    static Set<String> displaySprites(Minecraft mc, BlockPos pos, int radius, String model)
            throws ReflectiveOperationException {
        var sprites = new TreeSet<String>();
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (!(entity instanceof Display.ItemDisplay display) || !matchesDisplayPosition(entity, pos, radius)) continue;
            var item = display.itemRenderState();
            if (item == null || !model.equals(String.valueOf(item.itemStack().get(DataComponents.ITEM_MODEL)))) continue;
            if (mc.getEntityRenderDispatcher().extractEntity(entity, 1f) instanceof ItemDisplayEntityRenderState state)
                sprites.addAll(itemSprites(state.item));
        }
        return sprites;
    }

    static Entity entity(Minecraft mc, String uuid, Integer id) {
        if (id != null) return mc.level.getEntity(id);
        UUID wanted = UUID.fromString(uuid);
        for (Entity entity : mc.level.entitiesForRendering())
            if (entity.getUUID().equals(wanted)) return entity;
        return null;
    }

    static JsonObject renderer(Minecraft mc, Entity entity) throws ReflectiveOperationException {
        var dispatcher = mc.getEntityRenderDispatcher();
        var renderer = dispatcher.getRenderer(entity);
        if (renderer == null) return null;
        var state = dispatcher.extractEntity(entity, 1f);
        String carrier = renderer.getClass().getName(), identity = carrier;
        String texture = null;
        try {
            Class<?> holder = Class.forName("dev.moddedmc.companion.MobModels$Holder");
            if (holder.isInstance(state)) {
                Object frame = holder.getMethod("moddedmc$mobFrame").invoke(state);
                if (frame != null) {
                    Class<?> presentation = Class.forName("dev.moddedmc.companion.MobPresentation");
                    Object mob = presentation.getMethod("state", Entity.class).invoke(null, entity);
                    if (mob == null) return null;
                    identity = mob.getClass().getMethod("kind").invoke(mob).toString();
                    texture = frame.getClass().getMethod("texture").invoke(frame).toString();
                }
            }
        } catch (ClassNotFoundException ignored) {
            // Vanilla renderer; do not treat a carrier as a custom model.
        }
        return Wire.object("entity", entity.getUUID().toString(), "runtime_id", entity.getId(),
            "renderer", identity, "carrier_renderer", carrier, "texture", texture, "missing", false);
    }

    static JsonObject displayModel(Minecraft mc, BlockPos pos, int radius, String expected, boolean prefix, boolean edges) {
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (!(entity instanceof Display.ItemDisplay display) || !matchesDisplayPosition(entity, pos, radius)) continue;
            var item = display.itemRenderState();
            if (item == null) continue;
            var custom = item.itemStack().get(DataComponents.CUSTOM_DATA);
            if (custom != null && custom.copyTag().getCompound("moddedmc:fluid_box").isPresent()) continue;
            var id = item.itemStack().get(DataComponents.ITEM_MODEL);
            if (id == null) continue;
            String model = id.toString();
            if (prefix ? !model.startsWith(expected) : !model.equals(expected)) continue;
            if (mc.getModelManager().getItemModel(id) instanceof MissingItemModel) return null;
            var extracted = mc.getEntityRenderDispatcher().extractEntity(entity, 1f);
            if (!(extracted instanceof ItemDisplayEntityRenderState state) || state.item.isEmpty() || hiddenDisplay(state)) return null;
            var material = state.item.pickParticleMaterial(RandomSource.create(0));
            if (material == null || material.sprite().contents().name().toString().equals("minecraft:missingno"))
                return null;
            var result = Wire.object("model", id.toString(), "models", List.of(id.toString()),
                "entity", entity.getUUID().toString(), "particle_sprite", material.sprite().contents().name().toString(),
                "missing", false, "sky_light", LightCoordsUtil.sky(state.lightCoords));
            if (edges && state.renderState != null && state.renderState.billboardConstraints() == Display.BillboardConstraints.FIXED) {
                // Same transform order as Java's fixed item-display renderer,
                // applied to the extracted baked item extents in block space.
                var matrix = new org.joml.Matrix4f()
                    .rotateYXZ((float) Math.toRadians(-state.entityYRot), (float) Math.toRadians(state.entityXRot), 0)
                    .mul(state.renderState.transformation().get(state.interpolationProgress).getMatrix())
                    .rotateY((float) Math.PI);
                var bounds = new net.minecraft.world.phys.AABB.Builder();
                state.item.visitExtents(extent -> bounds.include(new org.joml.Vector3f(extent).mulPosition(matrix)
                    .add((float) (entity.getX() - pos.getX()), (float) (entity.getY() - pos.getY()),
                        (float) (entity.getZ() - pos.getZ()))));
                if (bounds.isDefined()) {
                    var b = bounds.build();
                    result.add("display_edges", Wire.object("north", b.minZ <= 0.01, "east", b.maxX >= 0.99,
                        "south", b.maxZ >= 0.99, "west", b.minX <= 0.01, "up", b.maxY >= 0.99, "down", b.minY <= 0.01));
                    result.add("display_bounds", Wire.GSON.toJsonTree(List.of(b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ)));
                    double offsetX = (b.minX + b.maxX) / 2 - (entity.getX() - pos.getX());
                    double offsetZ = (b.minZ + b.maxZ) / 2 - (entity.getZ() - pos.getZ());
                    result.add("display_center_side", Wire.object("north", offsetZ < -0.01, "east", offsetX > 0.01,
                        "south", offsetZ > 0.01, "west", offsetX < -0.01));
                }
            }
            return result;
        }
        return null;
    }

    /** Count real extracted item models, excluding the fluid geometry carrier. */
    static List<Integer> displayLights(Minecraft mc, BlockPos pos, int radius, String expected) {
        return displayLights(mc, pos, radius, expected, false);
    }

    static List<Integer> displayLights(Minecraft mc, BlockPos pos, int radius, String expected, boolean rig) {
        List<Integer> lights = new ArrayList<>();
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (!(entity instanceof Display.ItemDisplay display) || !matchesDisplayPosition(entity, pos, radius)) continue;
            var item = display.itemRenderState();
            if (item == null) continue;
            var custom = item.itemStack().get(DataComponents.CUSTOM_DATA);
            if (custom != null && custom.copyTag().getCompound("moddedmc:fluid_box").isPresent()) continue;
            var id = item.itemStack().get(DataComponents.ITEM_MODEL);
            if (id == null || !id.toString().equals(expected)) continue;
            var extracted = mc.getEntityRenderDispatcher().extractEntity(entity, 1f);
            if (!(extracted instanceof ItemDisplayEntityRenderState state)) continue;
            if (rig) {
                if (frameIs(state, "RigFrame$Animated")) lights.add(LightCoordsUtil.sky(state.lightCoords));
                continue;
            }
            if (state.item.isEmpty() || hiddenDisplay(state)) continue;
            if (mc.getModelManager().getItemModel(id) instanceof MissingItemModel) continue;
            var material = state.item.pickParticleMaterial(RandomSource.create(0));
            if (material != null && !material.sprite().contents().name().toString().equals("minecraft:missingno"))
                lights.add(LightCoordsUtil.sky(state.lightCoords));
        }
        return lights;
    }

    /** The actual extracted transform and model context used by the vanilla display renderer. */
    static List<JsonObject> displayPoses(Minecraft mc, BlockPos pos, int radius, String expected)
            throws ReflectiveOperationException {
        List<JsonObject> poses = new ArrayList<>();
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (!(entity instanceof Display.ItemDisplay display) || !matchesDisplayPosition(entity, pos, radius)) continue;
            var item = display.itemRenderState();
            if (item == null) continue;
            var id = item.itemStack().get(DataComponents.ITEM_MODEL);
            if (id == null || !id.toString().equals(expected)) continue;
            var extracted = mc.getEntityRenderDispatcher().extractEntity(entity, 1f);
            if (!(extracted instanceof ItemDisplayEntityRenderState state) || state.renderState == null
                    || state.item.isEmpty() || hiddenDisplay(state)) continue;
            var transform = state.renderState.transformation().get(state.interpolationProgress);
            var q = transform.leftRotation();
            var t = transform.translation();
            var s = transform.scale();
            var context = (net.minecraft.world.item.ItemDisplayContext) field(ItemStackRenderState.class,
                    state.item, "displayContext");
            poses.add(Wire.object("context", context.getSerializedName(),
                    "translation", List.of(roundPose(t.x()), roundPose(t.y()), roundPose(t.z())),
                    "rotation", List.of(roundPose(q.x()), roundPose(q.y()), roundPose(q.z()), roundPose(q.w())),
                    "scale", List.of(roundPose(s.x()), roundPose(s.y()), roundPose(s.z()))));
        }
        return poses;
    }

    private static double roundPose(float value) {
        return Math.round(value * 1_000_000d) / 1_000_000d;
    }

    private static boolean hiddenDisplay(ItemDisplayEntityRenderState state) {
        try {
            var holder = Class.forName("dev.moddedmc.companion.rig.RigFrame$Holder");
            if (!holder.isInstance(state)) return false;
            var frame = holder.getMethod("moddedmc$rigFrame").invoke(state);
            return frame != null && frame == Class.forName("dev.moddedmc.companion.DisplayVisibility").getField("HIDDEN").get(null);
        } catch (ReflectiveOperationException error) {
            return false;
        }
    }

    private static boolean frameIs(ItemDisplayEntityRenderState state, String type) {
        try {
            var holder = Class.forName("dev.moddedmc.companion.rig.RigFrame$Holder");
            if (!holder.isInstance(state)) return false;
            Object frame = holder.getMethod("moddedmc$rigFrame").invoke(state);
            return Class.forName("dev.moddedmc.companion.rig." + type).isInstance(frame);
        } catch (ReflectiveOperationException error) {
            return false;
        }
    }

    /** Observe the active extracted frame, rather than the carrier item or its NBT. */
    static JsonObject fluidBoxes(Minecraft mc, BlockPos pos) throws ReflectiveOperationException {
        Class<?> holder = Class.forName("dev.moddedmc.companion.rig.RigFrame$Holder");
        Class<?> frameType = Class.forName("dev.moddedmc.companion.rig.FluidBoxes$Frame");
        List<String> sprites = new ArrayList<>();
        List<Float> widths = new ArrayList<>(), heights = new ArrayList<>();
        List<Integer> skyLights = new ArrayList<>();
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (!(entity instanceof Display.ItemDisplay) || !entity.blockPosition().equals(pos)) continue;
            var state = mc.getEntityRenderDispatcher().extractEntity(entity, 1f);
            if (!holder.isInstance(state)) continue;
            Object frame = holder.getMethod("moddedmc$rigFrame").invoke(state);
            if (!frameType.isInstance(frame)) continue;
            float height = (float) frameType.getMethod("height").invoke(frame);
            for (Object segment : (List<?>) frameType.getMethod("segments").invoke(frame)) {
                var type = segment.getClass();
                var sprite = (net.minecraft.client.renderer.texture.TextureAtlasSprite)
                    type.getMethod("sprite").invoke(segment);
                sprites.add(sprite.contents().name().toString());
                widths.add((float) type.getMethod("x1").invoke(segment) -
                    (float) type.getMethod("x0").invoke(segment));
                heights.add(height);
                skyLights.add(LightCoordsUtil.sky((int) type.getMethod("light").invoke(segment)));
            }
        }
        return Wire.object("sprites", sprites, "widths", widths, "heights", heights,
            "segments", sprites.size(), "sky_lights", skyLights);
    }

    /** Sample the same live item display at three partial ticks, not three game ticks. */
    static Map<String, List<List<Float>>> itemRotationSamples(Minecraft mc, BlockPos pos, Set<String> models) {
        Map<String, List<List<Float>>> result = new TreeMap<>();
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (!(entity instanceof Display.ItemDisplay display) || (pos != null && !entity.blockPosition().equals(pos))) continue;
            var item = display.itemRenderState();
            if (item == null) continue;
            var model = item.itemStack().get(DataComponents.ITEM_MODEL);
            if (model == null || !models.contains(model.toString())) continue;
            List<List<Float>> samples = new ArrayList<>();
            for (float partial : new float[] {0f, 0.5f, 1f}) {
                var extracted = mc.getEntityRenderDispatcher().extractEntity(entity, partial);
                if (!(extracted instanceof ItemDisplayEntityRenderState state)
                        || state.renderState == null || (state.item.isEmpty() && !frameIs(state, "DisplayMeshes$Frame")) || hiddenDisplay(state)) break;
                var q = state.renderState.transformation().get(state.interpolationProgress).leftRotation();
                samples.add(List.of(q.x(), q.y(), q.z(), q.w()));
            }
            if (samples.size() == 3) {
                // A second matching display is a duplicate, not extra interpolation evidence.
                if (result.putIfAbsent(model.toString(), samples) != null)
                    throw new IllegalStateException("Multiple item displays of " + model);
            }
        }
        return result;
    }

    static boolean intermediateRotation(List<List<Float>> samples) {
        if (samples.size() != 3) return false;
        double first = quaternionAngle(samples.get(0), samples.get(1));
        double second = quaternionAngle(samples.get(1), samples.get(2));
        double total = quaternionAngle(samples.get(0), samples.get(2));
        return first > 0.0005 && second > 0.0005
            && Math.abs(first + second - total) < 0.001;
    }

    private static double quaternionAngle(List<Float> a, List<Float> b) {
        double dot = 0, aa = 0, bb = 0;
        for (int i = 0; i < 4; i++) {
            double x = a.get(i), y = b.get(i);
            dot += x * y;
            aa += x * x;
            bb += y * y;
        }
        if (!(aa > 0 && bb > 0)) return Double.NaN;
        return 2 * Math.acos(Math.min(1, Math.abs(dot) / Math.sqrt(aa * bb)));
    }

    static Map<String, List<Float>> rotations(Minecraft mc, BlockPos pos) {
        Map<String, List<Float>> result = new TreeMap<>();
        for (Entity entity : mc.level.entitiesForRendering()) {
            if (!(entity instanceof Display) || !entity.blockPosition().equals(pos)) continue;
            var extracted = mc.getEntityRenderDispatcher().extractEntity(entity, 1f);
            if (!(extracted instanceof DisplayEntityRenderState state) || state.renderState == null || !state.hasSubState())
                continue;
            var transformation = state.renderState.transformation().get(state.interpolationProgress);
            var left = transformation.leftRotation();
            var right = transformation.rightRotation();
            result.put(entity.getUUID().toString(), List.of(left.x(), left.y(), left.z(), left.w(),
                right.x(), right.y(), right.z(), right.w(), state.entityYRot, state.entityXRot));
        }
        return result;
    }

    static boolean changed(Map<String, List<Float>> before, Map<String, List<Float>> after) {
        for (var entry : before.entrySet()) {
            var current = after.get(entry.getKey());
            if (current == null) continue;
            var old = entry.getValue();
            // Quaternion sign flips represent the same rotation.
            for (int q = 0; q < 8; q += 4) {
                double dot = 0, a = 0, b = 0;
                for (int i = q; i < q + 4; i++) {
                    dot += old.get(i) * current.get(i);
                    a += old.get(i) * old.get(i);
                    b += current.get(i) * current.get(i);
                }
                if (a > 0 && b > 0 && Math.abs(dot) / Math.sqrt(a*b) < 0.999999) return true;
            }
            for (int i = 8; i < 10; i++)
                if (Math.abs(Math.IEEEremainder(current.get(i) - old.get(i), 360)) > 0.01) return true;
        }
        return false;
    }
}
