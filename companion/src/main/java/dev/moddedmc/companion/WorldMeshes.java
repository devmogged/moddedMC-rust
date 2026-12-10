package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector3f;

/** Server-tracked public geometry, independent of the viewer-private lease namespace. */
public final class WorldMeshes {
    private static final int MAX_PACKET = 14400, MAX_QUADS = 128;
    private static final int FULLBRIGHT = 0, VERTEX_LIGHT = 1, ANCHOR_LIGHT = 2, BLOCK_FULLBRIGHT = 3, QUAD_LIGHT = 4;
    // The server explicitly clears tracking descriptors. Only the client thread mutates this map.
    private static final Map<Identifier, Geometry> active = new LinkedHashMap<>();
    private static List<Draw> visible = List.of();
    private static boolean dirty;
    private static ClientLevel level;

    record Quad(List<PrivateMeshes.Vertex> vertices, float nx, float ny, float nz,
                List<Float> weights, Vec3 lightSample) {}
    record Geometry(Identifier texture, Vec3 origin, int color, int lighting,
                    BlockPos first, BlockPos second, List<Quad> quads) {}
    record Update(Identifier key, Identifier dimension, Geometry geometry) {}
    private record Draw(Identifier key, Geometry geometry) {}

    private WorldMeshes() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.level == null) return;
            resetWorld(client);
            Update update = decode(packet.bytes());
            if (update == null || !update.dimension().equals(client.level.dimension().identifier())) return;
            if (update.geometry() == null) {
                dirty |= active.remove(update.key()) != null;
            } else {
                Geometry prior = active.put(update.key(), update.geometry());
                dirty |= !update.geometry().equals(prior);
            }
        });
        ClientTickEvents.END_CLIENT_TICK.register(WorldMeshes::resetWorld);
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> reset());
    }

    private static void reset() {
        active.clear();
        visible = List.of();
        dirty = false;
        level = null;
    }

    private static void resetWorld(Minecraft client) {
        if (level != client.level) {
            reset();
            level = client.level;
        }
    }

    // Coalesce a burst of tracking updates into one immutable frame snapshot.
    private static List<Draw> snapshot() {
        if (dirty) {
            visible = active.entrySet().stream().map(e -> new Draw(e.getKey(), e.getValue())).toList();
            dirty = false;
        }
        return visible;
    }

    private static BlockPos anchor(ByteBuffer in, Vec3 origin) {
        int x = in.getInt(), y = in.getInt(), z = in.getInt();
        PrivateMeshes.coordinate(x - origin.x, 256);
        PrivateMeshes.coordinate(y - origin.y, 256);
        PrivateMeshes.coordinate(z - origin.z, 256);
        return new BlockPos(x, y, z);
    }

    static Update decode(byte[] packet) {
        if (packet.length > MAX_PACKET) return null;
        try {
            ByteBuffer in = ByteBuffer.wrap(packet);
            int version = Byte.toUnsignedInt(in.get());
            if (version != 1 && version != 2) return null;
            Identifier key = PrivateMeshes.identifier(in);
            Identifier dimension = PrivateMeshes.identifier(in);
            int operation = Byte.toUnsignedInt(in.get());
            if (operation == 0) return in.hasRemaining() ? null : new Update(key, dimension, null);
            if (operation != 1) return null;
            Identifier texture = PrivateMeshes.identifier(in);
            if (!texture.getPath().startsWith("textures/") || !texture.getPath().endsWith(".png")) return null;
            int color = in.getInt();
            Vec3 origin = new Vec3(PrivateMeshes.coordinate(in.getDouble(), 30_000_000),
                    PrivateMeshes.coordinate(in.getDouble(), 30_000_000),
                    PrivateMeshes.coordinate(in.getDouble(), 30_000_000));
            int lighting = Byte.toUnsignedInt(in.get());
            if (version == 1 ? lighting > BLOCK_FULLBRIGHT : lighting != QUAD_LIGHT) return null;
            BlockPos first = anchor(in, origin), second = anchor(in, origin);
            int count = Short.toUnsignedInt(in.getShort());
            if (count < 1 || count > MAX_QUADS || in.remaining() != count * (version == 1 ? 96 : 104)) return null;
            var quads = new ArrayList<Quad>(count);
            for (int q = 0; q < count; q++) {
                var vertices = new ArrayList<PrivateMeshes.Vertex>(4);
                for (int v = 0; v < 4; v++) {
                    vertices.add(new PrivateMeshes.Vertex(
                            (float) PrivateMeshes.coordinate(in.getFloat(), 256),
                            (float) PrivateMeshes.coordinate(in.getFloat(), 256),
                            (float) PrivateMeshes.coordinate(in.getFloat(), 256),
                            (float) PrivateMeshes.coordinate(in.getFloat(), 256),
                            (float) PrivateMeshes.coordinate(in.getFloat(), 256)));
                }
                var a = vertices.get(0);
                var b = vertices.get(1);
                var c = vertices.get(2);
                var normal = new Vector3f(b.x() - a.x(), b.y() - a.y(), b.z() - a.z())
                        .cross(c.x() - a.x(), c.y() - a.y(), c.z() - a.z());
                if (normal.lengthSquared() < 1e-12f) return null;
                normal.normalize();
                var weights = new ArrayList<Float>(4);
                Vec3 lightSample = null;
                if (version == 1) {
                    for (int v = 0; v < 4; v++) {
                        float weight = in.getFloat();
                        if (!Float.isFinite(weight) || weight < 0 || weight > 1) return null;
                        weights.add(weight);
                    }
                } else {
                    lightSample = new Vec3(PrivateMeshes.coordinate(in.getDouble(), 256),
                            PrivateMeshes.coordinate(in.getDouble(), 256),
                            PrivateMeshes.coordinate(in.getDouble(), 256));
                }
                quads.add(new Quad(List.copyOf(vertices), normal.x(), normal.y(), normal.z(), List.copyOf(weights), lightSample));
            }
            return new Update(key, dimension, new Geometry(texture, origin, color, lighting,
                    first, second, List.copyOf(quads)));
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    static int interpolateLight(int first, int second, float weight) {
        return LightCoordsUtil.pack(
                (int) Mth.lerp(weight, LightCoordsUtil.block(first), LightCoordsUtil.block(second)),
                (int) Mth.lerp(weight, LightCoordsUtil.sky(first), LightCoordsUtil.sky(second)));
    }

    private static int lightAt(ClientLevel level, BlockPos pos, Map<BlockPos, Integer> cache) {
        return cache.computeIfAbsent(pos, p -> level.hasChunkAt(p) ? LightCoordsUtil.getLightCoords(level, p) : 0);
    }

    private static int rawLight(ClientLevel level, BlockPos pos) {
        return LightCoordsUtil.pack(level.getBrightness(LightLayer.BLOCK, pos),
                level.getBrightness(LightLayer.SKY, pos));
    }

    static int incomingLight(int light, Direction from) {
        int sky = LightCoordsUtil.sky(light);
        // An unobstructed vertical skylight column retains level 15. Other
        // light entering a non-opaque cell loses one level.
        return LightCoordsUtil.pack(Math.max(0, LightCoordsUtil.block(light) - 1),
                from == Direction.UP && sky == 15 ? 15 : Math.max(0, sky - 1));
    }

    private static int anchorLight(ClientLevel level, BlockPos pos, Map<BlockPos, Integer> cache) {
        return cache.computeIfAbsent(pos, p -> {
            if (!level.hasChunkAt(p)) return 0;
            int light = rawLight(level, p);
            var state = level.getBlockState(p);
            var shape = LogicalBlockShapes.lookup(state, level, p, true);
            if (shape == null) shape = Companion.carrierShape(state);
            if (shape == null || Block.isShapeFullBlock(shape)) return light;
            // A partial logical block can occupy an opaque wire carrier.
            // Its transmitted light is the light entering the real shape's
            // open faces, not the artificial dark interior of that carrier.
            for (Direction side : Direction.values()) {
                var neighbor = p.relative(side);
                if (Block.isShapeFullBlock(shape.getFaceShape(side)) || !level.hasChunkAt(neighbor)) continue;
                light = LightCoordsUtil.max(light, incomingLight(rawLight(level, neighbor), side));
            }
            return light;
        });
    }

    private static int[][] lighting(ClientLevel level, Geometry mesh, Map<BlockPos, Integer> cache,
                                    Map<BlockPos, Integer> anchors) {
        int first = mesh.lighting() == ANCHOR_LIGHT ? anchorLight(level, mesh.first(), anchors) : 0;
        int second = mesh.lighting() == ANCHOR_LIGHT ? anchorLight(level, mesh.second(), anchors) : 0;
        int[][] result = new int[mesh.quads().size()][4];
        for (int q = 0; q < result.length; q++) {
            var quad = mesh.quads().get(q);
            if (mesh.lighting() == QUAD_LIGHT) {
                int light = lightAt(level, BlockPos.containing(mesh.origin().add(quad.lightSample())), cache);
                java.util.Arrays.fill(result[q], light);
                continue;
            }
            for (int v = 0; v < 4; v++) {
                var vertex = quad.vertices().get(v);
                result[q][v] = switch (mesh.lighting()) {
                    case FULLBRIGHT -> 0xF000F0;
                    case VERTEX_LIGHT -> lightAt(level, BlockPos.containing(mesh.origin()
                            .add(vertex.x(), vertex.y(), vertex.z())), cache);
                    case ANCHOR_LIGHT -> interpolateLight(first, second, quad.weights().get(v));
                    case BLOCK_FULLBRIGHT -> 0xff;
                    default -> throw new IllegalStateException("Invalid mesh lighting");
                };
            }
        }
        return result;
    }

    public static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        var client = Minecraft.getInstance();
        if (!camera.initialized || camera.pos == null || level == null || level != client.level) return;
        var snapshot = snapshot();
        if (snapshot.isEmpty()) return;
        Map<BlockPos, Integer> lights = new HashMap<>();
        Map<BlockPos, Integer> anchorLights = new HashMap<>();
        Map<Identifier, Boolean> textures = new HashMap<>();
        for (var draw : snapshot) {
            var mesh = draw.geometry();
            if (!level.hasChunkAt(mesh.first()) && !level.hasChunkAt(mesh.second())) continue;
            // Keep the descriptor across pack reloads. A missing texture can become available
            // without a replacement packet, and identical server publications are coalesced.
            if (!textures.computeIfAbsent(mesh.texture(), id -> client.getResourceManager().getResource(id).isPresent()))
                continue;
            new Frame(draw.key(), mesh, lighting(level, mesh, lights, anchorLights)).submit(pose, collector, camera);
        }
    }

    /** Immutable inputs to the actual geometry submission, observed only by the optional test adapter. */
    public record Frame(Identifier key, Geometry mesh, int[][] packed) {
        public Map<String, Object> submitted() {
            var vertices = new float[mesh.quads().size()][4][5];
            var weights = new float[mesh.quads().size()][4];
            var lightSamples = new ArrayList<List<Double>>();
            for (int q = 0; q < mesh.quads().size(); q++) {
                var quad = mesh.quads().get(q);
                if (quad.lightSample() != null) {
                    var sample = quad.lightSample();
                    lightSamples.add(List.of(sample.x, sample.y, sample.z));
                }
                for (int v = 0; v < 4; v++) {
                    var vertex = quad.vertices().get(v);
                    vertices[q][v] = new float[]{vertex.x(), vertex.y(), vertex.z(), vertex.u(), vertex.v()};
                    if (!quad.weights().isEmpty()) weights[q][v] = quad.weights().get(v);
                }
            }
            return Map.of("texture", mesh.texture().toString(), "quads", mesh.quads().size(),
                    "origin", List.of(mesh.origin().x, mesh.origin().y, mesh.origin().z),
                    "anchors", List.of(List.of(mesh.first().getX(), mesh.first().getY(), mesh.first().getZ()),
                            List.of(mesh.second().getX(), mesh.second().getY(), mesh.second().getZ())),
                    "color", Integer.toUnsignedLong(mesh.color()), "lighting", mesh.lighting(),
                    "packed_light", packed, "vertices", vertices, "light_weights", weights,
                    "light_samples", lightSamples);
        }

        public void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
            var offset = mesh.origin().subtract(camera.pos);
            pose.pushPose();
            pose.translate(offset.x, offset.y, offset.z);
            int color = mesh.color();
            collector.submitCustomGeometry(pose, RenderTypes.entityTranslucent(mesh.texture()), (matrix, out) -> {
                for (int q = 0; q < mesh.quads().size(); q++) {
                    var quad = mesh.quads().get(q);
                    for (int v = 0; v < 4; v++) {
                        var vertex = quad.vertices().get(v);
                        out.addVertex(matrix, vertex.x(), vertex.y(), vertex.z())
                                .setColor((color >>> 16) & 255, (color >>> 8) & 255, color & 255, color >>> 24)
                                .setUv(vertex.u(), vertex.v()).setOverlay(OverlayTexture.NO_OVERLAY)
                                .setLight(packed[q][v]).setNormal(matrix, quad.nx(), quad.ny(), quad.nz());
                    }
                }
            });
            pose.popPose();
        }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "world_mesh"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    int size = buf.readableBytes();
                    if (size > MAX_PACKET) {
                        buf.skipBytes(size);
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[size];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
