package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.serialization.JsonOps;
import net.minecraft.client.model.HumanoidModel;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.condition.EnabledIfEnvironmentVariable;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

class LayeredModelTest {
    @Test
    void specialShieldBakesPlateAndHandleWithReleaseStylePartTransforms() {
        var json = JsonParser.parseString("""
            {"definition":{"mesh":{"size":[64,64],"root":{"children":{
              "plate":{"pose":[16,0,0,0,0,0,1,1,1],"cubes":[
                {"origin":[0,0,0],"size":[16,16,1],"grow":[0,0,0],"uv":[0,0],"faces":["north"]}
              ]},
              "handle":{"cubes":[
                {"origin":[0,0,0],"size":[1,2,3],"grow":[0,0,0],"uv":[48,52],"mirror":true}
              ]}
            }}},"plain":"example:textures/shield.png"}}
            """);
        var shield = LayeredShield.Unbaked.CODEC.codec().parse(JsonOps.INSTANCE, json).getOrThrow().bake(null);
        var parts = new ArrayList<String>();
        shield.root().visit(new PoseStack(), (pose, path, index, cube) -> parts.add(path));
        assertEquals(2, parts.size());
        assertTrue(parts.contains("/plate"));
        assertTrue(parts.contains("/handle"));

        var extent = new ArrayList<Float>();
        shield.getExtents(point -> extent.add(point.x()));
        assertEquals(2.0f, extent.stream().max(Float::compareTo).orElseThrow());
    }

    @Test
    @EnabledIfEnvironmentVariable(named = "EPIC_KNIGHTS_RESOURCES", matches = ".+")
    void bakesEveryPreparedShieldAndWornArmorModel() throws IOException {
        var root = Path.of(System.getenv("EPIC_KNIGHTS_RESOURCES"), "assets", "magistuarmory", "moddedmc");
        int shieldCount = 0;
        try (var paths = Files.list(root.resolve("item_definitions"))) {
            for (var path : paths.toList()) {
                var model = read(path).getAsJsonObject("model");
                if (!model.has("on_true") || !model.getAsJsonObject("on_true").has("base")) continue;
                for (var pose : new String[]{"on_true", "on_false"}) {
                    var renderer = model.getAsJsonObject(pose).getAsJsonObject("model");
                    var shield = LayeredShield.Unbaked.CODEC.codec().parse(JsonOps.INSTANCE, renderer).getOrThrow().bake(null);
                    assertTrue(shield != null, path.toString());
                }
                shieldCount++;
            }
        }
        assertEquals(100, shieldCount);
        var worn = read(root.resolve("equipment_overlays.json"));
        EquipmentOverlays.read(worn);
        var shapes = worn.getAsJsonObject("meshes");
        var armor = worn.getAsJsonObject("armor");
        assertEquals(70, armor.size());
        for (var item : armor.entrySet()) {
            var geometry = LayeredModel.bake(shapes.getAsJsonObject(item.getValue().getAsString()));
            assertTrue(new HumanoidModel<>(geometry).head.hasChild("hat"), item.getKey());
        }
    }

    private static JsonObject read(Path path) throws IOException {
        return JsonParser.parseString(Files.readString(path)).getAsJsonObject();
    }

    @Test
    void rejectsMalformedMeshSizes() {
        var bad = JsonParser.parseString("{\"size\":[-64,64],\"root\":{}}").getAsJsonObject();
        assertThrows(IllegalArgumentException.class, () -> LayeredModel.bake(bad));
    }
}
