package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;

/** A short server-supplied HUD message for the local player's current mount. */
public final class MountHint {
    private static final int HEADER = 7;
    private static final int MAX_SIZE = HEADER + 128;
    private static Lease lease;

    record Update(int mount, int ticks, String text) {}
    private record Lease(ClientLevel level, Entity mount, long end, String text) {}

    private MountHint() {}

    static Update decode(byte[] bytes) {
        if (bytes.length < HEADER || bytes.length > MAX_SIZE || bytes[0] != 1) return null;
        var data = ByteBuffer.wrap(bytes, 1, bytes.length - 1);
        int mount = data.getInt();
        int ticks = Short.toUnsignedInt(data.getShort());
        if (mount < 0 || ticks > 300) return null;
        try {
            String text = StandardCharsets.UTF_8.newDecoder().decode(data).toString();
            if (text.codePoints().anyMatch(Character::isISOControl)) return null;
            return new Update(mount, ticks, text);
        } catch (CharacterCodingException invalid) {
            return null;
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> lease = null);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            if (!Companion.negotiated() || client.level == null || client.player == null) return;
            var update = decode(packet.bytes);
            var mount = client.player.getVehicle();
            if (update == null || mount == null || mount.getId() != update.mount()) return;
            lease = update.ticks() == 0 || update.text().isEmpty() ? null
                    : new Lease(client.level, mount, client.level.getGameTime() + update.ticks(), update.text());
        });
    }

    public static void draw(GuiGraphicsExtractor graphics) {
        if (lease == null) return;
        var client = Minecraft.getInstance();
        if (lease.level != client.level || client.player == null || !client.player.isAlive()
                || client.player.getVehicle() != lease.mount || lease.level.getGameTime() >= lease.end) {
            lease = null;
            return;
        }
        if (client.gui.hud.isHidden() || client.gui.screen() != null) return;
        int width = client.font.width(lease.text);
        int x = (graphics.guiWidth() - width) / 2;
        int y = graphics.guiHeight() - 71;
        graphics.fill(x - 4, y - 3, x + width + 4, y + 10, 0xc01b211f);
        graphics.text(client.font, lease.text, x, y, 0xfff5efd9, false);
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "mount_hint"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    int length = buf.readableBytes();
                    if (length > MAX_SIZE) {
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
