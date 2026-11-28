package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.CameraType;
import net.minecraft.client.Minecraft;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;

/** Released landing camera impulse: quadratic decay, proximity and accessibility scaling. */
public final class CameraImpulse {
    private static int remaining, total;
    private static float intensity;
    private static Object level;

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.player == null || client.level == null) return;
            resetWorld(client);
            try {
                var data = JsonParser.parseString(new String(packet.bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                var at = data.getAsJsonArray("origin");
                var origin = new Vec3(at.get(0).getAsDouble(), at.get(1).getAsDouble(), at.get(2).getAsDouble());
                float radius = data.get("radius").getAsFloat(), power = data.get("intensity").getAsFloat();
                int duration = data.get("duration").getAsInt();
                double distance = client.player.position().distanceTo(origin);
                if (!Double.isFinite(distance) || !Float.isFinite(radius) || radius <= 0
                        || distance > radius || !Float.isFinite(power) || power <= 0
                        || duration <= 0 || duration > 1800) return;
                float proximity = 1.0f - Math.clamp((float)(distance / radius), 0, 1);
                intensity = Math.max(intensity, power * (0.35f + proximity * 0.65f));
                total = Math.max(total, duration);
                remaining = Math.max(remaining, duration);
            } catch (RuntimeException ignored) {}
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            if (!client.isPaused() && remaining > 0 && --remaining == 0) clear();
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> clear());
    }

    private static void resetWorld(Minecraft client) {
        if (level != client.level) { level = client.level; clear(); }
    }

    private static void clear() {
        remaining = total = 0;
        intensity = 0;
    }

    public static Vec3 sample(float partial) {
        if (remaining <= 0 || total <= 0) return Vec3.ZERO;
        var client = Minecraft.getInstance();
        float left = Math.clamp(remaining - partial, 0, total);
        float life = left / total, elapsed = total - left;
        double scale = intensity * life * life * client.options.screenEffectScale().get()
                * (client.options.getCameraType() == CameraType.FIRST_PERSON ? 1.35 : 1.0);
        return new Vec3(0, Math.sin(elapsed * 4.10 + 0.65) * 0.07 * scale,
                Math.sin(elapsed * 3.35 + 1.20) * 0.11 * scale);
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "camera_impulse"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > 1024) { buf.skipBytes(buf.readableBytes()); return new Packet(new byte[0]); }
                    byte[] bytes = new byte[buf.readableBytes()]; buf.readBytes(bytes); return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
