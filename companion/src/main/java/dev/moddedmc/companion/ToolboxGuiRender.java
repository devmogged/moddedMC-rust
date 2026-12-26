package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import dev.moddedmc.companion.rig.GuiRigState;
import dev.moddedmc.companion.rig.RigFrame;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.util.LightCoordsUtil;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/** One real GUI entity submission of the four released static baked box parts. */
final class ToolboxGuiRender {
    static Matrix4f lidTransform(float lid) {
        return new Matrix4f().translate(0, -6 / 16f, 12 / 16f)
                .rotateX((float)Math.toRadians(-105 * lid))
                .translate(0, 6 / 16f, -12 / 16f);
    }

    static Matrix4f drawerTransform(float drawers, int offset) {
        return new Matrix4f().translate(0, -offset / 8f, drawers * -.175f * (2 - offset));
    }

    static void extract(Minecraft mc, GuiGraphicsExtractor graphics, int left, int top,
                        ToolboxScreenPresentation.Preview view, float partial) {
        var base = ToolboxGuiModels.base(mc, view.color());
        var lid = ToolboxGuiModels.lid(mc, view.color());
        var drawer = ToolboxGuiModels.drawer(mc);
        if (base == null || lid == null || drawer == null) return;
        // Released extra area is [218,116]..[290,184], with the model's
        // origin at [268,183] and scale 50. Current PIP first translates
        // to texture center and scales (s,s,-s), then applies this local
        // translation and identity rotation. X/Y therefore retain the
        // exact original screen-relative origin independent of GUI scale.
        int x = left + 218, y = top + 116;
        var translation = new Vector3f(14 / 50f, 33 / 50f, 0);
        var frame = new Frame(view.color(), base, lid, drawer, view.pose.lid(partial),
                view.pose.drawers(partial), view.receipt);
        graphics.enableScissor(x, y, x + 72, y + 68);
        try {
            graphics.entity(new GuiRigState(frame), 50, translation, new Quaternionf(), new Quaternionf(),
                    x, y, x + 72, y + 68);
        } finally { graphics.disableScissor(); }
    }

    private record Frame(String color, ToolboxGuiModels.Part base, ToolboxGuiModels.Part lid,
                         ToolboxGuiModels.Part drawer, float lidValue, float drawersValue,
                         ToolboxScreenPresentation.Receipt receipt) implements RigFrame.Animated {
        @Override public void submit(PoseStack pose, SubmitNodeCollector collector, CameraRenderState camera) {
            var parts = new ArrayList<Map<String, Object>>(4);
            pose.pushPose();
            try {
                pose.rotate(Axis.XP.rotationDegrees(-22));
                pose.rotate(Axis.YP.rotationDegrees(-202));
                part(pose, collector, base, parts);
                pose.pushPose();
                try {
                    pose.mulPose(lidTransform(lidValue));
                    part(pose, collector, lid, parts);
                } finally { pose.popPose(); }
                for (int offset = 0; offset < 2; offset++) {
                    pose.pushPose();
                    try {
                        pose.mulPose(drawerTransform(drawersValue, offset));
                        part(pose, collector, drawer, parts);
                    } finally { pose.popPose(); }
                }
            } finally { pose.popPose(); }
            receipt.modelSubmitted(color, lidValue, drawersValue, List.copyOf(parts));
        }
    }

    private static void part(PoseStack pose, SubmitNodeCollector collector, ToolboxGuiModels.Part part,
                             List<Map<String, Object>> actual) {
        pose.pushPose();
        try {
            // The released GuiGameElement flips Y after its parent hinge/drawer transform.
            pose.scale(1, -1, 1);
            float[] matrix = new float[16];
            pose.last().pose().get(matrix);
            // Current ItemTransform.apply(NO_TRANSFORM) explicitly translates
            // (-.5,-.5,-.5). These exact static parts have no display/local
            // transform. Restore the released block-origin coordinates.
            pose.translate(.5f, .5f, .5f);
            float[] itemMatrix = new float[16];
            pose.last().pose().get(itemMatrix);
            part.state().submit(pose, collector, LightCoordsUtil.FULL_BRIGHT, OverlayTexture.NO_OVERLAY, 0);
            actual.add(Map.of("model", part.id().toString(), "sprites", part.sprites(),
                    "quads", part.quads(), "bounds", part.bounds(), "matrix", matrix,
                    "item_submit_matrix", itemMatrix));
        } finally { pose.popPose(); }
    }
}
