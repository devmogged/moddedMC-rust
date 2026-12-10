package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ArmorCatalog;
import dev.moddedmc.companion.HeldIngredientPresentation;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.world.InteractionHand;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(HumanoidModel.class)
abstract class HeldIngredientArmMixin {
    @Inject(method = "setupAnim(Lnet/minecraft/client/renderer/entity/state/HumanoidRenderState;)V", at = @At("TAIL"))
    private void moddedmc$ingredientArm(HumanoidRenderState state, CallbackInfo ci) {
        var entity = ArmorCatalog.wearer(state);
        if (entity == null || !entity.isUsingItem()) return;
        var spec = HeldIngredientPresentation.read(entity.getUseItem());
        if (spec == null || !spec.flipping()) return;
        var arm = entity.getUsedItemHand() == InteractionHand.MAIN_HAND
                ? entity.getMainArm() : entity.getMainArm().getOpposite();
        float phase = spec.phase(entity.level(), Minecraft.getInstance().getDeltaTracker().getGameTimeDeltaPartialTick(false));
        var model = (HumanoidModel<?>)(Object)this;
        model.getArm(arm).xRot = (float) Math.toRadians(spec.armPitch() + spec.armAmplitude() * Math.sin(2 * Math.PI * phase));
    }
}
