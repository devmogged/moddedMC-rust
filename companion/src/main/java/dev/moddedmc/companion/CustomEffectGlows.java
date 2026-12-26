package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import com.mojang.blaze3d.pipeline.RenderTarget;
import com.mojang.blaze3d.pipeline.TextureTarget;
import com.mojang.blaze3d.resource.GraphicsResourceAllocator;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.blaze3d.vertex.DefaultVertexFormat;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.renderpearl.api.GpuFormat;
import com.mojang.renderpearl.api.pipeline.BlendFactor;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.renderpearl.api.textures.FilterMode;
import dev.moddedmc.companion.mixin.RenderTypeAccessor;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.OptionalDouble;
import java.util.TreeMap;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.model.Model;
import net.minecraft.client.renderer.BindGroupLayouts;
import net.minecraft.client.renderer.PostChain;
import net.minecraft.client.renderer.RenderPassLayouts;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.ShaderManager;
import net.minecraft.client.renderer.SubmitNodeStorage;
import net.minecraft.client.renderer.feature.FeatureRenderDispatcher;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.renderer.texture.UvMapping;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.entity.LivingEntity;
import org.joml.Vector4f;
import org.slf4j.LoggerFactory;

/** A separate, depth-tested status-effect bloom; never repurposes vanilla outlines. */
public final class CustomEffectGlows {
    private static final String PREFIX = "moddedmc/effect_glows/";
    private static final Identifier CHAIN = Identifier.parse("moddedmc:effect_glow");
    private static volatile List<Map.Entry<Identifier, EffectGlowProfile>> profiles = List.of();
    private static final Map<Identifier, RenderType> MASK_TYPES = new HashMap<>();
    private static RenderPipeline maskPipeline, compositePipeline;
    private static SubmitNodeStorage pending;
    private static RenderTarget mask;
    private static boolean collecting;

    public interface Holder {
        int moddedmc$effectGlow();
        void moddedmc$effectGlow(int color);
    }

    private CustomEffectGlows() {}

