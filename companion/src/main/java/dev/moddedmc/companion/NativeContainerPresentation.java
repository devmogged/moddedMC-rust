package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import java.util.HashMap;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.blockentity.BlockEntityRenderDispatcher;
import net.minecraft.client.renderer.blockentity.state.ChestRenderState;
import net.minecraft.client.renderer.blockentity.state.DecoratedPotRenderState;
import net.minecraft.client.renderer.blockentity.state.ShulkerBoxRenderState;
import net.minecraft.client.renderer.block.dispatch.BlockStateModel;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.sprite.SpriteId;
import net.minecraft.client.renderer.state.level.LevelRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvents;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.entity.item.ItemEntity;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.DyeColor;
import net.minecraft.world.item.ItemStackTemplate;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.ChestBlockEntity;
import net.minecraft.world.level.block.entity.DecoratedPotBlockEntity;
import net.minecraft.world.level.block.entity.PotDecorations;
import net.minecraft.world.level.block.entity.ShulkerBoxBlockEntity;
import net.minecraft.world.level.block.entity.TrappedChestBlockEntity;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.world.phys.shapes.CollisionContext;
import net.minecraft.world.phys.shapes.EntityCollisionContext;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

/** Native vanilla geometry for companion-rendered containers. */
public final class NativeContainerPresentation {
    private static final Map<BlockPos, View> VIEWS = new HashMap<>();
    private static final Map<BlockPos, BlockState> HIDDEN = new ConcurrentHashMap<>();
    private static final Map<BlockPos, BarrelView> BARRELS = new ConcurrentHashMap<>();
    private static final Map<BlockPos, BlockState> BRUSHES = new ConcurrentHashMap<>();
    private static final Set<BlockState> SHULKER_CARRIERS = ConcurrentHashMap.newKeySet();
    private static final VoxelShape BROKEN_POT = Block.box(1, 0, 1, 15, 8, 15);

    private record BarrelView(BlockState source, BlockState display, boolean claimed, boolean vanilla) {}

    private static int claimTint(boolean claimed) {
        return claimed ? 0xffa0a0a0 : 0xffffdc79;
    }

    private static final class View {
        final BlockState source;
        final BlockEntity entity;
        boolean open;
        boolean claimed;
        String kind;
        LootrArt.QuarkChest quark;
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

    static void update(ClientLevel level, BlockPos pos, Identifier kind, JsonObject data, boolean claimed) {
        if (!level.hasChunk(pos.getX() >> 4, pos.getZ() >> 4)) return;
        if (kind.getNamespace().equals("lootr") && (kind.getPath().equals("suspicious_sand")
                || kind.getPath().equals("suspicious_gravel"))) {
            boolean show = claimed && !BlockEntityPresentation.vanillaLootrTextures();
            var source = level.getBlockState(pos);
            VIEWS.remove(pos);
            boolean hadHidden = HIDDEN.remove(pos) != null;
            boolean hadBarrel = BARRELS.remove(pos) != null;
            var previous = show ? BRUSHES.put(pos, source) : BRUSHES.remove(pos);
            if (hadHidden || hadBarrel || previous != (show ? source : null)) dirty(level, pos);
            return;
        }
        if (BRUSHES.remove(pos) != null) dirty(level, pos);
        var quark = LootrArt.quarkChest(kind);
        if (data == null || (!kind.getNamespace().equals("lootr") && quark == null) || !data.has("facing")) {
            remove(level, pos);
            return;
        }
        String path = quark == null ? kind.getPath() : quark.trapped() ? "trapped_chest" : "chest";
        try {
            int facing = data.get("facing").getAsBigDecimal().intValueExact();
            if (facing < 0 || facing > 5) return;
            var direction = Direction.from3DDataValue(facing);
            var source = level.getBlockState(pos);
            if (kind.getPath().equals("barrel") && data.has("barrel_open")) {
                var display = Blocks.BARREL.defaultBlockState()
                        .setValue(BlockStateProperties.FACING, direction)
                        .setValue(BlockStateProperties.OPEN, data.get("barrel_open").getAsBoolean());
                var next = new BarrelView(source, display, claimed, BlockEntityPresentation.vanillaLootrTextures());
                var previous = BARRELS.put(pos, next);
                VIEWS.remove(pos);
                boolean wasHidden = HIDDEN.remove(pos) != null;
                if (wasHidden || !next.equals(previous)) dirty(level, pos);
                return;
            }
            if (BARRELS.remove(pos) != null) dirty(level, pos);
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
                setOpen(view, data.get("shulker_open").getAsBoolean(), tick);
                SHULKER_CARRIERS.add(source);
            } else if (data.has("chest_open") && direction.getAxis().isHorizontal()) {
                var block = switch (path) {
                    case "chest" -> Blocks.CHEST;
                    case "trapped_chest" -> Blocks.TRAPPED_CHEST;
                    case "copper_chest" -> Blocks.COPPER_CHEST.waxed().unaffected();
                    case "exposed_copper_chest" -> Blocks.COPPER_CHEST.waxed().exposed();
                    case "weathered_copper_chest" -> Blocks.COPPER_CHEST.waxed().weathered();
                    case "oxidized_copper_chest" -> Blocks.COPPER_CHEST.waxed().oxidized();
                    default -> null;
                };
                if (block == null) return;
                if (replace || !(view.entity instanceof ChestBlockEntity)) {
                    var state = block.defaultBlockState().setValue(BlockStateProperties.HORIZONTAL_FACING, direction);
                    var chest = block == Blocks.TRAPPED_CHEST
                            ? new TrappedChestBlockEntity(pos, state) : new ChestBlockEntity(pos, state);
                    view = new View(source, chest, tick);
                }
                setOpen(view, data.get("chest_open").getAsBoolean(), tick);
            } else {
                remove(level, pos);
                return;
            }
            view.entity.setLevel(level);
            view.claimed = claimed;
            view.kind = path;
            view.quark = quark;
            VIEWS.put(pos, view);
            if (HIDDEN.put(pos, source) != source) dirty(level, pos);
        } catch (RuntimeException ignored) {
            remove(level, pos);
        }
    }

