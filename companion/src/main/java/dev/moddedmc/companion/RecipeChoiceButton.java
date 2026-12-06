package dev.moddedmc.companion;

import dev.moddedmc.companion.mixin.InventoryWidgetPosition;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.Tooltip;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.network.chat.Component;
import net.minecraft.world.inventory.AbstractCraftingMenu;
import net.minecraft.world.inventory.AbstractFurnaceMenu;
import net.minecraft.world.inventory.CrafterMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.inventory.SmithingMenu;

public final class RecipeChoiceButton {
    private final AbstractContainerScreen<?> screen;
    private final Slot result;
    private final Button button;

    private RecipeChoiceButton(AbstractContainerScreen<?> screen, Slot result) {
        this.screen = screen;
        this.result = result;
        button = Button.builder(Component.literal("↔"), ignored -> {
            var client = Minecraft.getInstance();
            var connection = client.getConnection();
            if (connection != null && client.gui.screen() == screen
                    && client.player != null && client.player.containerMenu == screen.getMenu()) {
                connection.sendCommand("polymorph recipes");
            }
        }).size(16, 15).build();
        button.setTooltip(Tooltip.create(Component.literal("Choose recipe")));
        updatePosition();
    }

    public static RecipeChoiceButton create(Screen screen) {
        var connection = Minecraft.getInstance().getConnection();
        if (connection == null || !(screen instanceof AbstractContainerScreen<?> container)) {
            return null;
        }
        var command = connection.getCommands().getRoot().getChild("polymorph");
        if (command == null || command.getChild("recipes") == null) {
            return null;
        }
        var menu = container.getMenu();
        var result = switch (menu) {
            case AbstractCraftingMenu crafting -> crafting.getResultSlot();
            case AbstractFurnaceMenu furnace -> furnace.getResultSlot();
            case SmithingMenu smithing -> smithing.getSlot(SmithingMenu.RESULT_SLOT);
            case CrafterMenu crafter -> crafter.getSlot(45);
            default -> null;
        };
        return result == null ? null : new RecipeChoiceButton(container, result);
    }

    public Button button() {
        return button;
    }

    public void updatePosition() {
        var origin = (InventoryWidgetPosition) screen;
        button.setX(origin.moddedmc$left() + result.x);
        button.setY(origin.moddedmc$top() + result.y - 17);
        button.visible = !result.getItem().isEmpty()
                || screen.getMenu() instanceof AbstractFurnaceMenu furnace && furnace.getSlot(0).hasItem();
    }
}
