package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import java.util.Map;
import java.util.function.Function;
import net.minecraft.client.renderer.oit.OitStage;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

@Mixin(RenderSetup.class)
public interface RenderSetupAccessor {
    @Accessor("pipelineProvider") Function<OitStage, RenderPipeline> moddedmc$pipelineProvider();
    @Accessor("textures") Map<String, ?> moddedmc$textures();
}
