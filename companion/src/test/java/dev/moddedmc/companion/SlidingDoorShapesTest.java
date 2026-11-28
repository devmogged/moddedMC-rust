package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class SlidingDoorShapesTest {
    private static BlockState carrier;
    @TempDir Path temp;

    @BeforeAll
    static void bootstrap() {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        carrier = BuiltInRegistries.BLOCK.getValue(Identifier.withDefaultNamespace("waxed_copper_door"))
                .defaultBlockState();
    }

    @Test
    void selectsAnOpenDoorFromTheNeighboringCell() throws IOException {
        var door = carrier;
        var pack = createPack("{\"" + Block.getId(door) + "\":[[-0.8125, 0, 0.8125, 0.1875, 1, 1]]}");
        var shape = SlidingDoorShapes.load(pack).shapes().get(door);
        assertNotNull(shape);

        var doorPosition = new BlockPos(0, 64, 0);
        var eye = new Vec3(-0.6, 64.5, -1);
        var end = new Vec3(-0.6, 64.5, 2);
        var hit = SlidingDoorShapes.clip(pos -> pos.equals(doorPosition) ? shape : null, eye, end, 6);
        assertNotNull(hit);
        assertEquals(doorPosition, hit.getBlockPos());
        assertEquals(-0.5, hit.getLocation().x, 1e-6);

        // An ordinary selection closer to the eye occludes the door.
        assertNull(SlidingDoorShapes.clip(pos -> pos.equals(doorPosition) ? shape : null, eye, end, 1));
    }

    @Test
    void includesClosedDoorCarriersForMountedInput() throws IOException {
        var pack = createPack("{\"" + Block.getId(carrier) + "\":[]}");
        var catalog = SlidingDoorShapes.load(pack);
        assertTrue(catalog.states().contains(carrier));
        assertNull(catalog.shapes().get(carrier));
    }

    @Test
    void rejectsNonDoorCarriersAndOversizedCoordinates() throws IOException {
        var stone = Block.getId(Blocks.STONE.defaultBlockState());
        var door = Block.getId(carrier);
        assertTrue(SlidingDoorShapes.load(createPack("{\"" + stone + "\":[[0,0,0,1,1,1]]}")).states().isEmpty());
        assertTrue(SlidingDoorShapes.load(createPack("{\"" + door + "\":[[-2,0,0,1,1,1]]}")).states().isEmpty());
    }

    private Path createPack(String json) throws IOException {
        var pack = Files.createTempFile(temp, "pack-", ".zip");
        try (var zip = new ZipOutputStream(Files.newOutputStream(pack))) {
            zip.putNextEntry(new ZipEntry("assets/moddedmc/moddedmc/sliding_door_shapes.json"));
            zip.write(json.getBytes(StandardCharsets.UTF_8));
        }
        return pack;
    }
}
