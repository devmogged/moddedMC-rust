package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.HeldIngredientPresentation;
import net.minecraft.client.Minecraft;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ItemStack.class)
abstract class HeldIngredientBarMixin {
    @Inject(method = "isBarVisible", at = @At("HEAD"), cancellable = true)
    private void moddedmc$ingredientBarVisible(CallbackInfoReturnable<Boolean> result) {
        if (HeldIngredientPresentation.read((ItemStack)(Object)this) != null) result.setReturnValue(true);
    }

    @Inject(method = "getBarWidth", at = @At("HEAD"), cancellable = true)
    private void moddedmc$ingredientBarWidth(CallbackInfoReturnable<Integer> result) {
        var spec = HeldIngredientPresentation.read((ItemStack)(Object)this);
        if (spec != null) result.setReturnValue(spec.barWidth(Minecraft.getInstance().level));
    }

    @Inject(method = "getBarColor", at = @At("HEAD"), cancellable = true)
    private void moddedmc$ingredientBarColor(CallbackInfoReturnable<Integer> result) {
        var spec = HeldIngredientPresentation.read((ItemStack)(Object)this);
        if (spec != null) result.setReturnValue(spec.barColor());
    }
}
