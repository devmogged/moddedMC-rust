package dev.moddedmc.companion.rig;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.google.gson.JsonPrimitive;
import java.util.List;
import java.util.function.Consumer;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class RigMembraneTest {
    private static JsonObject sample() {
        return JsonParser.parseString("""
                {
                  "format":"saints_membrane","version":3,"units_per_block":16,
                  "coordinates":"blockbench_bone_local",
                  "texture_resource":"","lines":[],"panels":[],
                  "connected_wings":[{
                    "coordinates":"blockbench_model","visible":true,
                    "bones":["joint"],
                    "rest_matrices":[[0,1,0,0,-1,0,0,0,0,0,1,0,4,8,12,1]],
                    "planes":[{
                      "bone":"web","cube_index":0,"crease":null,"source_motion":null,
                      "positions":[0,0,0,1,0,0,0,1,0],
                      "uvs":[0,0,1,0,0,1],"triangles":[0,1,2],
                      "skin_bones":[0,-1,-1,-1,0,-1,-1,-1,0,-1,-1,-1],
                      "skin_weights":[0.999,0,0,0,1,0,0,0,1,0,0,0],
                      "skin_points":[
                        0,0,0,0,0,0,0,0,0,0,0,0,
                        1,0,0,1,0,0,1,0,0,1,0,0,
                        0,1,0,0,1,0,0,1,0,0,1,0]
                    }]
                  }]
                }
                """).getAsJsonObject();
    }

    private static JsonObject wing(JsonObject root) {
        return root.getAsJsonArray("connected_wings").get(0).getAsJsonObject();
    }

    private static JsonObject plane(JsonObject root) {
        return wing(root).getAsJsonArray("planes").get(0).getAsJsonObject();
    }

    private static void rejects(Consumer<JsonObject> mutation) {
        JsonObject root = sample();
        mutation.accept(root);
        assertThrows(IllegalArgumentException.class, () -> RigMembrane.parse(root));
    }

    @Test
    void preservesModelUnitsAndInvertsColumnMajorRest() {
        RigMembrane.Wing wing = RigMembrane.parse(sample()).wings().getFirst();
        assertEquals(List.of("joint"), wing.bones());
        Vector3f local = wing.inverseRest().getFirst().transformPosition(new Vector3f(4, 9, 12));
        assertEquals(1, local.x, 1e-6f);
        assertEquals(0, local.y, 1e-6f);
        assertEquals(0, local.z, 1e-6f);
        RigMembrane.Plane plane = wing.planes().getFirst();
        assertEquals("web", plane.bone());
        assertEquals(0, plane.cubeIndex());
        assertArrayEquals(new int[] {0, 1, 2}, plane.triangles());
        assertEquals(-1, plane.indices()[1]);
        assertEquals(1.0f, plane.weights()[0]);
        assertEquals(1.0f, plane.positions()[3]);
        assertEquals(36, plane.skinPoints().length);
        assertEquals(1.0f, plane.skinPoints()[12]);
    }

    @Test
    void ownersAreUniqueAcrossWingsButAllowDistinctCubesOnOneBone() {
        JsonObject root = sample();
        JsonObject other = wing(root).deepCopy();
        root.getAsJsonArray("connected_wings").add(other);
        assertThrows(IllegalArgumentException.class, () -> RigMembrane.parse(root));
        other.getAsJsonArray("planes").get(0).getAsJsonObject().addProperty("cube_index", 1);
        assertEquals(2, RigMembrane.parse(root).wings().size());
    }

    @Test
    void rejectsInvalidDimensionsIndicesAndWeights() {
        for (String field : List.of("positions", "uvs", "triangles", "skin_bones",
                "skin_weights", "skin_points")) {
            rejects(root -> plane(root).getAsJsonArray(field).remove(0));
        }
        rejects(root -> plane(root).remove("skin_points"));
        rejects(root -> plane(root).addProperty("cube_index", -1));
        rejects(root -> plane(root).getAsJsonArray("triangles").set(0, new JsonPrimitive(3)));
        rejects(root -> plane(root).getAsJsonArray("triangles").set(0, new JsonPrimitive(0.5)));
        rejects(root -> plane(root).getAsJsonArray("skin_bones").set(0, new JsonPrimitive(1)));
        rejects(root -> plane(root).getAsJsonArray("skin_bones").set(1, new JsonPrimitive(-2)));
        rejects(root -> plane(root).getAsJsonArray("skin_weights").set(0, new JsonPrimitive(0.8)));
        rejects(root -> plane(root).getAsJsonArray("skin_weights").set(1, new JsonPrimitive(0.001)));
        rejects(root -> plane(root).getAsJsonArray("skin_weights").set(1, new JsonPrimitive(-0.001)));
        rejects(root -> plane(root).getAsJsonArray("uvs").set(0, new JsonPrimitive(Float.NaN)));
        rejects(root -> plane(root).getAsJsonArray("positions").set(0, new JsonPrimitive(1e20)));
        rejects(root -> plane(root).getAsJsonArray("triangles").set(0, new JsonPrimitive("0")));
    }

    @Test
    void rejectsInvalidMatricesAndUnsupportedExports() {
        rejects(root -> wing(root).getAsJsonArray("rest_matrices").remove(0));
        rejects(root -> wing(root).getAsJsonArray("rest_matrices").get(0)
                .getAsJsonArray().set(1, new JsonPrimitive(0)));
        rejects(root -> wing(root).getAsJsonArray("rest_matrices").get(0)
                .getAsJsonArray().set(3, new JsonPrimitive(1)));
        rejects(root -> root.addProperty("version", 3.5));
        rejects(root -> root.addProperty("units_per_block", 32));
        rejects(root -> wing(root).addProperty("coordinates", "blockbench_bone_local"));
        rejects(root -> root.addProperty("texture_resource", "other"));
        rejects(root -> root.getAsJsonArray("panels").add(new JsonObject()));
        for (String field : List.of("crease", "source_motion", "lod_triangles")) {
            rejects(root -> plane(root).add(field, new JsonArray()));
        }
    }

    @Test
    void rejectsOversizedAndMalformedInputs() {
        rejects(root -> {
            JsonArray positions = new JsonArray();
            for (int i = 0; i < 8193 * 3; i++) {
                positions.add(0);
            }
            plane(root).add("positions", positions);
        });
        rejects(root -> {
            JsonArray wings = root.getAsJsonArray("connected_wings");
            while (wings.size() < 17) {
                wings.add(wing(root));
            }
        });
        rejects(root -> root.remove("connected_wings"));
        rejects(root -> wing(root).addProperty("visible", "true"));
        rejects(root -> plane(root).addProperty("bone", " "));
        assertThrows(IllegalArgumentException.class, () -> RigMembrane.parse(null));
    }

    @Test
    @org.junit.jupiter.api.condition.EnabledIfEnvironmentVariable(named = "SAINTS_RELEASE_JAR", matches = ".+")
    void verifyReleaseSkinning() throws java.io.IOException {
        var counts = java.util.Map.of("cindervane", 204, "ignivorus", 146,
                "raevyx", 140, "varasuchus", 61, "volitans", 146);
        try (var zip = new java.util.zip.ZipFile(System.getenv("SAINTS_RELEASE_JAR"))) {
            for (var entry : counts.entrySet()) {
                var member = zip.getEntry("assets/saintsdragons/membranes/entity/" + entry.getKey() + ".json");
                try (var input = new java.io.InputStreamReader(zip.getInputStream(member), java.nio.charset.StandardCharsets.UTF_8)) {
                    RigMembrane membrane = RigMembrane.parse(JsonParser.parseReader(input).getAsJsonObject());
                    var poses = new java.util.HashMap<String, org.joml.Matrix4f>();
                    for (var wing : membrane.wings()) {
                        for (int i = 0; i < wing.bones().size(); i++) {
                            poses.put(wing.bones().get(i), new org.joml.Matrix4f(wing.inverseRest().get(i)).invert());
                        }
                    }
                    var frame = new RigSkinning(membrane).prepare(poses);
                    assertEquals(entry.getValue().intValue(),
                            frame.stream().mapToInt(surface -> surface.xyz().length / 3).sum());
                    for (var surface : frame) {
                        org.junit.jupiter.api.Assertions.assertTrue(surface.quads().length > 0);
                        assertEquals(0, surface.quads().length % 4);
                        assertEquals(surface.quads().length * 3, surface.normals().length);
                        for (float n : surface.normals()) org.junit.jupiter.api.Assertions.assertTrue(Float.isFinite(n));
                        for (float n : surface.xyz()) org.junit.jupiter.api.Assertions.assertTrue(Float.isFinite(n));
                    }
                }
            }
        }
    }
}
