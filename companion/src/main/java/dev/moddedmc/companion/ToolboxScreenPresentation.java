package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.Set;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.world.inventory.Slot;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.state.BlockState;

/** A viewer-local visual lease; the actual managed menu still owns every item and click. */
public final class ToolboxScreenPresentation {
    private static final byte[] KEY = "\"toolbox_screen\"".getBytes(StandardCharsets.US_ASCII);
    private static final Set<String> COLORS = Set.of("white", "orange", "magenta", "light_blue",
            "yellow", "lime", "pink", "gray", "light_gray", "cyan", "purple", "blue",
            "brown", "green", "red", "black");
    private static ClientLevel level;
    private static long tick;
    private static Pending pending;
    private static Preview preview;

    private record Source(ClientLevel level, BlockPos pos, BlockState carrier, int logical, String color) {
        boolean sameCarrier(ClientLevel current) {
            return level == current && level.hasChunk(pos.getX() >> 4, pos.getZ() >> 4)
                    && level.getBlockState(pos) == carrier;
        }

        boolean compatiblePending(ClientLevel current) {
            if (!sameCarrier(current)) return false;
            var id = LogicalBlockShapes.stateId(level, pos);
            return id == null || id == logical;
        }

        boolean live(ClientLevel current) {
            if (!sameCarrier(current)) return false;
            var id = LogicalBlockShapes.stateId(level, pos);
            return id != null && id == logical;
        }
    }

    private record Pending(Source source, long token, boolean fresh, long expiry) {}

    static final class Preview {
        final Source source;
        final ToolboxGuiPose pose = new ToolboxGuiPose();
        long token;
        Receipt receipt = new Receipt();
        Preview(Source source, long token) {
            this.source = source;
            this.token = token;
        }

        String color() { return source.color(); }
    }

    private static boolean mightBeToolbox(byte[] data) {
        if (data.length > 8192) return false;
        outer: for (int i = 0; i <= data.length - KEY.length; i++) {
            for (int k = 0; k < KEY.length; k++) if (data[i + k] != KEY[k]) continue outer;
            return true;
        }
        return false;
    }

    private static void reset(ClientLevel current) {
        if (level == current) return;
        level = current;
        tick = 0;
        pending = null;
        preview = null;
    }

    /** Handle only this explicit existing private sideband. All other snapshots retain their old decoder. */
    static boolean receive(ClientLevel current, byte[] bytes) {
        if (!mightBeToolbox(bytes)) return false;
        reset(current);
        try {
            var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            var kind = Identifier.tryParse(root.get("kind").getAsString());
            if (kind == null || !kind.getNamespace().equals("create")
                    || !kind.getPath().endsWith("_toolbox")) return false;
            String color = kind.getPath().substring(0, kind.getPath().length() - 8);
            if (!COLORS.contains(color)) return false;
            var data = root.getAsJsonObject("snapshot");
            if (data == null || !data.has("toolbox_screen")) return false;
            if (root.get("version").getAsInt() != 1 || !root.get("transient").getAsBoolean()
                    || data.size() != 3) return true;
            String raw = data.get("toolbox_screen").getAsString();
            if (!raw.matches("[0-9]{1,20}")) return true;
            long token = Long.parseUnsignedLong(raw);
            if (token == 0 || !data.get("fresh").getAsJsonPrimitive().isBoolean()) return true;
            long logical = data.get("state").getAsLong();
            if (logical < 0 || logical > 0xffff_ffffL) return true;
            var pos = new BlockPos(root.get("x").getAsInt(), root.get("y").getAsInt(), root.get("z").getAsInt());
            if (!current.hasChunk(pos.getX() >> 4, pos.getZ() >> 4)) return true;
            var carrier = current.getBlockState(pos);
            if (carrier.isAir()) return true;
            var source = new Source(current, pos, carrier, (int)logical, color);
            if (source.compatiblePending(current))
                pending = new Pending(source, token, data.get("fresh").getAsBoolean(), tick + 40);
        } catch (RuntimeException invalid) {
            // Malformed presentation data must never select a different screen or item.
        }
        return true;
    }

