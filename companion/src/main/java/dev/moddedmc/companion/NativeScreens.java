package dev.moddedmc.companion;

import com.google.gson.Gson;
import java.lang.ref.WeakReference;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.inventory.ContainerScreen;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.inventory.ChestMenu;

final class NativeScreens {
    private static final int VERSION = 1;
    private static final int MAX = 8192;
    private static final int MAX_SEARCH_UNITS = 256;
    private static final int RECIPE_TRANSFER = 6;
    private static WeakReference<ChestMenu> transferMenu = new WeakReference<>(null);
    private static long transferToken;
    private static int transferSequence;
    private static final Gson GSON = new Gson();
    static final int RESULT = 2, CONTROL = 3, CURSOR_CONTROL = 4, HEAD = 5, FEET = 8, DISPLAY = 9;

    record Position(int index, int role, int x, int y) {}
    record Texture(String resource, int width, int height, int status_y, int[][] regions) {
        boolean valid(int screenWidth, int screenHeight) {
            if (resource == null || resource.length() > 200 || resource.contains("..")
                    || !resource.matches("[a-z0-9_.-]+:textures/[a-z0-9_./-]+[.]png")
                    || width < 1 || width > 4096 || height < 1 || height > 4096
                    || status_y < 0 || status_y > screenHeight - 9
                    || regions == null || regions.length < 1 || regions.length > 8) return false;
            for (var region : regions) {
                if (region == null || region.length != 6
                        || !fits(region[0], region[4], screenWidth)
                        || !fits(region[1], region[5], screenHeight)
                        || !fits(region[2], region[4], width)
                        || !fits(region[3], region[5], height)) return false;
            }
            return true;
        }

        private static boolean fits(int origin, int size, int limit) {
            return origin >= 0 && size > 0 && size <= limit && origin <= limit - size;
        }
    }

    record Layout(int width, int height, int[] inventory, Position[] slots, Texture texture) {
        boolean valid(int count) {
            return valid(count, 512);
        }

        boolean valid(int count, int maxHeight) {
            if (width < 176 || width > 512 || height < 100 || height > maxHeight
                    || inventory == null || inventory.length != 3
                    || !fits(inventory[0], inventory[1], 160, 52)
                    || !fits(inventory[0], inventory[2], 160, 16)
                    || slots == null || slots.length > count
                    || (texture != null && !texture.valid(width, height))) return false;
            long seen = 0;
            for (var slot : slots) {
                if (slot == null || slot.index < 0 || slot.index >= count
                        || slot.role < 0 || slot.role > DISPLAY
                        || !fits(slot.x, slot.y, 16, 16)
                        || (seen & (1L << slot.index)) != 0) return false;
                seen |= 1L << slot.index;
            }
            return true;
        }

        long controls() {
            long controls = 0;
            for (var slot : slots) {
                if (slot.role == CONTROL || slot.role == CURSOR_CONTROL) controls |= 1L << slot.index;
            }
            return controls;
        }

        private boolean fits(int x, int y, int w, int h) {
            return x >= 0 && x <= width - w && y >= 0 && y <= height - h;
        }
    }

    record State(String text, int progress, long disabled) {
        boolean valid(long controls) {
            return text != null && text.length() <= 256 && progress >= -1 && progress <= 100
                    && (disabled & ~controls) == 0;
        }
    }

    record Message(int menu, long token, Layout layout, State state, String input, int limit, Integer live_confirm) {
        Message(int menu, long token, Layout layout, State state, String input, int limit) {
            this(menu, token, layout, state, input, limit, null);
        }
    }

