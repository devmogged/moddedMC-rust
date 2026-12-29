package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.BiPredicate;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.shapes.Shapes;

/** Client-local held-item fade for bounded, lease-tracked public block outlines. */
public final class HeldRangeOutlines {
    static final int LIMIT = 512;
    private static final int MAX_ITEMS = 16, MAX_BOXES = 2, MAX_FADE = 40;
    private static final double MAX_OFFSET = 128;
    private static final Tracker<BlockState> ACTIVE = new Tracker<>();
    private static ClientLevel level;

    private HeldRangeOutlines() {}

    record Bounds(double minX, double minY, double minZ, double maxX, double maxY, double maxZ) {}
    record Box(Bounds bounds, int argb) {}
    record Spec(String incarnation, Set<Identifier> held, int fadeTicks, List<Box> boxes) {
        boolean matches(Identifier main, Identifier offhand) {
            return (main != null && held.contains(main)) || (offhand != null && held.contains(offhand));
        }
    }

    static Spec decode(JsonObject snapshot) {
        if (snapshot == null || !snapshot.has("range_outline")) return null;
        try {
            var fields = snapshot.getAsJsonObject("range_outline");
            if (integer(fields.get("version")) != 1) return null;
            var token = fields.get("incarnation");
            if (!token.isJsonPrimitive() || !token.getAsJsonPrimitive().isString()) return null;
            String incarnation = token.getAsString();
            if (!incarnation.matches("[A-Za-z0-9_-]{1,64}")) return null;
            int fade = integer(fields.get("fade_ticks"));
            if (fade < 1 || fade > MAX_FADE) return null;
            var items = fields.getAsJsonArray("held_items");
            if (items.isEmpty() || items.size() > MAX_ITEMS) return null;
            var held = new HashSet<Identifier>();
            for (var item : items) {
                if (!item.isJsonPrimitive() || !item.getAsJsonPrimitive().isString()) return null;
                String text = item.getAsString();
                if (text.length() > 128 || !text.contains(":")) return null;
                var id = Identifier.tryParse(text);
                if (id == null || !id.toString().equals(text) || !held.add(id)) return null;
            }
            var entries = fields.getAsJsonArray("boxes");
            if (entries.isEmpty() || entries.size() > MAX_BOXES) return null;
            var boxes = new ArrayList<Box>(entries.size());
            for (var raw : entries) {
                var box = raw.getAsJsonObject();
                var coordinates = box.getAsJsonArray("bounds");
                if (coordinates.size() != 6) return null;
                double[] points = new double[6];
                for (int i = 0; i < points.length; i++) {
                    var coordinate = coordinates.get(i);
                    if (!coordinate.isJsonPrimitive() || !coordinate.getAsJsonPrimitive().isNumber()) return null;
                    double value = coordinate.getAsDouble();
                    if (!Double.isFinite(value) || Math.abs(value) > MAX_OFFSET) return null;
                    points[i] = value;
                }
                if (points[0] >= points[3] || points[1] >= points[4] || points[2] >= points[5]) return null;
                var color = box.get("argb");
                if (!color.isJsonPrimitive() || !color.getAsJsonPrimitive().isNumber()) return null;
                long argb = color.getAsBigDecimal().longValueExact();
                if (argb < 0x01000000L || argb > 0xffffffffL) return null;
                boxes.add(new Box(new Bounds(points[0], points[1], points[2], points[3], points[4], points[5]), (int)argb));
            }
            return new Spec(incarnation, Set.copyOf(held), fade, List.copyOf(boxes));
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    private static int integer(JsonElement value) {
        if (!value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber()) throw new IllegalArgumentException();
        return value.getAsBigDecimal().intValueExact();
    }

    record Fade(int previous, int current) {
        static final Fade ZERO = new Fade(0, 0);

        Fade tick(boolean held, int duration) {
            int next = held ? Math.min(duration, current + 1) : Math.max(0, current - 1);
            return current == next && previous == current ? this : new Fade(current, next);
        }

        float weight(float partial, int duration) {
            float sample = Float.isFinite(partial) ? Math.max(0, Math.min(1, partial)) : 0;
            return (previous + (current - previous) * sample) / duration;
        }
    }

    record View<C>(Identifier kind, C carrier, Spec spec, Fade fade) {
        List<Box> frames(float partial) {
            float weight = fade.weight(partial, spec.fadeTicks());
            if (weight <= 0) return List.of();
            var result = new ArrayList<Box>(spec.boxes().size());
            for (var box : spec.boxes()) {
                int alpha = Math.round((box.argb() >>> 24) * weight);
                if (alpha > 0) result.add(new Box(box.bounds(), (box.argb() & 0x00ffffff) | (alpha << 24)));
            }
            return List.copyOf(result);
        }
    }

    /** One independent fade per authoritative block position; carrier comparison is by identity. */
    static final class Tracker<C> {
        private final Map<BlockPos, View<C>> views = new HashMap<>();

        void update(BlockPos pos, Identifier kind, C carrier, Spec spec) {
            if (spec == null || carrier == null) {
                views.remove(pos);
                return;
            }
            var prior = views.get(pos);
            if (prior == null && views.size() >= LIMIT) return;
            var fade = prior != null && prior.carrier() == carrier && prior.kind().equals(kind)
                    && prior.spec().incarnation().equals(spec.incarnation())
                    && prior.spec().held().equals(spec.held()) && prior.spec().fadeTicks() == spec.fadeTicks()
                    ? prior.fade() : Fade.ZERO;
            views.put(pos.immutable(), new View<>(kind, carrier, spec, fade));
        }

        void tick(Identifier main, Identifier offhand, BiPredicate<BlockPos, C> live) {
            views.entrySet().removeIf(entry -> !live.test(entry.getKey(), entry.getValue().carrier()));
            views.replaceAll((pos, view) -> {
                var fade = view.fade().tick(view.spec().matches(main, offhand), view.spec().fadeTicks());
                return fade == view.fade() ? view : new View<>(view.kind(), view.carrier(), view.spec(), fade);
            });
        }

        void unload(int x, int z) {
            views.keySet().removeIf(pos -> pos.getX() >> 4 == x && pos.getZ() >> 4 == z);
        }

        void clear() { views.clear(); }

        List<Box> frames(BlockPos pos, float partial) {
            var view = views.get(pos);
            return view == null ? List.of() : view.frames(partial);
        }
    }

    static void update(ClientLevel world, BlockPos pos, Identifier kind, Spec spec) {
        if (level != world) {
            clear();
            level = world;
        }
        // Keep the legacy no-outline path free of a new block-state lookup.
        var carrier = spec != null && world != null && world.hasChunkAt(pos) ? world.getBlockState(pos) : null;
        ACTIVE.update(pos, kind, carrier, spec);
    }

    static void unload(int x, int z) { ACTIVE.unload(x, z); }

    static void clear() {
        ACTIVE.clear();
        level = null;
    }

    private static boolean live(ClientLevel world, BlockPos pos, BlockState carrier) {
        return world.hasChunkAt(pos) && world.getBlockState(pos) == carrier;
    }

    static void tick(Minecraft client) {
        if (level != client.level || client.player == null || !Companion.negotiated()) {
            clear();
            return;
        }
        if (ACTIVE.views.isEmpty() || client.isPaused()) return;
        ACTIVE.tick(DisplayVisibility.heldItemId(client.player.getMainHandItem()),
                DisplayVisibility.heldItemId(client.player.getOffhandItem()),
                (pos, carrier) -> live(level, pos, carrier));
    }

    public static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        var client = Minecraft.getInstance();
        var world = client.level;
        if (ACTIVE.views.isEmpty() || world == null || world != level || client.player == null
                || !Companion.negotiated() || !camera.initialized) return;
        float partial = client.getDeltaTracker().getGameTimeDeltaPartialTick(false);
        for (var entry : ACTIVE.views.entrySet()) {
            var pos = entry.getKey();
            var view = entry.getValue();
            if (!live(world, pos, view.carrier())) continue;
            var boxes = view.frames(partial);
            if (boxes.isEmpty()) continue;
            pose.pushPose();
            try {
                pose.translate(pos.getX() - camera.pos.x(), pos.getY() - camera.pos.y(), pos.getZ() - camera.pos.z());
                for (var box : boxes) {
                    var b = box.bounds();
                    collector.submitShapeOutline(pose, Shapes.box(b.minX(), b.minY(), b.minZ(), b.maxX(), b.maxY(), b.maxZ()),
                            RenderTypes.lines(), box.argb(), 2.5f, false);
                }
            } finally {
                pose.popPose();
            }
        }
    }
}
