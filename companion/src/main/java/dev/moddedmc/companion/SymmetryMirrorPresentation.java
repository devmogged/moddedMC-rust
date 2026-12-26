package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import dev.moddedmc.companion.mixin.ItemRenderLayerAccessor;
import dev.moddedmc.companion.mixin.ItemRenderStateAccessor;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.item.ItemModel;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.resources.model.cuboid.ItemTransform;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.nbt.ByteTag;
import net.minecraft.nbt.IntTag;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.phys.Vec3;

/** The released viewer-local mirror for every enabled Wand in the physical hotbar. */
public final class SymmetryMirrorPresentation {
    private static final Identifier WAND = Identifier.fromNamespaceAndPath("create", "wand_of_symmetry");
    private static final String PARTS = "moddedmc/parts/symmetry_effect/";
    private static final Set<String> SPRITES = Set.of("create:block/symmetry_mirror", "create:block/brass_block");
    private static final Map<Identifier, Mesh> meshes = new HashMap<>();
    private static ClientLevel trackedLevel;
    private static int animationTicks, particleTicks;

    private SymmetryMirrorPresentation() {}

    record Mirror(BlockPos pos, Identifier model, int faces, float angle) {}

    static Mirror mirror(ItemStack stack) {
        if (stack.isEmpty() || stack.getCount() != 1 || !WAND.equals(DisplayVisibility.heldItemId(stack)))
            return null;
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        if (custom == null) return null;
        var data = custom.copyTag().getCompoundOrEmpty(WAND.toString());
        if (!(data.get("Enabled") instanceof ByteTag) || data.getIntOr("Enabled", 0) != 1
                || !(data.get("Kind") instanceof ByteTag) || !(data.get("Alignment") instanceof ByteTag))
            return null;
        var origin = data.getListOrEmpty("Origin");
        if (origin.size() != 3 || !(origin.get(0) instanceof IntTag x)
                || !(origin.get(1) instanceof IntTag y) || !(origin.get(2) instanceof IntTag z))
            return null;
        return geometry(new BlockPos(x.value(), y.value(), z.value()),
                data.getIntOr("Kind", -1), data.getIntOr("Alignment", -1));
    }

    static Mirror geometry(BlockPos pos, int kind, int alignment) {
        if (Math.abs((long) pos.getX()) > 30_000_000 || Math.abs((long) pos.getZ()) > 30_000_000
                || Math.abs((long) pos.getY()) > 2048) return null;
        return switch (kind) {
            case 1 -> alignment >= 0 && alignment <= 1
                    ? new Mirror(pos, part("plane"), 38, 90f * alignment) : null;
            case 2 -> alignment >= 0 && alignment <= 1
                    ? new Mirror(pos, part("crossplane"), 56, 45f * alignment) : null;
            case 3 -> alignment == 0 ? new Mirror(pos, part("tripleplane"), 68, 0) : null;
            default -> null;
        };
    }

    private static Identifier part(String name) {
        return Identifier.fromNamespaceAndPath("create", PARTS + name);
    }

    static float height(int ticks, float partial) {
        // Catnip's ordinary local world clock, not server game time or a
        // client position prediction for the physical Wand.
        return .2f + Mth.sin((ticks + partial) / 16f) / 5f;
    }

    static void register() {
        ClientTickEvents.END_CLIENT_TICK.register(SymmetryMirrorPresentation::tick);
        ClientPlayConnectionEvents.DISCONNECT.register((listener, mc) -> clear());
    }

    private static void clear() {
        trackedLevel = null;
        meshes.clear();
        // Catnip resets its render clock on a real ClientLevel load/unload.
        // The independent SymmetryHandler particle counter does not reset.
        animationTicks = 0;
    }

    private static void updateLevel(Minecraft mc) {
        if (trackedLevel != mc.level) {
            clear();
            trackedLevel = mc.level;
        }
    }

    private static boolean ready(Minecraft mc) {
        updateLevel(mc);
        return Companion.negotiated() && mc.level != null && mc.player != null;
    }

