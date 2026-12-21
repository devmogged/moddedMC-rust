package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.sugar.Local;
import dev.moddedmc.companion.BlockEntityPresentation;
import net.minecraft.client.renderer.blockentity.AbstractSignRenderer;
import net.minecraft.client.renderer.blockentity.state.SignRenderState;
import net.minecraft.util.ARGB;
import net.minecraft.world.level.block.entity.SignText;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(AbstractSignRenderer.class)
abstract class SignAppearanceRendererMixin {
    // The third colour lookup is the text of a sign that does not glow.
    @ModifyExpressionValue(method = "submitSignText", at = @At(value = "INVOKE", ordinal = 2,
            target = "Lnet/minecraft/world/level/block/ColorCollection;pick(Lnet/minecraft/world/item/DyeColor;)Ljava/lang/Object;"))
    private Object moddedmc$signTextColor(Object dark, @Local(argsOnly = true) SignRenderState state,
            @Local(argsOnly = true) SignText text) {
        var style = BlockEntityPresentation.sign(state.blockPos);
        return style == null ? dark
                : (Object) ARGB.scaleRGB(AbstractSignRenderer.BRIGHT_TEXT_COLORS.pick(text.getColor()), style.textBrightness());
    }
}
