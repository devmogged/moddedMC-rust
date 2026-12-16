package dev.moddedmc.companion;

import dev.moddedmc.companion.JeiBookCategory.Station;
import mezz.jei.api.IModPlugin;
import mezz.jei.api.constants.RecipeTypes;
import mezz.jei.api.ingredients.subtypes.UidContext;
import mezz.jei.api.recipe.transfer.IRecipeTransferContext;
import mezz.jei.api.recipe.transfer.IRecipeTransferListener;
import mezz.jei.api.recipe.transfer.RecipeTransferResult;
import mezz.jei.api.registration.IRecipeCatalystRegistration;
import mezz.jei.api.registration.IRecipeCategoryRegistration;
import mezz.jei.api.registration.IRecipeTransferRegistration;
import mezz.jei.api.registration.ISubtypeRegistration;
import mezz.jei.api.runtime.IJeiRuntime;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.BlastFurnaceMenu;
import net.minecraft.world.inventory.CraftingMenu;
import net.minecraft.world.inventory.FurnaceMenu;
import net.minecraft.world.inventory.InventoryMenu;
import net.minecraft.world.inventory.MenuType;
import net.minecraft.world.inventory.SmokerMenu;
import net.minecraft.world.item.crafting.RecipeHolder;

/** Keeps the recipe chosen in JEI when its transfer fills the player's crafting grid. */
public final class JeiRecipeTransfer implements IModPlugin {
    private JeiBookCatalog catalog;

    public JeiRecipeTransfer() {
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            if (catalog != null) catalog.update(client);
        });
    }

    @Override
    public void registerItemSubtypes(ISubtypeRegistration registration) {
        if (!Companion.negotiated()) return;
        // The pack can project any number of distinct items through one vanilla item.
        BuiltInRegistries.ITEM.forEach(item -> registration.registerSubtypeInterpreter(item, (stack, context) -> {
            var model = JeiBookCatalog.model(stack);
            if (model != null) return model;
            // JEI suppresses the type fallback once an item has an interpreter.
            // Keep ordinary ingredients distinct without narrowing recipe lookups.
            if (context != UidContext.Ingredient || stack.isEmpty()) return null;
            var patch = stack.getComponentsPatch();
            return patch.isEmpty() ? null : patch;
        }));
    }

    @Override
    public void registerCategories(IRecipeCategoryRegistration registration) {
        if (!Companion.negotiated()) return;
        var gui = registration.getJeiHelpers().getGuiHelper();
        for (var station : Station.values()) registration.addRecipeCategories(new JeiBookCategory(station, gui));
    }

    @Override
    public void registerRecipeCatalysts(IRecipeCatalystRegistration registration) {
        if (!Companion.negotiated()) return;
        for (var station : Station.values()) registration.addCraftingStation(station.type, station.item);
    }

    @Override
    public void onRuntimeAvailable(IJeiRuntime runtime) {
        if (Companion.negotiated()) {
            catalog = new JeiBookCatalog(runtime);
            var filter = runtime.getGuiRuntime().getIngredientFilter();
            CatalogueSearch.viewer(filter::getFilterText, filter::setFilterText);
        }
    }

    @Override
    public void onRuntimeUnavailable() {
        CatalogueSearch.viewer(null, null);
        catalog = null;
    }

    private <C extends AbstractContainerMenu> void register(IRecipeTransferRegistration registration,
            Class<C> menu, MenuType<C> type, Station station) {
        var handler = new JeiBookTransfer<>(menu, type, station, registration.getTransferHelper(),
                recipe -> catalog != null && catalog.active(recipe));
        registration.addRecipeTransferHandler(handler, station.type);
    }

    @Override
    public Identifier getPluginUid() {
        return Identifier.fromNamespaceAndPath("moddedmc", "polymorph_transfer");
    }

    @Override
    public void registerRecipeTransferHandlers(IRecipeTransferRegistration registration) {
        if (Companion.negotiated()) {
            var helper = registration.getTransferHelper();
            registration.addRecipeTransferHandler(new JeiManagedTransfer<>(Station.CRAFTING.type, helper,
                    recipe -> catalog != null && catalog.active(recipe) ? recipe.key() : null), Station.CRAFTING.type);
            registration.addRecipeTransferHandler(new JeiManagedTransfer<>(RecipeTypes.CRAFTING, helper,
                    recipe -> recipe.id().identifier()), RecipeTypes.CRAFTING);
            register(registration, InventoryMenu.class, null, Station.CRAFTING);
            register(registration, CraftingMenu.class, MenuType.CRAFTING, Station.CRAFTING);
            register(registration, FurnaceMenu.class, MenuType.FURNACE, Station.SMELTING);
            register(registration, BlastFurnaceMenu.class, MenuType.BLAST_FURNACE, Station.BLASTING);
            register(registration, SmokerMenu.class, MenuType.SMOKER, Station.SMOKING);
        }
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
