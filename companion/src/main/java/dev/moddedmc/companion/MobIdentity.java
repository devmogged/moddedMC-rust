package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.UUID;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;

/** A stable species for one tracking interval, independent of animation updates. */
public record MobIdentity(int entity, UUID uuid, Identifier kind) {
    private static final int HEADER = 1 + Integer.BYTES + 2 * Long.BYTES;
    private static final int MAX_PACKET = 32768;

    public interface Holder {
        void moddedmc$setMobIdentity(MobIdentity identity);
        MobIdentity moddedmc$mobIdentity();
    }

    boolean matches(int id, UUID current) {
        return entity == id && uuid.equals(current);
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var level = context.client().level;
            if (!Companion.canUseMobIdentity() || level == null) return;
            var identity = decode(packet.bytes());
            if (identity == null) return;
            var mob = level.getEntity(identity.entity());
            if (mob instanceof Holder holder && !mob.isRemoved() && identity.matches(mob.getId(), mob.getUUID()))
                holder.moddedmc$setMobIdentity(identity);
        });
    }

    static MobIdentity decode(byte[] bytes) {
        if (bytes.length <= HEADER || bytes.length > MAX_PACKET) return null;
        var data = ByteBuffer.wrap(bytes);
        if (data.get() != 1) return null;
        int entity = data.getInt();
        var uuid = new UUID(data.getLong(), data.getLong());
        var text = new String(bytes, HEADER, data.remaining(), StandardCharsets.US_ASCII);
        var kind = Identifier.tryParse(text);
        if (entity < 0 || kind == null || kind.getNamespace().equals("minecraft")
                || kind.getPath().isEmpty() || !text.equals(kind.toString())) return null;
        return new MobIdentity(entity, uuid, kind);
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "mob_identity"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    if (buf.readableBytes() > MAX_PACKET) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });

        @Override public Type<Packet> type() { return TYPE; }
    }
}
