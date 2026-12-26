package dev.moddedmc.companion;

import dev.moddedmc.companion.mixin.ItemRenderLayerAccessor;
import dev.moddedmc.companion.mixin.ItemRenderStateAccessor;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.item.ItemModel;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.cuboid.ItemTransform;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;

/** Resolves the original static coloured parts, never a guessed placeholder item or texture. */
final class ToolboxGuiModels {
    private static final Map<Identifier, Part> CACHE = new LinkedHashMap<>();
    private static final int MAX_MODELS = 33;
    record Part(Identifier id, ItemModel source, ItemStackRenderState state,
                List<String> sprites, int quads, List<Float> bounds) {}

    private static Part resolve(Minecraft mc, String path, String color, int quads, int[] extrema) {
        var id = Identifier.parse("create:moddedmc/parts/toolbox/" + path);
        var model = mc.getModelManager().getItemModel(id);
        var cached = CACHE.get(id);
        if (cached != null && cached.source() == model) return cached;
        if (mc.getResourceManager().getResource(Identifier.parse(
                "create:items/moddedmc/parts/toolbox/" + path + ".json")).isEmpty()) return null;
        var state = new ItemStackRenderState();
        var stack = new ItemStack(Items.PAPER);
        stack.set(DataComponents.ITEM_MODEL, id);
        // The released box parts have no display transforms. Resolve the same
        // actual baked quads as the existing timed block-model path.
        model.update(state, stack, mc.getItemModelResolver(), ItemDisplayContext.NONE, mc.level, null, 0);
        var access = (ItemRenderStateAccessor) (Object)state;
        if (state.isEmpty() || access.moddedmc$layerCount() != 1) return null;
        var layer = (ItemRenderLayerAccessor) (Object)access.moddedmc$layers()[0];
        if (layer.moddedmc$itemTransform() != ItemTransform.NO_TRANSFORM
                || layer.moddedmc$localTransform() != null && !layer.moddedmc$localTransform().equals(new org.joml.Matrix4f())) return null;
        var all = layer.moddedmc$quads().all();
        if (all.size() != quads) return null;
        String sprite = "create:block/toolbox/" + color;
        var sprites = all.stream().map(q -> q.materialInfo().sprite().contents().name().toString())
                .distinct().sorted().toList();
        if (!sprites.equals(List.of(sprite))) return null;
        float[] bounds = {Float.POSITIVE_INFINITY, Float.POSITIVE_INFINITY, Float.POSITIVE_INFINITY,
                Float.NEGATIVE_INFINITY, Float.NEGATIVE_INFINITY, Float.NEGATIVE_INFINITY};
        for (BakedQuad quad : all) for (int i = 0; i < 4; i++) {
            var v = quad.position(i);
            float[] xyz = {v.x(), v.y(), v.z()};
            for (int axis = 0; axis < 3; axis++) {
                if (!Float.isFinite(xyz[axis])) return null;
                bounds[axis] = Math.min(bounds[axis], xyz[axis]);
                bounds[axis + 3] = Math.max(bounds[axis + 3], xyz[axis]);
            }
        }
        for (int i = 0; i < bounds.length; i++)
            if (Math.abs(bounds[i] - extrema[i] / 16f) > 1.0e-4f) return null;
        var part = new Part(id, model, state, sprites, all.size(),
                List.of(bounds[0], bounds[1], bounds[2], bounds[3], bounds[4], bounds[5]));
        if (CACHE.size() >= MAX_MODELS) CACHE.clear();
        CACHE.put(id, part);
        return part;
    }

    static Part base(Minecraft mc, String color) {
        return resolve(mc, "base/" + color, color, 6, new int[]{1, 0, 4, 15, 6, 12});
    }

    static Part lid(Minecraft mc, String color) {
        return resolve(mc, "lid/" + color, color, 20, new int[]{1, 5, 3, 15, 11, 12});
    }

    static Part drawer(Minecraft mc) {
        return resolve(mc, "drawer", "brown", 5, new int[]{2, 1, 4, 14, 3, 10});
    }
}
