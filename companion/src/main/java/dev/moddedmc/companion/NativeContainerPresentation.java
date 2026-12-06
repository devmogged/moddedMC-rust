package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.HashMap;
import java.util.Map;
import java.util.Optional;
import java.util.concurrent.ConcurrentHashMap;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.blockentity.BlockEntityRenderDispatcher;
import net.minecraft.client.renderer.blockentity.state.ShulkerBoxRenderState;
import net.minecraft.client.renderer.state.level.LevelRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.ItemStackTemplate;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.DecoratedPotBlockEntity;
import net.minecraft.world.level.block.entity.PotDecorations;
import net.minecraft.world.level.block.entity.ShulkerBoxBlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;

/** Native vanilla geometry for companion-rendered containers. */
public final class NativeContainerPresentation {
    private static final Map<BlockPos, View> VIEWS = new HashMap<>();
    private static final Map<BlockPos, BlockState> HIDDEN = new ConcurrentHashMap<>();

    private static final class View {
        final BlockState source;
        final BlockEntity entity;
        boolean open;
        long changed;
        long wobble = -1;
        float start;

        View(BlockState source, BlockEntity entity, long now) {
            this.source = source;
            this.entity = entity;
            changed = now;
        }

        float progress(long tick, float partial) {
            float elapsed = (tick - changed + partial) / 10.0f;
            return open ? Math.min(1, start + elapsed) : Math.max(0, start - elapsed);
        }
    }

    private NativeContainerPresentation() {}

    static void update(ClientLevel level, BlockPos pos, Identifier kind, JsonObject data) {
        if (!level.hasChunk(pos.getX() >> 4, pos.getZ() >> 4)) return;
        if (data == null || !kind.getNamespace().equals("lootr") || !data.has("facing")) {
            remove(level, pos);
            return;
        }
        try {
            int facing = data.get("facing").getAsBigDecimal().intValueExact();
            if (facing < 0 || facing > 5) return;
            var direction = Direction.from3DDataValue(facing);
            var source = level.getBlockState(pos);
            long tick = level.getGameTime();
            var view = VIEWS.get(pos);
            boolean replace = view == null || view.source != source;
            if (kind.getPath().equals("decorated_pot") && data.has("pot_sherds") && direction.getAxis().isHorizontal()) {
                if (replace || !(view.entity instanceof DecoratedPotBlockEntity)) {
                    var state = Blocks.DECORATED_POT.defaultBlockState().setValue(BlockStateProperties.HORIZONTAL_FACING, direction);
                    view = new View(source, new DecoratedPotBlockEntity(pos, state), tick);
                }
                var sherds = data.getAsJsonArray("pot_sherds");
                if (sherds.size() != 4) return;
                var pot = (DecoratedPotBlockEntity) view.entity;
                var stack = new ItemStack(Items.DECORATED_POT);
                stack.set(DataComponents.POT_DECORATIONS, new PotDecorations(
                        sherd(sherds.get(0).getAsString()), sherd(sherds.get(1).getAsString()),
                        sherd(sherds.get(2).getAsString()), sherd(sherds.get(3).getAsString())));
                pot.applyComponentsFromItemStack(stack);
                long wobble = data.get("pot_wobble").getAsLong();
                if (wobble >= 0 && wobble != view.wobble && Math.abs(tick - wobble) <= 20) {
                    view.wobble = wobble;
                    pot.wobbleStartedAtTick = tick;
                    pot.lastWobbleStyle = DecoratedPotBlockEntity.WobbleStyle.NEGATIVE;
                }
            } else if (kind.getPath().equals("shulker_box") && data.has("shulker_open")) {
                if (replace || !(view.entity instanceof ShulkerBoxBlockEntity)) {
                    var state = Blocks.SHULKER_BOX.defaultBlockState().setValue(BlockStateProperties.FACING, direction);
                    view = new View(source, new ShulkerBoxBlockEntity(pos, state), tick);
                }
                boolean open = data.get("shulker_open").getAsBoolean();
                if (open != view.open) {
                    view.start = view.progress(tick, 0);
                    view.changed = tick;
                    view.open = open;
                }
            } else {
                remove(level, pos);
                return;
            }
            view.entity.setLevel(level);
            VIEWS.put(pos, view);
            if (HIDDEN.put(pos, source) != source) dirty(level, pos);
        } catch (RuntimeException ignored) {
            remove(level, pos);
        }
    }

    private static Optional<ItemStackTemplate> sherd(String value) {
        var id = Identifier.tryParse(value);
        return id == null ? Optional.empty() : BuiltInRegistries.ITEM.get(id).map(holder ->
                ItemStackTemplate.fromNonEmptyStack(new ItemStack(holder.value())));
    }

    private static void remove(ClientLevel level, BlockPos pos) {
        VIEWS.remove(pos);
        if (HIDDEN.remove(pos) != null) dirty(level, pos);
    }

    private static void dirty(ClientLevel level, BlockPos pos) {
        level.setSectionDirtyWithNeighbors(pos.getX() >> 4, pos.getY() >> 4, pos.getZ() >> 4);
    }

    static void unload(int x, int z) {
        VIEWS.keySet().removeIf(pos -> pos.getX() >> 4 == x && pos.getZ() >> 4 == z);
        HIDDEN.keySet().removeIf(pos -> pos.getX() >> 4 == x && pos.getZ() >> 4 == z);
    }

    static void clear() {
        VIEWS.clear();
        HIDDEN.clear();
    }

    public static boolean hideBaked(BlockPos pos, BlockState state) {
        return HIDDEN.get(pos) == state;
    }

    public static void extract(BlockEntityRenderDispatcher dispatcher, LevelRenderState state) {
        if (VIEWS.isEmpty()) return;
        var iterator = VIEWS.entrySet().iterator();
        while (iterator.hasNext()) {
            var entry = iterator.next();
            var pos = entry.getKey();
            var view = entry.getValue();
            var level = (ClientLevel) view.entity.getLevel();
            if (level == null || level.getBlockState(pos) != view.source) {
                iterator.remove();
                HIDDEN.remove(pos);
                if (level != null) dirty(level, pos);
                continue;
            }
            var rendered = dispatcher.tryExtractRenderState(view.entity, state.worldPartialTicks, null, false);
            if (rendered == null) continue;
            if (rendered instanceof ShulkerBoxRenderState shulker) {
                shulker.progress = view.progress(level.getGameTime(), state.worldPartialTicks);
            }
            state.blockEntityRenderStates.add(rendered);
        }
    }
}
