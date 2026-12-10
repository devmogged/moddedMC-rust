package dev.moddedmc.companion.ponder;

import com.mojang.blaze3d.platform.Lighting;
import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.navigation.ScreenRectangle;
import net.minecraft.client.gui.render.pip.PictureInPictureRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.block.BlockModelRenderState;
import net.minecraft.client.renderer.block.BlockModelResolver;
import net.minecraft.client.renderer.block.model.BlockDisplayContext;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.gui.pip.PictureInPictureRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.shapes.Shapes;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.jspecify.annotations.Nullable;

import java.util.List;
import java.util.Map;

/** Draws a Ponder scene's blocks, kinetic overlays and outlines into the GUI. */
final class PonderRenderer extends PictureInPictureRenderer<PonderRenderer.State> {
    /** One block in the frame: its palette entry, eased position and kinetic angle. */
    record Part(PonderScene.Palette palette, Vector3f position, float angle,
                @Nullable Quaternionf rotation, @Nullable Vector3f pivot) {}

    record Box(AABB box, int color) {}

    /** An item lying on a block, such as a depot's. */
    record Held(Vector3f position, ItemStack item) {}

    record Frame(String scene, float time, List<Part> parts, List<Box> outlines, List<Held> items, List<PonderWire.Draw> wires,
                 float pitch, float yaw, Vector3f center) {}

    record State(Frame frame, int x0, int y0, int x1, int y1, float scale,
                 @Nullable ScreenRectangle scissorArea, @Nullable ScreenRectangle bounds)
            implements PictureInPictureRenderState {
        State(Frame frame, int x0, int y0, int x1, int y1, float scale, @Nullable ScreenRectangle scissorArea) {
            this(frame, x0, y0, x1, y1, scale, scissorArea,
                    PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea));
        }

        /** Optional test adapter reads this after the actual picture-in-picture submission. */
        public Map<String, Object> wireObservation() {
            return Map.of("scene", frame.scene(), "tick", frame.time(),
                    "links", frame.wires().stream().map(PonderWire.Draw::observation).toList());
        }
    }

    /** Built on first use: the renderer is created with the game renderer, before models exist. */
    private @Nullable BlockModelResolver blocks;
    private final BlockDisplayContext context = BlockDisplayContext.create();

    @Override
    public Class<State> getRenderStateClass() {
        return State.class;
    }

    @Override
    protected void renderToTexture(State state, PoseStack pose, SubmitNodeCollector collector) {
        Minecraft minecraft = Minecraft.getInstance();
        minecraft.gameRenderer.lighting().setupFor(Lighting.Entry.ENTITY_IN_UI);
        if (blocks == null) blocks = new BlockModelResolver(minecraft.getModelManager());
        Frame frame = state.frame();
        transform(pose, frame);
        int light = LightCoordsUtil.FULL_BRIGHT;
        for (Part part : frame.parts()) {
            pose.pushPose();
            if (part.rotation() != null && part.pivot() != null) {
                pose.rotateAround(part.rotation(), part.pivot().x, part.pivot().y, part.pivot().z);
            }
            pose.translate(part.position().x, part.position().y, part.position().z);
            var model = new BlockModelRenderState();
            blocks.update(model, part.palette().state(), context);
            model.submit(pose, collector, light, OverlayTexture.NO_OVERLAY, 0);
            pose.translate(0.5f, 0.5f, 0.5f);
            PonderScene.Model body = part.palette().body();
            if (body != null) submitPart(minecraft, pose, collector, body, null, light);
            PonderScene.Model overlay = part.palette().overlay();
            if (overlay != null) {
                submitPart(minecraft, pose, collector, overlay, spin(part.palette().axis(), part.angle()), light);
            }
            pose.popPose();
        }
        for (Held held : frame.items()) {
            pose.pushPose();
            pose.translate(held.position().x, held.position().y + 1 / 32f, held.position().z);
            pose.rotate(new Quaternionf().rotateX(Mth.HALF_PI));
            pose.scale(0.5f, 0.5f, 0.5f);
            submitItem(minecraft, pose, collector, held.item(), ItemDisplayContext.FIXED, light);
            pose.popPose();
        }
        for (PonderWire.Draw wire : frame.wires()) {
            collector.submitCustomGeometry(pose, RenderTypes.entityTranslucent(wire.mesh().texture()), (matrix, out) -> {
                for (var quad : wire.quads()) {
                    for (var vertex : quad.vertices()) {
                        var point = vertex.position();
                        out.addVertex(matrix, point.x, point.y, point.z).setColor(255, 255, 255, 255)
                                .setUv(vertex.u(), vertex.v()).setOverlay(OverlayTexture.NO_OVERLAY).setLight(light)
                                .setNormal(matrix, quad.normal().x, quad.normal().y, quad.normal().z);
                    }
                }
            });
        }
        for (Box outline : frame.outlines()) {
            AABB b = outline.box();
            collector.submitShapeOutline(pose, Shapes.box(b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ),
                    RenderTypes.lines(), 0xFF000000 | outline.color(), 2.5f, false);
        }
    }

    /** One display part as an item display draws it: spin, then blockstate orientation, then the renderer's half turn. */
    private static void submitPart(Minecraft minecraft, PoseStack pose, SubmitNodeCollector collector,
                                   PonderScene.Model model, @Nullable Quaternionf spin, int light) {
        pose.pushPose();
        if (spin != null) pose.rotate(spin);
        pose.rotate(model.orientation());
        pose.rotate(new Quaternionf().rotateY(Mth.PI));
        submitItem(minecraft, pose, collector, PonderPlayback.stack(model.id().toString()),
                model.fixed() ? ItemDisplayContext.FIXED : ItemDisplayContext.NONE, light);
        pose.popPose();
    }

    private static void submitItem(Minecraft minecraft, PoseStack pose, SubmitNodeCollector collector,
                                   ItemStack stack, ItemDisplayContext context, int light) {
        if (minecraft.level == null) return;
        var item = new ItemStackRenderState();
        minecraft.getItemModelResolver().updateForTopItem(item, stack, context, minecraft.level, null, 0);
        item.submit(pose, collector, light, OverlayTexture.NO_OVERLAY, 0);
    }

    /**
     * The scene transform shared with the screen's 2D projection: GUI y grows downward. The
     * picture-in-picture pass negates depth, so a negative X turn tilts the top toward the viewer.
     */
    static void transform(PoseStack pose, Frame frame) {
        pose.rotate(new Quaternionf().rotateZ(Mth.PI));
        pose.rotate(new Quaternionf().rotateX(-frame.pitch() * Mth.DEG_TO_RAD));
        pose.rotate(new Quaternionf().rotateY(frame.yaw() * Mth.DEG_TO_RAD));
        pose.translate(-frame.center().x, -frame.center().y, -frame.center().z);
    }

    private static Quaternionf spin(char axis, float angle) {
        return switch (axis) {
            case 'x' -> new Quaternionf().rotateX(angle);
            case 'z' -> new Quaternionf().rotateZ(angle);
            default -> new Quaternionf().rotateY(angle);
        };
    }

    @Override
    protected float getTranslateY(int height, int guiScale) {
        return height / 2.0F;
    }

    @Override
    protected String getTextureLabel() {
        return "ponder";
    }
}
