package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientChunkEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.EntityTypes;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;

/** Client-only item models for public block entity snapshots. */
final class BlockEntityPresentation {
    private static final int MAX_PACKET = 8192;
    private static final Map<BlockPos, ItemDisplay> DISPLAYS = new HashMap<>();
    private static ClientLevel level;
    private static int nextId = -1;

    record State(BlockPos pos, Identifier kind, Identifier itemModel) {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            updateLevel(context.client());
            if (!Companion.negotiated() || level == null) return;
            var state = decode(packet.bytes());
            if (state == null) return;
            var previous = DISPLAYS.remove(state.pos());
            if (previous != null) previous.discard();
            if (state.itemModel() == null || !level.hasChunk(state.pos().getX() >> 4, state.pos().getZ() >> 4)) return;
            var display = new PresentationDisplay(level);
            // Server entities use positive IDs. Keep visual-only entities out of that namespace.
            while (level.getEntity(nextId) != null) nextId--;
            display.setId(nextId--);
            var stack = new ItemStack(Items.PAPER);
            stack.set(DataComponents.ITEM_MODEL, state.itemModel());
            display.getSlot(0).set(stack);
            display.snapTo(state.pos().getX() + 0.5, state.pos().getY() + 1.25, state.pos().getZ() + 0.5);
            display.setOldPosAndRot();
            level.addEntity(display);
            DISPLAYS.put(state.pos(), display);
        });
        ClientChunkEvents.CHUNK_UNLOAD.register((world, chunk) -> {
            if (world != level) return;
            DISPLAYS.entrySet().removeIf(entry -> {
                var pos = entry.getKey();
                if (pos.getX() >> 4 != chunk.getPos().x() || pos.getZ() >> 4 != chunk.getPos().z()) return false;
                entry.getValue().discard();
                return true;
            });
        });
        ClientTickEvents.END_CLIENT_TICK.register(BlockEntityPresentation::updateLevel);
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear());
    }

    private static void updateLevel(Minecraft client) {
        if (level != client.level) {
            clear();
            level = client.level;
        }
    }

    private static void clear() {
        DISPLAYS.values().forEach(ItemDisplay::discard);
        DISPLAYS.clear();
        level = null;
        nextId = -1;
    }

    private static final class PresentationDisplay extends ItemDisplay {
        PresentationDisplay(ClientLevel level) {
            super(EntityTypes.ITEM_DISPLAY, level);
        }

        @Override public boolean isPickable() { return false; }

        // The server enforces each mod's range through show/clear packets (at most 128 blocks).
        // Allow the display to render throughout that range, including its offset from the block.
        @Override public boolean shouldRenderAtSqrDistance(double distance) {
            return distance <= 130.0 * 130.0;
        }
    }

    static State decode(byte[] bytes) {
        if (bytes.length == 0 || bytes.length > MAX_PACKET) return null;
        try {
            var data = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            if (integer(data.get("version")) != 1) return null;
            var pos = new BlockPos(integer(data.get("x")), integer(data.get("y")), integer(data.get("z")));
            var kind = identifier(data.get("kind"));
            if (kind == null) return null;
            var snapshot = data.get("snapshot");
            if (snapshot.isJsonNull()) return new State(pos, kind, null);
            var model = snapshot.getAsJsonObject().get("item_model");
            // Other public snapshot fields belong to future presentation types.
            return new State(pos, kind, model == null || model.isJsonNull() ? null : identifier(model));
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    private static int integer(JsonElement value) {
        if (!value.getAsJsonPrimitive().isNumber()) throw new IllegalArgumentException();
        return value.getAsBigDecimal().intValueExact();
    }

    private static Identifier identifier(JsonElement value) {
        return value.getAsJsonPrimitive().isString() ? Identifier.tryParse(value.getAsString()) : null;
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "block_entity_presentation"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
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
