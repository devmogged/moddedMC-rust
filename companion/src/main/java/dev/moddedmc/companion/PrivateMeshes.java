package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector3f;

/** Ephemeral local geometry; never inserts an entity into the client or server level. */
public final class PrivateMeshes {
    private static final int MAX_PACKET = 11200, MAX_QUADS = 128, MAX_LEASES = 8;
    private static final Map<Identifier, Lease> leases = new LinkedHashMap<>();
    // Published from the client thread; rendering consumes only immutable snapshots.
    private static volatile List<Geometry> visible = List.of();
    private static volatile Map<String, Object> presentationAlphaProbe = Map.of();
    private static Object level;
    private static long tick;

    record Vertex(float x, float y, float z, float u, float v) {}
    record Quad(List<Vertex> vertices, float nx, float ny, float nz) {}
    record Geometry(Identifier key, Identifier texture, Vec3 origin, int color, boolean firstPersonOnly, List<Quad> quads) {}
    record Update(Identifier key, Identifier dimension, int ttl, Geometry geometry) {}
    private record Lease(Geometry geometry, long deadline) {}

    private PrivateMeshes() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.level == null) return;
            resetWorld(client);
            Update update = decode(packet.bytes());
            if (update == null || !update.dimension().equals(client.level.dimension().identifier())) return;
            if (update.ttl() == 0) {
                leases.remove(update.key());
            } else {
                Geometry mesh = update.geometry();
                if (client.getResourceManager().getResource(mesh.texture()).isEmpty()) return;
                if (!leases.containsKey(update.key()) && leases.size() >= MAX_LEASES) return;
                leases.put(update.key(), new Lease(mesh, tick + update.ttl()));
            }
            publish();
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            if (client.level == null) return;
            tick++;
            if (leases.values().removeIf(lease -> tick >= lease.deadline())) publish();
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> reset());
    }

    private static void publish() {
        visible = leases.values().stream().map(Lease::geometry).toList();
    }

    private static void reset() {
        leases.clear();
        visible = List.of();
        presentationAlphaProbe = Map.of();
        tick = 0;
        level = null;
    }

    private static void resetWorld(Minecraft client) {
        if (level != client.level) {
            reset();
            level = client.level;
        }
    }

    private static Identifier identifier(ByteBuffer in) {
        int length = Short.toUnsignedInt(in.getShort());
        if (length == 0 || length > 256 || length > in.remaining()) throw new IllegalArgumentException("identifier length");
        byte[] bytes = new byte[length];
        in.get(bytes);
        String name = new String(bytes, StandardCharsets.US_ASCII);
        int colon = name.indexOf(':');
        if (colon <= 0 || colon == name.length() - 1) throw new IllegalArgumentException("identifier namespace");
        var id = Identifier.parse(name);
        if (!id.toString().equals(name) || id.getNamespace().equals(".") || id.getNamespace().equals("..")
                || List.of(id.getPath().split("/", -1)).stream().anyMatch(p -> p.isEmpty() || p.equals(".") || p.equals("..")))
            throw new IllegalArgumentException("identifier path");
        return id;
    }

    private static double coordinate(double value, double limit) {
        if (!Double.isFinite(value) || Math.abs(value) > limit) throw new IllegalArgumentException("mesh coordinate");
        return value;
    }

    static Update decode(byte[] packet) {
        if (packet.length > MAX_PACKET) return null;
        try {
            ByteBuffer in = ByteBuffer.wrap(packet);
            if (in.get() != 1) return null;
            Identifier key = identifier(in);
            Identifier dimension = identifier(in);
            int ttl = Byte.toUnsignedInt(in.get());
            if (ttl == 0) return in.hasRemaining() ? null : new Update(key, dimension, 0, null);
            if (ttl > 40) return null;
            int flags = Byte.toUnsignedInt(in.get());
            if (flags > 1) return null;
            Identifier texture = identifier(in);
            if (!texture.getPath().startsWith("textures/") || !texture.getPath().endsWith(".png")) return null;
            int color = in.getInt();
            Vec3 origin = new Vec3(coordinate(in.getDouble(), 30_000_000),
                    coordinate(in.getDouble(), 30_000_000), coordinate(in.getDouble(), 30_000_000));
            int count = Short.toUnsignedInt(in.getShort());
            if (count < 1 || count > MAX_QUADS || in.remaining() != count * 80) return null;
            var quads = new ArrayList<Quad>(count);
            for (int q = 0; q < count; q++) {
                var vertices = new ArrayList<Vertex>(4);
                for (int v = 0; v < 4; v++) {
                    vertices.add(new Vertex((float) coordinate(in.getFloat(), 256), (float) coordinate(in.getFloat(), 256),
                            (float) coordinate(in.getFloat(), 256), (float) coordinate(in.getFloat(), 256),
                            (float) coordinate(in.getFloat(), 256)));
                }
                var a = vertices.get(0);
                var b = vertices.get(1);
                var c = vertices.get(2);
                var normal = new Vector3f(b.x()-a.x(), b.y()-a.y(), b.z()-a.z())
                        .cross(c.x()-a.x(), c.y()-a.y(), c.z()-a.z());
                if (normal.lengthSquared() < 1e-12f) return null;
                normal.normalize();
                quads.add(new Quad(List.copyOf(vertices), normal.x(), normal.y(), normal.z()));
            }
            return new Update(key, dimension, ttl, new Geometry(key, texture, origin, color, flags == 1, List.copyOf(quads)));
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    public static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        if (!camera.initialized || camera.pos == null) return;
        presentationAlphaProbe = Map.of();
        for (var mesh : visible) {
            if (mesh.firstPersonOnly() && !camera.isFirstPerson) continue;
            var offset = mesh.origin().subtract(camera.pos);
            pose.pushPose();
            pose.translate(offset.x, offset.y, offset.z);
            int color = mesh.color();
            long wallClockMillis = System.currentTimeMillis();
            Map<String, Object> animation = PlacementPresentations.meshAlphaProbe(mesh.key(), wallClockMillis);
            float placementAlpha = ((Number)animation.get("mesh_placement_alpha")).floatValue();
            int baseAlpha = color >>> 24;
            int alpha = Math.clamp(Math.round(baseAlpha * placementAlpha), 0, 255);
            collector.submitCustomGeometry(pose, RenderTypes.entityTranslucent(mesh.texture()), (matrix, out) -> {
                for (var quad : mesh.quads()) {
                    for (var vertex : quad.vertices()) {
                        out.addVertex(matrix, vertex.x(), vertex.y(), vertex.z())
                                .setColor((color >>> 16) & 255, (color >>> 8) & 255, color & 255, alpha)
                                .setUv(vertex.u(), vertex.v()).setOverlay(OverlayTexture.NO_OVERLAY)
                                .setLight(0xF000F0).setNormal(matrix, quad.nx(), quad.ny(), quad.nz());
                    }
                }
            });
            if (PlacementPresentations.manages(mesh.key())) {
                var probe = new LinkedHashMap<String, Object>(animation);
                probe.put("mesh_key", mesh.key().toString());
                probe.put("mesh_alpha", alpha);
                probe.put("mesh_base_alpha", baseAlpha);
                probe.put("mesh_wall_clock_millis", wallClockMillis);
                presentationAlphaProbe = Map.copyOf(probe);
            }
            pose.popPose();
        }
    }

    static Map<String, Object> presentationAlphaProbe() { return presentationAlphaProbe; }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "private_mesh"));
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
