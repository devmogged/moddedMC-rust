package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.util.UUID;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EntityDimensions;

/** The server's effective dimensions for the exact living carrier being tracked. */
public final class CarrierDimensions {
    private static final int VERSION = 1;
    private static final int PACKET_BYTES = 33;
    private static final float MAX_DIMENSION = 512; // Registration limit (32) times maximum scale (16).

    public record Size(float width, float height, float eyeHeight) {
        public EntityDimensions applyTo(EntityDimensions original) {
            return new EntityDimensions(width, height, eyeHeight, original.attachments(), original.fixed());
        }
    }

    public interface Holder {
        void moddedmc$setCarrierDimensions(Size size);
    }

    record Update(int entity, UUID uuid, Size size) {
        boolean matches(int id, UUID identity) {
            return entity == id && uuid.equals(identity);
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var level = context.client().level;
            if (!Companion.negotiated() || level == null) return;
            var update = decode(packet.bytes());
            if (update == null) return;
            var entity = level.getEntity(update.entity());
            if (entity instanceof Holder holder && !entity.isRemoved()
                    && update.matches(entity.getId(), entity.getUUID())) {
                holder.moddedmc$setCarrierDimensions(update.size());
            }
        });
    }

    static Update decode(byte[] bytes) {
        if (bytes.length != PACKET_BYTES) return null;
        var data = ByteBuffer.wrap(bytes);
        if (data.get() != VERSION) return null;
        int id = data.getInt();
        var uuid = new UUID(data.getLong(), data.getLong());
        float width = data.getFloat();
        float height = data.getFloat();
        float eyes = data.getFloat();
        if (id < 0 || !(width > 0 && width <= MAX_DIMENSION) || !(height > 0 && height <= MAX_DIMENSION)
                || !(eyes >= 0 && eyes <= MAX_DIMENSION)) return null;
        return new Update(id, uuid, new Size(width, height, eyes));
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "entity_dimensions"));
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
