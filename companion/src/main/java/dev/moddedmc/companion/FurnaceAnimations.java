package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.sounds.SoundEvents;
import net.minecraft.sounds.SoundSource;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

/** Display ticks for lit furnaces projected onto another block's wire state. */
record FurnaceAnimations(Direction facing, boolean soul) {
    private static final String ENTRY = "assets/moddedmc/moddedmc/furnace_animations.json";
    private static final int MAX_BYTES = 524_288;

    static Map<BlockState, FurnaceAnimations> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read furnace animations", error);
            return Map.of();
        }
    }

    static Map<BlockState, FurnaceAnimations> load(ZipFile zip) {
        try {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Furnace animation catalog too large");
                var json = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                var profiles = new HashMap<BlockState, FurnaceAnimations>();
                for (var element : json.entrySet()) {
                    int id = Integer.parseInt(element.getKey());
                    var state = Block.stateById(id);
                    var profile = element.getValue().getAsJsonObject();
                    var facing = Direction.byName(profile.get("facing").getAsString());
                    if (id < 0 || Block.getId(state) != id || facing == null || facing.getAxis().isVertical()) {
                        throw new IOException("Invalid furnace animation carrier");
                    }
                    profiles.put(state, new FurnaceAnimations(facing, profile.get("soul").getAsBoolean()));
                }
                return Map.copyOf(profiles);
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read furnace animations", error);
            return Map.of();
        }
    }

    void tick(Level level, BlockPos pos, RandomSource random) {
        double x = pos.getX() + 0.5;
        double y = pos.getY();
        double z = pos.getZ() + 0.5;
        if (random.nextDouble() < 0.1) {
            level.playLocalSound(x, y, z, SoundEvents.FURNACE_FIRE_CRACKLE, SoundSource.BLOCKS, 1, 1, false);
        }
        double lateral = random.nextDouble() * 0.6 - 0.3;
        x += facing.getAxis() == Direction.Axis.X ? facing.getStepX() * 0.52 : lateral;
        y += random.nextDouble() * 6.0 / 16.0;
        z += facing.getAxis() == Direction.Axis.Z ? facing.getStepZ() * 0.52 : lateral;
        level.addParticle(ParticleTypes.SMOKE, x, y, z, 0, 0, 0);
        level.addParticle(soul ? ParticleTypes.SOUL_FIRE_FLAME : ParticleTypes.FLAME, x, y, z, 0, 0, 0);
    }
}
