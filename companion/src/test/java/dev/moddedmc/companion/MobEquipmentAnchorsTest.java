package dev.moddedmc.companion;

import static org.junit.jupiter.api.Assertions.*;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicReference;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.item.ItemDisplayContext;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

final class MobEquipmentAnchorsTest {
    private static final String MAIN = """
            {"slot":"mainhand","bone":"right_hand","translation":[0,1,0],"rotation":[0,90,0]}
            """;
    private static final String OFF = """
            {"slot":"offhand","bone":"left_hand","translation":[0,0,0],"rotation":[0,0,0]}
            """;
    private static final String MODEL = """
            {"version":1,"coordinates":"citadel_model_pixels_radians","texture_size":[16,16],
             "textures":["example:textures/entity/panel.png"],
             "parts":[
                {"name":"body","pivot":[0,0,0],"rotation":[0,0,0],"cubes":[]},
                {"name":"right_hand","parent":"body","pivot":[16,0,0],"rotation":[0,0,0],"cubes":[
                   {"uv":[0,0],"origin":[0,0,0],"size":[1,1,1],"inflate":0,"mirror":false}]},
                {"name":"left_hand","parent":"body","pivot":[0,0,16],"rotation":[0,0,0],"cubes":[
                   {"uv":[0,0],"origin":[0,0,0],"size":[1,1,1],"inflate":0,"mirror":false}]}],
             "keyframes":{"hold":[{"ticks":4,"transforms":[
                 {"operation":"move","part":"body","value":[16,0,0]},
                 {"operation":"rotate","part":"body","value":[0,1.57079632679,0]},
                 {"operation":"scale","part":"body","value":[2,1,1]}]}]},
             "hold_final_poses":["hold"],
             "overlay_attachments":{"badge":[{"bone":"body","model":"example:moddedmc/parts/badge",
                 "translation":[0,0,0],"rotation":[0,0,0]}]}}
            """;

    private static JsonObject model() {
        return JsonParser.parseString(MODEL).getAsJsonObject();
    }

    private static JsonObject withAnchors() {
        var json = model();
        json.add("equipment_anchors", JsonParser.parseString("[" + MAIN + "," + OFF + "]"));
        return json;
    }

    private static MobModels.Frame frame(MobModels.Definition definition, float age) {
        return new MobModels.Frame(definition, definition.texture(), null, "hold", age,
                0, 0, 0, 0, false, null, "");
    }

    private static void point(Vector3f point, float x, float y, float z) {
        assertEquals(x, point.x, .0001f);
        assertEquals(y, point.y, .0001f);
        assertEquals(z, point.z, .0001f);
    }

    @Test void absentSchemaAndExistingConstructorsPreserveStaticOverlays() {
        var legacy = MobModels.parse(model());
        assertTrue(legacy.equipmentAnchors().isEmpty());
        assertEquals(1, legacy.overlayAttachments().get("badge").size());
        var previousConstructor = new MobModels.Definition(legacy.model(), legacy.texture(), legacy.variants(),
                legacy.overlays(), legacy.scale(), legacy.hidden(), legacy.variantHidden(), legacy.baseParts(),
                legacy.materials(), legacy.scatter(), legacy.overlayAttachments(), legacy.shadowRadius(),
                legacy.ambientParticles(), legacy.overlayMode());
        assertTrue(previousConstructor.equipmentAnchors().isEmpty());
        assertEquals(legacy.overlayAttachments(), previousConstructor.overlayAttachments());

        var definition = MobModels.parse(withAnchors());
        assertEquals(2, definition.equipmentAnchors().size());
        assertEquals("body", definition.overlayAttachments().get("badge").getFirst().bone());
        assertEquals("right_hand", definition.equipmentAnchors().getFirst().bone());
        assertEquals(MobEquipmentAnchors.Slot.MAINHAND, definition.equipmentAnchors().getFirst().slot());
        assertEquals(new MobEquipmentAnchors.Offset(0, 1, 0), definition.equipmentAnchors().getFirst().translation());
        assertEquals(new MobEquipmentAnchors.Offset(0, 90, 0), definition.equipmentAnchors().getFirst().rotation());
        assertEquals(MobEquipmentAnchors.Slot.OFFHAND, definition.equipmentAnchors().getLast().slot());
    }