    private static void tick(Minecraft mc) {
        updateLevel(mc);
        if (mc.isPaused()) return;
        animationTicks = (animationTicks + 1) % 1_728_000;
        if (mc.level != null) particleTicks = (particleTicks + 1) % 10;
        if (!ready(mc) || particleTicks != 0) return;
        var random = mc.level.getRandom();
        for (int slot = 0; slot < 9; slot++) {
            var mirror = mirror(mc.player.getInventory().getItem(slot));
            if (mirror == null || !mc.level.hasChunkAt(mirror.pos)) continue;
            double x = mirror.pos.getX() + .5 + (random.nextDouble() - .5) * .3;
            double z = mirror.pos.getZ() + .5 + (random.nextDouble() - .5) * .3;
            mc.level.addParticle(ParticleTypes.END_ROD, x, mirror.pos.getY() + .25, z,
                    0, random.nextDouble() / 8, 0);
        }
    }

    private record Mesh(ItemModel source, ItemStackRenderState state, int quads, List<String> sprites) {}

    private static Mesh mesh(Minecraft mc, Mirror mirror) {
        ItemModel model = mc.getModelManager().getItemModel(mirror.model);
        Mesh cached = meshes.get(mirror.model);
        if (cached != null && cached.source == model) return cached;
        var stack = new ItemStack(Items.PAPER);
        stack.set(DataComponents.ITEM_MODEL, mirror.model);
        var state = new ItemStackRenderState();
        model.update(state, stack, mc.getItemModelResolver(), ItemDisplayContext.NONE, mc.level, null, 0);
        var access = (ItemRenderStateAccessor) (Object) state;
        if (state.isEmpty() || access.moddedmc$layerCount() != 1) return null;
        var layer = (ItemRenderLayerAccessor) (Object) access.moddedmc$layers()[0];
        if (layer.moddedmc$itemTransform() != ItemTransform.NO_TRANSFORM
                || layer.moddedmc$localTransform() != null && !layer.moddedmc$localTransform().equals(new org.joml.Matrix4f())) return null;
        var quads = layer.moddedmc$quads().all();
        var sprites = quads.stream().map(q -> q.materialInfo().sprite().contents().name().toString())
                .distinct().sorted().toList();
        if (quads.size() != mirror.faces || !Set.copyOf(sprites).equals(SPRITES)) return null;
        Mesh found = new Mesh(model, state, quads.size(), sprites);
        meshes.put(mirror.model, found);
        return found;
    }

    public static void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
        var mc = Minecraft.getInstance();
        if (!ready(mc) || !camera.initialized || camera.pos == null) return;
        float offset = height(animationTicks, mc.getDeltaTracker().getGameTimeDeltaPartialTick(false));
        for (int slot = 0; slot < 9; slot++) {
            var mirror = mirror(mc.player.getInventory().getItem(slot));
            if (mirror == null || !mc.level.hasChunkAt(mirror.pos)) continue;
            var mesh = mesh(mc, mirror);
            if (mesh == null) continue;
            new Frame(mirror.pos, mirror.model, mirror.angle, offset, slot,
                    LightCoordsUtil.getLightCoords(mc.level, mirror.pos), mesh).submit(pose, collector, camera);
        }
    }

    /** Only actual resolved baked models reach this frame submission. */
    public record Frame(BlockPos pos, Identifier model, float angle, float offset, int slot,
                        int light, Mesh mesh) {
        public Map<String, Object> submitted() {
            return Map.of("model", model.toString(), "angle", angle, "offset", offset, "slot", slot,
                    "scale", 1f, "quads", mesh.quads, "sprites", mesh.sprites,
                    "packed_light", light, "full_bright", false);
        }

        public void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
            // The raw item model has the current native NONE centering (-.5).
            // Compensate about the exact released model center before its Y turn.
            var origin = Vec3.atCenterOf(pos).subtract(camera.pos);
            pose.pushPose();
            pose.translate(origin.x, origin.y + offset, origin.z);
            pose.rotate(Axis.YP.rotationDegrees(angle));
            mesh.state.submit(pose, collector, light, OverlayTexture.NO_OVERLAY, 0);
            pose.popPose();
        }
    }
}
