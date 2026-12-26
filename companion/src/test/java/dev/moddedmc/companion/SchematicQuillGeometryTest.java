package dev.moddedmc.companion;

import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class SchematicQuillGeometryTest {
    @Test
    void acceptedCornersAreInclusiveAndTheOutlineChasesHalfEachTick() {
        var box = SchematicQuillGeometry.selection(new BlockPos(2, 4, -1), new BlockPos(-2, 3, 1));
        assertEquals(-2, box.minX);
        assertEquals(3, box.maxX);
        assertEquals(3, box.minY);
        assertEquals(5, box.maxY);
        assertEquals(-1, box.minZ);
        assertEquals(2, box.maxZ);
        var first = new AABB(0, 0, 0, 1, 1, 1);
        var second = new AABB(0, 0, 0, 5, 3, 1);
        var chased = SchematicQuillGeometry.interpolate(first, second, .5f);
        assertEquals(3, chased.maxX);
        assertEquals(2, chased.maxY);
        assertEquals(2, SchematicQuillGeometry.interpolate(first, chased, .5f).maxX);
    }

    @Test
    void outsideSelectsEntryAndInsideSelectsExitUsingTheActualCameraSide() {
        var box = new AABB(0, 0, 0, 3, 2, 2);
        var outside = new Vec3(-2.5, .8, .5);
        var target = new Vec3(67.5, .8, .5);
        assertEquals(Direction.WEST, SchematicQuillGeometry.pointedFace(box, outside, target, outside));
        var inside = new Vec3(1.5, .8, .5);
        assertEquals(Direction.EAST, SchematicQuillGeometry.pointedFace(box, inside, target, inside));
        assertNull(SchematicQuillGeometry.pointedFace(box, outside, new Vec3(-72.5, .8, .5), outside));
    }

    @Test
    void checkerTilesInReleasedDimensionsAndEachEdgeIsASolidCuboid() {
        var box = new AABB(0, 0, 0, 3, 2, 1);
        var ordinary = SchematicQuillGeometry.faces(box, Direction.NORTH, false);
        var highlighted = SchematicQuillGeometry.faces(box, Direction.NORTH, true);
        assertEquals(5, ordinary.size());
        assertEquals(1, highlighted.size());
        var north = highlighted.getFirst();
        assertEquals(-1f, north.nz());
        assertEquals(3f, north.vertices().get(2).u());
        assertEquals(2f, north.vertices().get(2).v());
        var edges = SchematicQuillGeometry.edges(box, SchematicQuillGeometry.EDGE_WIDTH);
        assertEquals(72, edges.size());
        double minX = edges.stream().flatMap(q -> q.vertices().stream())
                .mapToDouble(PrivateMeshes.Vertex::x).min().orElseThrow();
        double maxX = edges.stream().flatMap(q -> q.vertices().stream())
                .mapToDouble(PrivateMeshes.Vertex::x).max().orElseThrow();
        assertEquals(-1 / 32.0, minX);
        assertEquals(3 + 1 / 32.0, maxX);
    }

    @Test
    void onlyExactTransparentOwnedSnapshotCarriesAnAcceptedBox() {
        var key = net.minecraft.resources.Identifier.parse("create:schematic_quill/snapshot");
        var texture = net.minecraft.resources.Identifier.parse("moddedmc:textures/misc/quill_outline_white.png");
        var box = new AABB(0, 0, 0, 4, 2, 1);
        var quads = new java.util.ArrayList<PrivateMeshes.Quad>();
        for (Direction direction : new Direction[] {Direction.DOWN, Direction.UP, Direction.NORTH,
                Direction.SOUTH, Direction.WEST, Direction.EAST})
            quads.add(SchematicQuillGeometry.face(box, direction, false));
        var geometry = new PrivateMeshes.Geometry(texture, new Vec3(8, 100, -7), 0x030b, 0,
                java.util.List.copyOf(quads));
        var receipt = SchematicQuillPreview.decode(key, geometry);
        assertNotNull(receipt);
        assertEquals(SchematicQuillPreview.Stage.VOLUME, receipt.stage());
        assertEquals(11, receipt.range());
        assertEquals(new AABB(8, 100, -7, 12, 102, -6), receipt.bounds());
        assertNull(SchematicQuillPreview.decode(
                net.minecraft.resources.Identifier.parse("create:other"), geometry));
        assertNull(SchematicQuillPreview.decode(key, new PrivateMeshes.Geometry(texture, geometry.origin(),
                0x33030b, 0, geometry.quads())));
        assertNull(SchematicQuillPreview.decode(key, new PrivateMeshes.Geometry(texture, geometry.origin(),
                0x010b, 0, geometry.quads())));
        assertNull(SchematicQuillPreview.decode(key, new PrivateMeshes.Geometry(texture, geometry.origin(),
                0x0365, 0, geometry.quads())));
        quads.set(1, quads.getFirst());
        assertNull(SchematicQuillPreview.decode(key, new PrivateMeshes.Geometry(texture, geometry.origin(),
                0x030b, 0, java.util.List.copyOf(quads))));
    }

    @Test
    void releaseFadeIsCubicWithEightTickWindow() {
        var box = new AABB(0, 0, 0, 1, 1, 1);
        assertEquals(1f, new SchematicQuillPreview.Draw(box, box, box, null, 0).alpha(.5f));
        assertEquals(.125f, new SchematicQuillPreview.Draw(box, box, box, null, -4).alpha(1));
        assertEquals(0f, new SchematicQuillPreview.Draw(box, box, box, null, -8).alpha(1));
    }
}
