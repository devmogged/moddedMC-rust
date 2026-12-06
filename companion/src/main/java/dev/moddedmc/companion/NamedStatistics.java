package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.lang.ref.WeakReference;
import java.nio.charset.StandardCharsets;
import java.util.Collections;
import java.util.Map;
import java.util.TreeMap;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.network.chat.Component;
import net.minecraft.stats.StatFormatter;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.ObjectSelectionList;
import net.minecraft.client.gui.screens.achievement.StatsScreen;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;

/** Named counters for the current Statistics screen, outside the vanilla wire registry. */
public final class NamedStatistics {
    private static final byte VERSION = 1;
    private static final int MAX_BYTES = 256 * 1024;
    private static WeakReference<StatsScreen> screen = new WeakReference<>(null);
    private static Map<String, Integer> counts = Map.of();

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var values = decode(packet.bytes());
            context.client().execute(() -> {
                if (Companion.negotiated() && context.client().getConnection() == context.player().connection
                        && context.client().gui.screen() == screen.get()) {
                    counts = values;
                }
            });
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> {
            screen.clear();
            counts = Map.of();
        });
    }

    public static void request(StatsScreen target) {
        var connection = Minecraft.getInstance().getConnection();
        counts = Map.of();
        screen = new WeakReference<>(target);
        if (Companion.negotiated() && connection != null) {
            connection.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{VERSION})));
        }
    }

    public static Map<String, Integer> snapshot(StatsScreen target) {
        return screen.get() == target ? counts : Map.of();
    }

    static Map<String, Integer> decode(byte[] bytes) {
        if (bytes.length < 2 || bytes.length > MAX_BYTES || bytes[0] != VERSION) return Map.of();
        try {
            var entries = JsonParser.parseString(new String(bytes, 1, bytes.length - 1, StandardCharsets.UTF_8))
                    .getAsJsonObject();
            var values = new TreeMap<String, Integer>();
            for (var entry : entries.entrySet()) {
                var id = Identifier.tryParse(entry.getKey());
                var value = entry.getValue().getAsJsonPrimitive();
                if (id == null || !id.toString().equals(entry.getKey()) || !value.isNumber()) return Map.of();
                int count = value.getAsBigDecimal().intValueExact();
                if (count < 0) return Map.of();
                values.put(id.toString(), count);
            }
            return Collections.unmodifiableMap(values);
        } catch (RuntimeException invalid) {
            return Map.of();
        }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "named_statistics"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
            (buf, packet) -> buf.writeBytes(packet.bytes),
            buf -> {
                if (buf.readableBytes() > MAX_BYTES) {
                    buf.skipBytes(buf.readableBytes());
                    return new Packet(new byte[0]);
                }
                var bytes = new byte[buf.readableBytes()];
                buf.readBytes(bytes);
                return new Packet(bytes);
            });
        @Override public Type<Packet> type() { return TYPE; }
    }

    public static final class Row extends ObjectSelectionList.Entry<Row> {
        private final Font font;
        private final Component label;
        private final String value;

        public Row(Font font, String id, int count) {
            this.font = font;
            label = Component.translatableWithFallback("stat." + id.replace(':', '.'), id);
            value = StatFormatter.DEFAULT.format(count);
        }

        @Override public void extractContent(GuiGraphicsExtractor graphics, int x, int y, boolean hovered, float partialTick) {
            int top = getContentYMiddle() - font.lineHeight / 2;
            graphics.text(font, label, getContentX() + 2, top, -1);
            graphics.text(font, value, getContentRight() - font.width(value) - 4, top, -1);
        }

        @Override public Component getNarration() {
            return Component.translatable("narrator.select", label.copy().append(": ").append(value));
        }
    }

    private NamedStatistics() {}
}
