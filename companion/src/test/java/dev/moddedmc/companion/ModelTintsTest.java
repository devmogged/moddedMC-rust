package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.lang.reflect.Proxy;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;
import net.minecraft.SharedConstants;
import net.minecraft.client.renderer.BiomeColors;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.core.BlockPos;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class ModelTintsTest {
    @TempDir Path temp;

    @BeforeAll
    static void bootstrap() {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
    }

    @Test
    void adjacentPositionsAndReloadUseTheirOwnColors() throws IOException {
        var state = Blocks.NOTE_BLOCK.defaultBlockState();
        var pack = createPack("{\"" + Block.getId(state) + "\":{\"2\":{\"kind\":1,\"rgb\":0,\"item_rgb\":1193046}}}");
        var level = (BlockAndTintGetter) Proxy.newProxyInstance(BlockAndTintGetter.class.getClassLoader(),
                new Class<?>[]{BlockAndTintGetter.class}, (proxy, method, args) -> {
                    if (!method.getName().equals("getBlockTint")) throw new UnsupportedOperationException(method.getName());
                    assertEquals(BiomeColors.GRASS_COLOR_RESOLVER, args[1]);
                    return ((BlockPos) args[0]).getX() == 0 ? 0x123456 : 0x654321;
                });
        for (int reload = 0; reload < 2; reload++) {
            var catalog = ModelTints.load(pack);
            assertNull(catalog.get(Blocks.STONE.defaultBlockState()));
            var sources = catalog.get(state);
            assertEquals(0xffffffff, sources.get(0).color(state));
            var tint = sources.get(2);
            assertEquals(0xff123456, tint.color(state));
            assertEquals(0xff123456, tint.colorInWorld(state, level, new BlockPos(0, 64, 0)));
            assertEquals(0xff654321, tint.colorInWorld(state, level, new BlockPos(1, 64, 0)));
            assertEquals(0xff123456, tint.colorInWorld(state, level, new BlockPos(0, 64, 0)));
        }
    }

    @Test
    void invalidCatalogDoesNotOverrideVanilla() throws IOException {
        int id = Block.getId(Blocks.NOTE_BLOCK.defaultBlockState());
        assertTrue(ModelTints.load(createPack("{\"" + id + "\":{\"256\":{\"kind\":0,\"rgb\":0,\"item_rgb\":0}}}")).isEmpty());
    }

    private Path createPack(String json) throws IOException {
        var pack = Files.createTempFile(temp, "model-tints-", ".zip");
        try (var zip = new ZipOutputStream(Files.newOutputStream(pack))) {
            zip.putNextEntry(new ZipEntry("assets/moddedmc/moddedmc/model_tints.json"));
            zip.write(json.getBytes(StandardCharsets.UTF_8));
        }
        return pack;
    }
}