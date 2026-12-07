package dev.moddedmc.companion;

import mezz.jei.api.IModPlugin;
import mezz.jei.api.recipe.transfer.IRecipeTransferContext;
import mezz.jei.api.recipe.transfer.IRecipeTransferListener;
import mezz.jei.api.recipe.transfer.RecipeTransferResult;
import mezz.jei.api.registration.IRecipeTransferRegistration;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.crafting.RecipeHolder;

/** Keeps the recipe chosen in JEI when its transfer fills the player's crafting grid. */
public final class JeiRecipeTransfer implements IModPlugin {
    @Override
    public Identifier getPluginUid() {
        return Identifier.fromNamespaceAndPath("moddedmc", "polymorph_transfer");
    }

    @Override
    public void registerRecipeTransferHandlers(IRecipeTransferRegistration registration) {
        registration.addRecipeTransferListener(new IRecipeTransferListener() {
            @Override
            public void afterRecipeTransfer(IRecipeTransferContext<?, ?> transfer, RecipeTransferResult result) {
                if (result == RecipeTransferResult.SUCCESS
                        && transfer.getRecipe() instanceof RecipeHolder<?> recipe) {
                    RecipeTransfers.select(transfer.getContainer(), recipe);
                }
            }
        });
    }
}