    private static NativeInventoryScreen screen(Minecraft client, long token) {
        if (!Companion.negotiated() || client.player == null
                || !(client.gui.screen() instanceof NativeInventoryScreen screen)) return null;
        return screen.getMenu() == client.player.containerMenu && screen.toolboxView(token) ? screen : null;
    }

    private static void attach(Minecraft client) {
        if (pending == null) return;
        if (pending.expiry() < tick || !pending.source().compatiblePending(client.level)) {
            pending = null;
            return;
        }
        // A loaded physical carrier alone does not identify a dye or source.
        // Wait within the existing bounded admission for the exact logical ID.
        if (!pending.source().live(client.level) || screen(client, pending.token()) == null) return;
        if (preview != null && preview.source.equals(pending.source())) {
            // Reopening a source keeps the locally observed opening/closing pose.
            if (preview.token != pending.token()) preview.receipt = new Receipt();
            preview.token = pending.token();
        } else if (pending.fresh()) {
            // No live view was observed. This is a viewer-local initial
            // phase, not proof that another viewer's earlier close settled.
            preview = new Preview(pending.source(), pending.token());
        } else {
            // A different pre-opened view may already be partly open. Never
            // manufacture its starting phase when it was not locally observed.
            preview = null;
        }
        pending = null;
    }

    static void tick(Minecraft client) {
        reset(Companion.negotiated() ? client.level : null);
        if (level == null) return;
        tick++;
        attach(client);
        if (preview == null) return;
        if (!preview.source.live(level)) {
            preview = null;
            return;
        }
        boolean open = screen(client, preview.token) != null;
        preview.pose.tick(open);
        if (!open && preview.pose.closed()) preview = null;
    }

    /** Observations are made only after the GUI's real extractor/collector accepts a part or decoration. */
    static final class Receipt {
        private Map<String, Object> rendered;
        private boolean partial;
        private final Map<String, Integer> counts = new LinkedHashMap<>();
        private Integer hovered;

        synchronized void modelSubmitted(String color, float lid, float drawers,
                                         List<Map<String, Object>> parts) {
            partial |= lid > 0 && lid < 1 && drawers > 0 && drawers < 1;
            rendered = Map.of("color", color, "models", parts.stream().map(p -> p.get("model")).toList(),
                    "parts", parts, "lid", lid, "drawers", drawers, "lid_open", lid >= .999999f,
                    "seen_partial", partial);
        }

        synchronized void beginDecorations() {
            counts.clear();
            hovered = null;
        }

        synchronized void decorated(int index, int count, boolean hovering) {
            counts.put(Integer.toString(index), count);
            if (hovering) hovered = index;
        }

        synchronized Map<String, Object> snapshot() {
            if (rendered == null) return null;
            var result = new LinkedHashMap<String, Object>(rendered);
            result.put("counts", Map.copyOf(counts));
            result.put("hovered", hovered);
            return result;
        }
    }

    public static String count(Object screen, Slot front, String vanilla) {
        if (vanilla != null || !(screen instanceof NativeInventoryScreen nativeScreen)) return null;
        return nativeScreen.toolboxCount(front);
    }

    public static void decorated(Object screen, Slot front, String exact, int mx, int my) {
        if (!(screen instanceof NativeInventoryScreen nativeScreen)) return;
        var current = current(Minecraft.getInstance(), nativeScreen);
        if (current == null) return;
        current.receipt.decorated(front.index, Integer.parseInt(exact), nativeScreen.toolboxHovered(front, mx, my));
    }

    /** Optional read-only Testkit observation, never a synthetic render or click. */
    public static Map<String, Object> submitted(Object screen) {
        if (!(screen instanceof NativeInventoryScreen nativeScreen)) return null;
        var current = current(Minecraft.getInstance(), nativeScreen);
        return current == null ? null : current.receipt.snapshot();
    }

    static Preview current(Minecraft client, NativeInventoryScreen screen) {
        reset(Companion.negotiated() ? client.level : null);
        attach(client);
        return preview != null && preview.source.live(client.level)
                && screen(client, preview.token) == screen ? preview : null;
    }
}
