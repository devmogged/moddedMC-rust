package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;

/** A short server-controlled scale for the local first-person world camera. */
public final class LocalFov {
    private static final int LENGTH = 11;
    private static Lease lease;

    record Update(int entity, float scale, int ticks) {}
    private record Lease(ClientLevel level, Entity player, float scale, long end) {}

    static Update decode(byte[] bytes) {
        if (bytes.length != LENGTH || bytes[0] != 1) return null;
        var data = ByteBuffer.wrap(bytes, 1, LENGTH - 1);
        int entity = data.getInt();
        float scale = data.getFloat();
        int ticks = Short.toUnsignedInt(data.getShort());
        return entity < 0 || !Float.isFinite(scale) || scale < 0.05f || scale > 4f || ticks > 1200
                ? null : new Update(entity, scale, ticks);
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> lease = null);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            var update = decode(packet.bytes);
            if (!Companion.negotiated() || update == null || client.level == null || client.player == null
                    || update.entity() != client.player.getId()) return;
            lease = update.ticks() == 0 ? null : new Lease(client.level, client.player, update.scale(),
                    client.level.getGameTime() + update.ticks());
        });
    }

    public static float apply(Entity camera, boolean detached, float vanilla) {
        if (lease == null) return vanilla;
        var client = Minecraft.getInstance();
        if (lease.level != client.level || lease.player != client.player || !lease.player.isAlive()
                || lease.level.getGameTime() >= lease.end) {
            lease = null;
            return vanilla;
        }
        return detached || camera != lease.player ? vanilla : Math.clamp(vanilla * lease.scale, 1f, 179f);
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "local_fov"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    int length = buf.readableBytes();
                    if (length != LENGTH) {
                        buf.skipBytes(length);
                        return new Packet(new byte[0]);
                    }
                    var bytes = new byte[length];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
