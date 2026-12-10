package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.util.HashMap;
import java.util.Map;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Interaction;

/** Opt-in prediction for exact native interaction carriers, never vanilla actors globally. */
public final class ActorUsePrediction {
    private static final int VERSION = 1;
    private static final int PACKET_BYTES = 21;
    private static final long LEASE = 1200;
    private static final Map<Integer, Entry> ACTORS = new HashMap<>();
    private static ClientLevel level;

    private record Entry(UUID uuid, long received) {}
    record Update(int id, UUID uuid) {
        boolean matches(int entityId, UUID identity) {
            return id == entityId && uuid.equals(identity);
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            updateLevel(context.client());
            if (!Companion.negotiated() || level == null) return;
            var update = decode(packet.bytes());
            if (update == null) return;
            var entity = level.getEntity(update.id());
            if (entity != null && (!(entity instanceof Interaction)
                    || !update.matches(entity.getId(), entity.getUUID()))) return;
            ACTORS.put(update.id(), new Entry(update.uuid(), level.getGameTime()));
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            updateLevel(client);
            if (level == null) return;
            ACTORS.entrySet().removeIf(pair -> {
                var entry = pair.getValue();
                var entity = level.getEntity(pair.getKey());
                return level.getGameTime() - entry.received() > LEASE
                        || (entity != null && (entity.isRemoved() || !entity.getUUID().equals(entry.uuid())));
            });
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear());
    }

    private static void updateLevel(Minecraft client) {
        if (level != client.level) {
            clear();
            level = client.level;
        }
    }

    private static void clear() {
        ACTORS.clear();
        level = null;
    }

    public static boolean emptyHandOnly(Interaction actor) {
        updateLevel(Minecraft.getInstance());
        if (!Companion.negotiated() || level == null || actor.isRemoved()
                || level.getEntity(actor.getId()) != actor) return false;
        var entry = ACTORS.get(actor.getId());
        return entry != null && entry.uuid().equals(actor.getUUID())
                && level.getGameTime() - entry.received() <= LEASE;
    }

    // Fixed-size big-endian payload: version, signed entity ID, then the UUID bytes.
    static Update decode(byte[] bytes) {
        if (bytes.length != PACKET_BYTES) return null;
        var data = ByteBuffer.wrap(bytes);
        if (data.get() != VERSION) return null;
        int id = data.getInt();
        var uuid = new UUID(data.getLong(), data.getLong());
        return id >= 0 ? new Update(id, uuid) : null;
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "actor_use_prediction"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    if (buf.readableBytes() != PACKET_BYTES) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[PACKET_BYTES];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
