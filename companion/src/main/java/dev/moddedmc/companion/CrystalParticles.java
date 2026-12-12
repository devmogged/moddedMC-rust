package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.core.BlockPos;
import net.minecraft.core.particles.ColorParticleOption;
import net.minecraft.core.particles.DustParticleOptions;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

/** Crystal display ticks use the client's local animation sampling and particle settings. */
record CrystalParticles(int color, int growthCeiling, int maxHeight) {
    private static final String ENTRY = "assets/moddedmc/moddedmc/crystal_particles.json";
    private static final int MAX_BYTES = 524_288;

    static Map<BlockState, CrystalParticles> load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Map.of();
            try (var input = zip.getInputStream(entry)) {
                byte[] bytes = input.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Crystal particle catalog too large");
                var json = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                var profiles = new HashMap<BlockState, CrystalParticles>();
                for (var element : json.entrySet()) {
                    int id = Integer.parseInt(element.getKey());
                    var state = Block.stateById(id);
                    var profile = element.getValue().getAsJsonObject();
                    int color = profile.get("color").getAsBigDecimal().intValueExact();
                    int ceiling = profile.get("growth_ceiling").getAsBigDecimal().intValueExact();
                    int height = profile.get("max_height").getAsBigDecimal().intValueExact();
                    if (id < 0 || Block.getId(state) != id || state.isAir() || color < 0 || color > 0xffffff
                            || height < 0 || height > 64) {
                        throw new IOException("Invalid crystal particle profile for state " + id);
                    }
                    profiles.put(state, new CrystalParticles(color, ceiling, height));
                }
                return Map.copyOf(profiles);
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read crystal particles", error);
            return Map.of();
        }
    }

    private boolean canGrow(BlockState state, Level level, BlockPos pos) {
        if (maxHeight == 0 || pos.getY() >= growthCeiling || !level.isEmptyBlock(pos.above())) return false;
        for (int i = 1; i < maxHeight; i++) {
            if (level.getBlockState(pos.below(i)) != state) return true;
        }
        return false;
    }

    void tick(BlockState state, Level level, BlockPos pos, RandomSource random) {
        if (canGrow(state, level, pos)) {
            level.addParticle(ColorParticleOption.create(ParticleTypes.ENTITY_EFFECT, 0xff000000 | color),
                    pos.getX() + random.nextDouble(), pos.getY() + random.nextDouble(), pos.getZ() + random.nextDouble(),
                    random.nextFloat(), random.nextFloat(), random.nextFloat());
        }
        for (int i = 0; i < 4; i++) {
            double dx = random.nextDouble() * 5 - 2.5;
            double dy = random.nextDouble() * 5 - 2.5;
            double dz = random.nextDouble() * 5 - 2.5;
            double x = pos.getX() + 0.5 + dx;
            double y = pos.getY() + 0.5 + dy;
            double z = pos.getZ() + 0.5 + dz;
            float size = 0.4f + random.nextFloat() * 0.5f;
            if (random.nextDouble() < 0.1) {
                double divisor = -2 * (dx * dx + dy * dy + dz * dz);
                if (divisor == 0) divisor = 1e-4;
                level.addParticle(ParticleTypes.END_ROD, x, y, z, dx / divisor, dy / divisor, dz / divisor);
            }
            level.addParticle(new DustParticleOptions(color, size), x, y, z, 0, 0, 0);
        }
    }
}
