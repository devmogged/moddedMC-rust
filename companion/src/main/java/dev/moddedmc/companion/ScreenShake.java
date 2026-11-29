package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;

/** Entity-local shake profile from ScreenShakeComponent and FabricClientEventHandler. */
public final class ScreenShake {
    private static final Map<Integer, Tremor> ACTIVE = new HashMap<>();
    private static Object level;
    private static Vec3 offsets = Vec3.ZERO;
    private static final class Tremor {
        final UUID uuid;
        float previous, amount, radius, decay, held;
        int hold;
        Tremor(UUID uuid) { this.uuid = uuid; }
        void tick() {
            previous = amount;
            if (hold > 0) {
                amount = Math.max(amount, held);
                if (--hold == 0) amount = held = 0;
            } else {
                amount = decay > 0 ? Math.max(0, amount - decay) : 0;
            }
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.level == null) return;
            resetWorld(client);
            try {
                var data = JsonParser.parseString(new String(packet.bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                int id = data.get("entity").getAsInt(), hold = data.get("hold").getAsInt();
                UUID uuid = UUID.fromString(data.get("uuid").getAsString());
                float radius = data.get("radius").getAsFloat(), intensity = data.get("intensity").getAsFloat(),
                        decay = data.get("decay").getAsFloat();
                if (!Float.isFinite(radius) || radius <= 0 || radius > 64 || !Float.isFinite(intensity)
                        || intensity < 0 || intensity > 16 || !Float.isFinite(decay) || decay < 0
                        || hold < 0 || hold > 1800) return;
                var tremor = ACTIVE.get(id);
                if (intensity == 0) {
                    if (tremor != null && uuid.equals(tremor.uuid)) ACTIVE.remove(id);
                    return;
                }
                if (tremor == null || !uuid.equals(tremor.uuid)) {
                    tremor = new Tremor(uuid);
                    ACTIVE.put(id, tremor);
                }
                tremor.radius = radius;
                tremor.decay = decay;
                if (data.has("snapshot") && data.get("snapshot").getAsBoolean()) {
                    float held = data.get("held").getAsFloat();
                    if (!Float.isFinite(held) || held < 0 || held > 16) return;
                    tremor.amount = intensity;
                    tremor.hold = hold;
                    tremor.held = held;
                    return;
                }
                tremor.amount = Math.max(tremor.amount, intensity);
                if (hold > 0) {
                    tremor.hold = Math.max(tremor.hold, hold);
                    tremor.held = Math.max(tremor.held, intensity);
                }
            } catch (RuntimeException ignored) {}
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            if (client.level == null || client.isPaused()) return;
            ACTIVE.entrySet().removeIf(entry -> {
                var tremor = entry.getValue();
                var source = client.level.getEntity(entry.getKey());
                if (source == null || !source.getUUID().equals(tremor.uuid)) return true;
                tremor.tick();
                return tremor.previous <= 0 && tremor.amount <= 0;
            });
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> ACTIVE.clear());
    }

    private static void resetWorld(Minecraft client) {
        if (level != client.level) { level = client.level; ACTIVE.clear(); offsets = Vec3.ZERO; }
    }

    public static Vec3 sample(float partial) {
        var client = Minecraft.getInstance();
        var viewer = client.getCameraEntity();
        if (client.level == null || viewer == null || ACTIVE.isEmpty()) return Vec3.ZERO;
        double nearest = 64, amount = 0;
        for (var entry : ACTIVE.entrySet()) {
            var source = client.level.getEntity(entry.getKey());
            var tremor = entry.getValue();
            if (source == null || !source.getUUID().equals(tremor.uuid)) continue;
            double distance = source.position().distanceTo(viewer.position());
            if (distance >= nearest) continue;
            nearest = distance;
            float interpolated = tremor.previous + (tremor.amount - tremor.previous) * partial;
            amount = Math.min((1 - Math.min(1, distance / tremor.radius)) * Math.max(interpolated, 0), 2);
        }
        if (amount <= 0) return Vec3.ZERO;
        double scale = amount * client.options.screenEffectScale().get();
        var result = new Vec3(offsets.x * 0.2 * scale, offsets.y * 0.2 * scale, offsets.z * 0.5 * scale);
        offsets = new Vec3(Math.random() * 2 - 1, Math.random() * 2 - 1, Math.random() * 2 - 1);
        return result;
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "screen_shake"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > 1024) { buf.skipBytes(buf.readableBytes()); return new Packet(new byte[0]); }
                    byte[] bytes = new byte[buf.readableBytes()]; buf.readBytes(bytes); return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
