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
                "{\"x\":-10,\"z\":-10,\"step\":10,\"width\":2,\"height\":2,\"colors\":[-1,0,123,16777215]}"));
        assertNotNull(terrain);
        assertEquals(List.of(new StandalonePackScreen.PlotPoint(26, 6),
                        new StandalonePackScreen.PlotPoint(50, 30)),
                StandalonePackScreen.projectPlot(JsonParser.parseString("[[-10,-10],[0,0]]"), plot, terrain));
        assertNull(StandalonePackScreen.PlotTerrain.parse(JsonParser.parseString(
                "{\"x\":0,\"z\":0,\"step\":1,\"width\":2,\"height\":2,\"colors\":[0]}")));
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
