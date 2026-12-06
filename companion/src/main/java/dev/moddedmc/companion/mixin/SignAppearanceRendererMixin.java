package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import dev.moddedmc.companion.BlockEntityPresentation;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.blockentity.AbstractSignRenderer;
import net.minecraft.client.renderer.blockentity.state.SignRenderState;
import net.minecraft.util.ARGB;
import net.minecraft.world.level.block.entity.SignText;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(AbstractSignRenderer.class)
abstract class SignAppearanceRendererMixin {
    @Redirect(method = "submitSignText", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/renderer/blockentity/AbstractSignRenderer;getDarkColor(Lnet/minecraft/world/level/block/entity/SignText;)I"))
    private int moddedmc$signTextColor(SignText text, SignRenderState state, PoseStack pose,
            SubmitNodeCollector nodes, SignText renderedText) {
        var style = BlockEntityPresentation.sign(state.blockPos);
        if (style == null || text.hasGlowingText()) return AbstractSignRenderer.getDarkColor(text);
        return ARGB.scaleRGB(text.getColor().getTextColor(), style.textBrightness());
    }
}
