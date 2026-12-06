package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;

/** Bounded client-local fade and direction state for server-authorized placement targets. */
public final class PlacementPresentations {
    private static final int MAX_PACKET = 1024, MAX_LEASES = 8, MAX_TTL = 40;
    private static final double CYCLE_MILLIS = 2500.0;
    private static final Map<Identifier, Lease> leases = new LinkedHashMap<>();
    private static final LinkedHashSet<Identifier> managedKeys = new LinkedHashSet<>();
    private static volatile Set<Identifier> managedSnapshot = Set.of();
    private static volatile Map<Identifier, LeaseView> visible = Map.of();
    private static Object level;
    private static long tick;
    private static volatile Map<String, Object> lastDraw = Map.of();

    record Update(Identifier key, Identifier dimension, int ttl, boolean valid, int cue, float opacity, boolean pulse,
                  Identifier texture, Vec3 target) {}
    record LeaseView(Identifier key, Identifier dimension, long deadline, boolean valid, int cue,
                     float opacity, boolean pulse, Identifier texture, Vec3 target, int activation, float angle) {
        LeaseView withAnimation(int nextActivation, float nextAngle) {
            return new LeaseView(key, dimension, deadline, valid, cue, opacity, pulse, texture, target, nextActivation, nextAngle);
        }
    }
    private record Lease(LeaseView view) {}

