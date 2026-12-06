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
              "overlay_textures":{"markings":"example:textures/entity/variant.png"},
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
        assertEquals(Identifier.parse("example:textures/entity/variant.png"), definition.overlays().get("markings"));
        assertEquals(0.8f, definition.scale());
        var bite = new MobModels.Frame(definition, definition.texture(), null, "bite", 5, 0, 0, 0, 0, false,
                Identifier.parse("example:mob"), "");
        model.setupAnim(bite);
        assertEquals(1.25f, head.xRot, 0.0001f);
        var sample = model.animationSample(bite);
        assertEquals(1, sample.index());
        assertEquals(10, sample.duration());
        assertEquals(0.5f, sample.progress());
        assertEquals(0f, sample.keyframeProgress());
        var midpoint = new MobModels.Frame(definition, definition.texture(), null, "bite", 7.5f, 0, 0, 0, 0, false,
                Identifier.parse("example:mob"), "");
        model.setupAnim(midpoint);
        assertEquals(0.25f + (1f - (float)Math.sin(Math.PI / 4)), head.xRot, 0.0001f);
        assertEquals(1, model.animationSample(midpoint).index());
        assertEquals(0.5f, model.animationSample(midpoint).keyframeProgress());
        var ended = new MobModels.Frame(definition, definition.texture(), null, "bite", 10, 0, 0, 0, 0, false,
                Identifier.parse("example:mob"), "");
        model.setupAnim(ended);
        assertEquals(0.25f, head.xRot, 0.0001f);
        assertEquals(-1, model.animationSample(ended).index());
        assertEquals(1f, model.animationSample(ended).progress());
        assertNull(model.animationSample(ended).keyframeProgress());
        var idle = new MobModels.Frame(definition, definition.texture(), null, "", 0, 0, 0, 0, 0, false,
                Identifier.parse("example:mob"), "");
        model.setupAnim(idle);
        assertEquals(0.25f, head.xRot, 0.0001f);
        assertNull(model.animationSample(idle));
    }

    @Test void holdsTheFinalTransformAndResetsVariantVisibilityWhenReused() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        var origin = json.getAsJsonObject("keyframes").getAsJsonArray("bite").get(0);
        json.getAsJsonObject("keyframes").add("rest",
                JsonParser.parseString("[" + origin + "]"));
        json.add("hold_final_poses", JsonParser.parseString("[\"rest\"]"));
        json.add("variant_hidden", JsonParser.parseString("{\"bare\":[\"head\"]}"));
        var definition = MobModels.parse(json);
        var model = definition.model();
        var head = model.root().getChild("root").getChild("head");
        var kind = Identifier.parse("example:mob");

        model.setupAnim(new MobModels.Frame(definition, definition.texture(), null, "rest", 25_000, 0, 0, 0, 0,
                false, kind, "bare"));
        assertEquals(1.25f, head.xRot, 0.0001f);
        assertFalse(head.visible);

        model.setupAnim(new MobModels.Frame(definition, definition.texture(), null, "", 0, 0, 0, 0, 0,
                false, kind, ""));
        assertEquals(0.25f, head.xRot, 0.0001f);
        assertTrue(head.visible);
    }

    @Test void rejectsBrokenHierarchyAndUnlistedTexture() {
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(JsonParser.parseString(
                MODEL.replace("\"parent\":\"root\"", "\"parent\":\"missing\"")).getAsJsonObject()));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(JsonParser.parseString(
                MODEL.replace("\"meep\":\"example:textures/entity/variant.png\"",
                        "\"meep\":\"example:textures/entity/missing.png\"")).getAsJsonObject()));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(JsonParser.parseString(
                MODEL.replace("\"markings\":\"example:textures/entity/variant.png\"",
                        "\"markings\":\"example:textures/entity/missing.png\"")).getAsJsonObject()));
    }

    @Test void interpolatesPartScaleAndRestoresItAfterTheClip() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        var transforms = json.getAsJsonObject("keyframes").getAsJsonArray("bite").get(0)
                .getAsJsonObject().getAsJsonArray("transforms");
        var scale = JsonParser.parseString("""
                {"operation":"scale","part":"head","value":[0,2,1]}
                """);
        transforms.add(scale);
        var definition = MobModels.parse(json);
        var model = definition.model();
        var root = model.root().getChild("root");
        var head = root.getChild("head");
        var kind = Identifier.parse("example:mob");

        model.setupAnim(new MobModels.Frame(definition, definition.texture(), null, "bite", 5, 0, 0, 0, 0,
                false, kind, ""));
        assertEquals(0f, head.xScale);
        assertEquals(2f, head.yScale);
        assertEquals(1f, head.zScale);
        assertEquals(1f, root.yScale);

        model.setupAnim(new MobModels.Frame(definition, definition.texture(), null, "bite", 7.5f, 0, 0, 0, 0,
                false, kind, ""));
        assertEquals(0.70710677f, head.xScale, 0.0001f);
        assertEquals(1.2928932f, head.yScale, 0.0001f);

        model.setupAnim(new MobModels.Frame(definition, definition.texture(), null, "", 0, 0, 0, 0, 0,
                false, kind, ""));
        assertEquals(1f, head.xScale);
        assertEquals(1f, head.yScale);
        transforms.add(scale);
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }
}
