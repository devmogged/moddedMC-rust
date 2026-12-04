package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ArmorCatalog;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ItemStack.class)
abstract class ArmorAirBarMixin {
    @Inject(method = "isBarVisible", at = @At("HEAD"), cancellable = true)
    private void moddedmc$airBarVisible(CallbackInfoReturnable<Boolean> result) {
        if (ArmorCatalog.airBar((ItemStack) (Object) this) != null) result.setReturnValue(true);
    }

    @Inject(method = "getBarWidth", at = @At("HEAD"), cancellable = true)
    private void moddedmc$airBarWidth(CallbackInfoReturnable<Integer> result) {
        ItemStack stack = (ItemStack) (Object) this;
        var bar = ArmorCatalog.airBar(stack);
        if (bar != null) result.setReturnValue(bar.width(stack));
    }

    @Inject(method = "getBarColor", at = @At("HEAD"), cancellable = true)
    private void moddedmc$airBarColor(CallbackInfoReturnable<Integer> result) {
        var bar = ArmorCatalog.airBar((ItemStack) (Object) this);
        if (bar != null) result.setReturnValue(bar.color());
    }
}
