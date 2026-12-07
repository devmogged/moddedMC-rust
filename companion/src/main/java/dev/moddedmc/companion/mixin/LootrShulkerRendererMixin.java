package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.sugar.Local;
import dev.moddedmc.companion.NativeContainerPresentation;
import net.minecraft.client.renderer.blockentity.ShulkerBoxRenderer;
import net.minecraft.client.renderer.blockentity.state.ShulkerBoxRenderState;
import net.minecraft.client.resources.model.sprite.SpriteId;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(ShulkerBoxRenderer.class)
abstract class LootrShulkerRendererMixin {
    @ModifyExpressionValue(method = "submit(Lnet/minecraft/client/renderer/blockentity/state/ShulkerBoxRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
            at = @At(value = "FIELD", target = "Lnet/minecraft/client/renderer/Sheets;DEFAULT_SHULKER_TEXTURE_LOCATION:Lnet/minecraft/client/resources/model/sprite/SpriteId;"))
    private SpriteId moddedmc$skin(SpriteId original, @Local(argsOnly = true) ShulkerBoxRenderState state) {
        var skin = NativeContainerPresentation.shulkerSprite(state);
        return skin == null ? original : skin;
    }
}
