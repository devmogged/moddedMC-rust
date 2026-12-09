package dev.moddedmc.companion.ponder;

import net.minecraft.resources.Identifier;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

import java.util.Map;
import java.util.List;

import static org.junit.jupiter.api.Assertions.*;

class PonderWireTest {
    private static final Identifier COPPER = Identifier.parse("createaddition:textures/wire/copper.png");
    private static final Vector3f A = new Vector3f(2.5f, 3.3125f, 3.5f);
    private static final Vector3f B = new Vector3f(4.5f, 2.3125f, 2.5f);
    private static final float DISTANCE = (float) Math.sqrt(6);

    @Test
    void savedLinkIsHiddenUntilBothSocketsAreVisibleAndFollowsTheirFlyIn() {
        var link = new PonderWire.Link(new PonderWire.Endpoint(1, A), new PonderWire.Endpoint(2, B), DISTANCE, COPPER);
        var first = new PonderWire.Placement(new Vector3f(2, 3, 3), new Vector3f(2, 3.75f, 3), null, null);
        var second = new PonderWire.Placement(new Vector3f(4, 2, 2), new Vector3f(4, 2.75f, 2), null, null);
        assertNull(link.resolve(Map.of()));
        assertNull(link.resolve(Map.of(1L, first)));
        assertNull(link.resolve(Map.of(2L, second)));
        var mesh = link.resolve(Map.of(1L, first, 2L, second));
        assertNotNull(mesh);
        assertEquals(new Vector3f(A).add(0, .75f, 0), mesh.from());
        assertEquals(new Vector3f(B).add(0, .75f, 0), mesh.to());
        assertEquals(48, mesh.quads().size());
        assertEquals(A, link.from().point(), "resolving a frame must not mutate the saved link");
    }

    @Test
    void socketUsesTheSameRotationAroundTheSectionPivotAsTheBlock() {
        var placement = new PonderWire.Placement(new Vector3f(2, 3, 3), new Vector3f(3, 3, 3),
                new Quaternionf().rotateY((float) (Math.PI / 2)), new Vector3f(3, 3, 3));
        var tip = placement.tip(A);
        assertEquals(3.5f, tip.x, 1e-6f);
        assertEquals(3.3125f, tip.y, 1e-6f);
        assertEquals(2.5f, tip.z, 1e-6f);
    }

    @Test
    void sectionTurnsAccumulateAtConstantSpeedAndReturnToOriginalPose() {
        var original = new Vector3f(2, 3, 3);
        var point = new Vector3f(2.5f, 3.5f, 3.5f);
        var pivot = new Vector3f(1.5f, 3.5f, 3.5f);
        var transforms = List.of(
                new PonderPlayback.Transform(0, 20, new Vector3f(), pivot, new Vector3f(0, 90, 0)),
                new PonderPlayback.Transform(40, 20, new Vector3f(), pivot, new Vector3f(0, -90, 0)),
                new PonderPlayback.Transform(80, 20, new Vector3f(), pivot, new Vector3f(0, 60, 0)),
                new PonderPlayback.Transform(110, 20, new Vector3f(), pivot, new Vector3f(0, 60, 0)));
        var partial = PonderPlayback.sectionPlacement(original, original, transforms, 5).tip(point);
        assertEquals(1.5 + Math.cos(Math.PI / 8), partial.x, 1e-6);
        assertEquals(3.5 - Math.sin(Math.PI / 8), partial.z, 1e-6);
        var reset = PonderPlayback.sectionPlacement(original, original, transforms, 60).tip(point);
        assertEquals(point.x, reset.x, 1e-6);
        assertEquals(point.z, reset.z, 1e-6);
        var finalPose = PonderPlayback.sectionPlacement(original, original, transforms, 130).tip(point);
        assertEquals(1, finalPose.x, 1e-6);
        assertEquals(3.5 - Math.sqrt(3) / 2, finalPose.z, 1e-6);
    }

    @Test
    void releasedCrossedStripsHaveTwentyFourSectionsAndAlternatingTextureHalves() {
        var mesh = new PonderWire.Mesh(A, B, DISTANCE, COPPER);
        var quads = mesh.quads();
        assertEquals(48, quads.size());
        assertEquals(A, mesh.center(0));
        assertEquals(B, mesh.center(24));
        assertEquals(3.5f, mesh.center(12).x, 1e-6f);
        assertEquals(3.3125f - .75f - DISTANCE / 32f, mesh.center(12).y, 1e-6f);
        assertEquals(3f, mesh.center(12).z, 1e-6f);
        for (int strip = 0; strip < 2; strip++) {
            for (int i = 0; i < 24; i++) {
                var quad = quads.get(strip * 24 + i);
                assertEquals(i % 2 == 0 ? .75f : .25f, quad.vertices().get(0).u());
                assertEquals(i % 2 == 0 ? .25f : .75f, quad.vertices().get(2).u());
                assertEquals(1f, quad.normal().length(), 1e-5f);
                if (i < 23) {
                    var next = quads.get(strip * 24 + i + 1);
                    assertEquals(quad.vertices().get(2), next.vertices().get(1));
                    assertEquals(quad.vertices().get(3), next.vertices().get(0));
                }
            }
        }
    }

    @Test
    void verticalLinkHasTwoNondegenerateCrossedStrips() {
        var mesh = new PonderWire.Mesh(new Vector3f(0, 1, 0), new Vector3f(0, 5, 0), 4, COPPER);
        var quads = mesh.quads();
        assertEquals(48, quads.size());
        assertEquals(0f, quads.get(0).normal().dot(quads.get(24).normal()), 1e-5f);
    }
}
