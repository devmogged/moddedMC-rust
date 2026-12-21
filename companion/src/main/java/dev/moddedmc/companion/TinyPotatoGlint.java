package dev.moddedmc.companion;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.renderpearl.api.textures.FilterMode;
import dev.moddedmc.companion.mixin.RenderSetupAccessor;
import dev.moddedmc.companion.mixin.RenderTypeAccessor;
import dev.moddedmc.companion.mixin.TextureBindingAccessor;
import java.util.HashMap;
import java.util.Map;
import java.util.WeakHashMap;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.pipeline.variant.ItemRenderPipelineVariant;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.TextureTransform;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.geometry.ItemQuads;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;

/** Reuses vanilla item glint pipelines, with the release's per-rune sampler. */
public final class TinyPotatoGlint {
    private record MaterialKey(RenderType original, Identifier texture) {}
    private static final Map<MaterialKey, RenderType> MATERIALS = new HashMap<>();
    private static final Map<ItemQuads, Map<Identifier, ItemQuads>> MODELS = new WeakHashMap<>();

    private TinyPotatoGlint() {}

    public static ItemQuads quads(ItemStack stack, ItemQuads original) {
        var color = TinyPotatoArt.runeColor(stack);
        if (color == null || original.isEmpty()) return original;
        var texture = Identifier.fromNamespaceAndPath("quark", "textures/glint/enchanted_item_glint_" + color + ".png");
        if (Minecraft.getInstance().getResourceManager().getResource(texture).isEmpty()) return original;
        synchronized (MODELS) {
            return MODELS.computeIfAbsent(original, ignored -> new HashMap<>())
                    .computeIfAbsent(texture, id -> ItemQuads.split(original.all().stream().map(q -> recolor(q, id)).toList()));
        }
    }

    private static BakedQuad recolor(BakedQuad quad, Identifier texture) {
        var info = quad.materialInfo();
        var normal = material(info.itemGlintRenderType(), texture);
        var special = material(info.itemGlintSpecialRenderType(), texture);
        if (normal == info.itemGlintRenderType() && special == info.itemGlintSpecialRenderType()) return quad;
        var colored = new BakedQuad.MaterialInfo(info.sprite(), info.layer(), info.itemRenderType(),
                normal, special, info.tintIndex(), info.shadeDirectionOverride(), info.lightEmission());
        return new BakedQuad(quad.position0(), quad.position1(), quad.position2(), quad.position3(),
                quad.packedUV0(), quad.packedUV1(), quad.packedUV2(), quad.packedUV3(), quad.direction(), colored);
    }

    private static boolean uses(RenderPipeline pipeline, ItemRenderPipelineVariant variant) {
        return pipeline == RenderPipelines.item(new RenderPipelines.ItemParameters(variant, null));
    }

    private static RenderType material(RenderType original, Identifier texture) {
        if (original == null) return null;
        return MATERIALS.computeIfAbsent(new MaterialKey(original, texture), key -> {
            var setup = (RenderSetupAccessor) (Object) ((RenderTypeAccessor) original).moddedmc$setup();
            var pipelines = setup.moddedmc$pipelineProvider();
            var pipeline = pipelines.apply(null);
            boolean translucent = uses(pipeline, ItemRenderPipelineVariant.TRANSLUCENT_GLINT)
                    || uses(pipeline, ItemRenderPipelineVariant.TRANSLUCENT_GLINT_SPECIAL);
            if (!translucent && !uses(pipeline, ItemRenderPipelineVariant.CUTOUT_GLINT)
                    && !uses(pipeline, ItemRenderPipelineVariant.CUTOUT_GLINT_SPECIAL)) return original;
            var bindings = setup.moddedmc$textures();
            if (!(bindings.get("Sampler0") instanceof TextureBindingAccessor base)) return original;
            var builder = RenderSetup.builder(pipelines)
                    .withTexture("Sampler0", base.moddedmc$location())
                    .withTexture("GlintSampler", texture, () -> RenderSystem.getSamplerCache().getRepeat(FilterMode.LINEAR))
                    .setTextureTransform(TextureTransform.GLINT_TEXTURING)
                    .useLightmap().useOverlay().affectsCrumbling()
                    .setOutline(RenderSetup.OutlineProperty.AFFECTS_OUTLINE);
            if (translucent) builder.sortOnUpload();
            return RenderTypeAccessor.moddedmc$create("quark_rune_" + texture.getPath(), builder.createRenderSetup());
        });
    }
}
