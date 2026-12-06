package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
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
import net.minecraft.resources.Identifier;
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

    @Test
    void positionNoiseIsDeterministicAndUsesEachBlockPosition() throws IOException {
        var state = Blocks.NOTE_BLOCK.defaultBlockState();
        int id = Block.getId(state);
        var definition = noiseDefinition(1);
        var tint = ModelTints.parse("{\"" + id + "\":{\"0\":{\"kind\":4,\"rgb\":0,\"item_rgb\":1193046,\"position_noise\":" + definition + "}}}")
                .get(state).get(0);
        var a = tint.colorInWorld(state, null, new BlockPos(-7, 64, -9));
        var b = tint.colorInWorld(state, null, new BlockPos(-6, 64, -9));
        // Golden RGB values obtained by invoking the released Quark 4.1-489
        // MyaliteColorLogic against mapped Minecraft 1.20.1.
        assertEquals(0xffac3dcc, a);
        assertEquals(0xffa93dcc, b);
        assertEquals(0xff723dcc, tint.colorInWorld(state, null, BlockPos.ZERO));
        assertEquals(0xffad3dcc, tint.colorInWorld(state, null, new BlockPos(0, 64, 0)));
        assertEquals(0xffaf3dcc, tint.colorInWorld(state, null, new BlockPos(1, 64, 0)));
        assertEquals(0xffb73dcc, tint.colorInWorld(state, null, new BlockPos(1024, 120, -900)));
        assertEquals(0xff8a3dcc, tint.colorInWorld(state, null, new BlockPos(-29999999, 300, 29999999)));
        assertEquals(0xff8c3dcc, tint.colorInWorld(state, null, new BlockPos(0, 150, 0)));
        assertNotEquals(a, b);
        assertEquals(a, tint.colorInWorld(state, null, new BlockPos(-7, 64, -9)));
        var reloaded = ModelTints.parse("{\"" + id + "\":{\"0\":{\"kind\":4,\"rgb\":0,\"item_rgb\":1193046,\"position_noise\":" + definition + "}}}")
                .get(state).get(0);
        assertEquals(a, reloaded.colorInWorld(state, null, new BlockPos(-7, 64, -9)));
    }

    @Test
    void positionNoiseItemModeUsesViewOrPlayerPositionThenRgbFallback() throws IOException {
        var state = Blocks.NOTE_BLOCK.defaultBlockState();
        int id = Block.getId(state);
        var contextual = ModelTints.parse("{\"" + id + "\":{\"0\":{\"kind\":4,\"rgb\":0,\"item_rgb\":1193046,\"position_noise\":" + noiseDefinition(1) + "}}}")
                .get(state).get(0);
        var fixed = ModelTints.parse("{\"" + id + "\":{\"0\":{\"kind\":4,\"rgb\":0,\"item_rgb\":1193046,\"position_noise\":" + noiseDefinition(0) + "}}}")
                .get(state).get(0);
        assertEquals(0xff123456, fixed.color(state));
        var expected = contextual.colorInWorld(state, null, new BlockPos(0, 64, 0));
        assertEquals(new BlockPos(0, 64, 0), ModelTints.inventoryPosition(new BlockPos(0, 64, 0), new BlockPos(9, 70, 9)));
        assertEquals(new BlockPos(9, 70, 9), ModelTints.inventoryPosition(null, new BlockPos(9, 70, 9)));
        assertNull(ModelTints.inventoryPosition(null, null));
        assertEquals(expected, contextual.colorInWorld(state, null,
                ModelTints.inventoryPosition(new BlockPos(0, 64, 0), null)));
        var catalog = ModelTints.parseItems("{\"test:stone\":{\"0\":{\"kind\":4,\"item_rgb\":1193046,\"position_noise\":" + noiseDefinition(1) + "},\"1\":{\"kind\":4,\"item_rgb\":1193046,\"position_noise\":" + noiseDefinition(0) + "}}}");
        var items = catalog.get(Identifier.parse("test:stone"));
        assertEquals(0xff123456, ModelTints.itemColor(items.get(1).positionNoise(), new BlockPos(0, 64, 0), null));
        var noise = items.get(0).positionNoise();
        assertEquals(expected, ModelTints.itemColor(noise, new BlockPos(0, 64, 0), new BlockPos(9, 70, 9)));
        assertEquals(expected, ModelTints.itemColor(noise, null, new BlockPos(0, 64, 0)));
        assertEquals(0xff123456, ModelTints.itemColor(noise, null, null));
    }

    @Test
    void foliageItemTintKeepsItsWorldResolverAndInventoryFallback() throws IOException {
        var catalog = ModelTints.parseItems("{\"test:hedge\":{\"0\":{\"kind\":2,\"rgb\":0,\"item_rgb\":4764952}}}");
        var tint = catalog.get(Identifier.parse("test:hedge")).get(0);
        assertEquals(2, tint.kind());
        assertNull(tint.positionNoise());
        assertEquals(0xff48b518, tint.colorInWorld(null, null, BlockPos.ZERO));
    }

    @Test
    void malformedPositionNoiseCatalogIsRejected() throws IOException {
        int id = Block.getId(Blocks.NOTE_BLOCK.defaultBlockState());
        assertTrue(ModelTints.load(createPack("{\"" + id + "\":{\"0\":{\"kind\":4,\"rgb\":0,\"item_rgb\":0,\"position_noise\":{\"seed\":1,\"octaves\":[0,0],\"position_scale\":0.15,\"domain_warp\":2,\"vertical_phase\":0.78,\"hue_scale\":0.15,\"hue_offset\":-0.25,\"saturation\":0.7,\"brightness\":0.8,\"item_fallback\":1}}}}" )).isEmpty());
    }

    private static String noiseDefinition(int itemFallback) {
        return "{\"seed\":4543543,\"octaves\":[-4,-3,-2,-1,0,1,2,3,4],\"position_scale\":0.15,\"domain_warp\":2,\"vertical_phase\":0.7853981633974483,\"hue_scale\":0.15,\"hue_offset\":-0.25,\"saturation\":0.7,\"brightness\":0.8,\"item_fallback\":" + itemFallback + "}";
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
