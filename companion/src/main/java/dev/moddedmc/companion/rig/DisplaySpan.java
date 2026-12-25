package dev.moddedmc.companion.rig;

import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.world.item.component.CustomData;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.Identifier;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.item.ItemStack;
import org.joml.Matrix4f;
import org.joml.Quaternionf;

/** Bounded static mesh instances in a single regular item display. An incomplete
 * release pack leaves the complete ordinary span model, never half a rail. */
final class DisplaySpan {
    private record Part(Identifier model, List<DisplayMeshes.Layer> layers, Matrix4f local, int sample) {}
    private record Plan(List<Part> parts, List<BlockPos> samples) {}
    private record Draw(Matrix4f local, DisplayMeshes.Frame mesh) {}
    private record Group(List<Draw> draws) implements RigFrame {
        @Override public void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
            for (var draw : draws) {
                pose.pushPose();
                pose.mulPose(draw.local());
                draw.mesh().submit(pose, collector, camera);
                pose.popPose();
            }
        }
    }
    // Match both the actual item snapshot and resource generation. Transforms
    // and frames are reused, but each sample still tracks live block/sky light.
    private static final Map<ItemDisplay, Cached> cache = new WeakHashMap<>();
    private static final class Cached {
        final CustomData data;
        final Map<Identifier, List<DisplayMeshes.Layer>> definitions;
        final Plan plan;
        final int[] lights;
        BlockPos anchor;
        Group frame;
        Cached(CustomData data, Map<Identifier, List<DisplayMeshes.Layer>> definitions, Plan plan) {
            this.data = data;
            this.definitions = definitions;
            this.plan = plan;
            lights = plan == null ? null : new int[plan.samples().size()];
        }
    }
    private DisplaySpan() {}

    static RigFrame extract(ItemDisplay display, Identifier model, ItemStack stack,
                            Map<Identifier, List<DisplayMeshes.Layer>> definitions, int light) {
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        if (custom == null) return null;
        var entry = cache.get(display);
        if (entry == null || entry.data != custom || entry.definitions != definitions) {
            var data = custom.copyTag();
            // Static spans opt into this path alone. Preserve ordinary handling
            // if another item effect or visibility rule is present on the stack.
            var spec = data.size() == 1 ? data.getCompound("moddedmc:span_parts").orElse(null) : null;
            entry = new Cached(custom, definitions, spec == null ? null : parse(model, spec, definitions));
            cache.put(display, entry);
        }
        if (entry.plan == null) return null;
        BlockPos anchor = display.blockPosition();
        boolean changed = !anchor.equals(entry.anchor);
        for (int i = 0; i < entry.lights.length; i++) {
            var point = anchor.offset(entry.plan.samples().get(i));
            int sampled = display.level().hasChunkAt(point) ? LightCoordsUtil.getLightCoords(display.level(), point) : light;
            changed |= sampled != entry.lights[i];
            entry.lights[i] = sampled;
        }
        if (changed || entry.frame == null) {
            var draws = new ArrayList<Draw>(entry.plan.parts().size());
            for (var part : entry.plan.parts()) {
                var mesh = new DisplayMeshes.Frame(part.model(), anchor, display.getUUID(), part.layers(),
                        entry.lights[part.sample()], 0, List.of(), null);
                draws.add(new Draw(part.local(), mesh));
            }
            entry.frame = new Group(List.copyOf(draws));
            entry.anchor = anchor;
        }
        return entry.frame;
    }

    private static Plan parse(Identifier model, CompoundTag tag,
                              Map<Identifier, List<DisplayMeshes.Layer>> definitions) {
        String path = model.getPath();
        if (!path.startsWith("moddedmc/parts/") || !path.endsWith("/span")) return null;
        float len = tag.getFloatOr("length", Float.NaN);
        var rows = tag.getListOrEmpty("instances");
        if (!(len >= 1f / 64 && len <= 8) || rows.isEmpty() || rows.size() > 6) return null;
        var parts = new ArrayList<Part>();
        var samples = new ArrayList<BlockPos>();
        int quads = 0;
        for (var value : rows) {
            if (!(value instanceof CompoundTag row)) return null;
            String name = row.getStringOr("part", "");
            if (!name.matches("[a-z0-9_]{1,32}")) return null;
            var id = Identifier.fromNamespaceAndPath(model.getNamespace(), path.substring(0, path.length() - 4) + name);
            var layers = definitions.get(id);
            if (layers == null) return null;
            for (var layer : layers) {
                if (layer.rotation() != null || layer.scroll() != null) return null;
                quads += layer.quads().size();
            }
            var t = row.getListOrEmpty("t");
            var q = row.getListOrEmpty("q");
            float sz = row.getFloatOr("sz", Float.NaN);
            int[] at = row.getIntArray("light").orElse(null);
            if (t.size() != 3 || q.size() != 4 || !(sz > 0 && sz <= 8) || at == null || at.length != 3
                    || quads > 8192) return null;
            float[] v = new float[3];
            for (int i = 0; i < 3; i++) {
                v[i] = t.getFloatOr(i, Float.NaN);
                if (!(Math.abs(v[i]) <= 8) || Math.abs((long) at[i]) > 1024) return null;
            }
            var rotation = new Quaternionf(q.getFloatOr(0, Float.NaN), q.getFloatOr(1, Float.NaN),
                    q.getFloatOr(2, Float.NaN), q.getFloatOr(3, Float.NaN));
            float norm = rotation.lengthSquared();
            if (!(norm >= .999f && norm <= 1.001f)) return null;
            var sample = new BlockPos(at[0], at[1], at[2]);
            int index = samples.indexOf(sample);
            if (index < 0) { index = samples.size(); samples.add(sample); }
            var local = new Matrix4f().scaling(1, 1, 1 / len).translate(v[0], v[1], v[2])
                    .rotate(rotation).scale(1, 1, sz);
            parts.add(new Part(id, layers, local, index));
        }
        return new Plan(List.copyOf(parts), List.copyOf(samples));
    }
}
