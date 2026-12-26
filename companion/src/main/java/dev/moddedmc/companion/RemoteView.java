package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.CameraType;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.EntityHitResult;

final class RemoteView {
    private static final Identifier ID = Identifier.fromNamespaceAndPath("moddedmc", "remote_view");
    private static int generation, target = -1;
    private static Entity attached;
    private static ClientLevel level;
    private static CameraType previous;

    private RemoteView() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(CameraPacket.TYPE, CameraPacket.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(InputPacket.TYPE, InputPacket.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(CameraPacket.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.level == null || packet.bytes.length != 8) return;
            var bytes = ByteBuffer.wrap(packet.bytes);
            int received = bytes.getInt();
            int subject = bytes.getInt();
            if (subject < 0) {
                if (generation == received) reset(client);
                return;
            }
            reset(client);
            generation = received;
            target = subject;
            level = client.level;
        });
        ClientTickEvents.END_CLIENT_TICK.register(RemoteView::tick);
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> reset(client));
    }

    private static void tick(Minecraft client) {
        if (target < 0) return;
        var player = client.player;
        if (player == null || client.level != level || !player.isAlive() || player.isShiftKeyDown()
                || (attached != null && (attached.isRemoved() || client.getCameraEntity() != attached))) {
            send(client, false, 0, 0, -1);
            reset(client);
            return;
        }
        if (attached == null) {
            var subject = level.getEntity(target);
            if (subject == null || client.getCameraEntity() != player) return;
            attached = subject;
            previous = client.options.getCameraType();
            client.setCameraEntity(subject);
            client.options.setCameraType(CameraType.FIRST_PERSON);
        }
        float yaw = Mth.wrapDegrees(player.getYRot());
        float pitch = Math.clamp(player.getXRot(), -90, 90);
        attached.setYRot(yaw);
        attached.setXRot(pitch);
        int aimed = client.hitResult instanceof EntityHitResult hit ? hit.getEntity().getId() : -1;
        send(client, true, yaw, pitch, aimed);
    }

    private static void send(Minecraft client, boolean steering, float yaw, float pitch, int aimed) {
        if (client.getConnection() == null) return;
        var data = ByteBuffer.allocate(17).putInt(generation).put((byte) (steering ? 1 : 0))
                .putFloat(yaw).putFloat(pitch).putInt(aimed).array();
        client.getConnection().send(new ServerboundCustomPayloadPacket(new InputPacket(data)));
    }

    private static void reset(Minecraft client) {
        if (attached != null && client.getCameraEntity() == attached && client.player != null)
            client.setCameraEntity(client.player);
        if (previous != null && client.options.getCameraType() == CameraType.FIRST_PERSON)
            client.options.setCameraType(previous);
        target = -1;
        level = null;
        attached = null;
        previous = null;
    }

    private static byte[] read(FriendlyByteBuf buffer, int length) {
        if (buffer.readableBytes() != length) {
            buffer.skipBytes(buffer.readableBytes());
            return new byte[0];
        }
        byte[] bytes = new byte[length];
        buffer.readBytes(bytes);
        return bytes;
    }

    private record CameraPacket(byte[] bytes) implements CustomPacketPayload {
        static final Type<CameraPacket> TYPE = new Type<>(ID);
        static final StreamCodec<FriendlyByteBuf, CameraPacket> CODEC = StreamCodec.of(
                (buffer, packet) -> buffer.writeBytes(packet.bytes), buffer -> new CameraPacket(read(buffer, 8)));
        @Override public Type<CameraPacket> type() { return TYPE; }
    }

    private record InputPacket(byte[] bytes) implements CustomPacketPayload {
        static final Type<InputPacket> TYPE = new Type<>(ID);
        static final StreamCodec<FriendlyByteBuf, InputPacket> CODEC = StreamCodec.of(
                (buffer, packet) -> buffer.writeBytes(packet.bytes), buffer -> new InputPacket(read(buffer, 17)));
        @Override public Type<InputPacket> type() { return TYPE; }
    }
}