    static Message decode(byte[] bytes) {
        if (bytes.length < 3 || bytes.length > MAX || bytes[0] != VERSION
                || (bytes[1] != 1 && bytes[1] != 3 && bytes[1] != 5)) return null;
        try {
            var message = GSON.fromJson(new String(bytes, 2, bytes.length - 2, StandardCharsets.UTF_8), Message.class);
            if (message == null || message.menu <= 0 || message.menu > 255 || message.token <= 0
                    || (message.input != null && (message.input.length() > (bytes[1] == 5 ? MAX_SEARCH_UNITS : 50)
                    || message.input.chars().anyMatch(Character::isISOControl)))) return null;
            if (bytes[1] == 5) {
                return message.layout == null && message.state == null && message.input != null
                        && message.limit >= 1 && message.limit <= MAX_SEARCH_UNITS && message.input.length() <= message.limit
                        ? message : null;
            }
            return message.state == null || ((bytes[1] == 1) != (message.layout != null)) ? null : message;
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayConnectionEvents.JOIN.register((listener, sender, client) -> {
            if (Companion.negotiated()) {
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 0})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 7})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 11})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 14})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 17})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 21})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 23})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 25})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 27})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION, 37})));
            }
        });
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> receive(context.client(), packet.bytes));
    }

    private static void receive(Minecraft client, byte[] bytes) {
        if (!Companion.negotiated() || client.player == null) return;
        if (bytes.length >= 2 && bytes[0] == VERSION && bytes[1] == 28) {
            if (bytes.length > MAX) return;
            try {
                var open = GSON.fromJson(new String(bytes, 2, bytes.length - 2, StandardCharsets.UTF_8),
                        ManagedSlotStyles.Open.class);
                if (open != null && client.gui.screen() instanceof ManagedSlotStyles.View view
                        && client.gui.screen() instanceof net.minecraft.client.gui.screens.inventory.AbstractContainerScreen<?> screen
                        && screen.getMenu() instanceof ChestMenu menu && menu == client.player.containerMenu
                        && open.menu() == menu.containerId && open.valid(menu.getRowCount() * 9))
                    view.moddedmc$attachSlotStyles(open);
            } catch (RuntimeException invalid) {
                // Never apply a partial style to a different menu.
            }
            return;
        }
        if (bytes.length >= 2 && bytes[0] == VERSION && bytes[1] == 26) {
            if (bytes.length > MAX) return;
            try {
                var open = GSON.fromJson(new String(bytes, 2, bytes.length - 2, StandardCharsets.UTF_8),
                        PhysicalInventorySearch.Open.class);
                if (open != null && open.valid() && client.gui.screen() instanceof PhysicalInventorySearch.View view
                        && client.gui.screen() instanceof net.minecraft.client.gui.screens.inventory.AbstractContainerScreen<?> screen
                        && screen.getMenu() == client.player.containerMenu && open.menu() == screen.getMenu().containerId)
                    view.moddedmc$attachPhysicalSearch(open);
            } catch (RuntimeException invalid) {
                // Invalid opt-in data leaves the currently installed native screen alone.
            }
            return;
        }
        var nativeParent = DependencyTreeScreen.liveParent(client);
        if (bytes.length >= 2 && bytes[0] == VERSION && bytes[1] == 24) {
            if (nativeParent != null) DependencyTreeScreen.receive(client, nativeParent, bytes);
            return;
        }
        if (bytes.length == 16 && bytes[0] == VERSION && bytes[1] == 22) {
            var data = ByteBuffer.wrap(bytes);
            if (nativeParent != null && nativeParent.getMenu().containerId == Byte.toUnsignedInt(bytes[2])) {
                nativeParent.acknowledgeDraft(data.getLong(3), data.getInt(11), bytes[15] == 1);
            }
            return;
        }
        if (bytes.length == 35 && bytes[0] == VERSION && bytes[1] == 20) {
            if (client.gui.screen() instanceof SearchScreen screen && screen.getMenu() == client.player.containerMenu
                    && screen.getMenu().containerId == Byte.toUnsignedInt(bytes[2])) {
                var data = ByteBuffer.wrap(bytes);
                screen.enableResultPreview(data.getLong(3), data.getLong(11), data.getLong(19), data.getLong(27));
            }
            return;
        }
        if (bytes.length == 27 && bytes[0] == VERSION && (bytes[1] == 12 || bytes[1] == 15 || bytes[1] == 18)) {
            if (client.gui.screen() instanceof SearchScreen screen && screen.getMenu() == client.player.containerMenu
                    && screen.getMenu().containerId == Byte.toUnsignedInt(bytes[2])) {
                var data = ByteBuffer.wrap(bytes);
                if (bytes[1] == 12) screen.enableWheel(data.getLong(3), data.getLong(11), data.getLong(19));
                else if (bytes[1] == 18) screen.enablePreview(data.getLong(3), data.getLong(11), data.getLong(19));
                else screen.enableInsert(data.getLong(3), data.getLong(11), data.getLong(19));
            }
            return;
        }
        if (bytes.length == 10 && bytes[0] == VERSION && bytes[1] == 10) {
            CatalogueScreen.restore(client, ByteBuffer.wrap(bytes).getLong(2));
            return;
        }
        if (bytes.length >= 2 && bytes[0] == VERSION && bytes[1] == 8) {
            CatalogueScreen.receive(client, bytes);
            return;
        }
        if (bytes.length == 11 && bytes[0] == VERSION && bytes[1] == RECIPE_TRANSFER) {
            if (client.player.containerMenu instanceof ChestMenu menu && menu.containerId == Byte.toUnsignedInt(bytes[2])) {
                transferMenu = new WeakReference<>(menu);
                transferToken = ByteBuffer.wrap(bytes, 3, Long.BYTES).getLong();
                transferSequence = 0;
            }
            return;
        }
        var message = decode(bytes);
        if (message == null || message.menu != client.player.containerMenu.containerId) return;
        if (bytes[1] == 5) {
            if (client.gui.screen() instanceof PackScreen pack && pack.getMenu() == client.player.containerMenu) {
                pack.numberInput(message);
                return;
            }
            if (client.gui.screen() instanceof ContainerScreen screen && !(screen instanceof SearchScreen)
                    && screen.getMenu() == client.player.containerMenu) {
                client.gui.setScreen(new SearchScreen(screen.getMenu(), client.player.getInventory(),
                        screen.getTitle(), message));
            }
            return;
        }
        if (message.layout == null) {
            if (nativeParent != null) nativeParent.update(message);
            return;
        }
        if (client.gui.screen() instanceof ContainerScreen screen && screen.getMenu() == client.player.containerMenu
                && message.layout.valid(screen.getMenu().getRowCount() * 9)
                && message.state.valid(message.layout.controls())) {
            // Keep the exact chest menu, including its cursor, revision and item synchronization.
            var menu = screen.getMenu();
            var inventory = client.player.getInventory();
            var title = screen.getTitle();
            client.gui.setScreen(TranslationScreen.matches(message.layout())
                    ? new TranslationScreen(menu, inventory, title, message)
                    : new NativeInventoryScreen(menu, inventory, title, message));
        }
    }

    // JEI replaces the parent screen while browsing, but the actual menu stays open.
    static boolean transfer(ChestMenu menu, Identifier id, boolean apply) {
        var client = Minecraft.getInstance();
        var connection = client.getConnection();
        if (!Companion.negotiated() || connection == null || client.player == null
                || client.player.containerMenu != menu || menu != transferMenu.get()
                || transferToken <= 0 || !menu.getCarried().isEmpty() || client.player.isSpectator()) return false;
        var text = id.toString();
        if (text.length() > 256) return false;
        if (apply) {
            var name = text.getBytes(StandardCharsets.UTF_8);
            byte[] bytes = ByteBuffer.allocate(14 + name.length).put((byte) VERSION).put((byte) RECIPE_TRANSFER)
                    .putLong(transferToken).putInt(++transferSequence).put(name).array();
            connection.send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
        }
        return true;
    }

    static void click(long token, int sequence, int slot) {
        var connection = Minecraft.getInstance().getConnection();
        if (connection == null || !Companion.negotiated()) return;
        byte[] bytes = ByteBuffer.allocate(15).put((byte) VERSION).put((byte) 2)
                .putLong(token).putInt(sequence).put((byte) slot).array();
        connection.send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
    }

    static void settingsSweep(long token, int sequence, int revision, long slots, int button) {
        var connection = Minecraft.getInstance().getConnection();
        if (connection == null || !Companion.negotiated() || token == 0 || sequence <= 0
                || revision < 0 || Long.bitCount(slots) < 2 || slots >>> 54 != 0
                || button < 0 || button > 1) return;
        byte[] bytes = ByteBuffer.allocate(27).put((byte) VERSION).put((byte) 38)
                .putLong(token).putInt(sequence).putInt(revision).putLong(slots).put((byte) button).array();
        connection.send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
    }

    static void modifiedInput(int opcode, long token, int sequence, int revision, int slot, int mode) {
        var connection = Minecraft.getInstance().getConnection();
        if (connection == null || !Companion.negotiated()) return;
        byte[] bytes = ByteBuffer.allocate(20).put((byte) VERSION).put((byte) opcode)
                .putLong(token).putInt(sequence).putInt(revision).put((byte) slot).put((byte) mode).array();
        connection.send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
    }

    static void cell(long token, int sequence, int index, int kind, int button) {
        var connection = Minecraft.getInstance().getConnection();
        if (connection == null || !Companion.negotiated()) return;
        byte[] bytes = ByteBuffer.allocate(18).put((byte) VERSION).put((byte) 9)
                .putLong(token).putInt(sequence).putShort((short) index).put((byte) kind).put((byte) button).array();
        connection.send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
    }

    static void submit(long token, int sequence, String text) {
        var connection = Minecraft.getInstance().getConnection();
        if (connection == null || !Companion.negotiated()) return;
        byte[] utf8 = text.getBytes(StandardCharsets.UTF_8);
        if (text.length() > MAX_SEARCH_UNITS || utf8.length > 3 * MAX_SEARCH_UNITS) return;
        byte[] bytes = ByteBuffer.allocate(14 + utf8.length).put((byte) VERSION).put((byte) 4)
                .putLong(token).putInt(sequence).put(utf8).array();
        connection.send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "native_screen"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    int limit = buf.readableBytes() >= 2 && buf.getByte(buf.readerIndex()) == VERSION
                            && (buf.getByte(buf.readerIndex() + 1) == 8 || buf.getByte(buf.readerIndex() + 1) == 24) ? 512 * 1024 : MAX;
                    if (buf.readableBytes() > limit) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    var bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
