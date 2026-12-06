package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CustomEffects;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.inventory.InventoryScreen;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(InventoryScreen.class)
abstract class CustomEffectsInventoryMixin {
    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void moddedmc$customEffectIcons(GuiGraphicsExtractor graphics, int mx, int my, float partialTick,
                                             CallbackInfo ci) {
        var position = (InventoryWidgetPosition) this;
        CustomEffects.drawInventory(graphics, mx, my, position.moddedmc$left() - 22, position.moddedmc$top() + 7);
    }
}
