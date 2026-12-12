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
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.gui.pip.PictureInPictureRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.resources.Identifier;
import net.minecraft.core.component.DataComponents;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.util.Mth;
import net.minecraft.util.RandomSource;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomModelData;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.shapes.Shapes;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.jspecify.annotations.Nullable;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Draws a Ponder scene's blocks, kinetic overlays and outlines into the GUI. */
final class PonderRenderer extends PictureInPictureRenderer<PonderRenderer.State> {
    /** One block in the frame: its palette entry, eased position and kinetic angle. */
    record Part(List<Integer> block, PonderScene.Palette palette, Vector3f position, float angle,
                @Nullable Quaternionf rotation, @Nullable Vector3f pivot) {
        Map<String, Object> observation() {
            var q = rotation == null ? new Quaternionf() : rotation;
            var center = new Vector3f(position).add(.5f, .5f, .5f);
            if (rotation != null && pivot != null) center.sub(pivot).rotate(rotation).add(pivot);
            return Map.of("block", block, "center", List.of(center.x, center.y, center.z),
                    "rotation", List.of(q.x, q.y, q.z, q.w), "overlay_angle", angle);
        }
    }

    record Box(AABB box, int color) {}

    record Cuboid(List<Integer> block, Vector3f center, Vector3f size, @Nullable Quaternionf rotation,
                  int color, float value) {
        Map<String, Object> observation() {
            return Map.of("kind", "cuboid", "block", block,
                    "center", List.of(center.x, center.y, center.z),
                    "size", List.of(size.x, size.y, size.z),
                    "argb", Integer.toUnsignedLong(color), "value", value);
        }
    }

    private static final int[] CUBOID_FACES = {
            0, 2, 3, 1, 4, 5, 7, 6, 0, 1, 5, 4,
            2, 6, 7, 3, 0, 4, 6, 2, 1, 3, 7, 5,
    };

    /** An item lying on a block, such as a depot's. */
    record Held(Vector3f position, ItemStack item) {}

    /** Release stock-link bulb and upward animated WiFi sprite, in section coordinates. */
    record LinkVisual(PonderActors.Cell cell, Vector3f bulb, Quaternionf rotation,
                      Vector3f sprite, int frame, float glow) {}

    record Animated(List<Integer> block, PonderPartAnimation.Pose part, Vector3f position, Quaternionf rotation,
                    @Nullable Part base, ItemDisplayContext context, boolean halfTurn) {
        Animated(List<Integer> block, PonderPartAnimation.Pose part, Vector3f position, Quaternionf rotation, Part base) {
            this(block, part, position, rotation, base, ItemDisplayContext.NONE, true);
        }
    }

    /** The resolved item and pose actually submitted to the collector. */
    record RenderedAnimated(Animated draw, ItemStackRenderState item) {
        Map<String, Object> observation() {
            var p = draw.part();
            var material = item.pickParticleMaterial(RandomSource.create(0));
            var bounds = item.getModelBoundingBox();
            Map<String, Object> result = new LinkedHashMap<>();
            result.put("block", draw.block());
            result.put("name", p.name());
            result.put("model", p.model().toString());
            result.put("position", xyz(draw.position()));
            result.put("offset", xyz(p.offset()));
            result.put("rotation", xyzw(draw.rotation()));
            result.put("local_rotation", xyzw(p.rotation()));
            result.put("overlay_angle", draw.base() == null || draw.base().palette().overlay() == null ? 0 : draw.base().angle());
            result.put("context", draw.context().toString());
            result.put("scale", p.scale());
            result.put("progress", p.progress());
            result.put("extension", p.extension());
            result.put("active", p.active());
            result.put("tint", p.tint());
            result.put("sprite", material == null ? "" : material.sprite().contents().name().toString());
            result.put("bounds", List.of(bounds.minX, bounds.minY, bounds.minZ, bounds.maxX, bounds.maxY, bounds.maxZ));
            result.put("empty", item.isEmpty());
            return result;
        }

        private static List<Float> xyz(Vector3f v) { return List.of(v.x, v.y, v.z); }
        private static List<Float> xyzw(Quaternionf q) { return List.of(q.x, q.y, q.z, q.w); }
    }

    record Frame(String scene, float time, float animationTime, List<Part> parts, List<Animated> animated,
                 List<Box> outlines, List<Held> items, List<PonderWire.Draw> wires, List<LinkVisual> links,
                 List<Cuboid> cuboids, List<PonderFilterSlot.Highlight> filterHighlights,
                 PonderSceneEffects.Frame effects, float pitch, float yaw, Vector3f center) {}

