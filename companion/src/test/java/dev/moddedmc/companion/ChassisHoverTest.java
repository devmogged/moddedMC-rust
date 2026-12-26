package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ChassisHoverTest {
    private static final String PROFILE = """
            {"version":1,"available":true,"group_available":true,
             "members":[[[0,0,0],"7",40001],[[0,0,-1],"8",40002]],
             "cells":[[[1,0,0],[0,1]],[[2,0,0],[0]],[[1,0,-1],[1]]]}
            """;

    private static ChassisHover.Data decode(String raw) {
        return ChassisHover.decode(JsonParser.parseString(raw));
    }

    @Test void validatesTheCompleteViewerSelectionAndActualMemberGenerations() {
        var data = decode(PROFILE);
        assertNotNull(data);
        assertTrue(data.available());
        assertTrue(data.groupAvailable());
        var origin = new BlockPos(10, 80, 5);
        assertEquals(Map.of(origin, new ChassisHover.Member(7L, 40001),
                origin.north(), new ChassisHover.Member(8L, 40002)), data.membersAt(origin));
        assertEquals(Map.of(origin, Set.of(origin.east(), origin.relative(Direction.EAST, 2)),
                origin.north(), Set.of(origin.east(), origin.east().north())), data.includedAt(origin));
        assertThrows(UnsupportedOperationException.class, () -> data.members().clear());
        for (String malformed : List.of("null", "{}", PROFILE.replace("\"version\":1", "\"version\":1.5"),
                PROFILE.replace("[0,0,-1]", "[0,0,0]"),
                PROFILE.replace("\"7\"", "\"-1\""),
                PROFILE.replace("\"8\"", "8"),
                PROFILE.replace("[[1,0,-1],[1]]", "[[1,0,-1],[2]]"),
                PROFILE.replace("[[1,0,-1],[1]]", "[[1,0,0],[1]]"),
                PROFILE.replace("[[1,0,-1],[1]]", "[[129,0,-1],[1]]"),
                PROFILE.replace("[0,1]", "[1,0]"),
                PROFILE.replace("[0,1]", "[0,0]"),
                PROFILE.replace("\"7\",40001", "\"7\",0"),
                PROFILE.replace("[0,0,0]", "[0,1,0]"),
                PROFILE.replace("\"group_available\":true", "\"group_available\":false"))) {
            assertNull(decode(malformed), malformed);
        }
        var single = decode("""
                {"version":1,"available":true,"group_available":false,
                 "members":[[[0,0,0],"7",40001]],"cells":[[[1,0,0],[0]]]}
                """);
        assertNotNull(single);
        assertFalse(single.groupAvailable());
        assertEquals(Map.of(origin, Set.of(origin.east())), single.includedAt(origin));
        var unavailable = decode("{\"version\":1,\"available\":false}");
        assertNotNull(unavailable);
        assertFalse(unavailable.available());
        assertTrue(unavailable.includedAt(origin).isEmpty());
    }

    @Test void ordinaryHoverAndMainHandLossKeepDifferentReleasedTimers() {
        var timer = new ChassisHover.Timer();
        for (int i = 0; i < 199; i++) timer.tick(true);
        assertEquals(1, timer.remaining());
        assertEquals(0, timer.fade());
        timer.keep();
        assertEquals(200, timer.remaining());
        timer.tick(false);
        assertEquals(20, timer.remaining());
        for (int i = 0; i < 20; i++) timer.tick(false);
        assertEquals(0, timer.remaining());
        assertEquals(1f, ChassisHover.alpha(timer.fade(), 0.5f), 1e-6f);
        timer.tick(false);
        timer.tick(false);
        assertEquals(0.421875f, ChassisHover.alpha(timer.fade(), 1), 1e-6f);
        for (int i = 0; i < 6; i++) timer.tick(false);
        assertTrue(timer.finished());
        assertEquals(0, ChassisHover.alpha(timer.fade(), 1), 1e-6f);
        timer.keep();
        assertFalse(timer.finished());
        assertEquals(200, timer.remaining());
    }

    @Test void sharedClusterCancelsInteriorFacesAndEveryEvenIncidenceEdge() {
        var p = new BlockPos(1, 0, 0);
        var two = ChassisRangePreview.select(BlockPos.ZERO, Set.of(p, p.east()));
        assertNotNull(two);
        assertTrue(two.exact());
        assertEquals(10, two.faces().size());
        assertEquals(16, two.edges().size());
        assertEquals(10, two.checkerFaces().size());
        assertEquals(96, two.solidEdges().size());
        var east = two.checkerFaces().stream().filter(q -> q.nx() == 1).findFirst().orElseThrow();
        assertTrue(east.vertices().stream().allMatch(v -> v.x() == 3 + 1 / 128f));
        assertTrue(two.solidEdges().stream().allMatch(q -> q.nx() == 0 && q.ny() == 1 && q.nz() == 0));
        assertEquals(1 - 1 / 32f, two.solidEdges().stream().flatMap(q -> q.vertices().stream())
                .mapToDouble(PrivateMeshes.Vertex::x).min().orElseThrow(), 1e-6);
        var faded = ChassisRangePreview.edgeQuads(two.edges(), 0.5f);
        assertEquals(1 - 1 / 64f, faded.stream().flatMap(q -> q.vertices().stream())
                .mapToDouble(PrivateMeshes.Vertex::x).min().orElseThrow(), 1e-6);

        var diagonal = ChassisRangePreview.select(BlockPos.ZERO, Set.of(BlockPos.ZERO, new BlockPos(1, 1, 0)));
        assertNotNull(diagonal);
        assertEquals(12, diagonal.faces().size());
        assertEquals(22, diagonal.edges().size());
        assertFalse(diagonal.edges().contains(new ChassisRangePreview.Edge(new BlockPos(1, 1, 0), Direction.SOUTH)));
    }
}
