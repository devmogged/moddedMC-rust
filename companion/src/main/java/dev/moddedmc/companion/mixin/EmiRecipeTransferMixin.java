package dev.moddedmc.companion.mixin;

import dev.emi.emi.api.recipe.EmiRecipe;
import dev.emi.emi.api.recipe.handler.EmiCraftContext;
import dev.moddedmc.companion.RecipeTransfers;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Pseudo;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Pseudo
@Mixin(targets = "dev.emi.emi.registry.EmiRecipeFiller", remap = false)
abstract class EmiRecipeTransferMixin {
    @Inject(method = "performFill", at = @At("RETURN"))
    private static void moddedmc$selectTransferredRecipe(
            EmiRecipe recipe, AbstractContainerScreen<?> screen, EmiCraftContext.Type type,
            EmiCraftContext.Destination destination, int count, CallbackInfoReturnable<Boolean> result) {
        if (destination == EmiCraftContext.Destination.NONE && result.getReturnValue()) {
            RecipeTransfers.select(screen.getMenu(), recipe.getBackingRecipe());
        }
    }
}