    @Test void boundedSchemaRejectsInvalidSlotsBonesVectorsAndDuplicateAnchors() {
        for (String invalid : List.of("null", "true", "3", "{}", "\"mainhand\"", "[]",
                "[3]", "[null]", "[" + MAIN + "," + MAIN + "]", "[" + MAIN + "," + OFF + "," + MAIN + "]",
                "[" + MAIN.replace("mainhand", "head") + "]",
                "[" + MAIN.replace("\"mainhand\"", "1") + "]",
                "[" + MAIN.replace("right_hand", "unknown") + "]",
                "[" + MAIN.replace("\"right_hand\"", "true") + "]",
                "[" + MAIN.replace("\"translation\":[0,1,0],", "") + "]",
                "[" + MAIN.replace("\"slot\":", "\"model\":\"example:fake\",\"slot\":") + "]",
                "[" + MAIN.replace("[0,1,0]", "[0,1]") + "]",
                "[" + MAIN.replace("[0,1,0]", "[0,5,0]") + "]",
                "[" + MAIN.replace("[0,1,0]", "[0,4.00000001,0]") + "]",
                "[" + MAIN.replace("[0,1,0]", "[0,1e99,0]") + "]",
                "[" + MAIN.replace("[0,1,0]", "[0,\"1\",0]") + "]",
                "[" + MAIN.replace("[0,1,0]", "[0,true,0]") + "]",
                "[" + MAIN.replace("[0,90,0]", "[0,361,0]") + "]",
                "[" + MAIN.replace("[0,90,0]", "[0,360.00000001,0]") + "]")) {
            var json = model();
            json.add("equipment_anchors", JsonParser.parseString(invalid));
            assertThrows(IllegalArgumentException.class, () -> MobModels.parse(json), invalid);
        }
        var boundary = model();
        boundary.add("equipment_anchors", JsonParser.parseString("[" + MAIN
                .replace("[0,1,0]", "[-4,4,0]").replace("[0,90,0]", "[-360,360,0]") + "]"));
        assertEquals(1, MobModels.parse(boundary).equipmentAnchors().size());
    }

    @Test void selectedSlotsKeepActualItemsAndPhysicalThirdPersonContext() {
        var anchors = MobModels.parse(withAnchors()).equipmentAnchors();
        var calls = new ArrayList<MobEquipmentAnchors.Slot>();
        for (var mainArm : List.of(HumanoidArm.RIGHT, HumanoidArm.LEFT)) {
            calls.clear();
            var selected = MobEquipmentAnchors.select(anchors, mainArm, slot -> {
                calls.add(slot);
                return slot == MobEquipmentAnchors.Slot.MAINHAND ? "main-slot" : "off-slot";
            }, String::isEmpty);
            assertEquals(List.of(MobEquipmentAnchors.Slot.MAINHAND, MobEquipmentAnchors.Slot.OFFHAND), calls);
            assertEquals(List.of("main-slot", "off-slot"), selected.stream().map(MobEquipmentAnchors.Selection::item).toList());
            assertEquals("right_hand", selected.getFirst().anchor().bone());
            assertEquals("left_hand", selected.getLast().anchor().bone());
            assertEquals(mainArm == HumanoidArm.RIGHT ? ItemDisplayContext.THIRD_PERSON_RIGHT_HAND
                    : ItemDisplayContext.THIRD_PERSON_LEFT_HAND, selected.getFirst().context());
            assertEquals(mainArm == HumanoidArm.RIGHT ? ItemDisplayContext.THIRD_PERSON_LEFT_HAND
                    : ItemDisplayContext.THIRD_PERSON_RIGHT_HAND, selected.getLast().context());
        }
        var offOnly = MobEquipmentAnchors.select(anchors, HumanoidArm.RIGHT,
                slot -> slot == MobEquipmentAnchors.Slot.MAINHAND ? "" : "off-slot", String::isEmpty);
        assertEquals(1, offOnly.size());
        assertEquals(MobEquipmentAnchors.Slot.OFFHAND, offOnly.getFirst().anchor().slot());
        assertEquals(ItemDisplayContext.THIRD_PERSON_LEFT_HAND, offOnly.getFirst().context());
        assertTrue(MobEquipmentAnchors.select(anchors, HumanoidArm.LEFT, slot -> "", String::isEmpty).isEmpty());
        assertTrue(MobEquipmentAnchors.select(anchors, HumanoidArm.LEFT, slot -> (String)null, String::isEmpty).isEmpty());
        assertTrue(MobEquipmentAnchors.select(List.of(), HumanoidArm.RIGHT,
                slot -> fail("undeclared slot must not be read"), String::isEmpty).isEmpty());
    }

