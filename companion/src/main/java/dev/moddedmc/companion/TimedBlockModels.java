package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.mixin.ItemRenderLayerAccessor;
import dev.moddedmc.companion.mixin.ItemRenderStateAccessor;
import java.math.BigDecimal;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.geom.builders.UVPair;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.item.ItemModel;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.attribute.EnvironmentAttributes;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector4fc;

/** Bounded, opt-in presentation of a ticking block entity's pack-baked model. */
public final class TimedBlockModels {
    private static final int LIMIT = 4096;
    private static final Map<BlockPos, View> ACTIVE = new HashMap<>();
    private static final Map<Identifier, Mesh> MESHES = new HashMap<>();

    record Spec(Identifier model, String incarnation, int remaining, int lifetime,
                float amplitude, float frequency, boolean cloud) {
        float scale(long ticks, float partial) {
            return (remaining - partial - amplitude * (float) Math.sin((ticks + partial) * frequency)) / lifetime;
        }
    }
    private record Mesh(ItemModel source, Map<Identifier, List<BakedQuad>> groups) {}
    private record View(BlockState carrier, Spec spec) {}

    public interface CloudParticleTint {
        void moddedmc$tintCloud(float red, float green, float blue);
    }

    private TimedBlockModels() {}

    static Spec decode(JsonObject fields) {
        if (fields == null || !fields.has("timed_model")) return null;
        try {
            var data = fields.getAsJsonObject("timed_model");
            var model = Identifier.tryParse(string(data.get("model")));
            String incarnation = string(data.get("incarnation"));
            int remaining = integer(data.get("remaining")), lifetime = integer(data.get("lifetime"));
            if (model == null || model.getPath().isEmpty() || incarnation.isEmpty() || incarnation.length() > 32
                    || lifetime < 1
                    || lifetime > 12000 || remaining < 0 || remaining > lifetime) return null;
            float amplitude = boundedNumber(data.get("amplitude"), lifetime / 2f);
            float frequency = boundedNumber(data.get("frequency"), 2);
            boolean cloud = data.has("cloud") && bool(data.get("cloud"));
            return new Spec(model, incarnation, remaining, lifetime, amplitude, frequency, cloud);
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    private static String string(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString()) throw new IllegalArgumentException();
        return value.getAsString();
    }

    private static int integer(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) throw new IllegalArgumentException();
        return value.getAsBigDecimal().intValueExact();
    }

