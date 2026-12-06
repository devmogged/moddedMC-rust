package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.EquipmentOverlays;
import net.minecraft.client.renderer.FirstPersonHandsAndItemsRenderer;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.ItemUseAnimation;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(FirstPersonHandsAndItemsRenderer.class)
public abstract class HeldItemBlockingPoseMixin {
    @Redirect(method = "submitArmWithItem", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/item/ItemStack;getUseAnimation()Lnet/minecraft/world/item/ItemUseAnimation;"))
    private ItemUseAnimation moddedmc$modelBlockingAnimation(ItemStack stack) {
        var animation = stack.getUseAnimation();
        return animation == ItemUseAnimation.BLOCK && EquipmentOverlays.hasBlockingPose(stack)
                ? ItemUseAnimation.NONE : animation;
    }
}
