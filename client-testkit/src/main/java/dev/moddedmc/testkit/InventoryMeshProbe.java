package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.List;
import java.util.TreeMap;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.resources.model.cuboid.ItemTransform;
import org.joml.Vector3fc;

/** Observe the renderer and authored transform on the actual resolved item layer. */
final class InventoryMeshProbe {
    private InventoryMeshProbe() {}

    private static Field field(Class<?> type, String name) throws ReflectiveOperationException {
        var result = type.getDeclaredField(name);
        result.setAccessible(true);
        return result;
    }

    private static Object property(Object row, String name) throws ReflectiveOperationException {
        Method method = row.getClass().getDeclaredMethod(name);
        method.setAccessible(true);
        return method.invoke(row);
    }

    private static List<Float> vector(Vector3fc value) {
        return List.of(value.x(), value.y(), value.z());
    }

    static JsonObject describe(ItemStackRenderState state) throws ReflectiveOperationException {
        Class<?> expected = Class.forName("dev.moddedmc.companion.rig.DisplayMeshes$ItemGeometry");
        Class<?> layerType = ItemStackRenderState.LayerRenderState.class;
        var layers = (ItemStackRenderState.LayerRenderState[])
                field(ItemStackRenderState.class, "layers").get(state);
        int count = field(ItemStackRenderState.class, "activeLayerCount").getInt(state);
        if (count != 1) throw new IllegalStateException("mesh item must have exactly one resolved layer");
        var layer = layers[0];
        var renderer = field(layerType, "specialRenderer").get(layer);
        var argument = field(layerType, "argumentForSpecialRendering").get(layer);
        var transform = (ItemTransform) field(layerType, "itemTransform").get(layer);
        String mesh = null;
        var textures = new TreeMap<String, Integer>();
        if (renderer != null && expected.isInstance(argument)) {
            mesh = property(argument, "model").toString();
            for (var material : (List<?>) property(argument, "layers")) {
                String texture = property(material, "texture").toString();
                int quads = ((List<?>) property(material, "quads")).size();
                textures.merge(texture, quads, Integer::sum);
            }
        }
        return Wire.object("mesh", mesh, "quads", textures.values().stream().mapToInt(Integer::intValue).sum(),
                "textures", textures, "rotation", vector(transform.rotation()),
                "translation", vector(transform.translation()), "scale", vector(transform.scale()));
    }
}