    private static float boundedNumber(JsonElement value, float max) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) throw new IllegalArgumentException();
        var number = value.getAsBigDecimal();
        // Check the authored numeric value before float rounding can hide a boundary violation.
        if (number.signum() < 0 || number.compareTo(BigDecimal.valueOf(max)) > 0) throw new IllegalArgumentException();
        float result = number.floatValue();
        if (!Float.isFinite(result)) throw new IllegalArgumentException();
        return result;
    }

    private static boolean bool(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isBoolean()) throw new IllegalArgumentException();
        return value.getAsBoolean();
    }

    static void update(ClientLevel level, BlockPos pos, JsonObject fields) {
        Spec spec = decode(fields);
        if (spec == null) {
            ACTIVE.remove(pos);
            return;
        }
        var prior = ACTIVE.get(pos);
        if (prior == null && ACTIVE.size() >= LIMIT) return;
        var carrier = level.getBlockState(pos);
        ACTIVE.put(pos.immutable(), new View(carrier, spec));
        if (spec.cloud && prior != null && prior.carrier == carrier && prior.spec.incarnation.equals(spec.incarnation)
                && prior.spec.remaining > spec.remaining) {
            emit(Minecraft.getInstance(), level, pos, spec);
        }
    }

    static void unload(int x, int z) {
        ACTIVE.keySet().removeIf(pos -> pos.getX() >> 4 == x && pos.getZ() >> 4 == z);
    }

    static void clear() {
        ACTIVE.clear();
        MESHES.clear();
    }

    static void tick(Minecraft client) {
        if (ACTIVE.isEmpty()) return;
        var level = client.level;
        if (level == null) { clear(); return; }
        ACTIVE.entrySet().removeIf(entry -> !level.hasChunkAt(entry.getKey())
                || level.getBlockState(entry.getKey()) != entry.getValue().carrier);
    }

    private static Vector4fc tint(ClientLevel level, BlockPos pos) {
        return level.environmentAttributes().getValue(EnvironmentAttributes.CLOUD_COLOR, pos);
    }

    private static void emit(Minecraft client, ClientLevel level, BlockPos pos, Spec spec) {
        var random = level.getRandom();
        if (spec.remaining % 20 == 0) {
            var color = tint(level, pos);
            int count = Math.max(0, 7 - (spec.lifetime - spec.remaining) / 30);
            for (int i = 0; i < count; i++) {
                var particle = client.particleEngine.createParticle(ParticleTypes.CLOUD,
                        pos.getX() + random.nextDouble(), pos.getY() + random.nextDouble(),
                        pos.getZ() + random.nextDouble(), 0, 0, 0);
                if (particle instanceof CloudParticleTint tinted) tinted.moddedmc$tintCloud(color.x(), color.y(), color.z());
            }
        }
        if (level.isRaining() && random.nextInt(4) == 0) {
            double size = (double) spec.remaining / spec.lifetime * 10 / 16;
            level.addParticle(ParticleTypes.FALLING_WATER, pos.getX() + 0.5 + (random.nextDouble() - 0.5) * size,
                    pos.getY() + 0.5 - size / 2, pos.getZ() + 0.5 + (random.nextDouble() - 0.5) * size, 0, 0, 0);
        }
    }

    private static Mesh mesh(Minecraft client, Identifier id) {
        ItemModel model = client.getModelManager().getItemModel(id);
        Mesh existing = MESHES.get(id);
        if (existing != null && existing.source == model) return existing;
        var state = new ItemStackRenderState();
        var stack = new ItemStack(Items.PAPER);
        stack.set(DataComponents.ITEM_MODEL, id);
        model.update(state, stack, client.getItemModelResolver(), ItemDisplayContext.NONE, client.level, null, 0);
        var access = (ItemRenderStateAccessor) (Object) state;
        Map<Identifier, List<BakedQuad>> groups = new HashMap<>();
        if (access.moddedmc$layerCount() == 1) {
            var quads = ((ItemRenderLayerAccessor) (Object) access.moddedmc$layers()[0]).moddedmc$quads().all();
            if (quads.size() <= 64) for (var quad : quads) {
                groups.computeIfAbsent(quad.materialInfo().sprite().atlasLocation(), ignored -> new ArrayList<>()).add(quad);
            }
        }
        Mesh mesh = new Mesh(model, groups);
        if (MESHES.size() >= 256) MESHES.clear();
        MESHES.put(id, mesh);
        return mesh;
    }

    static float shade(Direction direction) {
        return switch (direction) {
            case UP -> 1f;
            case DOWN -> 0.7f;
            case EAST, WEST -> 0.9f;
            case NORTH, SOUTH -> 0.8f;
        };
    }

    public static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        if (ACTIVE.isEmpty()) return;
        var client = Minecraft.getInstance();
        var level = client.level;
        if (level == null || !camera.initialized) return;
        float partial = level.tickRateManager().runsNormally() ? client.getDeltaTracker().getGameTimeDeltaPartialTick(false) : 0;
        for (var entry : ACTIVE.entrySet()) {
            var pos = entry.getKey();
            var view = entry.getValue();
            if (!level.hasChunkAt(pos) || level.getBlockState(pos) != view.carrier) continue;
            var spec = view.spec;
            float scale = spec.scale(level.getGameTime(), partial);
            if (!(scale > 0)) continue;
            var color = spec.cloud ? tint(level, pos) : null;
            var mesh = mesh(client, spec.model);
            if (mesh.groups.isEmpty()) continue;
            new Frame(pos, spec.model, spec.remaining, scale, color, mesh.groups).submit(pose, collector, camera);
        }
    }

    /** Immutable inputs to a submitted world model; also read by the optional client testkit. */
    public record Frame(BlockPos pos, Identifier model, int remaining, float scale, Vector4fc color,
                        Map<Identifier, List<BakedQuad>> groups) {
        public Map<String, Object> submitted() {
            var quads = groups.values().stream().flatMap(List::stream).toList();
            var vertices = quads.stream().map(q -> q.materialInfo().sprite().contents().name().toString()).distinct().toList();
            return Map.of("model", model.toString(), "remaining", remaining, "scale", scale,
                    "quads", quads.size(), "sprites", vertices, "full_bright", true,
                    "cloud_tint", color != null, "face_shades", color != null
                            ? quads.stream().map(q -> shade(q.direction())).toList() : List.of());
        }

        public void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
            var origin = Vec3.atCenterOf(pos).subtract(camera.pos);
            pose.pushPose();
            pose.translate(origin.x, origin.y, origin.z);
            pose.scale(scale, scale, scale);
            for (var group : groups.entrySet()) {
                collector.submitCustomGeometry(pose, RenderTypes.entityTranslucentCull(group.getKey()), (matrix, out) -> {
                    for (var quad : group.getValue()) {
                        float shade = color != null ? shade(quad.direction()) : 1;
                        int r = (int) (255 * shade * (color == null ? 1 : color.x()));
                        int g = (int) (255 * shade * (color == null ? 1 : color.y()));
                        int b = (int) (255 * shade * (color == null ? 1 : color.z()));
                        for (int i = 0; i < 4; i++) {
                            var vertex = quad.position(i);
                            long uv = quad.packedUV(i);
                            out.addVertex(matrix, vertex.x() - 0.5f, vertex.y() - 0.5f, vertex.z() - 0.5f)
                                    .setColor(r, g, b, 255).setUv(UVPair.unpackU(uv), UVPair.unpackV(uv))
                                    .setOverlay(OverlayTexture.NO_OVERLAY).setLight(LightCoordsUtil.FULL_BRIGHT)
                                    .setNormal(matrix, 0, 1, 0);
                        }
                    }
                });
            }
            pose.popPose();
        }
    }
}
