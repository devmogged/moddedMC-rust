package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;
import net.minecraft.SharedConstants;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class GlassRenderingTest {
    @TempDir Path temp;

    @BeforeAll
    static void bootstrap() {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
    }

    @Test
    void projectedGlassLayersAndNeighborIdentity() throws IOException {
        var clear = Blocks.NOTE_BLOCK.defaultBlockState();
        var red = clear.setValue(BlockStateProperties.NOTE, 1);
        var blue = clear.setValue(BlockStateProperties.NOTE, 2);
        var rotatedRed = clear.setValue(BlockStateProperties.NOTE, 3);
        String json = "{\"" + Block.getId(clear) + "\":0,\"" + Block.getId(red)
                + "\":1,\"" + Block.getId(blue) + "\":1,\"" + Block.getId(rotatedRed) + "\":1}";
        String groups = "{\"" + Block.getId(rotatedRed) + "\":" + Block.getId(red) + "}";
        var rendering = GlassRendering.load(pack(json, groups, null));
        assertEquals(ChunkSectionLayer.CUTOUT, rendering.layer(clear));
        assertEquals(ChunkSectionLayer.TRANSLUCENT, rendering.layer(red));
        assertEquals(ChunkSectionLayer.TRANSLUCENT, rendering.layer(rotatedRed));
        assertEquals(ChunkSectionLayer.TRANSLUCENT, rendering.layer(blue));
        assertEquals(Boolean.TRUE, rendering.skipRendering(red, red));
        assertEquals(Boolean.TRUE, rendering.skipRendering(red, rotatedRed));
        assertEquals(Boolean.TRUE, rendering.skipRendering(rotatedRed, red));
        assertEquals(Boolean.FALSE, rendering.skipRendering(red, blue));
        assertEquals(Boolean.FALSE, rendering.skipRendering(clear, red));
        assertNull(rendering.skipRendering(Blocks.GLASS.defaultBlockState(), clear));
    }

    @Test
    void legacyPackCullsOnlyIdenticalStates() throws IOException {
        var first = Blocks.NOTE_BLOCK.defaultBlockState();
        var second = first.setValue(BlockStateProperties.NOTE, 1);
        String layers = "{\"" + Block.getId(first) + "\":1,\"" + Block.getId(second) + "\":1}";
        var rendering = GlassRendering.load(pack(layers, null, null));
        assertEquals(ChunkSectionLayer.TRANSLUCENT, rendering.layer(first));
        assertEquals(Boolean.TRUE, rendering.skipRendering(first, first));
        assertEquals(Boolean.FALSE, rendering.skipRendering(first, second));
    }

    @Test
    void pillarWindowUsesItsSavedAxisAndKeepsFacesBetweenDifferentAxes() throws IOException {
        var vertical = Blocks.NOTE_BLOCK.defaultBlockState();
        var horizontal = vertical.setValue(BlockStateProperties.NOTE, 1);
        var sprite = "railways:block/palettes/red/single_pane_window";
        String layers = "{\"" + Block.getId(vertical) + "\":0,\"" + Block.getId(horizontal) + "\":0}";
        String pillars = "{\"" + Block.getId(vertical) + "\":[\"y\",\"" + sprite
                + "\"],\"" + Block.getId(horizontal) + "\":[\"z\",\"" + sprite + "\"]}";
        var rendering = GlassRendering.load(pack(layers, null, pillars));
        assertEquals(new GlassRendering.Pillar(Direction.UP, Identifier.parse(sprite)), rendering.pillars().get(vertical));
        assertEquals(new GlassRendering.Pillar(Direction.NORTH, Identifier.parse(sprite)), rendering.pillars().get(horizontal));
        assertEquals(Boolean.TRUE, rendering.skipRendering(vertical, vertical));
        assertEquals(Boolean.FALSE, rendering.skipRendering(vertical, horizontal));
    }

    private Path pack(String layers, String groups, String pillars) throws IOException {
        var pack = Files.createTempFile(temp, "glass-", ".zip");
        try (var zip = new ZipOutputStream(Files.newOutputStream(pack))) {
            zip.putNextEntry(new ZipEntry("assets/moddedmc/moddedmc/glass_render.json"));
            zip.write(layers.getBytes(StandardCharsets.UTF_8));
            if (groups != null) {
                zip.putNextEntry(new ZipEntry("assets/moddedmc/moddedmc/glass_cull_groups.json"));
                zip.write(groups.getBytes(StandardCharsets.UTF_8));
            }
            if (pillars != null) {
                zip.putNextEntry(new ZipEntry("assets/moddedmc/moddedmc/pillar_glass.json"));
                zip.write(pillars.getBytes(StandardCharsets.UTF_8));
            }
        }
        return pack;
    }
}
