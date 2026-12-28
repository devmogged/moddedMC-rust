package dev.moddedmc.companion.rig;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonPrimitive;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.joml.Matrix4f;

/** Connected-wing v3 exports in Blockbench model units, with four influences per vertex. */
record RigMembrane(List<Wing> wings) {
    record Wing(List<String> bones, List<Matrix4f> inverseRest, List<Plane> planes) {}

    record Plane(String bone, int cubeIndex, float[] positions, float[] uvs,
                 int[] triangles, int[] indices, float[] weights, float[] skinPoints) {}

    private record Owner(String bone, int cubeIndex) {}

    private static final int MAX_WINGS = 16;
    private static final int MAX_BONES = 256;
    private static final int MAX_PLANES = 256;
    private static final int MAX_VERTICES = 8192;
    private static final int MAX_TRIANGLE_INDICES = 49152;
    private static final float MAX_VALUE = 65536.0f;

    static RigMembrane parse(JsonObject json) {
        require(json != null, "Missing membrane");
        require("saints_membrane".equals(string(json.get("format"))), "Invalid membrane format");
        require(integer(json.get("version")) == 3, "Expected membrane version 3");
        require(integer(json.get("units_per_block")) == 16, "Expected 16 units per block");
        if (json.has("coordinates")) {
            require("blockbench_bone_local".equals(string(json.get("coordinates"))),
                    "Invalid membrane coordinates");
        }
        if (json.has("texture_resource")) {
            require(string(json.get("texture_resource")).isEmpty(), "Expected entity texture");
        }
        for (String key : List.of("lines", "panels")) {
            require(!json.has(key) || array(json.get(key)).isEmpty(), "Unsupported " + key);
        }

        JsonArray connected = array(json.get("connected_wings"));
        require(!connected.isEmpty() && connected.size() <= MAX_WINGS, "Invalid wing count");
        List<Wing> wings = new ArrayList<>();
        Set<Owner> owners = new HashSet<>();
        int verticesLeft = MAX_VERTICES;
        int indicesLeft = MAX_TRIANGLE_INDICES;
        for (JsonElement element : connected) {
            JsonObject wing = object(element);
            if (wing.has("visible")) {
                require(wing.get("visible") instanceof JsonPrimitive visible
                        && visible.isBoolean(), "Invalid wing visibility");
                if (!wing.get("visible").getAsBoolean()) {
                    continue;
                }
            }
            require("blockbench_model".equals(string(wing.get("coordinates"))),
                    "Invalid wing coordinates");
            JsonArray names = array(wing.get("bones"));
            JsonArray matrices = array(wing.get("rest_matrices"));
            require(!names.isEmpty() && names.size() <= MAX_BONES
                    && matrices.size() == names.size(), "Invalid bone palette");
            List<String> bones = new ArrayList<>();
            List<Matrix4f> inverseRest = new ArrayList<>();
            Set<String> unique = new HashSet<>();
            for (int i = 0; i < names.size(); i++) {
                String bone = name(names.get(i));
                require(unique.add(bone), "Duplicate palette bone");
                bones.add(bone);
                inverseRest.add(inverse(matrices.get(i)));
            }

            JsonArray surfaces = array(wing.get("planes"));
            require(!surfaces.isEmpty() && surfaces.size() <= MAX_PLANES - owners.size(),
                    "Invalid plane count");
            List<Plane> planes = new ArrayList<>();
            for (JsonElement surface : surfaces) {
                JsonObject plane = object(surface);
                String bone = name(plane.get("bone"));
                int cube = integer(plane.get("cube_index"));
                require(cube >= 0 && cube < 65536, "Invalid cube index");
                // The source cube's owner need not be a skinning palette bone.
                require(owners.add(new Owner(bone, cube)), "Duplicate membrane cube owner");
                for (String key : List.of("crease", "source_motion", "lod_triangles")) {
                    require(!plane.has(key) || plane.get(key).isJsonNull(), "Unsupported " + key);
                }

                JsonArray xyz = array(plane.get("positions"));
                require(xyz.size() >= 9 && xyz.size() % 3 == 0
                        && xyz.size() <= verticesLeft * 3, "Invalid vertex count");
                int vertices = xyz.size() / 3;
                verticesLeft -= vertices;
                float[] positions = floats(xyz, vertices * 3);
                float[] uvs = floats(plane.get("uvs"), vertices * 2);
                JsonArray shape = array(plane.get("triangles"));
                require(!shape.isEmpty() && shape.size() % 3 == 0
                        && shape.size() <= indicesLeft, "Invalid triangle count");
                indicesLeft -= shape.size();
                int[] triangles = integers(shape, shape.size(), 0, vertices);
                int[] indices = integers(plane.get("skin_bones"), vertices * 4, -1, bones.size());
                float[] weights = floats(plane.get("skin_weights"), vertices * 4);
                float[] points = floats(plane.get("skin_points"), vertices * 12);
                normalize(indices, weights);
                planes.add(new Plane(bone, cube, positions, uvs, triangles, indices, weights, points));
            }
            wings.add(new Wing(List.copyOf(bones), List.copyOf(inverseRest), List.copyOf(planes)));
        }
        require(!wings.isEmpty(), "No visible connected wings");
        return new RigMembrane(List.copyOf(wings));
    }

