package dev.moddedmc.companion;

import com.google.gson.Gson;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;

/** Connection-local standalone screen transport. */
final class PackScreens {
    private static final int MAX = 256 * 1024;
    private static final Gson GSON = new Gson();
    private record Pending(Identifier id, StandaloneLayout layout, String token, RangeBoard board) {}
    private static Pending pending;
    private static BlockPos heldPos;
    private static Direction heldFace;
    private static int heldTicks, heldSlot;
    private static Object heldLevel;

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayConnectionEvents.JOIN.register((listener, sender, client) -> {
            if (Companion.negotiated()) listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{1, 0})));
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> {
            pending = null;
            resetHold();
        });
        ClientTickEvents.END_CLIENT_TICK.register(PackScreens::tick);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var bytes = packet.bytes();
            if (bytes.length < 3 || bytes[0] != 1 || bytes[1] != 1) return;
            try {
                var open = JsonParser.parseString(new String(bytes, 2, bytes.length - 2, StandardCharsets.UTF_8)).getAsJsonObject();
                var id = Identifier.tryParse(open.get("id").getAsString());
                var token = open.get("token").getAsString();
                var state = open.getAsJsonObject("state");
                var gridActions = StandaloneItemGrid.authorizedActions(open.get("gridActions"));
                var upload = open.get("upload");
                var reply = open.get("replyTo");
                String replyTo = reply == null || reply.isJsonNull() ? null : reply.getAsString();
                if (id == null || state == null || !token.matches("[0-9]{1,20}")) return;
                context.client().execute(() -> {
                    if (!Companion.negotiated() || context.client().getConnection() == null) return;
                    if (SchematicFiles.TABLE_SCREEN.equals(id) && upload != null && upload.isJsonObject()) {
                        var settings = upload.getAsJsonObject();
                        int max = uploadLimit(settings, "max_bytes", SchematicFiles.MAX_FILE);
                        int part = uploadLimit(settings, "part_bytes", 32_000);
                        if (max == 0 || part == 0) {
                            close(token);
                            return;
                        }
                        var files = SchematicFiles.localFiles(context.client(), max);
                        state.add("rows", files);
                        state.addProperty("max_bytes", max);
                        state.addProperty("part_bytes", part);
                        state.addProperty("status", files.isEmpty() ? "No Schematics Saved" : "Choose a file to upload");
                    }
                    if (replyTo != null) {
                        if (!(context.client().gui.screen() instanceof StandalonePackScreen current)
                                || !current.hasToken(replyTo)) {
                            close(token);
                        } else if (current.matches(id)) {
                            current.update(token, state, gridActions);
                        } else {
                            var layout = StandaloneLayout.load(context.client(), id);
                            if (layout == null || layout.rangeBoard()) close(token);
                            else context.client().gui.setScreen(new StandalonePackScreen(id, layout, token, state, gridActions));
                        }
                    } else {
                        var layout = StandaloneLayout.load(context.client(), id);
                        if (layout == null) return;
                        if (layout.rangeBoard()) {
                            var board = RangeBoard.parse(state);
                            if (board == null) { close(token); return; }
                            if (context.client().gui.screen() instanceof RangeBoardScreen current
                                    && current.replaceToken(board, token)) return;
                            pending = new Pending(id, layout, token, board);
                            return;
                        }
                        pending = null;
                        context.client().gui.setScreen(new StandalonePackScreen(id, layout, token, state, gridActions));
                    }
                });
            } catch (RuntimeException error) {
                Companion.LOGGER.warn("Could not open a pack screen", error);
            }
        });
    }

    private static void resetHold() {
        heldTicks = 0;
        heldPos = null;
        heldFace = null;
        heldLevel = null;
    }

    private static void tick(Minecraft client) {
        if (!Companion.negotiated() || client.level == null || client.player == null
                || !client.player.isAlive() || client.gui.screen() != null
                || !client.options.keyUse.isDown() || !(client.hitResult instanceof BlockHitResult hit)
                || hit.getType() != HitResult.Type.BLOCK) {
            resetHold();
        } else {
            int slot = client.player.getInventory().getSelectedSlot();
            if (client.level != heldLevel || !hit.getBlockPos().equals(heldPos)
                    || hit.getDirection() != heldFace || heldSlot != slot) {
                resetHold();
                heldPos = hit.getBlockPos();
                heldFace = hit.getDirection();
                heldSlot = slot;
                heldLevel = client.level;
            }
            heldTicks = Math.min(5, heldTicks + 1);
        }
        if (pending == null) return;
        var next = pending;
        if (heldTicks == 0 || !next.board.pos().equals(heldPos) || next.board.face() != heldFace) {
            pending = null;
            close(next.token);
        } else if (heldTicks == 5) {
            pending = null;
            client.gui.setScreen(new RangeBoardScreen(next.id, next.layout, next.board, next.token));
            resetHold();
        }
    }

    static void click(String token, String action, String text) {
        var body = new JsonObject();
        body.addProperty("token", token);
        body.addProperty("action", action);
        body.addProperty("text", text);
        send(2, body);
    }

    static void close(String token) {
        var body = new JsonObject();
        body.addProperty("token", token);
        send(3, body);
    }

    static boolean upload(String token, String file, byte[] data, int part) {
        var connection = Minecraft.getInstance().getConnection();
        if (!Companion.negotiated() || connection == null || !token.matches("[0-9]{1,20}")
                || data.length == 0 || data.length > SchematicFiles.MAX_FILE || part <= 0 || part > 32_000) return false;
        final long key;
        try {
            key = Long.parseUnsignedLong(token);
        } catch (NumberFormatException ignored) {
            return false;
        }
        byte[] label = file.getBytes(StandardCharsets.US_ASCII);
        if (label.length == 0 || label.length > 100) return false;
        var start = ByteBuffer.allocate(14 + label.length);
        start.put((byte) 1).put((byte) 4).putLong(key).putInt(data.length).put(label);
        connection.send(new ServerboundCustomPayloadPacket(new Packet(start.array())));
        for (int offset = 0; offset < data.length; offset += part) {
            int length = Math.min(part, data.length - offset);
            var packet = ByteBuffer.allocate(10 + length);
            packet.put((byte) 1).put((byte) 5).putLong(key).put(data, offset, length);
            connection.send(new ServerboundCustomPayloadPacket(new Packet(packet.array())));
        }
        return true;
    }

    private static int uploadLimit(JsonObject settings, String field, int maximum) {
        var value = settings.get(field);
        if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) return 0;
        try {
            int limit = value.getAsBigDecimal().intValueExact();
            return limit > 0 && limit <= maximum ? limit : 0;
        } catch (ArithmeticException | NumberFormatException ignored) {
            return 0;
        }
    }

    private static void send(int opcode, JsonObject body) {
        var connection = net.minecraft.client.Minecraft.getInstance().getConnection();
        if (!Companion.negotiated() || connection == null) return;
        byte[] json = GSON.toJson(body).getBytes(StandardCharsets.UTF_8);
        if (json.length > 1022) return;
        byte[] bytes = Arrays.copyOf(json, json.length + 2);
        System.arraycopy(bytes, 0, bytes, 2, json.length);
        bytes[0] = 1;
        bytes[1] = (byte) opcode;
        connection.send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "pack_screen"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
            (buf, packet) -> buf.writeBytes(packet.bytes),
            buf -> {
                if (buf.readableBytes() > MAX + 2) {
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