    static void register() {
        maskPipeline = RenderPipeline.builder()
                .withLocation(Identifier.parse("moddedmc:pipeline/effect_glow_mask"))
                .withVertexShader(Identifier.parse("minecraft:core/rendertype_outline"))
                .withFragmentShader(Identifier.parse("moddedmc:core/effect_glow_mask"))
                .withBindGroupLayout(BindGroupLayouts.GLOBALS)
                .withBindGroupLayout(BindGroupLayouts.PROJECTION)
                .withBindGroupLayout(BindGroupLayouts.DYNAMIC_TRANSFORMS)
                .withBindGroupLayout(BindGroupLayouts.SAMPLER0)
                .withVertexBinding(0, DefaultVertexFormat.POSITION_TEX_COLOR)
                .withPrimitiveTopology(PrimitiveTopology.QUADS)
                .withColorTargetState(new ColorTargetState(BlendFunction.TRANSLUCENT))
                .withDepthStencilState(DepthStencilState.DEFAULT)
                .withCull(false).build();
        compositePipeline = RenderPipeline.builder()
                .withLocation(Identifier.parse("moddedmc:pipeline/effect_glow_composite"))
                .withVertexShader(Identifier.parse("minecraft:core/screentriangle"))
                .withFragmentShader(Identifier.parse("minecraft:core/blit_screen"))
                .withBindGroupLayout(BindGroupLayouts.GLOBALS)
                .withBindGroupLayout(BindGroupLayouts.IN_SAMPLER)
                .withPrimitiveTopology(PrimitiveTopology.TRIANGLES)
                .withColorTargetState(new ColorTargetState(Optional.of(new BlendFunction(
                        BlendFactor.SRC_ALPHA, BlendFactor.ONE, BlendFactor.ONE, BlendFactor.ZERO)), ColorTargetState.WRITE_COLOR))
                .withDepthStencilState(Optional.empty()).build();
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.parse("moddedmc:effect_glows"), (ResourceManagerReloadListener) CustomEffectGlows::reload);
    }

    private static void reload(ResourceManager resources) {
        var next = new TreeMap<Identifier, EffectGlowProfile>();
        for (var entry : resources.listResources(PREFIX.substring(0, PREFIX.length() - 1),
                id -> id.getPath().endsWith(".json")).entrySet()) {
            var path = entry.getKey().getPath();
            if (!path.startsWith(PREFIX) || path.length() <= PREFIX.length() + 5) continue;
            var effect = Identifier.tryParse(entry.getKey().getNamespace() + ":" + path.substring(PREFIX.length(), path.length() - 5));
            if (effect == null || next.size() >= 128) continue;
            try (var reader = entry.getValue().openAsReader()) {
                next.put(effect, EffectGlowProfile.read(JsonParser.parseReader(reader).getAsJsonObject()));
            } catch (Exception e) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid effect glow {}", effect, e);
            }
        }
        profiles = List.copyOf(next.entrySet());
        MASK_TYPES.clear();
    }

    public static int color(LivingEntity entity, float delta) {
        if (profiles.isEmpty() || !Companion.customEffectsNegotiated()) return 0;
        for (var entry : profiles) {
            int amplifier = TrackedCustomEffects.amplifier(entity, entry.getKey());
            if (amplifier >= 0) return entry.getValue().maskColor(amplifier, entity.level().getGameTime(), delta);
        }
        return 0;
    }

    public static void begin() {
        collecting = !profiles.isEmpty() && Companion.customEffectsNegotiated();
        pending = null;
    }

    public static <S> void submit(Model<? super S> model, S state, PoseStack pose, Identifier texture, UvMapping uv, int color) {
        if (!collecting || (color >>> 24) == 0 || texture == null) return;
        if (pending == null) pending = new SubmitNodeStorage();
        if (MASK_TYPES.size() >= 512 && !MASK_TYPES.containsKey(texture)) MASK_TYPES.clear();
        var type = MASK_TYPES.computeIfAbsent(texture, id -> RenderTypeAccessor.moddedmc$create("moddedmc_effect_glow",
                RenderSetup.nonOitBuilder(maskPipeline).withTexture("Sampler0", id).sortOnUpload().createRenderSetup()));
        pending.submitModel(model, state, pose, type, 0xF000F0, OverlayTexture.NO_OVERLAY, color, uv, 0);
    }

    public static void render(GraphicsResourceAllocator allocator, FeatureRenderDispatcher dispatcher,
                              ShaderManager shaders, RenderTarget main, CameraRenderState camera) {
        collecting = false;
        var storage = pending;
        pending = null;
        if (storage == null || !main.hasDepth()) return;
        var chain = shaders.getPostChain(CHAIN, java.util.Set.of(PostChain.MAIN_TARGET_ID));
        if (chain == null) return;
        if (mask == null) mask = new TextureTarget("moddedmc effect glow", main.width, main.height,
                GpuFormat.RGBA8_UNORM, main.getDepthTexture().getFormat());
        if (mask.width != main.width || mask.height != main.height) mask.resize(main.width, main.height);
        mask.copyDepthFrom(main);
        var modelView = RenderSystem.getModelViewStack();
        modelView.pushMatrix();
        modelView.mul(camera.viewRotationMatrix);
        try (var frame = dispatcher.prepareFrame(storage)) {
            var encoder = RenderSystem.getDevice().createCommandEncoder();
            try (var pass = encoder.createRenderPass(() -> "custom effect glow mask", RenderPassLayouts.COLOR_DEPTH, mask.getColorTextureView(),
                    Optional.of(new Vector4f()), mask.getDepthTextureView(), OptionalDouble.empty())) {
                RenderSystem.bindDefaultUniforms(pass);
                FeatureRenderDispatcher.renderAllFeatures(pass, frame);
            }
        } finally {
            modelView.popMatrix();
        }
        chain.process(mask, allocator);
        try (var pass = RenderSystem.getDevice().createCommandEncoder().createRenderPass(
                () -> "custom effect glow composite", RenderPassLayouts.COLOR_ONLY, main.getColorTextureView(), Optional.empty())) {
            pass.setPipeline(RenderSystem.getCompiledPipeline(compositePipeline, pass.activeSubpass()));
            RenderSystem.bindDefaultUniforms(pass);
            pass.setUniform("InSampler", mask.getColorTextureView(), RenderSystem.getSamplerCache().getClampToEdge(FilterMode.NEAREST));
            pass.draw(3, 1, 0, 0);
        }
    }

    public static void close() {
        collecting = false;
        pending = null;
        if (mask != null) {
            mask.destroyBuffers();
            mask = null;
        }
    }
}
