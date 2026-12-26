package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;

/** The held Wrench's ordinary range display; no setting or world edit is sent. */
final class ChassisHover {
    private static final Identifier WRENCH = Identifier.parse("create:wrench");
    static final int DISPLAY_TIME = 200, HAND_LOST_TIME = 20, FADE_TICKS = 8;
    private static final int FRESH_TICKS = 20;
    private static final int MAX_MEMBERS = 128, MAX_CELLS = 256, MAX_SPAN = 128;
    private static ClientLevel level;
    private static long clock;
    private static Candidate pending;
    private static Active active;
    private static volatile Draw draw;

    private ChassisHover() {}

    static boolean chassis(Identifier kind) {
        return kind.getNamespace().equals("create") && switch (kind.getPath()) {
            case "linear_chassis", "secondary_linear_chassis", "radial_chassis" -> true;
            default -> false;
        };
    }

    record Member(long incarnation, int state) {}
    record Data(boolean available, boolean groupAvailable, Map<BlockPos, Member> members,
                Map<BlockPos, Set<BlockPos>> included) {
        Map<BlockPos, Member> membersAt(BlockPos origin) {
            var absolute = new HashMap<BlockPos, Member>();
            members.forEach((pos, epoch) -> absolute.put(origin.offset(pos), epoch));
            return Map.copyOf(absolute);
        }
        Map<BlockPos, Set<BlockPos>> includedAt(BlockPos origin) {
            var absolute = new HashMap<BlockPos, Set<BlockPos>>();
            included.forEach((member, cells) -> {
                var terrain = new HashSet<BlockPos>();
                for (var pos : cells) terrain.add(origin.offset(pos));
                absolute.put(origin.offset(member), Set.copyOf(terrain));
            });
            return Map.copyOf(absolute);
        }
    }

