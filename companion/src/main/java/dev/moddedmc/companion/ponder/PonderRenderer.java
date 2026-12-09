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

/** Draws a Ponder scene's blocks, kinetic overlays and outlines into the GUI. */
final class PonderRenderer extends PictureInPictureRenderer<PonderRenderer.State> {
    /** One block in the frame: its palette entry, eased position and kinetic angle. */
    record Part(PonderScene.Palette palette, Vector3f position, float angle,
                @Nullable Quaternionf rotation, @Nullable Vector3f pivot) {}

    record Box(AABB box, int color) {}

    /** An item lying on a block, such as a depot's. */
    record Held(Vector3f position, ItemStack item) {}

    record Frame(List<Part> parts, List<Box> outlines, List<Held> items, List<PonderPlayback.Wire> wires,
                 float pitch, float yaw, Vector3f center) {}

    record State(Frame frame, int x0, int y0, int x1, int y1, float scale,
                 @Nullable ScreenRectangle scissorArea, @Nullable ScreenRectangle bounds)
            implements PictureInPictureRenderState {
        State(Frame frame, int x0, int y0, int x1, int y1, float scale, @Nullable ScreenRectangle scissorArea) {
            this(frame, x0, y0, x1, y1, scale, scissorArea,
                    PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea));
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
        for (PonderPlayback.Wire wire : frame.wires()) {
            var stack = PonderPlayback.stack(wire.model().toString());
            int count = Mth.clamp((int) Math.ceil(wire.distance() * 2), 2, 64);
            for (int i = 0; i < count; i++) {
                Vector3f a = sag(wire, i / (float) count), b = sag(wire, (i + 1) / (float) count);
                Vector3f delta = new Vector3f(b).sub(a);
                float length = delta.length();
                if (length < 1e-6f) continue;
                pose.pushPose();
                pose.translate((a.x + b.x) / 2, (a.y + b.y) / 2, (a.z + b.z) / 2);
                pose.rotate(new Quaternionf().rotationTo(0, 0, 1, delta.x, delta.y, delta.z));
                pose.scale(length * 2, length * 2, length * 2);
                submitItem(minecraft, pose, collector, stack, ItemDisplayContext.NONE, light);
                pose.popPose();
            }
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

    /** Release `wireVert`: a parabolic rise between the ends and a sine hang scaled by length. */
    private static Vector3f sag(PonderPlayback.Wire wire, float t) {
        Vector3f a = wire.from(), b = wire.to();
        float x = b.x - a.x, y = b.y - a.y, z = b.z - a.z;
        float vertical = y > 0 ? y * t * t : y - y * (1 - t) * (1 - t);
        return new Vector3f(a.x + x * t,
                a.y + vertical - Mth.sin(Mth.PI * t) * 0.5f * wire.distance() / 16, a.z + z * t);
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
