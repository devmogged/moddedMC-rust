package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Map;
import java.util.Objects;
import java.util.concurrent.ConcurrentHashMap;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientChunkEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.sprite.SpriteId;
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
public final class BlockEntityPresentation {
    private static final int MAX_PACKET = 8192;
    private static final Map<BlockPos, ItemDisplay> DISPLAYS = new HashMap<>();
    private static final Map<BlockPos, SignStyle> SIGNS = new ConcurrentHashMap<>();
    private static ClientLevel level;
    private static int nextId = -1;

    public record SignStyle(Identifier sprite, Identifier editor, float textBrightness) {}

    record State(BlockPos pos, Identifier kind, Identifier itemModel, SignStyle sign) {}

    public static SignStyle sign(BlockPos pos) {
        return SIGNS.get(pos);
    }

    public static BakedQuad canvasQuad(BakedQuad quad, SignStyle style) {
        var source = quad.materialInfo().sprite();
        var id = source.contents().name();
        // The geometry and UV orientation come from the stock spruce sign model.
        if (!id.getNamespace().equals("minecraft")
                || !(id.getPath().equals("block/spruce_sign") || id.getPath().equals("block/spruce_hanging_sign"))) {
            return quad;
        }
        var target = Minecraft.getInstance().getAtlasManager().get(new SpriteId(source.atlasLocation(), style.sprite()));
        return target.contents().name().equals(style.sprite()) ? ConnectedTextures.retile(quad, target, 0, 1) : quad;
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            updateLevel(context.client());
            if (!Companion.negotiated() || level == null) return;
            var state = decode(packet.bytes());
            if (state == null) return;
            var sign = state.sign();
            boolean loaded = level.hasChunk(state.pos().getX() >> 4, state.pos().getZ() >> 4);
            var before = sign == null || !loaded ? SIGNS.remove(state.pos()) : SIGNS.put(state.pos(), sign);
            if (loaded && !Objects.equals(before, sign)) {
                var pos = state.pos();
                level.setSectionDirtyWithNeighbors(pos.getX() >> 4, pos.getY() >> 4, pos.getZ() >> 4);
            }
            var previous = DISPLAYS.remove(state.pos());
            if (previous != null) previous.discard();
            if (state.itemModel() == null || !loaded) return;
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
            SIGNS.keySet().removeIf(pos -> pos.getX() >> 4 == chunk.getPos().x() && pos.getZ() >> 4 == chunk.getPos().z());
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
        SIGNS.clear();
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
            if (snapshot.isJsonNull()) return new State(pos, kind, null, null);
            var value = snapshot.getAsJsonObject();
            var model = value.get("item_model");
            var rawSign = value.get("sign");
            SignStyle sign = null;
            if (rawSign != null && rawSign.isJsonObject()) {
                var style = rawSign.getAsJsonObject();
                var sprite = identifier(style.get("sprite"));
                var editor = identifier(style.get("editor"));
                float brightness = style.get("text_brightness").getAsFloat();
                if (sprite != null && editor != null && Float.isFinite(brightness)
                        && brightness >= 0.0f && brightness <= 1.0f) {
                    sign = new SignStyle(sprite, editor, brightness);
                }
            }
            return new State(pos, kind, model == null || model.isJsonNull() ? null : identifier(model), sign);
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
