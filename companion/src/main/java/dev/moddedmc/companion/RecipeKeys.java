package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;

/** Names for the dynamic portion of the current server's vanilla recipe book. */
record RecipeKeys(int first, List<Identifier> keys) {
    private static final int VERSION = 1;
    private static final int FIRST = 1;
    private static final int LAST = 2;
    private static final int UNCHANGED = 4;
    private static final int MAX_KEYS = 65536;
    private static RecipeKeys pending;
    private static RecipeKeys current;
    private static int requests;

    static RecipeKeys current() {
        // A new JEI runtime can be either a recipe reload or a station refresh.
        // Never pair its new book with keys from a previous revision.
        return requests == 0 ? current : null;
    }

    static void clear() {
        pending = current = null;
        requests = 0;
    }

    static void register() {
        PayloadTypeRegistry.serverboundPlay().register(Page.TYPE, Page.CODEC);
        PayloadTypeRegistry.clientboundPlay().register(Page.TYPE, Page.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Page.TYPE, (page, context) -> {
            if (!Companion.negotiated() || context.client().player != context.player()) return;
            receive(page);
        });
    }

    static Page beginRequest() {
        requests++;
        return new Page(0, 0, List.of());
    }

    static void receive(Page page) {
        if (requests == 0) return;
        if (page.flags == UNCHANGED) {
            requests--;
            return;
        }
        if ((page.flags & FIRST) != 0) pending = new RecipeKeys(page.start, new ArrayList<>());
        if (pending == null || page.start - pending.first != pending.keys.size()
                || pending.keys.size() + page.keys.size() > MAX_KEYS) {
            pending = null;
        } else {
            pending.keys.addAll(page.keys);
        }
        if ((page.flags & LAST) != 0) {
            current = pending;
            pending = null;
            requests--;
        }
    }

    static void request() {
        var connection = Minecraft.getInstance().getConnection();
        if (connection != null && Companion.negotiated()) {
            connection.send(new ServerboundCustomPayloadPacket(beginRequest()));
        }
    }

    Identifier get(int index) {
        int offset = index - first;
        return offset < 0 || offset >= keys.size() ? null : keys.get(offset);
    }

    record Page(int start, int flags, List<Identifier> keys) implements CustomPacketPayload {
        private static final Type<Page> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "recipe_keys"));
        private static final StreamCodec<FriendlyByteBuf, Page> CODEC = StreamCodec.of(
                (buf, request) -> buf.writeByte(VERSION), Page::decode);

        static Page decode(FriendlyByteBuf buf) {
            if (buf.readableBytes() > 256 * 1024 || buf.readUnsignedByte() != VERSION) {
                throw new IllegalArgumentException("Unsupported recipe key page");
            }
            int flags = buf.readUnsignedByte();
            if (flags == UNCHANGED && !buf.isReadable()) return new Page(0, flags, List.of());
            if (flags > (FIRST | LAST)) throw new IllegalArgumentException("Invalid recipe key flags");
            int start = buf.readInt();
            if (start < 0 || start > Integer.MAX_VALUE - MAX_KEYS) throw new IllegalArgumentException("Invalid display index");
            var keys = new ArrayList<Identifier>();
            while (buf.isReadable()) {
                int length = buf.readUnsignedShort();
                if (length > 512 || length > buf.readableBytes() || keys.size() == MAX_KEYS) throw new IllegalArgumentException("Invalid recipe key");
                String key = buf.readCharSequence(length, StandardCharsets.UTF_8).toString();
                keys.add(key.isEmpty() ? null : Identifier.tryParse(key));
            }
            return new Page(start, flags, keys);
        }

        @Override public Type<Page> type() { return TYPE; }
    }
}
