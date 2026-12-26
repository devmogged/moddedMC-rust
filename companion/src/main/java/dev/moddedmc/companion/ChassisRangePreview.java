package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

/** Terrain selected by the authored Chassis board, relative to its real block. */
public final class ChassisRangePreview {
    private static final Identifier CHECKER = Identifier.parse("create:textures/special/highlighted_checkerboard.png");
    private static final int MAX_CELLS = 4096;
    private static final float SURFACE = .001f;
    // The same independently-authored opaque white pixel as the Quill outline.
    private static final Identifier BLANK = Identifier.parse("moddedmc:textures/misc/quill_outline_white.png");
    private static final int EXACT_CELLS = 256;
    private static final double FACE_OFFSET = 1 / 128.0;
    private static final float EDGE_WIDTH = 1 / 16f;
    private static final String FRAME_PREFIX = "chassis_range/";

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
    record Selection(BlockPos origin, List<Edge> edges, List<Face> faces,
                     List<PrivateMeshes.Quad> solidEdges, List<PrivateMeshes.Quad> checkerFaces,
                     int[][] edgeLight, int[][] faceLight) {
        boolean exact() { return !solidEdges.isEmpty(); }
    }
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
        selection = select(board.pos(), terrain);
        return selection;
    }

    static Selection select(BlockPos origin, Set<BlockPos> terrain) {
        if (terrain.isEmpty()) return null;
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
        var boundary = List.copyOf(edges);
        var surface = List.copyOf(faces);
        // Keep the older bounded board line fallback for very large views;
        // ordinary previews use the released world-width cuboids below.
        boolean exact = terrain.size() <= EXACT_CELLS;
        var solid = exact ? edgeQuads(boundary, 1) : List.<PrivateMeshes.Quad>of();
        var checker = exact ? faceQuads(surface) : List.<PrivateMeshes.Quad>of();
        return new Selection(origin, boundary, surface, solid, checker,
                fullLight(solid.size()), fullLight(checker.size()));
    }

    // Released BlockClusterOutline toggles every included edge, so a convex
    // or concave corner (odd incidence) survives; even incidence cancels.
    private static boolean boundary(Set<BlockPos> terrain, BlockPos pos, Direction u, Direction v) {
        int mask = 0;
        for (int i = 0; i < 4; i++) {
            if (terrain.contains(pos.relative(u, -(i & 1)).relative(v, -(i >> 1)))) mask |= 1 << i;
        }
        return (Integer.bitCount(mask) & 1) != 0;
    }

    static List<PrivateMeshes.Quad> faceQuads(List<Face> faces) {
        var quads = new ArrayList<PrivateMeshes.Quad>(faces.size());
        for (var face : faces) {
            var side = face.side();
            var p = face.cell();
            double x = p.getX() + side.getStepX() * FACE_OFFSET;
            double y = p.getY() + side.getStepY() * FACE_OFFSET;
            double z = p.getZ() + side.getStepZ() * FACE_OFFSET;
            quads.add(SchematicQuillGeometry.face(new AABB(x, y, z, x + 1, y + 1, z + 1), side, false));
        }
        return List.copyOf(quads);
    }

    static List<PrivateMeshes.Quad> edgeQuads(List<Edge> edges, float alpha) {
        var quads = new ArrayList<PrivateMeshes.Quad>(edges.size() * 6);
        double half = EDGE_WIDTH * alpha / 2;
        for (var edge : edges) {
            var p = edge.position();
            var d = edge.direction();
            var box = new AABB(p.getX() - half, p.getY() - half, p.getZ() - half,
                    p.getX() + d.getStepX() + half, p.getY() + d.getStepY() + half,
                    p.getZ() + d.getStepZ() + half);
            for (var side : Direction.values()) {
                var face = SchematicQuillGeometry.face(box, side, false);
                // The released chassis cluster explicitly disables line normals.
                quads.add(new PrivateMeshes.Quad(face.vertices(), 0, 1, 0, null));
            }
        }
        return List.copyOf(quads);
    }

    static boolean renderedKey(Identifier key) {
        return key.getNamespace().equals("create") && key.getPath().startsWith(FRAME_PREFIX);
    }

    static boolean edgeKey(Identifier key) {
        return renderedKey(key) && key.getPath().endsWith("_edges");
    }

    static boolean faceKey(Identifier key) {
        return renderedKey(key) && key.getPath().endsWith("_faces");
    }

    private static int[][] fullLight(int count) {
        var light = new int[count][];
        int[] quad = {LightCoordsUtil.FULL_BRIGHT, LightCoordsUtil.FULL_BRIGHT,
                LightCoordsUtil.FULL_BRIGHT, LightCoordsUtil.FULL_BRIGHT};
        java.util.Arrays.fill(light, quad);
        return light;
    }

    private static void frame(String key, Identifier texture, Vec3 origin, float alpha,
                              List<PrivateMeshes.Quad> quads, int[][] light, PoseStack pose,
                              SubmitNodeCollector collector, CameraRenderState camera) {
        if (quads.isEmpty()) return;
        int color = 0xffffff | (Math.clamp(Math.round(alpha * 255), 0, 255) << 24);
        var geometry = new PrivateMeshes.Geometry(texture, origin, color, 0, quads);
        new PrivateMeshes.Frame(Identifier.fromNamespaceAndPath("create", FRAME_PREFIX + key),
                geometry, light, alpha < 1).submit(pose, collector, camera);
    }

    static void submitExact(String kind, Selection selection, float alpha, PoseStack pose,
                            SubmitNodeCollector collector, CameraRenderState camera) {
        var client = Minecraft.getInstance();
        if (selection == null || !selection.exact() || alpha < 1 / 8f) return;
        var p = selection.origin();
        var origin = new Vec3(p.getX(), p.getY(), p.getZ());
        if (client.getResourceManager().getResource(CHECKER).isPresent()) {
            frame(kind + "_faces", CHECKER, origin, alpha, selection.checkerFaces(), selection.faceLight(),
                    pose, collector, camera);
        }
        if (client.getResourceManager().getResource(BLANK).isPresent()) {
            var edges = alpha == 1 ? selection.solidEdges() : edgeQuads(selection.edges(), alpha);
            frame(kind + "_edges", BLANK, origin, alpha, edges, selection.edgeLight(), pose, collector, camera);
        }
    }

    public static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        var client = Minecraft.getInstance();
        if (camera.pos == null) return;
        if (!(client.gui.screen() instanceof RangeBoardScreen board)) {
            ChassisHover.submit(pose, collector, camera);
            return;
        }
        var selection = board.terrain();
        if (selection == null) return;
        if (selection.exact() && client.getResourceManager().getResource(BLANK).isPresent()) {
            submitExact("board", selection, 1, pose, collector, camera);
            return;
        }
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
