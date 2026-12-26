package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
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
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector3f;

/** Ephemeral local geometry; never inserts an entity into the client or server level. */
public final class PrivateMeshes {
    private static final int MAX_PACKET = 14400, MAX_QUADS = 128, MAX_LEASES = 8;
    private static final int FIRST_PERSON = 1, WORLD_LIGHT = 2, INTERPOLATE = 4, STRIP_LIGHT = 8;
    private static final long FRAME_INTERVAL = 50_000_000L;
    private static final Map<Identifier, Lease> leases = new LinkedHashMap<>();
    // Published from the client thread; rendering consumes only immutable snapshots.
    private static volatile List<DrawLease> visible = List.of();
    private static volatile Map<String, Object> presentationAlphaProbe = Map.of();
    private static volatile Object level;
    private static long tick;
    private static final Identifier QUILL_SNAPSHOT = Identifier.parse("create:schematic_quill/snapshot");
    private static SchematicQuillPreview.Receipt quillReceipt;

    record Vertex(float x, float y, float z, float u, float v) {}
    record Quad(List<Vertex> vertices, float nx, float ny, float nz, Vec3 lightSample) {}
    record Geometry(Identifier texture, Vec3 origin, int color, int flags, List<Quad> quads) {
        boolean firstPersonOnly() { return (flags & FIRST_PERSON) != 0; }
        boolean worldLight() { return (flags & WORLD_LIGHT) != 0; }
        boolean stripLight() { return (flags & STRIP_LIGHT) != 0; }
    }
    record Update(Identifier key, Identifier dimension, int ttl, Geometry geometry) {}
    private record DrawLease(Identifier key, Lease lease) {}
    record Lease(Geometry previous, Geometry geometry, long started, long deadline) {
        Geometry sample(long now) {
            if (previous == null || now - started >= FRAME_INTERVAL) return geometry;
            return blend(previous, geometry, Math.max(0., (double)(now - started) / FRAME_INTERVAL));
        }
    }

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
                if (SchematicQuillPreview.snapshotKey(update.key())) quillReceipt = null;
            } else {
                Geometry mesh = update.geometry();
                if (client.getResourceManager().getResource(mesh.texture()).isEmpty()) return;
                if (!leases.containsKey(update.key()) && leases.size() >= MAX_LEASES) return;
                if (SchematicQuillPreview.snapshotKey(update.key())) {
                    quillReceipt = SchematicQuillPreview.decode(update.key(), mesh);
                    if (quillReceipt == null) {
                        leases.remove(update.key());
                        publish();
                        return;
                    }
                }
                leases.put(update.key(), replace(leases.get(update.key()), mesh, System.nanoTime(), tick + update.ttl()));
            }
            publish();
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            if (client.level == null) return;
            tick++;
            if (leases.values().removeIf(lease -> tick >= lease.deadline())) publish();
            if (!leases.containsKey(QUILL_SNAPSHOT)) quillReceipt = null;
            SchematicQuillPreview.tick(client, quillReceipt);
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> reset());
    }

    private static void publish() {
        visible = leases.entrySet().stream()
                .filter(e -> !SchematicQuillPreview.snapshotKey(e.getKey()))
                .map(e -> new DrawLease(e.getKey(), e.getValue())).toList();
    }

    private static void reset() {
        leases.clear();
        quillReceipt = null;
        SchematicQuillPreview.reset();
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

    static Identifier identifier(ByteBuffer in) {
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

    static double coordinate(double value, double limit) {
        if (!Double.isFinite(value) || Math.abs(value) > limit) throw new IllegalArgumentException("mesh coordinate");
        return value;
    }

    static Update decode(byte[] packet) {
        if (packet.length > MAX_PACKET) return null;
        try {
            ByteBuffer in = ByteBuffer.wrap(packet);
            int version = Byte.toUnsignedInt(in.get());
            if (version < 1 || version > 3) return null;
            boolean sampled = version == 3;
            Identifier key = identifier(in);
            Identifier dimension = identifier(in);
            int ttl = Byte.toUnsignedInt(in.get());
            if (ttl == 0) return in.hasRemaining() ? null : new Update(key, dimension, 0, null);
            if (ttl > 40) return null;
            int flags = Byte.toUnsignedInt(in.get());
            int allowedFlags = version == 1 ? FIRST_PERSON : FIRST_PERSON | WORLD_LIGHT | INTERPOLATE;
            if (version == 2) allowedFlags |= STRIP_LIGHT;
            if ((flags & ~allowedFlags) != 0
                    || (sampled || (flags & STRIP_LIGHT) != 0) && (flags & WORLD_LIGHT) == 0) return null;
            Identifier texture = identifier(in);
            if (!texture.getPath().startsWith("textures/") || !texture.getPath().endsWith(".png")) return null;
            int color = in.getInt();
            Vec3 origin = new Vec3(coordinate(in.getDouble(), 30_000_000),
                    coordinate(in.getDouble(), 30_000_000), coordinate(in.getDouble(), 30_000_000));
            int count = Short.toUnsignedInt(in.getShort());
            if (count < 1 || count > MAX_QUADS || in.remaining() != count * (sampled ? 104 : 80)) return null;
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
                Vec3 lightSample = sampled ? new Vec3(coordinate(in.getDouble(), 256),
                        coordinate(in.getDouble(), 256), coordinate(in.getDouble(), 256)) : null;
                quads.add(new Quad(List.copyOf(vertices), normal.x(), normal.y(), normal.z(), lightSample));
            }
            return new Update(key, dimension, ttl, new Geometry(texture, origin, color, flags, List.copyOf(quads)));
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    static Lease replace(Lease prior, Geometry next, long now, long deadline) {
        if (prior != null && prior.geometry().equals(next))
            return new Lease(prior.previous(), next, prior.started(), deadline);
        if (prior == null || (next.flags() & INTERPOLATE) == 0)
            return new Lease(null, next, now, deadline);
        var before = prior.sample(now);
        if (!compatible(before, next)) return new Lease(null, next, now, deadline);
        return new Lease(before, next, now, deadline);
    }

    private static boolean compatible(Geometry a, Geometry b) {
        if (!a.texture().equals(b.texture()) || a.color() != b.color()
                || (a.flags() & ~INTERPOLATE) != (b.flags() & ~INTERPOLATE)
                || a.quads().size() != b.quads().size()) return false;
        for (int i = 0; i < a.quads().size(); i++) {
            var aq = a.quads().get(i);
            var bq = b.quads().get(i);
            if ((aq.lightSample() == null) != (bq.lightSample() == null)) return false;
            for (int v = 0; v < 4; v++) {
                var av = aq.vertices().get(v);
                var bv = bq.vertices().get(v);
                if (av.u() != bv.u() || av.v() != bv.v()) return false;
            }
        }
        return true;
    }

    private static float lerp(float a, float b, double t) { return (float)(a + (b - a) * t); }

    static Geometry blend(Geometry before, Geometry after, double t) {
        var quads = new ArrayList<Quad>(after.quads().size());
        for (int i = 0; i < after.quads().size(); i++) {
            var a = before.quads().get(i);
            var b = after.quads().get(i);
            var vertices = new ArrayList<Vertex>(4);
            for (int v = 0; v < 4; v++) {
                var x = a.vertices().get(v);
                var y = b.vertices().get(v);
                vertices.add(new Vertex(lerp(x.x(), y.x(), t), lerp(x.y(), y.y(), t),
                        lerp(x.z(), y.z(), t), y.u(), y.v()));
            }
            var x = vertices.get(0);
            var y = vertices.get(1);
            var z = vertices.get(2);
            var normal = new Vector3f(y.x()-x.x(), y.y()-x.y(), y.z()-x.z())
                    .cross(z.x()-x.x(), z.y()-x.y(), z.z()-x.z());
            // A folding strip can collapse between valid endpoints. Snap the
            // whole update instead of submitting invalid geometry.
            if (normal.lengthSquared() < 1e-12f) return after;
            normal.normalize();
            var lightSample = a.lightSample() == null ? null : a.lightSample().lerp(b.lightSample(), t);
            quads.add(new Quad(List.copyOf(vertices), normal.x(), normal.y(), normal.z(), lightSample));
        }
        return new Geometry(after.texture(), before.origin().lerp(after.origin(), t),
                after.color(), after.flags(), List.copyOf(quads));
    }

    static Vec3 lightPosition(Geometry mesh, Quad quad, int index) {
        if (quad.lightSample() != null) return mesh.origin().add(quad.lightSample());
        var vertex = quad.vertices().get(index);
        if (!mesh.stripLight()) return mesh.origin().add(vertex.x(), vertex.y(), vertex.z());
        var other = quad.vertices().get(index ^ 1);
        return mesh.origin().add((vertex.x() + other.x()) * .5,
                (vertex.y() + other.y()) * .5, (vertex.z() + other.z()) * .5);
    }

    private static int[][] lighting(ClientLevel level, Geometry mesh, Map<BlockPos, Integer> cache) {
        int[][] result = new int[mesh.quads().size()][4];
        for (int q = 0; q < mesh.quads().size(); q++)
            for (int v = 0; v < 4; v++) {
                if (!mesh.worldLight()) result[q][v] = 0xF000F0;
                else if (level != null) {
                    var pos = BlockPos.containing(lightPosition(mesh, mesh.quads().get(q), v));
                    result[q][v] = cache.computeIfAbsent(pos, p -> level.hasChunkAt(p)
                            ? LightCoordsUtil.getLightCoords(level, p) : 0);
                }
            }
        return result;
    }

    public static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        presentationAlphaProbe = Map.of();
        var snapshot = visible;
        if (!camera.initialized || camera.pos == null) return;
        var clientLevel = Minecraft.getInstance().level;
        if (clientLevel == null || level != clientLevel) return;
        SchematicQuillPreview.submit(pose, collector, camera);
        if (snapshot.isEmpty()) return;
        long now = System.nanoTime();
        Map<BlockPos, Integer> lights = new HashMap<>();
        for (var draw : snapshot) {
            var lease = draw.lease();
            var mesh = lease.sample(now);
            if (mesh.firstPersonOnly() && !camera.isFirstPerson) continue;
            // Sample world light now on the client thread, not in the deferred
            // vertex submission callback. Reuse samples within this frame.
            var packed = lighting(clientLevel, mesh, lights);
            boolean intermediate = lease.previous() != null
                    && now > lease.started() && now - lease.started() < FRAME_INTERVAL
                    && !mesh.equals(lease.previous()) && !mesh.equals(lease.geometry());
            new Frame(draw.key(), mesh, packed, intermediate)
                    .submit(pose, collector, camera);
        }
    }

    /** Immutable inputs to the real custom-geometry submission. */
    public record Frame(Identifier key, Geometry mesh, int[][] packed, boolean intermediate) {
        /** Read-only diagnostic used by the optional client test adapter. */
        public Map<String, Object> submitted() {
            Map<String, Object> data = Map.of("texture", mesh.texture().toString(), "quads", mesh.quads().size(),
                    "world_light", mesh.worldLight(), "strip_light", mesh.stripLight(),
                    "origin", List.of(mesh.origin().x, mesh.origin().y, mesh.origin().z),
                    "intermediate", intermediate, "packed_light", packed);
            if (!SchematicQuillPreview.renderedKey(key) && !ChassisRangePreview.renderedKey(key)) return data;
            // Outline observations: actual emitted vertex bounds
            // and UV maxima rounded to 1/128 units, not inferred selection NBT.
            long[] lo = {Long.MAX_VALUE, Long.MAX_VALUE, Long.MAX_VALUE};
            long[] hi = {Long.MIN_VALUE, Long.MIN_VALUE, Long.MIN_VALUE};
            long u = 0, v = 0;
            for (var quad : mesh.quads()) {
                for (var vertex : quad.vertices()) {
                    long[] xyz = {Math.round((mesh.origin().x + vertex.x()) * 128),
                            Math.round((mesh.origin().y + vertex.y()) * 128),
                            Math.round((mesh.origin().z + vertex.z()) * 128)};
                    for (int axis = 0; axis < 3; axis++) {
                        lo[axis] = Math.min(lo[axis], xyz[axis]);
                        hi[axis] = Math.max(hi[axis], xyz[axis]);
                    }
                    u = Math.max(u, Math.round((double) vertex.u() * 128));
                    v = Math.max(v, Math.round((double) vertex.v() * 128));
                }
            }
            var measured = new LinkedHashMap<String, Object>(data);
            measured.put("vertex_bounds_128", List.of(lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]));
            measured.put("uv_max_128", List.of(u, v));
            measured.put("base_alpha", mesh.color() >>> 24);
            measured.put("rgb", mesh.color() & 0xffffff);
            if (mesh.quads().size() == 1) {
                var normal = mesh.quads().getFirst();
                measured.put("face_normal", List.of(normal.nx(), normal.ny(), normal.nz()));
            }
            return Map.copyOf(measured);
        }

        public void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
            var offset = mesh.origin().subtract(camera.pos);
            pose.pushPose();
            pose.translate(offset.x, offset.y, offset.z);
            int color = mesh.color();
            long wallClockMillis = System.currentTimeMillis();
            Map<String, Object> animation = PlacementPresentations.meshAlphaProbe(key, wallClockMillis);
            float placementAlpha = ((Number)animation.get("mesh_placement_alpha")).floatValue();
            int baseAlpha = color >>> 24;
            int alpha = Math.clamp(Math.round(baseAlpha * placementAlpha), 0, 255);
            var layer = SchematicQuillPreview.edgeKey(key) || ChassisRangePreview.edgeKey(key)
                    ? RenderTypes.entitySolid(mesh.texture())
                    : SchematicQuillPreview.outerFaceKey(key) || ChassisRangePreview.faceKey(key)
                    ? RenderTypes.entityTranslucentCull(mesh.texture())
                    : RenderTypes.entityTranslucent(mesh.texture());
            collector.submitCustomGeometry(pose, layer, (matrix, out) -> {
                for (int q = 0; q < mesh.quads().size(); q++) {
                    var quad = mesh.quads().get(q);
                    for (int v = 0; v < 4; v++) {
                        var vertex = quad.vertices().get(v);
                        out.addVertex(matrix, vertex.x(), vertex.y(), vertex.z())
                                .setColor((color >>> 16) & 255, (color >>> 8) & 255, color & 255, alpha)
                                .setUv(vertex.u(), vertex.v()).setOverlay(OverlayTexture.NO_OVERLAY)
                                .setLight(packed[q][v]).setNormal(matrix, quad.nx(), quad.ny(), quad.nz());
                    }
                }
            });
            if (PlacementPresentations.manages(key)) {
                var probe = new LinkedHashMap<String, Object>(animation);
                probe.put("mesh_key", key.toString());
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
