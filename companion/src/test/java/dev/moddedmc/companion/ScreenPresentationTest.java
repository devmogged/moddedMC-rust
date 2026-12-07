package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.List;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class ScreenPresentationTest {
    @Test
    void routePlotFitsExtremeCoordinatesAndPreservesDirection() {
        var plot = new StandaloneLayout.Plot("points", 0, 0, 100, 60, null);
        var points = JsonParser.parseString("[[-29999999,-29999999],[0,0],[29999999,29999999]]");
        assertEquals(List.of(
                new StandalonePackScreen.PlotPoint(26, 6),
                new StandalonePackScreen.PlotPoint(50, 30),
                new StandalonePackScreen.PlotPoint(74, 54)),
                StandalonePackScreen.projectPlot(points, plot));
        assertTrue(StandalonePackScreen.projectPlot(JsonParser.parseString("[[1.25,0]]"), plot).isEmpty());
        assertTrue(StandalonePackScreen.projectPlot(JsonParser.parseString("[[30000000,0]]"), plot).isEmpty());
    }

    @Test
    void terrainAndRouteShareWorldCoordinates() {
        var plot = new StandaloneLayout.Plot("points", 0, 0, 100, 60, "terrain");
        var terrain = StandalonePackScreen.PlotTerrain.parse(JsonParser.parseString(
                "[-10,-10,10,2,2,[0,-16777216,-16777093,-1]]"));
        assertNotNull(terrain);
        assertEquals(List.of(new StandalonePackScreen.PlotPoint(3, 2),
                        new StandalonePackScreen.PlotPoint(53, 32)),
                StandalonePackScreen.projectPlot(JsonParser.parseString("[[-10,-10],[0,0]]"), plot, terrain));
        assertNull(StandalonePackScreen.PlotTerrain.parse(JsonParser.parseString(
                "[0,0,1,2,2,[0]]")));
    }

    @Test
    void exploredTerrainPersistsAcrossSessionsAndZoomKeepsCursorPosition(
            @org.junit.jupiter.api.io.TempDir java.nio.file.Path dir) {
        var store = new ExploredTerrain.Store(dir);
        var sample = new ExploredTerrain.Sample(0xff123456, 72);
        store.put(-257, 255, sample);
        store.put(29_999_999, -29_999_999, sample);
        store.flush();
        var reopened = new ExploredTerrain.Store(dir);
        assertEquals(sample, reopened.get(-257, 255));
        assertEquals(sample, reopened.get(29_999_999, -29_999_999));
        assertNull(reopened.get(-256, 255));
        assertArrayEquals(new int[] {sample.color(), 0}, reopened.colors(-257, 255, 1, 2, 1));
        var plot = new StandaloneLayout.Plot("points", 0, 0, 100, 60, "terrain", true);
        var terrain = new StandalonePackScreen.PlotTerrain(-40, -24, 4, 20, 12, new int[240]);
        var zoom = terrain.zoom(75, 45, plot, true);
        assertEquals(2, zoom.step());
        assertEquals(terrain.coordinates(75, 45, plot), zoom.coordinates(75, 45, plot));
        var far = zoom.view(Long.MAX_VALUE, Long.MIN_VALUE, Integer.MAX_VALUE);
        assertTrue(far.x() + (long) far.columns() * far.step() <= 30_000_000);
        assertEquals(-29_999_999, far.z());
    }

    @Test
    void mountHintUsesExactUtf8AndRejectsInvalidPackets() {
        byte[] text = "Ready".getBytes(StandardCharsets.UTF_8);
        byte[] packet = ByteBuffer.allocate(7 + text.length)
                .put((byte) 1).putInt(12).putShort((short) 8).put(text).array();
        assertEquals(new MountHint.Update(12, 8, "Ready"), MountHint.decode(packet));
        packet[7] = (byte) 0xc0;
        assertNull(MountHint.decode(packet));
        packet[7] = (byte) '\n';
        assertNull(MountHint.decode(packet));
        assertNull(MountHint.decode(new byte[136]));
    }
}
