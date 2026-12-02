package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.ARGB;
import net.minecraft.world.item.DyeColor;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class BeaconColorsTest {
    @TempDir Path temp;

    @BeforeAll
    static void bootstrap() {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
    }

    @Test
    void cubeAndPaneColorsUseVanillaArgbMixing() throws IOException {
        var cube = Blocks.NOTE_BLOCK.defaultBlockState();
        var pane = BuiltInRegistries.BLOCK.getValue(Identifier.withDefaultNamespace("waxed_copper_bars"))
                .defaultBlockState();
        var vanilla = BuiltInRegistries.BLOCK.getValue(Identifier.withDefaultNamespace("blue_stained_glass"))
                .defaultBlockState();
        var pack = createPack("{\"" + Block.getId(cube) + "\":4136704,\"" + Block.getId(pane) + "\":65280}");
        var colors = BeaconColors.load(pack);
        assertEquals(0xff3f1f00, colors.get(cube).intValue());
        assertEquals(0xff00ff00, colors.get(pane).intValue());
        assertEquals(0xff1f8f00, ARGB.average(colors.get(cube), colors.get(pane)));
        assertNull(colors.get(vanilla));
        int vanillaBlue = DyeColor.BLUE.getTextureDiffuseColor();
        assertEquals(0xff2d6955,
                ARGB.average(ARGB.average(colors.get(cube), colors.get(pane)), vanillaBlue));
        assertEquals(colors, BeaconColors.load(pack)); // reload after reconnect
    }

    @Test
    void rejectsInvalidColorsAndPreservesBlack() throws IOException {
        int id = Block.getId(Blocks.NOTE_BLOCK.defaultBlockState());
        assertTrue(BeaconColors.load(createPack("{\"" + id + "\":16777216}")).isEmpty());
        assertTrue(BeaconColors.load(createPack("{\"" + id + "\":1.5}")).isEmpty());
        assertEquals(0xff000000, BeaconColors.load(createPack("{\"" + id + "\":0}"))
                .get(Blocks.NOTE_BLOCK.defaultBlockState()).intValue());
    }

    private Path createPack(String json) throws IOException {
        var pack = Files.createTempFile(temp, "beacon-", ".zip");
        try (var zip = new ZipOutputStream(Files.newOutputStream(pack))) {
            zip.putNextEntry(new ZipEntry("assets/moddedmc/moddedmc/beacon_colors.json"));
            zip.write(json.getBytes(StandardCharsets.UTF_8));
        }
        return pack;
    }
}
