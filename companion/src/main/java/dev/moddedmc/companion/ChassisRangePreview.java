package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;

/** Terrain selected by the authored Chassis board, relative to its real block. */
public final class ChassisRangePreview {
    private static final Identifier CHECKER = Identifier.parse("create:textures/special/highlighted_checkerboard.png");
    private static final int MAX_CELLS = 4096;
    private static final float SURFACE = .001f;

    record Cell(BlockPos relative, int single, int bulk) {}

    static List<Cell> cells(JsonElement data, int max) {
        if (data == null || !data.isJsonArray() || data.getAsJsonArray().size() > MAX_CELLS) return List.of();
        var cells = new ArrayList<Cell>();
        var seen = new HashSet<BlockPos>();
        for (var raw : data.getAsJsonArray()) {
            var record = raw.getAsJsonArray();
            if (record.size() != 5) return List.of();
            int x = record.get(0).getAsInt(), y = record.get(1).getAsInt(), z = record.get(2).getAsInt();
            if (Math.abs((long)x) > 30_000_000 || Math.abs((long)y) > 4096 || Math.abs((long)z) > 30_000_000) return List.of();
            int single = record.get(3).getAsInt(), group = record.get(4).getAsInt();
            if (single < 0 || group < 1 || single > max || group > max || single > 0 && group > single) return List.of();
            var position = new BlockPos(x, y, z);
            if (!seen.add(position)) return List.of();
            cells.add(new Cell(position, single, group));
        }
        return List.copyOf(cells);
    }

    record Face(BlockPos cell, Direction side) {}
    record Edge(BlockPos position, Direction direction) {}
    record Selection(BlockPos origin, List<Edge> edges, List<Face> faces) {}
    private static final Direction[] POSITIVE = { Direction.EAST, Direction.UP, Direction.SOUTH };
    private RangeBoard previous;
    private ClientLevel level;
    private int distance;
    private boolean bulk;
    private Selection selection;

    Selection view(ClientLevel current, RangeBoard board, int range, boolean grouped) {
        if (board.preview().isEmpty()) return null;
        if (current == level && board == previous && range == distance && grouped == bulk) return selection;
        level = current;
        previous = board;
        distance = range;
        bulk = grouped;
        var terrain = new HashSet<BlockPos>();
        for (var cell : board.preview()) {
            int minimum = grouped ? cell.bulk() : cell.single();
            if (minimum > 0 && minimum <= range && current.isLoaded(board.pos().offset(cell.relative()))) {
                terrain.add(cell.relative());
            }
        }
        var faces = new ArrayList<Face>();
        var edges = new HashSet<Edge>();
        for (var cell : terrain) {
            for (var side : Direction.values()) {
                if (!terrain.contains(cell.relative(side))) faces.add(new Face(cell, side));
            }
            for (int axis = 0; axis < 3; axis++) {
                var u = POSITIVE[(axis + 1) % 3];
                var v = POSITIVE[(axis + 2) % 3];
                for (int i = 0; i < 4; i++) {
                    var start = cell.relative(u, i & 1).relative(v, i >> 1);
                    if (boundary(terrain, start, u, v)) edges.add(new Edge(start, POSITIVE[axis]));
                }
            }
        }
        selection = terrain.isEmpty() ? null
                : new Selection(board.pos(), List.copyOf(edges), List.copyOf(faces));
        return selection;
    }

    // Flat neighboring faces share no line. A convex/concave corner (or two
    // diagonally touching cells) retains its one exposed outline segment.
    private static boolean boundary(HashSet<BlockPos> terrain, BlockPos pos, Direction u, Direction v) {
        int mask = 0;
        for (int i = 0; i < 4; i++) {
            if (terrain.contains(pos.relative(u, -(i & 1)).relative(v, -(i >> 1)))) mask |= 1 << i;
        }
        return (Integer.bitCount(mask) & 1) != 0 || mask == 6 || mask == 9;
    }

    public static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        var client = Minecraft.getInstance();
        if (!(client.gui.screen() instanceof RangeBoardScreen board) || camera.pos == null) return;
        var selection = board.terrain();
        if (selection == null) return;
        var origin = selection.origin();
        pose.pushPose();
        pose.translate(origin.getX() - camera.pos.x(), origin.getY() - camera.pos.y(), origin.getZ() - camera.pos.z());
        collector.submitCustomGeometry(pose, RenderTypes.linesDepthBias(), (matrix, output) -> {
            for (var edge : selection.edges()) {
                var side = edge.direction();
                var a = edge.position();
                var b = a.relative(side);
                for (int i = 0; i < 2; i++) {
                    var p = i == 0 ? a : b;
                    output.addVertex(matrix.pose(), p.getX(), p.getY(), p.getZ()).setColor(0xffffffff)
                            .setNormal(matrix, side.getStepX(), side.getStepY(), side.getStepZ()).setLineWidth(2.5f);
                }
            }
        });
        // The upstream checker is a local release asset; the outline itself
        // remains useful in a pack without authorized artwork installed.
        if (client.getResourceManager().getResource(CHECKER).isPresent()) submitFaces(pose, collector, selection);
        pose.popPose();
    }

    private static void submitFaces(PoseStack pose, SubmitNodeCollector collector, Selection selection) {
        collector.submitCustomGeometry(pose, RenderTypes.text(CHECKER), (matrix, output) -> {
            for (var face : selection.faces()) {
                var side = face.side();
                var cell = face.cell();
                float normal = side.getAxisDirection() == Direction.AxisDirection.POSITIVE ? 1 + SURFACE : -SURFACE;
                for (int i = 0; i < 4; i++) {
                    int u = i == 0 || i == 3 ? 0 : 1, v = i < 2 ? 0 : 1;
                    float x = cell.getX(), y = cell.getY(), z = cell.getZ();
                    switch (side.getAxis()) {
                        case X -> { x += normal; y += v; z += u; }
                        case Y -> { x += u; y += normal; z += v; }
                        case Z -> { x += u; y += v; z += normal; }
                    }
                    output.addVertex(matrix.pose(), x, y, z).setColor(0xffffffff).setUv(u, v)
                            .setLight(LightCoordsUtil.FULL_BRIGHT);
                }
            }
        });
    }
}
