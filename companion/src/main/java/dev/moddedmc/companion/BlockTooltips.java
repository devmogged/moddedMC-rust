package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.text.NumberFormat;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;

/** Viewer-local, short-lived machine information. No client request or world mutation. */
public final class BlockTooltips {
    private static final int MAX_PACKET = 16384;
    private static Object level;
    private static long tick;
    private static Lease lease;
    private static List<String> drawn = List.of();
    private record Row(int indent, Component text) {}
    private record Frame(Identifier dimension, Identifier item, int ttl, BlockPos target,
                         boolean sneaking, boolean worn, Identifier icon, List<Row> rows) {}
    private record Lease(Frame frame, BlockState state, long deadline, long since) {}

    private BlockTooltips() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var client = context.client();
            resetWorld(client);
            if (!Companion.negotiated() || client.level == null) return;
            Frame frame = decode(packet.bytes());
            if (frame == null || !frame.dimension().equals(client.level.dimension().identifier())) return;
            if (frame.ttl() == 0) {
                if (lease != null && frame.item().equals(lease.frame().item())) clear();
                return;
            }
            if (!client.level.hasChunkAt(frame.target())) return;
            var state = client.level.getBlockState(frame.target());
            long since = lease != null && lease.frame().target().equals(frame.target())
                    && lease.state() == state ? lease.since() : tick;
            lease = new Lease(frame, state, tick + frame.ttl(), since);
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            resetWorld(client);
            tick++;
            if (lease != null && (tick >= lease.deadline() || !eligible(client, lease))) clear();
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> reset());
    }

    private static void clear() {
        lease = null;
        drawn = List.of();
    }

    private static void reset() {
        clear();
        level = null;
        tick = 0;
    }

    private static void resetWorld(Minecraft client) {
        if (level != client.level) {
            reset();
            level = client.level;
        }
    }

    private static boolean inHead(Minecraft client, Frame frame) {
        var head = client.player.getItemBySlot(EquipmentSlot.HEAD);
        return !head.isEmpty() && frame.item().equals(head.get(DataComponents.ITEM_MODEL));
    }

    private static boolean wearing(Minecraft client, Frame frame) {
        return frame.worn() || inHead(client, frame);
    }

    private static boolean eligible(Minecraft client, Lease current) {
        if (!Companion.negotiated() || client.level == null || client.player == null
                || !client.player.isAlive() || client.player.isSpectator()) return false;
        Frame frame = current.frame();
        return wearing(client, frame)
                && client.player.isShiftKeyDown() == frame.sneaking()
                && frame.dimension().equals(client.level.dimension().identifier())
                && client.level.hasChunkAt(frame.target())
                && client.level.getBlockState(frame.target()) == current.state()
                && client.hitResult instanceof BlockHitResult hit
                && hit.getType() == HitResult.Type.BLOCK && hit.getBlockPos().equals(frame.target());
    }

    private static String formatNumber(double number) {
        if (!Double.isFinite(number) || Math.abs(number) > 1e15) throw new IllegalArgumentException("number");
        var format = NumberFormat.getNumberInstance(Locale.forLanguageTag(
                Minecraft.getInstance().getLanguageManager().getSelected().replace('_', '-')));
        format.setGroupingUsed(false);
        format.setMaximumFractionDigits(2);
        return format.format(number);
    }

    private static MutableComponent part(JsonObject value) {
        MutableComponent result;
        if (value.has("text")) result = Component.literal(value.get("text").getAsString());
        else if (value.has("number")) result = Component.literal(formatNumber(value.get("number").getAsDouble()));
        else {
            String key = value.get("key").getAsString();
            String fallback = value.has("fallback") ? value.get("fallback").getAsString() : key;
            var args = new ArrayList<Object>();
            if (value.has("args")) for (var arg : value.getAsJsonArray("args")) {
                args.add(arg.getAsJsonPrimitive().isNumber()
                        ? formatNumber(arg.getAsDouble()) : arg.getAsString());
            }
            result = Component.translatableWithFallback(key, fallback, args.toArray());
        }
        int color = value.has("color") ? value.get("color").getAsInt() : 0xffffff;
        boolean bold = value.has("bold") && value.get("bold").getAsBoolean();
        boolean italic = value.has("italic") && value.get("italic").getAsBoolean();
        return result.withStyle(style -> style.withColor(color).withBold(bold).withItalic(italic));
    }

    private static Frame decode(byte[] bytes) {
        if (bytes.length == 0 || bytes.length > MAX_PACKET) return null;
        try {
            var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            if (root.get("version").getAsInt() != 1) return null;
            var dimension = Identifier.parse(root.get("dimension").getAsString());
            var item = Identifier.parse(root.get("head_item").getAsString());
            int ttl = root.get("ttl").getAsInt();
            if (ttl == 0) return new Frame(dimension, item, 0, null, false, false, null, List.of());
            if (ttl < 0 || ttl > 40) return null;
            var pos = root.getAsJsonArray("target");
            if (pos.size() != 3) return null;
            var target = new BlockPos(pos.get(0).getAsInt(), pos.get(1).getAsInt(), pos.get(2).getAsInt());
            var tooltip = root.getAsJsonObject("tooltip");
            var icon = tooltip.has("icon") ? Identifier.parse(tooltip.get("icon").getAsString()) : null;
            var lines = tooltip.getAsJsonArray("lines");
            if (lines.isEmpty() || lines.size() > 32) return null;
            var rows = new ArrayList<Row>();
            for (var entry : lines) {
                var row = entry.getAsJsonObject();
                int indent = row.has("indent") ? row.get("indent").getAsInt() : 0;
                var parts = row.getAsJsonArray("parts");
                if (indent < 0 || indent > 4 || parts.size() > 8) return null;
                MutableComponent text = Component.empty();
                for (var value : parts) text.append(part(value.getAsJsonObject()));
                rows.add(new Row(indent, text));
            }
            // The server sets worn when the item is in an accessory slot the client cannot see.
            boolean worn = root.has("worn") && root.get("worn").getAsBoolean();
            return new Frame(dimension, item, ttl, target, root.get("sneaking").getAsBoolean(),
                    worn, icon, List.copyOf(rows));
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    public static void drawHud(GuiGraphicsExtractor graphics) {
        drawn = List.of();
        var client = Minecraft.getInstance();
        Lease current = lease;
        if (current == null || tick >= current.deadline() || !eligible(client, current)
                || client.gui.screen() != null || client.gui.hud.isHidden()) return;
        var font = client.font;
        var frame = current.frame();
        var lines = new ArrayList<net.minecraft.util.FormattedCharSequence>();
        var indents = new ArrayList<Integer>();
        var rowEnds = new ArrayList<Integer>();
        int width = 0;
        int maxWidth = Math.max(30, graphics.guiWidth() - 16);
        for (Row row : frame.rows()) {
            int indent = row.indent() * 10;
            var wrapped = font.split(row.text(), Math.max(10, maxWidth - indent));
            if (wrapped.isEmpty()) {
                lines.add(net.minecraft.util.FormattedCharSequence.EMPTY);
                indents.add(indent);
            }
            for (var line : wrapped) {
                lines.add(line);
                indents.add(indent);
                width = Math.max(width, indent + font.width(line));
            }
            rowEnds.add(lines.size());
        }
        if (lines.isEmpty()) return;
        int count = Math.min(lines.size(), Math.max(1, (graphics.guiHeight() - 36) / 10));
        int height = count * 10 + 6;
        int x = Math.max(4, Math.min(graphics.guiWidth() / 2 + 20, graphics.guiWidth() - width - 10));
        int y = Math.max(20, Math.min(graphics.guiHeight() / 2, graphics.guiHeight() - height - 4));
        int alpha = Math.min(240, 80 + (int)Math.max(0, tick - current.since()) * 12);
        graphics.fill(x - 4, y - 4, x + width + 4, y + height - 2, alpha << 24 | 0x100010);
        graphics.fill(x - 3, y - 3, x + width + 3, y - 2, 0xff5000ff);
        graphics.fill(x - 3, y + height - 3, x + width + 3, y + height - 2, 0xff28007f);
        graphics.fill(x - 3, y - 2, x - 2, y + height - 3, 0xff5000ff);
        graphics.fill(x + width + 2, y - 2, x + width + 3, y + height - 3, 0xff5000ff);
        ItemStack icon = client.player.getItemBySlot(EquipmentSlot.HEAD).copy();
        if (frame.icon() != null || !inHead(client, frame)) {
            icon = new ItemStack(Items.PAPER);
            icon.set(DataComponents.ITEM_MODEL, frame.icon() != null ? frame.icon() : frame.item());
        }
        graphics.item(icon, x + 8, y - 19);
        for (int i = 0; i < count; i++) {
            graphics.text(font, lines.get(i), x + indents.get(i), y + i * 10, 0xffffffff, true);
        }
        int complete = 0;
        while (complete < rowEnds.size() && rowEnds.get(complete) <= count) complete++;
        drawn = frame.rows().subList(0, complete).stream().map(row -> row.text().getString()).toList();
    }

    /** Last HUD extraction, used by the isolated real-client testkit. */
    public static List<String> drawnRows() { return drawn; }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "block_tooltip"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    int size = buf.readableBytes();
                    if (size > MAX_PACKET) {
                        buf.skipBytes(size);
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[size];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
