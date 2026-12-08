package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import dev.moddedmc.companion.rig.RigFrame;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.zip.ZipFile;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

/** Per-view display gates supplied by the negotiated pack. */
public record DisplayVisibility(Map<Identifier, Set<String>> revealItems, Map<Integer, Set<String>> revealBlocks) {
    public static final RigFrame HIDDEN = (pose, collector, camera) -> {};
    static final DisplayVisibility EMPTY = new DisplayVisibility(Map.of(), Map.of());
    private static final int MAX_BYTES = 1024 * 1024;
    private static volatile Map<String, Set<String>> tags = Map.of();

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            if (Companion.negotiated()) tags = decode(packet.bytes());
        });
    }

    static void clear() { tags = Map.of(); }

    private static Map<String, Set<String>> decode(byte[] bytes) {
        try {
            var result = new HashMap<String, Set<String>>();
            var json = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            for (var rule : json.entrySet()) {
                var items = new HashSet<String>();
                for (var item : rule.getValue().getAsJsonArray()) items.add(item.getAsString());
                result.put(rule.getKey(), Set.copyOf(items));
            }
            return Map.copyOf(result);
        } catch (RuntimeException error) { return Map.of(); }
    }

    static DisplayVisibility load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            var rules = new HashMap<Identifier, Set<String>>();
            readRules(zip, "display_visibility").forEach((key, items) -> rules.put(Identifier.parse(key), items));
            var blocks = new HashMap<Integer, Set<String>>();
            readRules(zip, "block_display_visibility").forEach((key, items) -> blocks.put(Integer.parseInt(key), items));
            return new DisplayVisibility(Map.copyOf(rules), Map.copyOf(blocks));
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read display visibility catalog", error);
            return EMPTY;
        }
    }

    private static Map<String, Set<String>> readRules(ZipFile zip, String name) throws IOException {
        var entry = zip.getEntry("assets/moddedmc/moddedmc/" + name + ".json");
        if (entry == null) return Map.of();
        try (var stream = zip.getInputStream(entry)) {
            var bytes = stream.readNBytes(MAX_BYTES + 1);
            if (bytes.length > MAX_BYTES) throw new IOException("Display visibility catalog too large");
            return decode(bytes);
        }
    }

    boolean hidden(ItemStack display) {
        var model = display.get(DataComponents.ITEM_MODEL);
        var items = model == null ? null : revealItems.get(model);
        return hidden(items);
    }

    boolean hidden(BlockState state) { return hidden(revealBlocks.get(Block.getId(state))); }

    private static boolean hidden(Set<String> items) {
        if (items == null) return false;
        var player = Minecraft.getInstance().player;
        return player == null || (!matches(items, player.getMainHandItem()) && !matches(items, player.getOffhandItem()));
    }

    private static boolean matches(Set<String> items, ItemStack stack) {
        if (stack.isEmpty()) return false;
        var model = stack.get(DataComponents.ITEM_MODEL);
        var id = (model == null ? BuiltInRegistries.ITEM.getKey(stack.getItem()) : model).toString();
        if (items.contains(id)) return true;
        var current = tags;
        return items.stream().anyMatch(rule -> rule.startsWith("#")
                && current.getOrDefault(rule.substring(1), Set.of()).contains(id));
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "display_visibility_tags"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > MAX_BYTES) { buf.skipBytes(buf.readableBytes()); return new Packet(new byte[0]); }
                    byte[] bytes = new byte[buf.readableBytes()]; buf.readBytes(bytes); return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
