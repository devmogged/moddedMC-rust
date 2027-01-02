package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.util.Map;
import java.util.UUID;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class MobAmbientDefinitionTest {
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

    @Test void onlyAnExplicitCutoutOverlayUsesTheCutoutPass() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        var texture = Identifier.parse("example:textures/entity/variant.png");
        var legacy = MobModels.parse(json);
        assertEquals(MobModels.MaterialMode.TRANSLUCENT, legacy.overlayMode());
        assertEquals(net.minecraft.client.renderer.rendertype.RenderTypes.entityTranslucent(texture),
                legacy.overlayMode().renderType(texture));
        var previousConstructor = new MobModels.Definition(legacy.model(), legacy.texture(), legacy.variants(),
                legacy.overlays(), legacy.scale(), legacy.hidden(), legacy.variantHidden(), legacy.baseParts(),
                legacy.materials(), legacy.scatter(), legacy.overlayAttachments(), legacy.shadowRadius(),
                legacy.ambientParticles());
        assertEquals(MobModels.MaterialMode.TRANSLUCENT, previousConstructor.overlayMode());
        json.addProperty("overlay_mode", "cutout");
        var cutout = MobModels.parse(json);
        assertEquals(texture, cutout.overlays().get("markings"));
        assertEquals(net.minecraft.client.renderer.rendertype.RenderTypes.entityCutout(texture),
                cutout.overlayMode().renderType(texture));
        json.addProperty("overlay_mode", "translucent");
        assertEquals(legacy.overlayMode(), MobModels.parse(json).overlayMode());
        for (String invalid : new String[]{"null", "true", "3", "{}", "\"emissive\"", "\"unknown\""}) {
            json.add("overlay_mode", JsonParser.parseString(invalid));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        }
        json.addProperty("overlay_mode", "cutout");
        json.remove("overlay_textures");
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        json.add("overlay_textures", JsonParser.parseString("{}"));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        json.remove("overlay_mode");
        assertEquals(MobModels.MaterialMode.TRANSLUCENT, MobModels.parse(json).overlayMode());
    }

    @Test void existingNamedMaterialRenderTypesStayUnchanged() {
        var texture = Identifier.parse("example:textures/entity/variant.png");
        var parts = java.util.Set.of("head");
        assertEquals(net.minecraft.client.renderer.rendertype.RenderTypes.entityTranslucent(texture),
                new MobModels.Material(texture, MobModels.MaterialMode.TRANSLUCENT, parts, null, null).renderType());
        assertEquals(net.minecraft.client.renderer.rendertype.RenderTypes.eyes(texture),
                new MobModels.Material(texture, MobModels.MaterialMode.EMISSIVE, parts, null, null).renderType());
        assertEquals(net.minecraft.client.renderer.rendertype.RenderTypes.entityCutout(texture),
                new MobModels.Material(texture, MobModels.MaterialMode.CUTOUT, parts, null, null).renderType());
    }

    @Test void optionalShadowRadiusIsAbsoluteAndBounded() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        assertNull(MobModels.parse(json).shadowRadius());
        for (float radius : new float[]{0, .5f, 32}) {
            json.addProperty("shadow_radius", radius);
            assertEquals(radius, MobModels.parse(json).shadowRadius().floatValue());
        }
        for (String invalid : new String[]{"-0.1", "32.1", "1e99", "null", "\"0.5\"", "true"}) {
            json.add("shadow_radius", JsonParser.parseString(invalid));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        }
    }

    @Test void fixedDeathFacingPrecedesHeadAndMaterialFrameCapture() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        json.addProperty("custom_death_animation", true);
        var ordinary = MobModels.parse(json);
        json.addProperty("death_yaw", 0);
        var fixed = MobModels.parse(json);

        checkFacing(fixed, "death", -285, -75, 0, 0, 0, 0);
        checkFacing(fixed, "death", 90, -75, 15, 0, 0, 0);
        checkFacing(fixed, "idle", 90, 12, 15, 90, 12, 15);
        checkFacing(ordinary, "death", 180, 0, 0, 180, 0, 0);
        json.addProperty("death_yaw", -90);
        checkFacing(MobModels.parse(json), "death", 45, 25, 15, -90, 0, 0);
    }

    private static void checkFacing(MobModels.Definition definition, String pose,
                                    float body, float head, float pitch,
                                    float expectedBody, float expectedHead, float expectedPitch) {
        var state = new LivingEntityRenderState();
        state.bodyRot = body;
        state.yRot = head;
        state.xRot = pitch;
        var presentation = new MobPresentation.State(1, new UUID(0, 1),
                Identifier.parse("example:actor"), pose, "", "", 13L, null,
                Map.of(), Map.of(), 0L);
        var frame = MobModels.presentedFrame(definition, presentation, state, 0, "", 0);
        assertEquals(expectedBody, state.bodyRot);
        assertEquals(expectedHead, state.yRot);
        assertEquals(expectedPitch, state.xRot);
        assertEquals(expectedHead, frame.headYaw());
        assertEquals(expectedPitch, frame.headPitch());
        var eyes = frame.forMaterial("eyes");
        assertEquals(expectedHead, eyes.headYaw());
        assertEquals(expectedPitch, eyes.headPitch());
        assertEquals(13f, frame.age());
    }

    @Test void deathYawRequiresCustomAnimationAndBoundedNumericDegrees() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        assertNull(MobModels.parse(json).deathYaw());
        json.addProperty("death_yaw", 0);
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        json.addProperty("custom_death_animation", true);
        for (String invalid : new String[]{"null", "true", "\"0\"", "[]", "{}", "181", "-181", "1e99"}) {
            json.add("death_yaw", JsonParser.parseString(invalid));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        }
    }

    @Test void customDeathAnimationRequiresAnExplicitBoolean() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        assertFalse(MobModels.parse(json).customDeathAnimation());
        for (boolean flag : new boolean[]{true, false}) {
            json.addProperty("custom_death_animation", flag);
            assertEquals(flag, MobModels.parse(json).customDeathAnimation());
        }
        for (String invalid : new String[]{"null", "1", "\"true\"", "[]", "{}"}) {
            json.add("custom_death_animation", JsonParser.parseString(invalid));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        }
    }

    @Test void healthVariantsUseStrictUpperBoundsAndReturnToTheOriginalSkin() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        json.getAsJsonObject("variant_textures").addProperty("low", "example:textures/entity/base.png");
        json.add("health_variants", JsonParser.parseString("""
                [{"below":0.25,"variant":"low"},{"below":0.5,"variant":"meep"}]
                """));
        var definition = MobModels.parse(json);
        assertEquals("normal", definition.variantAt(0.5f, "normal"));
        assertEquals("meep", definition.variantAt(Math.nextDown(0.5f), "normal"));
        assertEquals("meep", definition.variantAt(0.25f, "normal"));
        assertEquals("low", definition.variantAt(Math.nextDown(0.25f), "normal"));
        assertEquals("normal", definition.variantAt(1, "normal"));
    }

    @Test void rejectsUnknownSkinsAndUnorderedHealthFractions() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        for (String invalid : new String[]{"0", "-0.1", "1.1", "1e99", "null", "\"0.5\"", "true"}) {
            json.add("health_variants", JsonParser.parseString("""
                    [{"below":%s,"variant":"meep"}]
                    """.formatted(invalid)));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        }
        json.add("health_variants", JsonParser.parseString("""
                [{"below":0.5,"variant":"meep"},{"below":0.25,"variant":"meep"}]
                """));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        json.add("health_variants", JsonParser.parseString("""
                [{"below":0.5,"variant":"missing"}]
                """));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        json.remove("health_variants");
        json.add("materials", JsonParser.parseString("""
                {"glow":{"mode":"additive","parts":["head"],"texture":"example:textures/entity/base.png","variant":"missing"}}
                """));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }

    @Test void ambientCountUsesTheNamedPartSizeAndBounds() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        assertNull(MobModels.parse(json).ambientParticles());
        json.add("ambient_particles", JsonParser.parseString("""
                {"particle":"example:ambient","size_part":"head","size_offset":0.2,"spread_offset":1.5}
                """));
        var emitter = MobModels.parse(json).ambientParticles();
        assertEquals(Identifier.parse("example:ambient"), emitter.particle());
        assertEquals(2, emitter.count(emitter.size(1)));
        assertEquals(3, emitter.count(emitter.size(2.3183347f)));
        assertEquals(4, emitter.count(emitter.size(3)));
        assertEquals(4.7f, emitter.width(emitter.size(3)), 0.00001f);
        assertEquals(0, emitter.count(Float.NaN));
        assertEquals(0, emitter.count(32));
        json.getAsJsonObject("ambient_particles").addProperty("size_part", "missing");
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }
}
