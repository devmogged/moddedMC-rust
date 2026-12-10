package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.util.Map;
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

    @Test void dynamicPartsAndMaterialMasksResetAcrossPassesAndEntities() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        json.add("base_parts", JsonParser.parseString("[\"root\"]"));
        json.add("materials", JsonParser.parseString("""
                {"eyes":{"mode":"emissive","texture":"example:textures/entity/variant.png","parts":["head"]},
                 "gel":{"mode":"translucent","texture":"example:textures/entity/base.png","parts":["root"]}}
                """));
        var definition = MobModels.parse(json);
        var model = definition.model();
        var root = model.root().getChild("root");
        var head = root.getChild("head");
        var sample = new MobPresentation.PartTransform(
                new MobPresentation.Vector(3, 2, 1), new MobPresentation.Vector(0.5f, 1, 0),
                new MobPresentation.Vector(2, 1, 0.5f), true);
        var frame = new MobModels.Frame(definition, definition.texture(), null, "bite", 5,
                0, 0, 0, 0, false, Identifier.parse("example:mob"), "", Map.of("head", sample), "");
        model.setupAnim(frame);
        assertFalse(root.skipDraw);
        assertTrue(head.skipDraw);
        model.setupAnim(frame.forMaterial("eyes"));
        assertTrue(root.skipDraw);
        assertTrue(root.visible);
        assertFalse(head.skipDraw);
        assertEquals(3, head.x);
        assertEquals(-2, head.y);
        assertEquals(1.75f, head.xRot, 0.0001f);
        assertEquals(2, head.xScale);
        assertEquals(0.5f, head.zScale);
        assertSame(frame, frame.forMaterial("eyes").baseFrame());
        model.setupAnim(frame.forMaterial("gel"));
        assertFalse(root.skipDraw);
        assertTrue(head.skipDraw);
        model.setupAnim(new MobModels.Frame(definition, definition.texture(), null, "", 0,
                0, 0, 0, 0, false, Identifier.parse("example:mob"), ""));
        assertEquals(0, head.x);
        assertEquals(-4, head.y);
        assertEquals(0.25f, head.xRot);
        assertEquals(1, head.xScale);
        assertTrue(head.visible);
        assertEquals(MobModels.MaterialMode.EMISSIVE, definition.materials().get("eyes").mode());
        assertEquals(MobModels.MaterialMode.TRANSLUCENT, definition.materials().get("gel").mode());
        json.getAsJsonObject("materials").getAsJsonObject("eyes").addProperty("texture",
                "example:textures/entity/missing.png");
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }

    @Test void bakesTriangleAndQuadFacesWithExplicitTextureCoordinates() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        var head = json.getAsJsonArray("parts").get(1).getAsJsonObject();
        head.add("cubes", JsonParser.parseString("[]"));
        head.add("faces", JsonParser.parseString("""
                [[[0,0,2,0,0],[0,2,0,1,1],[0,-2,0,0,1]],
                 [[-1,-1,0,0,0],[1,-1,0,1,0],[1,1,0,1,1],[-1,1,0,0,1]]]
                """));
        var definition = MobModels.parse(json);
        var part = definition.model().root().getChild("root").getChild("head");
        var count = new java.util.concurrent.atomic.AtomicInteger();
        part.visit(new com.mojang.blaze3d.vertex.PoseStack(), (pose, name, index, cube) -> {
            assertEquals(1, cube.polygons.length);
            assertEquals(4, cube.polygons[0].vertices().length);
            assertEquals(0, cube.polygons[0].vertices()[0].u());
            assertEquals(1, cube.polygons[0].vertices()[1].u());
            count.incrementAndGet();
        });
        assertEquals(2, count.get());
        head.add("face_normal", JsonParser.parseString("[0,2,0]"));
        var shaded = MobModels.parse(json).model().root().getChild("root").getChild("head");
        shaded.visit(new com.mojang.blaze3d.vertex.PoseStack(), (pose, name, index, cube) -> {
            assertEquals(new org.joml.Vector3f(0, 1, 0), cube.polygons[0].normal());
        });
        head.add("face_normal", JsonParser.parseString("[0,0,0]"));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        head.remove("face_normal");
        head.add("faces", JsonParser.parseString("[[[0,0,0,0,0],[1,1,1,1,0],[2,2,2,1,1]]]"));
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }

    @Test void materialWaveDisplacesSubmittedPositionsAndDoesNotLeakIntoOtherPasses() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        json.add("materials", JsonParser.parseString("""
                {"gel":{"mode":"translucent","texture":"example:textures/entity/base.png","parts":["head"],
                 "vertex_wave":{"amplitude":[0.12,0.12,-0.12],"phase":[1.57079632679,1.4,0],
                 "speed":3000,"absolute_y":true}}}
                """));
        var definition = MobModels.parse(json);
        var frame = new MobModels.Frame(definition, definition.texture(), null, "", 0, 0, 0, 0, 0,
                false, Identifier.parse("example:mob"), "", Map.of(), "", null, 0.125f);
        var model = definition.model();
        var received = new java.util.ArrayList<Object[]>();
        var target = (com.mojang.blaze3d.vertex.VertexConsumer) java.lang.reflect.Proxy.newProxyInstance(
                getClass().getClassLoader(), new Class<?>[]{com.mojang.blaze3d.vertex.VertexConsumer.class},
                (proxy, method, arguments) -> {
                    if (method.getName().equals("addVertex")) received.add(arguments);
                    return method.getReturnType() == void.class ? null : proxy;
                });
        model.setupAnim(frame.forMaterial("gel"));
        var wave = model.waveVertices(target);
        wave.addVertex(2, -3, 4, 0xff010203, 0.25f, 0.5f, 123, 456, 0, 1, 0);
        var vertex = received.getFirst();
        assertEquals(2 + 0.12 * Math.cos(377), (float) vertex[0], 0.00001);
        assertEquals(-3 + 0.12 * Math.abs(Math.sin(373.4)), (float) vertex[1], 0.00001);
        assertEquals(4 - 0.12 * Math.sin(379), (float) vertex[2], 0.00001);
        assertArrayEquals(new Object[]{0xff010203, 0.25f, 0.5f, 123, 456, 0f, 1f, 0f},
                java.util.Arrays.copyOfRange(vertex, 3, vertex.length));
        model.setupAnim(frame);
        assertSame(target, model.waveVertices(target));
        json.getAsJsonObject("materials").getAsJsonObject("gel").addProperty("mode", "emissive");
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }

    @Test void scatterEmitsRepeatedGeometryWithinBudgetAndRestoresTemplatePose() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        json.getAsJsonArray("parts").get(1).getAsJsonObject().remove("parent");
        json.add("scatter", JsonParser.parseString("""
                {"part":"head","prefix":"head_","first":56,"limit":3,
                 "frequency":[0,0,0],"phase":[0,0,0]}
                """));
        json.add("materials", JsonParser.parseString("""
                {"eyes":{"mode":"emissive","texture":"example:textures/entity/base.png","parts":["head"]},
                 "gel":{"mode":"translucent","texture":"example:textures/entity/base.png","parts":["root"]}}
                """));
        var definition = MobModels.parse(json);
        var model = definition.model();
        var template = model.root().getChild("head");
        var scatter = new MobPresentation.Scatter("head", 56, 0xffffffffL, 100, 37, 1,
                1, 2, 0, new float[]{1,0,0,0,1,0,0,0,1},
                new MobPresentation.Vector(4,0,0), new MobPresentation.Vector(1,1,1));
        var frame = new MobModels.Frame(definition, definition.texture(), null, "", 0, 0, 0, 0, 0,
                false, Identifier.parse("example:mob"), "", Map.of(), "", null, 0,
                new MobPresentation.ScatterFrame(scatter, null, 1));
        var received = new java.util.ArrayList<Object[]>();
        var target = (com.mojang.blaze3d.vertex.VertexConsumer) java.lang.reflect.Proxy.newProxyInstance(
                getClass().getClassLoader(), new Class<?>[]{com.mojang.blaze3d.vertex.VertexConsumer.class},
                (proxy, method, arguments) -> {
                    if (method.getName().equals("addVertex")) received.add(arguments);
                    return method.getReturnType() == void.class ? null : proxy;
                });
        var pose = new com.mojang.blaze3d.vertex.PoseStack();
        model.setupAnim(new MobModels.Frame(definition, definition.texture(), null, "", 0, 0, 0, 0, 0,
                false, Identifier.parse("example:mob"), ""));
        model.renderParts(model.root(), pose, target, 0, 0, -1);
        int vertices = received.size();
        assertTrue(vertices > 0);
        received.clear();
        model.setupAnim(frame);
        var initial = template.storePose();
        model.renderParts(model.root(), pose, target, 0, 0, -1);
        assertEquals(vertices * 4, received.size());
        assertNotEquals(received.getFirst()[0], received.get(vertices)[0]);
        assertEquals(java.util.List.of("head_56", "head_57", "head_58"), model.renderedScatterParts());
        assertEquals(0xffffffffL - 55, model.declaredScatterCount());
        assertEquals(initial, template.storePose());
        received.clear();
        model.setupAnim(frame.forMaterial("eyes"));
        model.renderParts(model.root(), pose, target, 0, 0, -1);
        assertEquals(vertices * 4, received.size());
        model.setupAnim(frame.forMaterial("gel"));
        model.renderParts(model.root(), pose, target, 0, 0, -1);
        assertTrue(model.renderedScatterParts().isEmpty());
        assertEquals(vertices * 4, received.size());
        json.getAsJsonObject("scatter").addProperty("limit", 513);
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }

    @Test void attachmentsUseTheAnimatedAncestorPoseAndRejectInvalidDefinitions() {
        var json = JsonParser.parseString(MODEL).getAsJsonObject();
        json.add("overlay_attachments", JsonParser.parseString("""
                {"job":[{"bone":"head","model":"example:moddedmc/parts/prop",
                    "translation":[0,0.125,0],"rotation":[0,0,180]}]}
                """));
        var definition = MobModels.parse(json);
        var attachment = definition.overlayAttachments().get("job").getFirst();
        assertEquals("head", attachment.bone());
        assertEquals(Identifier.parse("example:moddedmc/parts/prop"), attachment.model());
        var model = definition.model();
        var frame = new MobModels.Frame(definition, definition.texture(), null, "bite", 5,
                0, 0, 0, 0, false, Identifier.parse("example:mob"), "");
        model.setupAnim(frame);
        var actual = new com.mojang.blaze3d.vertex.PoseStack();
        assertTrue(model.applyBonePose(attachment.bone(), actual));
        // The root is 24 pixels down and the head is 4 pixels above it.
        assertEquals(20f / 16, actual.last().pose().m31(), .0001f);
        assertEquals((float)Math.cos(1.25), actual.last().pose().m11(), .0001f);
        model.root().getChild("root").visible = false;
        assertFalse(model.applyBonePose(attachment.bone(), new com.mojang.blaze3d.vertex.PoseStack()));
        var entry = json.getAsJsonObject("overlay_attachments").getAsJsonArray("job").get(0).getAsJsonObject();
        entry.addProperty("bone", "missing");
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
        entry.addProperty("bone", "head");
        entry.addProperty("model", "minecraft:stone");
        assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json));
    }
}
