package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.renderer.block.FluidModel;
import net.minecraft.client.renderer.block.FluidRenderer;
import net.minecraft.client.renderer.block.FluidStateModelSet;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.client.resources.model.sprite.Material;
import net.minecraft.core.BlockPos;
import net.minecraft.data.AtlasIds;
import net.minecraft.resources.Identifier;
import net.minecraft.tags.FluidTags;
import net.minecraft.world.level.CardinalLighting;
import net.minecraft.world.level.ColorResolver;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.LiquidBlock;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.world.level.lighting.LevelLightEngine;
import net.minecraft.world.level.material.FluidState;
import net.minecraft.world.level.material.Fluids;
import org.slf4j.LoggerFactory;

record NativeFluidRendering(Map<BlockState, NativeFluidRendering.Cell> cells) {
    private static final String CATALOG = "assets/moddedmc/moddedmc/native_fluids.json";
    private static final int MAX_BYTES = 1_048_576;
    private static final int LEVEL_COUNT = 16;
    static final NativeFluidRendering EMPTY = new NativeFluidRendering(Map.of());

    private record Baked(TextureAtlasSprite still, TextureAtlasSprite flow, FluidRenderer renderer) {}

    private static final class Family {
        private final Identifier stillId;
        private final Identifier flowId;
        private final int tint;
        private volatile Baked baked;

        Family(Identifier stillId, Identifier flowId, int rgb) {
            this.stillId = stillId;
            this.flowId = flowId;
            this.tint = 0xff000000 | rgb;
        }

        FluidRenderer renderer() {
            var atlas = Minecraft.getInstance().getAtlasManager().getAtlasOrThrow(AtlasIds.BLOCKS);
            var still = atlas.getSprite(stillId);
            var flow = atlas.getSprite(flowId);
            var current = baked;
            if (current == null || current.still() != still || current.flow() != flow) {
                var model = new FluidModel(ChunkSectionLayer.TRANSLUCENT,
                        new Material.Baked(still, true), new Material.Baked(flow, true), null, state -> tint);
                current = new Baked(still, flow, new FluidRenderer(new FluidStateModelSet(Map.of(), model)));
                baked = current;
            }
            return current.renderer();
        }
    }

    record Cell(Family family, BlockState water) {}

    static NativeFluidRendering load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            return load(zip);
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read native fluid catalog", error);
            return EMPTY;
        }
    }

    static NativeFluidRendering load(ZipFile zip) {
        try {
            var entry = zip.getEntry(CATALOG);
            if (entry == null) return EMPTY;
            byte[] bytes;
            try (var in = zip.getInputStream(entry)) {
                bytes = in.readNBytes(MAX_BYTES + 1);
            }
            if (bytes.length > MAX_BYTES) throw new IOException("Native fluid catalog too large");
            var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            var cells = new HashMap<BlockState, Cell>();
            for (var entryByFamily : root.entrySet()) {
                var data = entryByFamily.getValue().getAsJsonObject();
                int rgb = data.get("rgb").getAsBigDecimal().intValueExact();
                if (rgb < 0 || rgb > 0xffffff) throw new IOException("Invalid native fluid tint");
                var family = new Family(Identifier.parse(data.get("still").getAsString()),
                        Identifier.parse(data.get("flow").getAsString()), rgb);
                var levels = data.getAsJsonObject("levels");
                int seen = 0;
                for (var byState : levels.entrySet()) {
                    int id = Integer.parseInt(byState.getKey());
                    var carrier = Block.stateById(id);
                    int level = byState.getValue().getAsBigDecimal().intValueExact();
                    if (id < 0 || Block.getId(carrier) != id || level < 0 || level >= LEVEL_COUNT
                            || (seen & (1 << level)) != 0 || !carrier.getFluidState().isEmpty()) {
                        throw new IOException("Invalid native fluid level for " + entryByFamily.getKey());
                    }
                    seen |= 1 << level;
                    var water = Blocks.WATER.defaultBlockState().setValue(LiquidBlock.LEVEL, level);
                    if (cells.putIfAbsent(carrier, new Cell(family, water)) != null) {
                        throw new IOException("Shared native fluid carrier " + id);
                    }
                }
                if (seen != (1 << LEVEL_COUNT) - 1) {
                    throw new IOException("Incomplete native fluid levels for " + entryByFamily.getKey());
                }
            }
            return new NativeFluidRendering(Map.copyOf(cells));
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read native fluid catalog", error);
            return EMPTY;
        }
    }

    boolean tessellate(BlockAndTintGetter level, BlockPos pos, BlockState state, FluidRenderer.Output output) {
        var cell = cells.get(state);
        if (cell == null) return false;
        var view = new FluidView(level, cells, cell.family());
        cell.family().renderer().tesselate(view, pos, output, cell.water(), cell.water().getFluidState());
        return true;
    }

    // The vanilla tessellator sees this family as water and all other liquids as foreign.
    private record FluidView(BlockAndTintGetter level, Map<BlockState, Cell> cells, Family family)
            implements BlockAndTintGetter {
        @Override public BlockState getBlockState(BlockPos pos) {
            var state = level.getBlockState(pos);
            var cell = cells.get(state);
            if (cell != null) return cell.family() == family ? cell.water() : Blocks.LAVA.defaultBlockState();
            if (!state.getFluidState().is(FluidTags.WATER)) return state;
            return state.hasProperty(BlockStateProperties.WATERLOGGED)
                    ? state.setValue(BlockStateProperties.WATERLOGGED, false) : Blocks.LAVA.defaultBlockState();
        }

        @Override public FluidState getFluidState(BlockPos pos) {
            var state = level.getBlockState(pos);
            var cell = cells.get(state);
            if (cell != null) return cell.family() == family ? cell.water().getFluidState() : Fluids.LAVA.defaultFluidState();
            var fluid = state.getFluidState();
            return fluid.is(FluidTags.WATER) ? Fluids.LAVA.defaultFluidState() : fluid;
        }

        @Override public int getLightEmission(BlockPos pos) { return level.getLightEmission(pos); }
        @Override public BlockEntity getBlockEntity(BlockPos pos) { return level.getBlockEntity(pos); }
        @Override public int getMinY() { return level.getMinY(); }
        @Override public int getHeight() { return level.getHeight(); }
        @Override public int getBlockTint(BlockPos pos, ColorResolver color) { return level.getBlockTint(pos, color); }
        @Override public CardinalLighting cardinalLighting() { return level.cardinalLighting(); }
        @Override public LevelLightEngine getLightEngine() { return level.getLightEngine(); }
    }
}