    private static Matrix4f inverse(JsonElement element) {
        // Upstream passes the exported column-major array directly to JOML.
        Matrix4f matrix = new Matrix4f().set(floats(element, 16));
        float determinant = matrix.determinant();
        require(matrix.isAffine() && Float.isFinite(determinant)
                && Math.abs(determinant) > 1.0e-8f, "Invalid rest matrix");
        matrix.invert();
        for (float value : matrix.get(new float[16])) {
            require(Float.isFinite(value) && Math.abs(value) <= MAX_VALUE,
                    "Invalid inverse rest matrix");
        }
        return matrix;
    }

    private static void normalize(int[] indices, float[] weights) {
        for (int start = 0; start < weights.length; start += 4) {
            float sum = 0;
            for (int i = start; i < start + 4; i++) {
                require(weights[i] >= 0 && (indices[i] >= 0 || weights[i] == 0),
                        "Invalid skin weight");
                sum += weights[i];
            }
            require(Math.abs(sum - 1) < 0.01f, "Skin weights must sum to one");
            for (int i = start; i < start + 4; i++) {
                weights[i] /= sum;
            }
        }
    }

    private static float[] floats(JsonElement element, int count) {
        JsonArray values = array(element);
        require(values.size() == count, "Invalid numeric array length");
        float[] result = new float[count];
        for (int i = 0; i < count; i++) {
            float value = number(values.get(i)).getAsFloat();
            require(Float.isFinite(value) && Math.abs(value) <= MAX_VALUE,
                    "Invalid membrane value");
            result[i] = value;
        }
        return result;
    }

    private static int[] integers(JsonElement element, int count, int min, int limit) {
        JsonArray values = array(element);
        require(values.size() == count, "Invalid index array length");
        int[] result = new int[count];
        for (int i = 0; i < count; i++) {
            int value = integer(values.get(i));
            require(value >= min && value < limit, "Membrane index out of range");
            result[i] = value;
        }
        return result;
    }

    private static int integer(JsonElement element) {
        try {
            return number(element).getAsBigDecimal().intValueExact();
        } catch (ArithmeticException ex) {
            throw new IllegalArgumentException("Expected integer membrane value", ex);
        }
    }

    private static JsonPrimitive number(JsonElement element) {
        require(element instanceof JsonPrimitive p && p.isNumber()
                && p.getAsString().length() <= 64, "Expected membrane number");
        return element.getAsJsonPrimitive();
    }

    private static String name(JsonElement element) {
        String value = string(element);
        require(!value.isBlank() && value.length() <= 256, "Invalid membrane bone name");
        return value;
    }

    private static String string(JsonElement element) {
        require(element instanceof JsonPrimitive p && p.isString(), "Expected membrane string");
        return element.getAsString();
    }

    private static JsonObject object(JsonElement element) {
        require(element instanceof JsonObject, "Expected membrane object");
        return element.getAsJsonObject();
    }

    private static JsonArray array(JsonElement element) {
        require(element instanceof JsonArray, "Expected membrane array");
        return element.getAsJsonArray();
    }

    private static void require(boolean valid, String message) {
        if (!valid) {
            throw new IllegalArgumentException(message);
        }
    }
}
