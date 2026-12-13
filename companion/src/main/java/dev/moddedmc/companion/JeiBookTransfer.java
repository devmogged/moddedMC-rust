package dev.moddedmc.companion;

import dev.moddedmc.companion.JeiBookCategory.Recipe;
import dev.moddedmc.companion.JeiBookCategory.Station;
import java.util.ArrayList;
import java.util.Objects;
import java.util.Optional;
import java.util.function.Predicate;
import mezz.jei.api.gui.ingredient.IRecipeSlotsView;
import mezz.jei.api.recipe.RecipeIngredientRole;
import mezz.jei.api.recipe.transfer.IRecipeTransferContext;
import mezz.jei.api.recipe.transfer.IRecipeTransferError;
import mezz.jei.api.recipe.transfer.IRecipeTransferHandler;
import mezz.jei.api.recipe.transfer.IRecipeTransferHandlerHelper;
import mezz.jei.api.recipe.transfer.RecipeTransferResult;
import mezz.jei.api.recipe.types.IRecipeType;
import net.minecraft.client.Minecraft;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.entity.player.StackedContents;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.AbstractCraftingMenu;
import net.minecraft.world.inventory.MenuType;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.crafting.display.ShapedCraftingRecipeDisplay;

/** JEI previews ingredient availability. Only the server moves stacks and chooses the result. */
record JeiBookTransfer<C extends AbstractContainerMenu>(
        Class<C> menu, MenuType<C> type, Station station, IRecipeTransferHandlerHelper errors,
        Predicate<Recipe> active) implements IRecipeTransferHandler<C, Recipe> {
    @Override public Class<C> getContainerClass() { return menu; }
    @Override public Optional<MenuType<C>> getMenuType() { return Optional.ofNullable(type); }
    @Override public IRecipeType<Recipe> getRecipeType() { return station.type; }

    private static void account(StackedContents<ItemStack> contents, ItemStack stack) {
        if (!stack.isEmpty()) contents.account(stack, stack.getCount());
    }

    private static boolean matches(ItemStack candidate, ItemStack offered) {
        return candidate.getItem() == offered.getItem()
                && Objects.equals(JeiBookCatalog.model(candidate), JeiBookCatalog.model(offered));
    }

    @Override
    public IRecipeTransferError transferRecipe(IRecipeTransferContext<Recipe, C> context, boolean apply) {
        var error = transferRecipe(context.getContainer(), context.getRecipe(), context.getRecipeSlots(),
                context.getPlayer(), context.isMaxTransfer(), apply);
        if (apply && error == null) context.completeRecipeTransfer(RecipeTransferResult.SUCCESS);
        return error;
    }

    @Override
    @SuppressWarnings("removal") // Still abstract in JEI 31.25.
    public IRecipeTransferError transferRecipe(C container, Recipe recipe, IRecipeSlotsView view,
            Player player, boolean all, boolean apply) {
        var client = Minecraft.getInstance();
        if (client.gameMode == null || client.player != player || player.containerMenu != container
                || !container.getCarried().isEmpty() || player.isSpectator() || !active.test(recipe)) {
            return errors.createInternalError();
        }
        var contents = new StackedContents<ItemStack>();
        for (var stack : player.getInventory().getNonEquipmentItems()) account(contents, stack);
        if (container instanceof AbstractCraftingMenu crafting) {
            if (recipe.entry().display() instanceof ShapedCraftingRecipeDisplay shaped
                    && (shaped.width() > crafting.getGridWidth() || shaped.height() > crafting.getGridHeight())
                    || recipe.ingredients().size() > crafting.getInputGridSlots().size()) {
                return errors.createUserErrorWithTooltip(Component.translatable("block.minecraft.crafting_table"));
            }
            for (var slot : crafting.getInputGridSlots()) account(contents, slot.getItem());
        } else {
            account(contents, container.getSlot(0).getItem());
        }
        var required = new ArrayList<StackedContents.IngredientInfo<ItemStack>>();
        for (var slot : view.getSlotViews(RecipeIngredientRole.INPUT)) {
            var alternatives = slot.getItemStacks().toList();
            if (!alternatives.isEmpty()) required.add(stack -> {
                for (var choice : alternatives) if (matches(choice, stack)) return true;
                return false;
            });
        }
        if (required.isEmpty() || !contents.tryPick(required, 1, null)) {
            return errors.createUserErrorWithTooltip(Component.translatable("jei.tooltip.error.recipe.transfer.missing"));
        }
        if (apply) client.gameMode.handlePlaceRecipe(container.containerId, recipe.entry().id(), all);
        return null;
    }
}