    public static VoxelShape contextualShape(BlockPos pos, BlockState state, CollisionContext context) {
        if (shulkerMayExtend(state)) {
            var view = VIEWS.get(pos);
            if (view != null && view.source == state && view.entity instanceof ShulkerBoxBlockEntity shulker) {
                var facing = shulker.getBlockState().getValue(BlockStateProperties.FACING);
                float extent = view.progress(shulker.getLevel().getGameTime(), 0) / 2;
                return Shapes.box(Math.min(0, facing.getStepX() * extent),
                        Math.min(0, facing.getStepY() * extent), Math.min(0, facing.getStepZ() * extent),
                        1 + Math.max(0, facing.getStepX() * extent), 1 + Math.max(0, facing.getStepY() * extent),
                        1 + Math.max(0, facing.getStepZ() * extent));
            }
        }
        if (!(context instanceof EntityCollisionContext collision)) return null;
        var entity = collision.getEntity();
        if (entity == null) return null;
        var view = VIEWS.get(pos);
        if (view == null || view.source != state || !(view.entity instanceof DecoratedPotBlockEntity)
                || entity.level() != view.entity.getLevel()) return null;
        return entity instanceof ItemEntity || (view.claimed && entity == Minecraft.getInstance().player)
                ? BROKEN_POT : null;
    }

    public static boolean shulkerMayExtend(BlockState state) {
        return SHULKER_CARRIERS.contains(state);
    }

    public static boolean claimedPot(DecoratedPotRenderState state) {
        var view = VIEWS.get(state.blockPos);
        return view != null && view.claimed && view.entity instanceof DecoratedPotBlockEntity;
    }

    public static boolean lootrPot(DecoratedPotRenderState state) {
        var view = VIEWS.get(state.blockPos);
        return view != null && view.entity instanceof DecoratedPotBlockEntity;
    }

    public static SpriteId shulkerSprite(ShulkerBoxRenderState state) {
        var view = VIEWS.get(state.blockPos);
        return view != null && view.entity instanceof ShulkerBoxBlockEntity
                && !BlockEntityPresentation.vanillaLootrTextures()
                ? LootrArt.shulker(view.claimed) : null;
    }

    static void breakPot(ClientLevel level, BlockPos pos, boolean ownClaim) {
        var view = VIEWS.get(pos);
        if (view == null || view.source != level.getBlockState(pos)
                || !(view.entity instanceof DecoratedPotBlockEntity pot)) return;
        var sound = ownClaim ? SoundEvents.DECORATED_POT.breakSound().orElseThrow().value() : SoundEvents.DECORATED_POT_INSERT_FAIL;
        double x = pos.getX() + 0.5, y = pos.getY(), z = pos.getZ() + 0.5;
        level.playLocalSound(x, y + 0.5, z, sound, SoundSource.BLOCKS, 1, 1, false);
        if (ownClaim) {
            var player = Minecraft.getInstance().player;
            if (player != null) {
                Blocks.DECORATED_POT.spawnDestroyByEntityParticles(level, player, pos, pot.getBlockState());
            }
        } else {
            for (int i = 0; i < 7; i++) {
                level.addParticle(ParticleTypes.DUST_PLUME, x, y + (view.claimed ? 0.5 : 1.2), z, 0, 0, 0);
            }
        }
    }