    private PlacementPresentations() {}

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
                if (!leases.containsKey(update.key()) && leases.size() >= MAX_LEASES) return;
                if (update.cue() == 2 && client.getResourceManager().getResource(update.texture()).isEmpty()) return;
                rememberManagedKey(update.key());
                Lease old = leases.get(update.key());
                int activation = old == null ? 0 : old.view().activation();
                float angle = old == null ? 0 : old.view().angle();
                var next = new LeaseView(update.key(), update.dimension(), tick + update.ttl(), update.valid(),
                        update.cue(), update.opacity(), update.pulse(), update.texture(), update.target(), activation, angle);
                leases.put(update.key(), new Lease(next));
            }
            publish();
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            if (client.level == null) return;
            tick++;
            boolean changed = false;
            for (var entry : leases.entrySet()) {
                LeaseView view = entry.getValue().view();
                int activation = advanceActivation(view.activation(), view.valid());
                entry.setValue(new Lease(view.withAnimation(activation, view.angle())));
                changed |= activation != view.activation();
            }
            changed |= leases.values().removeIf(lease -> tick >= lease.view().deadline());
            if (changed) publish();
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> reset());
    }

    private static void publish() {
        var snapshot = new LinkedHashMap<Identifier, LeaseView>();
        leases.forEach((key, lease) -> snapshot.put(key, lease.view()));
        visible = Map.copyOf(snapshot);
    }

    private static void rememberManagedKey(Identifier key) {
        managedKeys.remove(key);
        managedKeys.add(key);
        while (managedKeys.size() > MAX_LEASES) managedKeys.remove(managedKeys.iterator().next());
        managedSnapshot = Set.copyOf(managedKeys);
    }

    private static void reset() {
        leases.clear();
        managedKeys.clear();
        managedSnapshot = Set.of();
        visible = Map.of();
        lastDraw = Map.of();
        tick = 0;
        level = null;
    }

    private static void resetWorld(Minecraft client) {
        if (level != client.level) {
            reset();
            level = client.level;
        }
    }

    static float alpha(Identifier key, long wallClockMillis) {
        LeaseView view = visible.get(key);
        if (view == null) return managedSnapshot.contains(key) ? 0.0f : 1.0f;
        return alpha(view.activation(), wallClockMillis, view.opacity(), view.pulse());
    }

    static boolean manages(Identifier key) { return managedSnapshot.contains(key); }

    static Map<String, Object> meshAlphaProbe(Identifier key, long wallClockMillis) {
        LeaseView view = visible.get(key);
        if (view == null) {
            float alpha = managedSnapshot.contains(key) ? 0.0f : 1.0f;
            return Map.of("mesh_placement_alpha", alpha, "mesh_activation", 0,
                    "mesh_opacity", 0.0f, "mesh_periodic", false);
        }
        return Map.of("mesh_placement_alpha", alpha(view.activation(), wallClockMillis, view.opacity(), view.pulse()),
                "mesh_activation", view.activation(), "mesh_opacity", view.opacity(),
                "mesh_periodic", view.pulse());
    }

    static float alpha(int activation, long wallClockMillis) {
        return alpha(activation, wallClockMillis, 1.0f);
    }

    static float alpha(int activation, long wallClockMillis, float opacity) {
        return alpha(activation, wallClockMillis, opacity, true);
    }

    static float alpha(int activation, long wallClockMillis, float opacity, boolean pulse) {
        double phase = Math.floorMod(wallClockMillis, 2500L) / CYCLE_MILLIS;
        double wave = pulse ? 0.55 - 0.2 * Math.cos(2.0 * Math.PI * phase) : 1.0;
        return (float)(wave * opacity * Math.clamp(activation / 10.0, 0.0, 1.0));
    }

    static int advanceActivation(int activation, boolean valid) {
        return valid ? Math.min(10, activation + 1) : Math.max(0, activation - 2);
    }

    static int directionFrame(double angle) {
        double turn = Math.floorMod(Math.round(angle / (Math.PI / 8.0)), 16);
        return (int)turn;
    }

    static double chaseAngle(double current, double target) {
        double delta = Math.atan2(Math.sin(target - current), Math.cos(target - current));
        return current + delta * 0.25;
    }

    public static void drawHud(GuiGraphicsExtractor graphics, DeltaTracker delta) {
        lastDraw = Map.of();
        var client = Minecraft.getInstance();
        if (client.player == null || client.level == null || client.gui.hud.isHidden() || client.gui.screen() != null) return;
        float partialTick = delta.getGameTimeDeltaPartialTick(false);
        Vec3 look = client.player.getViewVector(partialTick);
        Vec3 up = new Vec3(0, 1, 0);
        Vec3 right = look.cross(up).normalize();
        var current = visible.values().stream().filter(v -> v.cue() != 0 && tick < v.deadline())
                .max((a, b) -> Long.compare(a.deadline(), b.deadline())).orElse(null);
        if (current == null) return;
        float fade = alpha(current.activation(), System.currentTimeMillis(), current.opacity(), current.pulse());
        float cueAlpha = fade * fade;
        Vec3 toward = current.target().subtract(client.player.getEyePosition(partialTick)).normalize();
        double targetAngle = Math.atan2(toward.dot(right), toward.dot(look));
        double angle = chaseAngle(current.angle(), targetAngle);
        current = current.withAnimation(current.activation(), (float)angle);
        leases.put(current.key(), new Lease(current));
        publish();
        int extent = 18, size = 9;
        int x = graphics.guiWidth() / 2 + (int)Math.round(Math.sin(angle) * extent) - size / 2;
        int y = graphics.guiHeight() / 2 - (int)Math.round(Math.cos(angle) * extent) - size / 2;
        long phaseMillis = Math.floorMod(System.currentTimeMillis(), 2500L);
        lastDraw = Map.ofEntries(
                Map.entry("key", current.key().toString()),
                Map.entry("visible", fade > 0),
                Map.entry("alpha", fade),
                Map.entry("opacity", current.opacity()),
                Map.entry("periodic", current.pulse()),
                Map.entry("cue_alpha", cueAlpha),
                Map.entry("angle", angle),
                Map.entry("frame", directionFrame(angle)),
                Map.entry("x", x),
                Map.entry("y", y),
                Map.entry("activation", current.activation()),
                Map.entry("tick", tick),
                Map.entry("phase_millis", phaseMillis));
        if (current.cue() == 2) {
            int frame = directionFrame(angle);
            int color = (Math.clamp(Math.round(cueAlpha * 255.0f), 0, 255) << 24) | 0x00ffffff;
            graphics.blit(RenderPipelines.GUI_TEXTURED, current.texture(), x, y, 0, frame * 16,
                    size, size, 16, 256, color);
        } else if (current.cue() == 1 && fade > 0) {
            var pose = graphics.pose();
            pose.pushMatrix();
            try {
                pose.translate(x + size / 2.0f, y + size / 2.0f);
                pose.rotate((float)angle);
                int color = Math.clamp(Math.round(cueAlpha * 255.0f), 0, 255) << 24 | 0x00ffffff;
                graphics.fill(-1, -4, 1, 4, color);
                graphics.fill(-3, -4, 3, -2, color);
                graphics.fill(-3, -4, -1, -1, color);
                graphics.fill(1, -4, 3, -1, color);
            } finally {
                pose.popMatrix();
            }
        }
    }

    /** Reports the last HUD draw and private-mesh alpha submitted to the isolated client testkit. */
    public static Map<String, Object> probe() {
        var result = new LinkedHashMap<String, Object>(lastDraw);
        result.putAll(PrivateMeshes.presentationAlphaProbe());
        return Map.copyOf(result);
    }

    static Update decode(byte[] packet) {
        if (packet.length > MAX_PACKET) return null;
        try {
            ByteBuffer in = ByteBuffer.wrap(packet);
            if (in.get() != 1) return null;
            Identifier key = identifier(in);
            Identifier dimension = identifier(in);
            int ttl = Byte.toUnsignedInt(in.get());
            if (ttl == 0) return in.hasRemaining() ? null : new Update(key, dimension, 0, false, 0, 0.0f, false, null, Vec3.ZERO);
            if (ttl > MAX_TTL) return null;
            int valid = Byte.toUnsignedInt(in.get()), cue = Byte.toUnsignedInt(in.get());
            if (valid > 1 || cue > 2) return null;
            float opacity = in.getFloat();
            if (!Float.isFinite(opacity) || opacity < 0.0f || opacity > 1.0f) return null;
            int pulse = Byte.toUnsignedInt(in.get());
            if (pulse > 1) return null;
            Identifier texture = cue == 2 ? identifier(in) : null;
            if (texture != null && (!texture.getPath().startsWith("textures/") || !texture.getPath().endsWith(".png"))) return null;
            Vec3 target = new Vec3(coordinate(in.getDouble()), coordinate(in.getDouble()), coordinate(in.getDouble()));
            if (in.hasRemaining()) return null;
            return new Update(key, dimension, ttl, valid == 1, cue, opacity, pulse == 1, texture, target);
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    private static Identifier identifier(ByteBuffer in) {
        int length = Short.toUnsignedInt(in.getShort());
        if (length == 0 || length > 256 || length > in.remaining()) throw new IllegalArgumentException("identifier length");
        byte[] bytes = new byte[length];
        in.get(bytes);
        String name = new String(bytes, StandardCharsets.US_ASCII);
        var id = Identifier.tryParse(name);
        if (id == null || !id.toString().equals(name)) throw new IllegalArgumentException("identifier");
        return id;
    }

    private static double coordinate(double value) {
        if (!Double.isFinite(value) || Math.abs(value) > 30_000_000.0) throw new IllegalArgumentException("target");
        return value;
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "placement_presentation"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    int size = buf.readableBytes();
                    if (size > MAX_PACKET) { buf.skipBytes(size); return new Packet(new byte[0]); }
                    byte[] bytes = new byte[size]; buf.readBytes(bytes); return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
