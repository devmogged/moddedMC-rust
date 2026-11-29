package dev.moddedmc.companion;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import dev.moddedmc.companion.mixin.RenderSetupAccessor;
import dev.moddedmc.companion.mixin.RenderTypeAccessor;
import dev.moddedmc.companion.mixin.TextureBindingAccessor;
import java.util.List;
import net.minecraft.client.gui.Font;
import net.minecraft.client.model.Model;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.block.MovingBlockRenderState;
import net.minecraft.client.renderer.block.dispatch.BlockStateModelPart;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.feature.ModelFeatureRenderer;
import net.minecraft.client.renderer.gizmos.DrawableGizmoPrimitives;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.state.level.QuadParticleRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.renderer.texture.UvMapping;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.geometry.ItemQuads;
import net.minecraft.network.chat.Component;
import net.minecraft.util.FormattedCharSequence;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.joml.Quaternionf;

/** Reuses the player's actual renderer and layers, but submits only tinted ghost geometry. */
public final class AfterimageCollector implements SubmitNodeCollector {
    private final OrderedSubmitNodeCollector target;
    private final int tint;

    public AfterimageCollector(OrderedSubmitNodeCollector target, int tint) {
        this.target = target;
        this.tint = tint;
    }

    @Override public OrderedSubmitNodeCollector order(int order) {
        return target instanceof SubmitNodeCollector root
                ? new AfterimageCollector(root.order(order), tint) : this;
    }

    private static RenderType translucent(RenderType type) {
        var setup = ((RenderTypeAccessor) type).moddedmc$setup();
        var binding = ((RenderSetupAccessor) (Object) setup).moddedmc$textures().get("Sampler0");
        return binding instanceof TextureBindingAccessor texture
                ? RenderTypes.entityTranslucent(texture.moddedmc$location(), false) : null;
    }

    @Override public <S> void submitModel(Model<? super S> model, S state, PoseStack pose,
            RenderType type, int light, int overlay, int color, UvMapping uv, int outline) {
        var ghost = translucent(type);
        if (ghost != null) target.submitModel(model, state, pose, ghost, light,
                OverlayTexture.NO_OVERLAY, tint, uv, EntityRenderState.NO_OUTLINE);
    }

    @Override public void submitItem(PoseStack pose, ItemDisplayContext context, int light, int overlay,
            int outline, int[] colors, ItemQuads quads, ItemStackRenderState.FoilType foil) {
        var tinted = quads.all().stream().map(AfterimageCollector::translucentQuad).toList();
        if (!tinted.isEmpty()) target.submitItem(pose, context, light, OverlayTexture.NO_OVERLAY,
                EntityRenderState.NO_OUTLINE, new int[]{tint}, new ItemQuads(tinted, List.of(), tinted),
                ItemStackRenderState.FoilType.NONE);
    }

    private static BakedQuad translucentQuad(BakedQuad q) {
        var m = q.materialInfo();
        var type = RenderTypes.itemTranslucent(m.sprite().atlasLocation());
        var material = new BakedQuad.MaterialInfo(m.sprite(), ChunkSectionLayer.TRANSLUCENT,
                type, type, type, 0, m.shadeDirectionOverride(), m.lightEmission());
        return new BakedQuad(q.position0(), q.position1(), q.position2(), q.position3(),
                q.packedUV0(), q.packedUV1(), q.packedUV2(), q.packedUV3(), q.direction(), material);
    }

    @Override public void submitCustomGeometry(PoseStack pose, RenderType type, CustomGeometryRenderer renderer) {
        var ghost = translucent(type);
        if (ghost != null) target.submitCustomGeometry(pose, ghost,
                (matrix, vertices) -> renderer.render(matrix, new GhostVertices(vertices, tint)));
    }

    private record GhostVertices(VertexConsumer target, int tint) implements VertexConsumer {
        @Override public VertexConsumer addVertex(float x,float y,float z) { target.addVertex(x,y,z); return this; }
        @Override public VertexConsumer setColor(int r,int g,int b,int a) { target.setColor(tint); return this; }
        @Override public VertexConsumer setColor(int color) { target.setColor(tint); return this; }
        @Override public VertexConsumer setUv(float u,float v) { target.setUv(u,v); return this; }
        @Override public VertexConsumer setUv1(int u,int v) { target.setUv1(u,v); return this; }
        @Override public VertexConsumer setUv2(int u,int v) { target.setUv2(u,v); return this; }
        @Override public VertexConsumer setUv3(float u,float v) { target.setUv3(u,v); return this; }
        @Override public VertexConsumer setNormal(float x,float y,float z) { target.setNormal(x,y,z); return this; }
        @Override public VertexConsumer setLineWidth(float width) { target.setLineWidth(width); return this; }
    }

    // Non-geometry submissions belong to the actual player, never to the echo.
    @Override public void submitShadow(PoseStack p,float r,List<EntityRenderState.ShadowPiece> s) {}
    @Override public void submitNameTag(PoseStack p,Vec3 v,int y,Component c,boolean b,int l,CameraRenderState s) {}
    @Override public void submitText(PoseStack p,float x,float y,FormattedCharSequence c,boolean b,Font.DisplayMode m,int l,int a,int z,int d) {}
    @Override public void submitTextBackground(PoseStack p,float x,float y,float w,float h,int c,Font.DisplayMode m,int l) {}
    @Override public void submitFlame(PoseStack p,EntityRenderState s,Quaternionf q) {}
    @Override public void submitLeash(PoseStack p,EntityRenderState.LeashState s) {}
    @Override public <S> void submitCrumblingOverlay(Model<? super S> m,S s,PoseStack p,RenderType t,int l,int o,int c,ModelFeatureRenderer.CrumblingOverlay d) {}
    @Override public void submitMovingBlock(PoseStack p,MovingBlockRenderState s,int l) {}
    @Override public void submitBlockModel(PoseStack p,RenderType t,List<BlockStateModelPart> m,int[] c,int l,int o,int a) {}
    @Override public void submitBreakingBlockModel(PoseStack p,List<BlockStateModelPart> m,int i,boolean b) {}
    @Override public void submitShapeOutline(PoseStack p,VoxelShape s,RenderType t,int c,float w,boolean b) {}
    @Override public void submitQuadParticleGroup(QuadParticleRenderState s) {}
    @Override public void submitGizmoPrimitives(DrawableGizmoPrimitives.Group g,CameraRenderState s,boolean b) {}
}
