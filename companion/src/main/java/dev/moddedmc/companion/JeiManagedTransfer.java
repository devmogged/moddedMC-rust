package dev.moddedmc.companion;

import java.util.Optional;
import java.util.function.Function;
import mezz.jei.api.gui.ingredient.IRecipeSlotsView;
import mezz.jei.api.recipe.transfer.IRecipeTransferContext;
import mezz.jei.api.recipe.transfer.IRecipeTransferError;
import mezz.jei.api.recipe.transfer.IRecipeTransferHandler;
import mezz.jei.api.recipe.transfer.IRecipeTransferHandlerHelper;
import mezz.jei.api.recipe.transfer.RecipeTransferResult;
import mezz.jei.api.recipe.types.IRecipeType;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.MenuType;

/** Storage may supply any ingredient, even when it is off the current page. */
record JeiManagedTransfer<R>(IRecipeType<R> type, IRecipeTransferHandlerHelper errors,
        Function<R, Identifier> key) implements IRecipeTransferHandler<ChestMenu, R> {
    @Override public Class<ChestMenu> getContainerClass() { return ChestMenu.class; }
    @Override public Optional<MenuType<ChestMenu>> getMenuType() { return Optional.empty(); }
    @Override public IRecipeType<R> getRecipeType() { return type; }

    private IRecipeTransferError send(ChestMenu menu, R recipe, boolean apply) {
        var id = key.apply(recipe);
        return id != null && NativeScreens.transfer(menu, id, apply) ? null : errors.createInternalError();
    }

    @Override
    public IRecipeTransferError transferRecipe(IRecipeTransferContext<R, ChestMenu> context, boolean apply) {
        var error = send(context.getContainer(), context.getRecipe(), apply);
        if (apply && error == null) context.completeRecipeTransfer(RecipeTransferResult.SUCCESS);
        return error;
    }

    @Override
    @SuppressWarnings("removal") // Still abstract in JEI 31.25.
    public IRecipeTransferError transferRecipe(ChestMenu menu, R recipe, IRecipeSlotsView view,
            Player player, boolean all, boolean apply) {
        return send(menu, recipe, apply);
    }
}
