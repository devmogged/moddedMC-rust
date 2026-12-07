package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;

/** Server-authoritative item choices beside the crosshair for a mounted control. */
public final class MountChoices {
    private static final int MAX_SIZE = 8 + 8 * (6 + 128);
    private static Lease lease;
    record Choice(Identifier model, int count, boolean selected) {}
    record Update(int mount, int ticks, List<Choice> choices) {}
    private record Lease(ClientLevel level, Entity mount, long end, List<Choice> choices) {}

    private MountChoices() {}

    static Update decode(byte[] bytes) {
        if (bytes.length < 8 || bytes.length > MAX_SIZE || bytes[0] != 1) return null;
        var data = ByteBuffer.wrap(bytes).position(1);
        int mount = data.getInt();
        int ticks = Short.toUnsignedInt(data.getShort());
        int length = Byte.toUnsignedInt(data.get());
        if (mount < 0 || ticks > 300 || length > 8) return null;
        var choices = new ArrayList<Choice>(length);
        boolean selected = false;
        for (int i = 0; i < length; i++) {
            if (data.remaining() < 6) return null;
            int modelLength = Byte.toUnsignedInt(data.get());
            int count = data.getInt();
            int flags = Byte.toUnsignedInt(data.get());
            if (modelLength == 0 || modelLength > 128 || data.remaining() < modelLength
                    || count < 0 || count > 99999 || flags > 1 || (selected && flags == 1)) return null;
            var modelBytes = new byte[modelLength];
            data.get(modelBytes);
            String name = new String(modelBytes, StandardCharsets.US_ASCII);
            var model = Identifier.tryParse(name);
            if (model == null || name.indexOf(':') <= 0 || model.getPath().isEmpty()) return null;
            selected |= flags == 1;
            choices.add(new Choice(model, count, flags == 1));
        }
        return data.hasRemaining() ? null : new Update(mount, ticks, List.copyOf(choices));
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
            lease = update.ticks() == 0 || update.choices().isEmpty() ? null
                    : new Lease(client.level, mount, client.level.getGameTime() + update.ticks(), update.choices());
        });
    }

    private static Lease current(Minecraft client) {
        if (lease != null && (lease.level != client.level || client.player == null || !client.player.isAlive()
                || client.player.getVehicle() != lease.mount || lease.level.getGameTime() >= lease.end)) lease = null;
        return lease;
    }

    /** No stock means the ordinary scroll behavior should retain the wheel. */
    public static boolean scrollAllowed(Minecraft client) {
        var current = current(client);
        return current == null || current.choices.stream().anyMatch(choice -> choice.count() > 0);
    }

    public static void draw(GuiGraphicsExtractor graphics) {
        var client = Minecraft.getInstance();
        var current = current(client);
        if (current == null || client.gui.hud.isHidden() || client.gui.screen() != null) return;
        int x = graphics.guiWidth() / 2 + 12;
        int y = (graphics.guiHeight() - 16) / 2;
        for (var choice : current.choices) {
            var icon = new ItemStack(Items.PAPER);
            icon.set(DataComponents.ITEM_MODEL, choice.model());
            graphics.item(icon, x, y);
            if (!choice.selected()) graphics.fill(x, y, x + 16, y + 16, 0x88000000);
            else if (choice.count() > 0) {
                graphics.fill(x - 2, y - 2, x + 18, y - 1, 0xffffffff);
                graphics.fill(x - 2, y + 17, x + 18, y + 18, 0xffffffff);
                graphics.fill(x - 2, y - 1, x - 1, y + 17, 0xffffffff);
                graphics.fill(x + 17, y - 1, x + 18, y + 17, 0xffffffff);
            }
            int color = choice.count() == 0 ? 0xffff5555 : choice.selected() ? 0xffffffff : 0xff999999;
            String count = Integer.toString(choice.count());
            graphics.text(client.font, count, x + 16 - client.font.width(count), y + 9, color, true);
            x += Math.max(20, client.font.width(count) + 4);
        }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "mount_choices"));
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
