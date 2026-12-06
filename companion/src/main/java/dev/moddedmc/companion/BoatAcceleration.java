package dev.moddedmc.companion;

import java.nio.ByteBuffer;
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
import net.minecraft.world.entity.vehicle.boat.AbstractBoat;

/** A connection-local acceleration policy for the current vanilla boat. */
public final class BoatAcceleration {
    private static final int LENGTH = 25;
    private static final int LEASE_TICKS = 16;
    private static Lease active;
    private static int remaining;

    private BoatAcceleration() {}

    record Lease(int id, UUID uuid, float factor) {
        static Lease read(byte[] bytes) {
            if (bytes.length != LENGTH || bytes[0] != 1) return null;
            var buf = ByteBuffer.wrap(bytes).position(1);
            int entity = buf.getInt();
            var uuid = new UUID(buf.getLong(), buf.getLong());
            float factor = buf.getFloat();
            return factor >= .05f && factor <= 1 ? new Lease(entity, uuid, factor) : null;
        }

        boolean matches(int entity, UUID identity) {
            return id == entity && uuid.equals(identity);
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            if (!Companion.negotiated()) return;
            var player = context.client().player;
            var lease = Lease.read(packet.bytes);
            if (lease != null && player != null && player.getVehicle() instanceof AbstractBoat boat
                    && boat.getControllingPassenger() == player && lease.matches(boat.getId(), boat.getUUID())) {
                active = lease;
                remaining = LEASE_TICKS;
            }
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            if (active != null && (!(client.player != null && client.player.getVehicle() instanceof AbstractBoat boat
                    && active.matches(boat.getId(), boat.getUUID())) || --remaining <= 0)) active = null;
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> active = null);
    }

    public static float scale(AbstractBoat boat, float value) {
        if (active == null) return value;
        var player = Minecraft.getInstance().player;
        return player != null && player.getVehicle() == boat
                && boat.getControllingPassenger() == player
                && active.matches(boat.getId(), boat.getUUID()) ? value * active.factor : value;
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "boat_acceleration"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() != LENGTH) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    var bytes = new byte[LENGTH];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });

        @Override public Type<Packet> type() { return TYPE; }
    }
}