    // Keep mutable observation data out of the render state's structural hash.
    static final class Submission {
        final List<RenderedAnimated> parts = new ArrayList<>();
        final List<Map<String,Object>> effects = new ArrayList<>();
    }

    record State(Frame frame, int x0, int y0, int x1, int y1, float scale,
                 @Nullable ScreenRectangle scissorArea, @Nullable ScreenRectangle bounds, Submission submitted)
            implements PictureInPictureRenderState {
        State(Frame frame, int x0, int y0, int x1, int y1, float scale, @Nullable ScreenRectangle scissorArea) {
            this(frame, x0, y0, x1, y1, scale, scissorArea,
                    PictureInPictureRenderState.getBounds(x0, y0, x1, y1, scissorArea), new Submission());
        }

        /** Optional test adapter reads this after the actual picture-in-picture submission. */
        public Map<String, Object> wireObservation() {
            return Map.of("scene", frame.scene(), "tick", frame.time(),
                    "links", frame.wires().stream().map(PonderWire.Draw::observation).toList());
        }

        public Map<String, Object> partObservation() {
            return Map.of("scene", frame.scene(), "tick", frame.time(), "animation_time", frame.animationTime(),
                    "blocks", frame.parts().stream().map(Part::observation).toList(),
                    "parts", submitted.parts.stream().map(RenderedAnimated::observation).toList(),
                    "effects", List.copyOf(submitted.effects));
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
        state.submitted().parts.clear();
        if (minecraft.level != null) for (Animated draw : frame.animated()) {
            var part = draw.part();
            var stack = PonderPlayback.stack(part.model().toString());
            if (part.tint() != null) stack.set(DataComponents.CUSTOM_MODEL_DATA,
                    new CustomModelData(List.of(), List.of(), List.of(), List.of(part.tint())));
            var item = new ItemStackRenderState();
            minecraft.getItemModelResolver().updateForTopItem(item, stack, draw.context(), minecraft.level, null, 0);
            pose.pushPose();
            pose.translate(draw.position().x, draw.position().y, draw.position().z);
            pose.rotate(draw.rotation());
            if (draw.halfTurn()) pose.rotate(new Quaternionf().rotateY(Mth.PI));
            pose.scale(part.scale(), part.scale(), part.scale());
            item.submit(pose, collector, light, OverlayTexture.NO_OVERLAY, 0);
            pose.popPose();
            state.submitted().parts.add(new RenderedAnimated(draw, item));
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
        state.submitted().effects.clear();
        frame.effects().submit(pose, collector, state.submitted().effects);
        for (Cuboid cuboid : frame.cuboids()) {
            pose.pushPose();
            pose.translate(cuboid.center().x, cuboid.center().y, cuboid.center().z);
            if (cuboid.rotation() != null) pose.rotate(cuboid.rotation());
            pose.scale(cuboid.size().x, cuboid.size().y, cuboid.size().z);
            submitCuboid(pose, collector, RenderTypes.lightning(), cuboid.color());
            pose.popPose();
            state.submitted().effects.add(cuboid.observation());
        }
        for (var highlight : frame.filterHighlights()) {
            submitFilterOutline(pose, collector, highlight);
            state.submitted().effects.add(highlight.observation());
        }
        for (var link : frame.links()) {
            var texture=Identifier.parse("create:textures/block/link_details.png");
            var sprite=Identifier.parse("create:textures/particle/wifi_"+link.frame()+".png");
            boolean hasBulb=minecraft.getResourceManager().getResource(texture).isPresent();
            boolean hasSprite=minecraft.getResourceManager().getResource(sprite).isPresent();
            float glow=link.glow();
            int brightness=PonderActors.LinkPulse.color(glow);
            if (hasBulb && glow>=.125f) {
                pose.pushPose();
                pose.translate(link.bulb().x,link.bulb().y,link.bulb().z);
                pose.rotate(link.rotation());
                submitQuads(pose,collector,RenderTypes.entityTranslucent(texture),bulb(false),255,light);
                if (brightness>0) submitQuads(pose,collector,RenderTypes.eyes(texture),bulb(true),brightness,light);
                pose.popPose();
            }
            if (hasSprite) {
                pose.pushPose();
                pose.translate(link.sprite().x,link.sprite().y,link.sprite().z);
                pose.rotate(new Quaternionf().rotateY(-frame.yaw()*Mth.DEG_TO_RAD));
                var q=quad(new Vector3f(-.5f,-.5f,0),new Vector3f(.5f,-.5f,0),
                        new Vector3f(.5f,.5f,0),new Vector3f(-.5f,.5f,0),0,0,16,16);
                submitQuads(pose,collector,RenderTypes.entityTranslucent(sprite,false),List.of(q),255,light);
                pose.popPose();
            }
            state.submitted().effects.add(Map.of("block",List.of(link.cell().x(),link.cell().y(),link.cell().z()),
                    "sprite",sprite.toString(),"sprite_present",hasSprite,"bulb_present",hasBulb,
                    "glow",glow,"color",brightness,"bulb_visible",hasBulb&&glow>=.125f));
        }
        for (Box outline : frame.outlines()) {
            AABB b = outline.box();
            collector.submitShapeOutline(pose, Shapes.box(b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ),
                    RenderTypes.lines(), 0xFF000000 | outline.color(), 2.5f, false);
        }
    }

    private static void submitCuboid(PoseStack pose, SubmitNodeCollector collector, RenderType type, int color) {
        collector.submitCustomGeometry(pose, type, (matrix, out) -> {
            for (int corner : CUBOID_FACES) {
                out.addVertex(matrix, (corner & 1) - 0.5f, ((corner >> 1) & 1) - 0.5f,
                        (corner >> 2) - 0.5f).setColor(color);
            }
        });
    }

    private static void submitFilterOutline(PoseStack pose, SubmitNodeCollector collector, PonderFilterSlot.Highlight highlight) {
        var extent = highlight.extent();
        float width = highlight.lineWidth();
        for (int axis = 0; axis < 3; axis++) {
            int u = (axis + 1) % 3;
            int v = (axis + 2) % 3;
            var size = new Vector3f(width).setComponent(axis, 2 * extent.get(axis) + width);
            for (int corner = 0; corner < 4; corner++) {
                var center = new Vector3f(highlight.center());
                center.setComponent(u, center.get(u) + ((corner & 1) == 0 ? -extent.get(u) : extent.get(u)));
                center.setComponent(v, center.get(v) + ((corner & 2) == 0 ? -extent.get(v) : extent.get(v)));
                pose.pushPose();
                pose.translate(center.x, center.y, center.z);
                pose.scale(size.x, size.y, size.z);
                submitCuboid(pose, collector, RenderTypes.debugQuads(), highlight.color());
                pose.popPose();
            }
        }
    }

    // The released display_link/tube and glow are cuboids around raw model origin zero.
    // The source uses one full-bright translucent layer plus the additive glow layer.
    private static List<PonderWire.Quad> bulb(boolean glow) {
        float r=(glow?3f:2.5f)/16, low=(glow?-.5f:0)/16, high=(glow?5.5f:5f)/16;
        var a=new Vector3f(-r,low,-r); var b=new Vector3f(r,low,-r);
        var c=new Vector3f(r,low,r); var d=new Vector3f(-r,low,r);
        var e=new Vector3f(-r,high,-r); var f=new Vector3f(r,high,-r);
        var g=new Vector3f(r,high,r); var h=new Vector3f(-r,high,r);
        return List.of(quad(b,a,e,f,16,2.5f,13.5f,5),quad(c,b,f,g,16,2.5f,13.5f,5),
                quad(d,c,g,h,13.5f,2.5f,16,5),quad(a,d,h,e,13.5f,2.5f,16,5),
                quad(h,g,f,e,13.5f,0,16,2.5f),quad(a,b,c,d,13.5f,5,16,7.5f));
    }

    private static PonderWire.Quad quad(Vector3f a,Vector3f b,Vector3f c,Vector3f d,float u0,float v0,float u1,float v1) {
        var normal=new Vector3f(b).sub(a).cross(new Vector3f(c).sub(a)).normalize();
        return new PonderWire.Quad(List.of(new PonderWire.Vertex(a,u0/16,v1/16),
                new PonderWire.Vertex(b,u1/16,v1/16),new PonderWire.Vertex(c,u1/16,v0/16),
                new PonderWire.Vertex(d,u0/16,v0/16)),normal);
    }

    private static void submitQuads(PoseStack pose,SubmitNodeCollector collector,
                                    RenderType type,
                                    List<PonderWire.Quad> quads,int color,int light) {
        collector.submitCustomGeometry(pose,type,(matrix,out)->{
            for (var quad:quads) for (var vertex:quad.vertices()) {
                var point=vertex.position();
                out.addVertex(matrix,point.x,point.y,point.z).setColor(color,color,color,255)
                        .setUv(vertex.u(),vertex.v()).setOverlay(OverlayTexture.NO_OVERLAY).setLight(light)
                        .setNormal(matrix,quad.normal().x,quad.normal().y,quad.normal().z);
            }
        });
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
