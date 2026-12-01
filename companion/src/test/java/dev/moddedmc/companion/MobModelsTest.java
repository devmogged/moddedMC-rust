package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class MobModelsTest {
    private static final String MODEL = """
            {
              "version":1,"coordinates":"citadel_model_pixels_radians","texture_size":[64,64],
              "textures":["example:textures/entity/base.png","example:textures/entity/variant.png"],
              "variant_textures":{"meep":"example:textures/entity/variant.png"},"scale":0.8,
              "parts":[
                {"name":"root","pivot":[0,24,0],"rotation":[0,0,0],"cubes":[]},
                {"name":"head","parent":"root","pivot":[0,-4,0],"rotation":[0.25,0,0],
                 "cubes":[{"uv":[0,0],"origin":[-1,-1,0],"size":[2,2,0],"inflate":0,"mirror":true}]}
              ],
              "keyframes":{"bite":[
                {"ticks":5,"transforms":[{"operation":"rotate","part":"head","value":[1,0,0]}]},
                {"ticks":5,"transforms":[]}
              ]}
            }
            """;

    @Test void parsesNativeHierarchyAndResetsAnimationBetweenEntities() {
        var definition = MobModels.parse(JsonParser.parseString(MODEL).getAsJsonObject());
        var model = definition.model();
        var head = model.root().getChild("root").getChild("head");
        assertEquals(Identifier.parse("example:textures/entity/variant.png"), definition.variants().get("meep"));
        assertEquals(0.8f, definition.scale());
        model.setupAnim(new MobModels.Frame(definition, definition.texture(), "bite", 5, 0, 0, 0, 0, false));
        assertEquals(1.25f, head.xRot, 0.0001f);
        model.setupAnim(new MobModels.Frame(definition, definition.texture(), "", 0, 0, 0, 0, 0, false));
        assertEquals(0.25f, head.xRot, 0.0001f);
    }

    @Test void rejectsBrokenHierarchyAndUnlistedTexture() {
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(JsonParser.parseString(
                MODEL.replace("\"parent\":\"root\"", "\"parent\":\"missing\"")).getAsJsonObject()));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(JsonParser.parseString(
                MODEL.replace("\"meep\":\"example:textures/entity/variant.png\"",
                        "\"meep\":\"example:textures/entity/missing.png\"")).getAsJsonObject()));
    }
}