    private static int integer(JsonElement value) {
        if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isNumber())
            throw new IllegalArgumentException("Expected integer");
        return value.getAsBigDecimal().intValueExact();
    }

    private static boolean bool(JsonElement value) {
        if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isBoolean())
            throw new IllegalArgumentException("Expected boolean");
        return value.getAsBoolean();
    }

    private static BlockPos relative(int x, int y, int z) {
        if (Math.abs((long)x) > MAX_SPAN || Math.abs((long)y) > MAX_SPAN || Math.abs((long)z) > MAX_SPAN)
            throw new IllegalArgumentException("Chassis selection exceeds bound");
        return new BlockPos(x, y, z);
    }

    static Data decode(JsonElement raw) {
        try {
            JsonObject data = raw.getAsJsonObject();
            if (integer(data.get("version")) != 1) return null;
            boolean available = bool(data.get("available"));
            if (!available) return new Data(false, false, Map.of(), Map.of());
            boolean grouped = bool(data.get("group_available"));
            var rows = data.getAsJsonArray("members");
            if (rows.size() == 0 || rows.size() > MAX_MEMBERS || !grouped && rows.size() != 1) return null;
            var members = new HashMap<BlockPos, Member>();
            var ordered = new ArrayList<BlockPos>();
            var included = new HashMap<BlockPos, HashSet<BlockPos>>();
            for (var row : rows) {
                var fields = row.getAsJsonArray();
                if (fields.size() != 3) return null;
                var coordinates = fields.get(0).getAsJsonArray();
                if (coordinates.size() != 3 || !fields.get(1).getAsJsonPrimitive().isString()) return null;
                var pos = relative(integer(coordinates.get(0)), integer(coordinates.get(1)), integer(coordinates.get(2)));
                long epoch = Long.parseUnsignedLong(fields.get(1).getAsString());
                int state = integer(fields.get(2));
                if (state <= 0 || members.put(pos, new Member(epoch, state)) != null) return null;
                ordered.add(pos);
                included.put(pos, new HashSet<>());
            }
            if (!members.containsKey(BlockPos.ZERO)) return null;
            rows = data.getAsJsonArray("cells");
            if (rows.size() > MAX_CELLS) return null;
            var seen = new HashSet<BlockPos>();
            for (var row : rows) {
                var fields = row.getAsJsonArray();
                if (fields.size() != 2) return null;
                var coordinates = fields.get(0).getAsJsonArray();
                if (coordinates.size() != 3) return null;
                var pos = relative(integer(coordinates.get(0)), integer(coordinates.get(1)), integer(coordinates.get(2)));
                var indices = fields.get(1).getAsJsonArray();
                if (!seen.add(pos) || indices.size() == 0 || indices.size() > ordered.size()) return null;
                int previous = -1;
                for (var rawIndex : indices) {
                    int index = integer(rawIndex);
                    if (index <= previous || index >= ordered.size()) return null;
                    included.get(ordered.get(index)).add(pos);
                    previous = index;
                }
            }
            var complete = new HashMap<BlockPos, Set<BlockPos>>();
            included.forEach((member, cells) -> complete.put(member, Set.copyOf(cells)));
            return new Data(true, grouped, Map.copyOf(members), Map.copyOf(complete));
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    static final class Timer {
        private int remaining = DISPLAY_TIME, fade;
        void keep() { remaining = DISPLAY_TIME; fade = 0; }
        void tick(boolean wrench) {
            if (remaining == 0) fade++;
            else if (!wrench && remaining > HAND_LOST_TIME) remaining = HAND_LOST_TIME;
            else remaining--;
        }
        int remaining() { return remaining; }
        int fade() { return fade; }
        boolean finished() { return fade >= FADE_TICKS; }
    }

    static float alpha(int fade, float partial) {
        if (fade <= 0) return 1;
        float before = 1 - (fade - 1) / (float) FADE_TICKS;
        float after = 1 - fade / (float) FADE_TICKS;
        float sample = net.minecraft.util.Mth.lerp(partial, before, after);
        return Math.max(0, sample * sample * sample);
    }

    private record Carrier(BlockState physical, Integer logical) {}
    private record Candidate(BlockPos origin, boolean groupAvailable, Map<BlockPos, Member> members,
                             Map<BlockPos, Carrier> carriers, Map<BlockPos, Set<BlockPos>> included,
                             Set<BlockPos> group, long received) {
        boolean liveMember(ClientLevel world, BlockPos pos) {
            return live(world, pos, carriers.get(pos), members.get(pos));
        }
        boolean supports(ClientLevel world, BlockPos target, boolean grouped) {
            if (!liveMember(world, target)) return false;
            return !grouped || groupAvailable && carriers.size() == members.size()
                    && members.keySet().stream().allMatch(pos -> liveMember(world, pos));
        }
        Map<BlockPos, Member> selectedMembers(BlockPos target, boolean grouped) {
            return grouped ? members : Map.of(target, members.get(target));
        }
        Set<BlockPos> selectedCells(BlockPos target, boolean grouped) {
            return grouped ? group : included.get(target);
        }
    }
    private record Active(BlockPos origin, Carrier carrier, boolean grouped,
                          Map<BlockPos, Member> members, Set<BlockPos> cells,
                          ChassisRangePreview.Selection selection, Timer timer, Candidate witness) {}
    private record Draw(ClientLevel level, BlockPos origin, Carrier carrier, Member member,
                        ChassisRangePreview.Selection selection, int fade) {}

    static void clear() {
        level = null;
        clock = 0;
        pending = null;
        active = null;
        draw = null;
    }

    private static boolean holding(Minecraft client) {
        return client.player != null && WRENCH.equals(DisplayVisibility.heldItemId(client.player.getMainHandItem()));
    }

    private static BlockPos target(Minecraft client) {
        return holding(client) && client.hitResult instanceof BlockHitResult hit
                && hit.getType() == HitResult.Type.BLOCK ? hit.getBlockPos() : null;
    }

    private static boolean live(ClientLevel world, BlockPos pos, Carrier carrier, Member member) {
        if (carrier == null || member == null || !world.hasChunkAt(pos)
                || world.getBlockState(pos) != carrier.physical()) return false;
        Integer logical = LogicalBlockShapes.stateId((BlockGetter) world, pos);
        // Native logical side-channel identity, where present, must agree
        // with the actual server descriptor. Direct allocated carriers
        // still require the previously observed physical state.
        return logical == null ? carrier.logical() == null : logical == member.state();
    }

    static void receive(ClientLevel current, BlockPos origin, Data data) {
        var client = Minecraft.getInstance();
        if (client.level != current || !current.hasChunkAt(origin) || !origin.equals(target(client))) return;
        if (level != current) {
            clear();
            level = current;
        }
        if (!data.available()) {
            pending = null;
            active = null;
            draw = null;
            return;
        }
        var members = data.membersAt(origin);
        var included = data.includedAt(origin);
        var carriers = new HashMap<BlockPos, Carrier>();
        for (var entry : members.entrySet()) {
            var member = entry.getKey();
            if (!current.hasChunkAt(member)) continue;
            var physical = current.getBlockState(member);
            Integer logical = LogicalBlockShapes.stateId((BlockGetter) current, member);
            if (!physical.isAir() && (logical == null || logical == entry.getValue().state())) {
                carriers.put(member, new Carrier(physical, logical));
            }
        }
        var group = new HashSet<BlockPos>();
        included.values().forEach(group::addAll);
        pending = new Candidate(origin, data.groupAvailable(), members, Map.copyOf(carriers),
                included, Set.copyOf(group), clock);
    }

    static void tick(Minecraft client) {
        if (!Companion.negotiated() || client.level == null || client.player == null) {
            clear();
            return;
        }
        if (level != client.level) {
            clear();
            level = client.level;
        }
        if (client.isPaused()) return;
        clock++;
        boolean wrench = holding(client);
        if (active != null) {
            active.timer().tick(wrench);
            if (active.timer().finished()
                    || !live(level, active.origin(), active.carrier(), active.members().get(active.origin())))
                active = null;
        }
        var target = target(client);
        boolean grouped = client.hasControlDown();
        if (pending != null && (clock - pending.received() > FRESH_TICKS
                || !pending.liveMember(level, pending.origin()))) pending = null;
        // A live admitted group's per-member images keep working locally even
        // between server heartbeats, including a frozen server. An unseen
        // chassis or a changed/unloaded carrier needs a new actual image.
        if (target != null) {
            var witness = pending != null && target.equals(pending.origin()) ? pending
                    : active != null && active.witness().members().containsKey(target) ? active.witness() : null;
            if (witness != null) {
                if (witness.supports(level, target, grouped)) {
                    var members = witness.selectedMembers(target, grouped);
                    var terrain = witness.selectedCells(target, grouped);
                    if (terrain.stream().allMatch(level::hasChunkAt)) {
                        if (active == null || active.grouped() != grouped || !active.members().equals(members)
                                || !active.cells().equals(terrain)) {
                            var relative = new HashSet<BlockPos>();
                            for (var pos : terrain) relative.add(pos.subtract(target));
                            active = new Active(target, witness.carriers().get(target), grouped, members, terrain,
                                    ChassisRangePreview.select(target, relative), new Timer(), witness);
                        } else {
                            active.timer().keep();
                            // Retain original render origin while refreshing a
                            // matching group at any of its admitted members.
                            active = new Active(active.origin(), active.carrier(), grouped, members, terrain,
                                    active.selection(), active.timer(), witness);
                        }
                    } else active = null;
                } else active = null;
            }
        }
        draw = active == null || active.selection() == null ? null
                : new Draw(level, active.origin(), active.carrier(), active.members().get(active.origin()),
                        active.selection(), active.timer().fade());
    }

    static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        var client = Minecraft.getInstance();
        var frame = draw;
        if (frame == null || client.level != frame.level() || !Companion.negotiated()
                || !live(frame.level(), frame.origin(), frame.carrier(), frame.member())) return;
        float partial = client.getDeltaTracker().getGameTimeDeltaPartialTick(false);
        ChassisRangePreview.submitExact("hover", frame.selection(), alpha(frame.fade(), partial),
                pose, collector, camera);
    }
}
