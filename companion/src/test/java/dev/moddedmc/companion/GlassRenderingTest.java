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
        var pack = Files.createTempFile(temp, "glass-", ".zip");
        String json = "{\"" + Block.getId(clear) + "\":0,\"" + Block.getId(red)
                + "\":1,\"" + Block.getId(blue) + "\":1}";
        try (var zip = new ZipOutputStream(Files.newOutputStream(pack))) {
            zip.putNextEntry(new ZipEntry("assets/moddedmc/moddedmc/glass_render.json"));
            zip.write(json.getBytes(StandardCharsets.UTF_8));
        }
        var layers = GlassRendering.load(pack);
        assertEquals(ChunkSectionLayer.CUTOUT, layers.get(clear));
        assertEquals(ChunkSectionLayer.TRANSLUCENT, layers.get(red));
        assertEquals(ChunkSectionLayer.TRANSLUCENT, layers.get(blue));
        assertEquals(Boolean.TRUE, GlassRendering.skipRendering(layers, red, red));
        assertEquals(Boolean.FALSE, GlassRendering.skipRendering(layers, red, blue));
        assertEquals(Boolean.FALSE, GlassRendering.skipRendering(layers, clear, red));
        assertNull(GlassRendering.skipRendering(layers, Blocks.GLASS.defaultBlockState(), clear));
    }
}