    @Test void realAnimatedAncestorPoseAndVisibilityDetermineBothHandMatrices() {
        var definition = MobModels.parse(withAnchors());
        var nativeModel = definition.model();
        for (float age : new float[]{4, 0, 4}) {
            nativeModel.setupAnim(frame(definition, age));
            var main = new PoseStack();
            assertTrue(MobEquipmentAnchors.applyPose(nativeModel, definition.equipmentAnchors().getFirst(), main));
            if (age == 4) {
                // Parent translated 16 pixels, rotated 90° about Y and scaled X by2;
                // child's 16-pixel X pivot follows its full ancestor matrix.
                point(main.last().pose().transformPosition(new Vector3f()), 1, 1, -2);
                point(main.last().pose().transformPosition(new Vector3f(1, 0, 0)), 0, 1, -2);
            } else {
                point(main.last().pose().transformPosition(new Vector3f()), 1, 1, 0);
            }
            var off = new PoseStack();
            assertTrue(MobEquipmentAnchors.applyPose(nativeModel, definition.equipmentAnchors().getLast(), off));
            if (age == 4) point(off.last().pose().transformPosition(new Vector3f()), 2, 0, 0);
            else point(off.last().pose().transformPosition(new Vector3f()), 0, 0, 1);
        }

        var json = withAnchors();
        json.add("hidden", JsonParser.parseString("[\"body\"]"));
        var hidden = MobModels.parse(json);
        hidden.model().setupAnim(frame(hidden, 4));
        for (var anchor : hidden.equipmentAnchors()) {
            var pose = new PoseStack();
            assertFalse(MobEquipmentAnchors.applyPose(hidden.model(), anchor, pose));
            point(pose.last().pose().transformPosition(new Vector3f()), 0, 0, 0);
        }
        json.add("hidden", JsonParser.parseString("[\"left_hand\"]"));
        var hiddenHand = MobModels.parse(json);
        hiddenHand.model().setupAnim(frame(hiddenHand, 4));
        assertTrue(MobEquipmentAnchors.applyPose(hiddenHand.model(), hiddenHand.equipmentAnchors().getFirst(), new PoseStack()));
        assertFalse(MobEquipmentAnchors.applyPose(hiddenHand.model(), hiddenHand.equipmentAnchors().getLast(), new PoseStack()));
    }

    @Test void captureIdentityUsesExactFrameEntityWorldAndConnectionAndResetsBeforeExtracting() {
        var definition = MobModels.parse(withAnchors());
        var first = frame(definition, 4);
        var equalLooking = frame(definition, 4);
        var entity = new Object();
        var level = new Object();
        var connection = new Object();
        var capture = new MobEquipmentAnchors.Identity(first, entity, level, connection);
        assertTrue(capture.matches(first, entity, level, connection));
        assertFalse(capture.matches(equalLooking, entity, level, connection));
        assertFalse(capture.matches(first, new Object(), level, connection));
        assertFalse(capture.matches(first, entity, new Object(), connection));
        assertFalse(capture.matches(first, entity, level, new Object()));
        assertFalse(capture.matches(first, entity, null, null));

        var state = new AtomicReference<>("previous");
        MobEquipmentAnchors.replace(state::set, () -> {
            assertNull(state.get());
            return "fresh";
        });
        assertEquals("fresh", state.get());
        MobEquipmentAnchors.replace(state::set, () -> null);
        assertNull(state.get());
        state.set("previous");
        assertThrows(IllegalStateException.class, () -> MobEquipmentAnchors.replace(state::set, () -> {
            assertNull(state.get());
            throw new IllegalStateException("unavailable");
        }));
        assertNull(state.get());
    }
}
