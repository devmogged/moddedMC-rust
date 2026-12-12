package dev.moddedmc.companion;

import com.google.gson.JsonObject;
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
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;
import org.slf4j.LoggerFactory;

/** Per-view display gates supplied by the negotiated pack. */
public record DisplayVisibility(Map<Identifier, Set<Identifier>> revealItems,
                                Map<Identifier, Set<Identifier>> revealTags) {
    public static final RigFrame HIDDEN = (pose, collector, camera) -> {};
    static final DisplayVisibility EMPTY = new DisplayVisibility(Map.of(), Map.of());
    private static final int MAX_BYTES = 1024 * 1024;
    private record Membership(long generation, Map<Identifier, Set<Identifier>> tags) {}
    private static volatile Membership membership = new Membership(0, Map.of());

    static DisplayVisibility load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            return new DisplayVisibility(readCatalog(zip, "display_visibility.json"),
                    readCatalog(zip, "display_visibility_tags.json"));
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read display visibility catalog", error);
            return EMPTY;
        }
    }

    private static Map<Identifier, Set<Identifier>> readCatalog(ZipFile zip, String name) throws IOException {
        var entry = zip.getEntry("assets/moddedmc/moddedmc/" + name);
        if (entry == null) return Map.of();
        try (var stream = zip.getInputStream(entry)) {
            var bytes = stream.readNBytes(MAX_BYTES + 1);
            if (bytes.length > MAX_BYTES) throw new IOException("Display visibility catalog too large");
            return decodeMap(JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject());
        }
    }

    private static Map<Identifier, Set<Identifier>> decodeMap(JsonObject json) {
        var rules = new HashMap<Identifier, Set<Identifier>>();
        for (var rule : json.entrySet()) {
            var items = new HashSet<Identifier>();
            for (var item : rule.getValue().getAsJsonArray()) items.add(Identifier.parse(item.getAsString()));
            rules.put(Identifier.parse(rule.getKey()), Set.copyOf(items));
        }
        return Map.copyOf(rules);
    }

    private static long animationTicks;

    public static boolean inWindow(int[] window) {
        if (window.length != 3 || window[1] < 0 || window[1] >= window[2] || window[2] > window[0]) return true;
        long phase = animationTicks % window[0];
        return phase >= window[1] && phase < window[2];
    }

    static void register() {
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            if (client.level != null && !client.isPaused()) animationTicks++;
        });
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Request.TYPE, Request.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            if (Companion.displayVisibilityTagsNegotiated()) apply(packet.bytes());
        });
    }

    static void request() {
        var connection = Minecraft.getInstance().getConnection();
        if (Companion.displayVisibilityTagsNegotiated() && connection != null) {
            connection.send(new ServerboundCustomPayloadPacket(new Request(new byte[] {1})));
        }
    }

    static void clear() {
        animationTicks = 0;
        membership = new Membership(0, Map.of());
    }

    static void apply(byte[] bytes) {
        if (bytes.length == 0 || bytes.length > MAX_BYTES) return;
        try {
            var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            long generation = root.get("generation").getAsLong();
            if (root.get("version").getAsInt() != 1 || generation <= 0 || generation < membership.generation()) return;
            membership = new Membership(generation, decodeMap(root.getAsJsonObject("tags")));
        } catch (RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Invalid display visibility tag projection", error);
        }
    }

    boolean hidden(ItemStack display) {
        var model = display.get(DataComponents.ITEM_MODEL);
        var tags = model == null ? null : revealTags.get(model);
        if (tags != null && Companion.displayVisibilityTagsNegotiated()) {
            var player = Minecraft.getInstance().player;
            if (player == null) return true;
            return !tagReveals(tags, heldItemId(player.getMainHandItem()), heldItemId(player.getOffhandItem()));
        }
        var items = model == null ? null : revealItems.get(model);
        if (items == null) return false;
        var player = Minecraft.getInstance().player;
        return player == null || (!matches(items, player.getMainHandItem()) && !matches(items, player.getOffhandItem()));
    }

    private static boolean matches(Set<Identifier> items, ItemStack stack) {
        var id = heldItemId(stack);
        return id != null && items.contains(id);
    }

    private static Identifier heldItemId(ItemStack stack) {
        if (stack.isEmpty()) return null;
        var model = stack.get(DataComponents.ITEM_MODEL);
        return model == null ? BuiltInRegistries.ITEM.getKey(stack.getItem()) : model;
    }

    static boolean tagReveals(Set<Identifier> tags, Identifier main, Identifier offhand) {
        var current = membership.tags();
        for (var tag : tags) {
            var members = current.get(tag);
            if (members != null && ((main != null && members.contains(main)) ||
                    (offhand != null && members.contains(offhand)))) return true;
        }
        return false;
    }

    private record Request(byte[] bytes) implements CustomPacketPayload {
        static final Type<Request> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "display_visibility_tags"));
        static final StreamCodec<FriendlyByteBuf, Request> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()), buf -> new Request(readBytes(buf, 1)));
        @Override public Type<Request> type() { return TYPE; }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "display_visibility_tags"));
        static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()), buf -> new Packet(readBytes(buf, MAX_BYTES)));
        @Override public Type<Packet> type() { return TYPE; }
    }

    private static byte[] readBytes(FriendlyByteBuf buf, int max) {
        int size = buf.readableBytes();
        if (size > max) { buf.skipBytes(size); return new byte[0]; }
        byte[] bytes = new byte[size];
        buf.readBytes(bytes);
        return bytes;
    }
}
