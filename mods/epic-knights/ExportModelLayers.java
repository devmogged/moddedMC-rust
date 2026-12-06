import com.google.gson.Gson;
import net.minecraft.client.model.geom.PartPose;
import net.minecraft.client.model.geom.builders.CubeDefinition;
import net.minecraft.client.model.geom.builders.CubeDeformation;
import net.minecraft.client.model.geom.builders.LayerDefinition;
import net.minecraft.client.model.geom.builders.MaterialDefinition;
import net.minecraft.client.model.geom.builders.MeshDefinition;
import net.minecraft.client.model.geom.builders.PartDefinition;
import net.minecraft.client.model.geom.builders.UVPair;
import net.minecraft.core.Direction;
import org.joml.Vector3fc;

import java.lang.reflect.Field;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;

// Local-only export from the release classes and the vanilla 26.3 model builders.
class ExportModelLayers {
    private static final Map<String, Field> FIELDS = new LinkedHashMap<>();

    private static Object field(Object owner, String name) {
        try {
            String key = owner.getClass().getName() + "." + name;
            Field field = FIELDS.get(key);
            if (field == null) {
                field = owner.getClass().getDeclaredField(name);
                field.setAccessible(true);
                FIELDS.put(key, field);
            }
            return field.get(owner);
        } catch (ReflectiveOperationException ex) {
            throw new IllegalStateException(name, ex);
        }
    }

    private static List<Float> vector(Object value) {
        var v = (Vector3fc) value;
        return List.of(v.x(), v.y(), v.z());
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> cube(CubeDefinition cube) {
        var uv = (UVPair) field(cube, "texCoord");
        var scale = (UVPair) field(cube, "texScale");
        var grow = (CubeDeformation) field(cube, "grow");
        var faces = (Set<Direction>) field(cube, "visibleFaces");
        var result = new LinkedHashMap<String, Object>();
        result.put("origin", vector(field(cube, "origin")));
        result.put("size", vector(field(cube, "dimensions")));
        result.put("uv", List.of(uv.u(), uv.v()));
        result.put("grow", List.of(field(grow, "growX"), field(grow, "growY"), field(grow, "growZ")));
        if (!Boolean.FALSE.equals(field(cube, "mirror"))) result.put("mirror", true);
        if (scale.u() != 1 || scale.v() != 1) result.put("uv_scale", List.of(scale.u(), scale.v()));
        if (faces.size() != Direction.values().length) {
            result.put("faces", faces.stream().map(Direction::getSerializedName).sorted().toList());
        }
        return result;
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> part(PartDefinition part) {
        var result = new LinkedHashMap<String, Object>();
        var pose = (PartPose) field(part, "partPose");
        if (!pose.equals(PartPose.ZERO)) {
            result.put("pose", List.of(pose.x(), pose.y(), pose.z(), pose.xRot(), pose.yRot(), pose.zRot(),
                    pose.xScale(), pose.yScale(), pose.zScale()));
        }
        var cubes = (List<CubeDefinition>) field(part, "cubes");
        if (!cubes.isEmpty()) result.put("cubes", cubes.stream().map(ExportModelLayers::cube).toList());
        var children = new TreeMap<String, Object>();
        for (var child : part.getChildren()) children.put(child.getKey(), part(child.getValue()));
        if (!children.isEmpty()) result.put("children", children);
        return result;
    }

    public static void main(String[] args) throws ReflectiveOperationException {
        var layers = new TreeMap<String, Object>();
        for (String name : args) {
            var type = Class.forName("com.magistuarmory.client.render.model." + name);
            var layer = (LayerDefinition) type.getMethod("createLayer").invoke(null);
            var mesh = (MeshDefinition) field(layer, "mesh");
            var material = (MaterialDefinition) field(layer, "material");
            layers.put(name, Map.of(
                    "size", List.of(field(material, "xTexSize"), field(material, "yTexSize")),
                    "root", part(mesh.getRoot())));
        }
        System.out.println(new Gson().toJson(layers));
    }
}
