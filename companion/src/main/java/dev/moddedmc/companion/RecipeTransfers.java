package dev.moddedmc.companion;

import dev.moddedmc.companion.mixin.CommandBoxAccessor;
import net.minecraft.client.Minecraft;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.item.crafting.RecipeHolder;

public final class RecipeTransfers {
    private RecipeTransfers() {}

    public static void select(AbstractContainerMenu menu, RecipeHolder<?> recipe) {
        if (recipe == null || menu == null || RecipeChoiceButton.resultSlot(menu) == null) return;
        var client = Minecraft.getInstance();
        var connection = client.getConnection();
        if (connection == null || client.player == null || client.player.containerMenu != menu) return;
        var polymorph = ((CommandBoxAccessor) connection.commandSuggestions()).moddedmc$dispatcher().getRoot().getChild("polymorph");
        if (polymorph != null && polymorph.getChild("transfer") != null) {
            connection.sendCommand("polymorph transfer " + menu.containerId + " \"" + recipe.id().identifier() + "\"");
        }
    }
}