    private static void setOpen(View view, boolean open, long tick) {
        if (open != view.open) {
            view.start = view.progress(tick, 0);
            view.changed = tick;
            view.open = open;
        }
    }

    private static Optional<ItemStackTemplate> sherd(String value) {
        var id = Identifier.tryParse(value);
        return id == null ? Optional.empty() : BuiltInRegistries.ITEM.get(id).map(holder ->
                ItemStackTemplate.fromNonEmptyStack(new ItemStack(holder.value())));
    }

    private static void remove(ClientLevel level, BlockPos pos) {
        VIEWS.remove(pos);
        boolean hidden = HIDDEN.remove(pos) != null;
        boolean barrel = BARRELS.remove(pos) != null;
        boolean brush = BRUSHES.remove(pos) != null;
        if (hidden || barrel || brush) dirty(level, pos);
    }

    private static void dirty(ClientLevel level, BlockPos pos) {
        level.setSectionDirtyWithNeighbors(pos.getX() >> 4, pos.getY() >> 4, pos.getZ() >> 4);
    }

    static void unload(int x, int z) {
        VIEWS.keySet().removeIf(pos -> pos.getX() >> 4 == x && pos.getZ() >> 4 == z);
        HIDDEN.keySet().removeIf(pos -> pos.getX() >> 4 == x && pos.getZ() >> 4 == z);
        BARRELS.keySet().removeIf(pos -> pos.getX() >> 4 == x && pos.getZ() >> 4 == z);
        BRUSHES.keySet().removeIf(pos -> pos.getX() >> 4 == x && pos.getZ() >> 4 == z);
    }

    static void clear() {
        VIEWS.clear();
        HIDDEN.clear();
        BARRELS.clear();
        BRUSHES.clear();
        SHULKER_CARRIERS.clear();
    }

    public static boolean hideBaked(BlockPos pos, BlockState state) {
        return HIDDEN.get(pos) == state;
    }

    public static BlockStateModel barrelModel(BlockPos pos, BlockState state, BlockStateModel original) {
        var barrel = BARRELS.get(pos);
        return barrel != null && barrel.source() == state
                ? Minecraft.getInstance().getModelManager().getBlockStateModelSet().get(barrel.display())
                : original;
    }

    public static int barrelTint(BlockPos pos, BlockState state) {
        var barrel = BARRELS.get(pos);
        return barrel != null && barrel.source() == state && !barrel.vanilla()
                && !LootrArt.hasBlockTexture("block/barrel_side")
                ? claimTint(barrel.claimed()) : -1;
    }

    public static BakedQuad terrainSkin(BlockPos pos, BlockState state, BakedQuad quad) {
        var source = quad.materialInfo().sprite().contents().name();
        if (!source.getNamespace().equals("minecraft")) return quad;
        var path = source.getPath();
        var barrel = BARRELS.get(pos);
        if (barrel != null && barrel.source() == state && !barrel.vanilla()
                && (path.equals("block/barrel_top") || path.equals("block/barrel_bottom")
                || path.equals("block/barrel_side") || path.equals("block/barrel_top_open"))) {
            return LootrArt.replace(quad, barrel.claimed()
                    ? "block/opened_" + path.substring("block/".length()) : path);
        }
        if (BRUSHES.get(pos) == state) {
            if (path.startsWith("block/suspicious_sand")) return LootrArt.replace(quad, "block/suspicious_sand_open");
            if (path.startsWith("block/suspicious_gravel")) return LootrArt.replace(quad, "block/suspicious_gravel_open");
        }
        return quad;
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
                if (!BlockEntityPresentation.vanillaLootrTextures() && LootrArt.shulker(view.claimed) == null) {
                    shulker.color = view.claimed ? DyeColor.GRAY : DyeColor.YELLOW;
                }
            } else if (rendered instanceof ChestRenderState chest) {
                float closed = 1 - view.progress(level.getGameTime(), state.worldPartialTicks);
                chest.open = 1 - closed * closed * closed;
                if (chest instanceof ChestMaterials.RenderState material) {
                    boolean vanilla = BlockEntityPresentation.vanillaLootrTextures();
                    var skin = view.quark == null ? null : view.quark.sprite(view.claimed, vanilla);
                    if (skin == null && !vanilla) skin = LootrArt.chest(view.kind, view.claimed);
                    if (skin != null) material.variant = skin;
                    else if (!vanilla) material.tint = claimTint(view.claimed);
                }
            }
            state.blockEntityRenderStates.add(rendered);
        }
    }
}
