package dev.moddedmc.testkit;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.mojang.blaze3d.platform.InputConstants;
import dev.moddedmc.testkit.mixin.MousePositionAccess;
import mezz.jei.api.gui.IRecipeLayoutDrawable;
import mezz.jei.api.recipe.RecipeIngredientRole;
import mezz.jei.api.runtime.IRecipesGui;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.MouseButtonInfo;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;

/** Loaded only for tests that run the optional JEI mod. */
final class JeiScreen {
    private static IRecipeLayoutDrawable<?> recipe(Screen screen, String key) {
        if (!(screen instanceof IRecipesGui gui)) throw new IllegalStateException("Expected the JEI recipes screen");
        var id = Identifier.parse(key);
        var layouts = gui.getVisibleRecipeLayouts();
        return layouts.stream().filter(layout -> layout.getSourceRecipeIds().contains(id)).findFirst()
                .orElseThrow(() -> new IllegalStateException("Expected " + id + " in "
                        + layouts.stream().map(IRecipeLayoutDrawable::getSourceRecipeIds).toList()));
    }

    static JsonObject read(Screen screen, String key) {
        var layout = recipe(screen, key);
        var inputs = new JsonArray();
        var outputs = new JsonArray();
        for (var slot : layout.getRecipeSlotsView().getSlotViews()) {
            var item = slot.getDisplayedItemStack().orElse(ItemStack.EMPTY);
            var value = Wire.object("item", BuiltInRegistries.ITEM.getKey(item.getItem()).toString(),
                    "model", String.valueOf(item.get(DataComponents.ITEM_MODEL)), "count", item.getCount());
            if (slot.getRole() == RecipeIngredientRole.INPUT) inputs.add(value);
            if (slot.getRole() == RecipeIngredientRole.OUTPUT) outputs.add(value);
        }
        return Wire.object("inputs", inputs, "outputs", outputs,
                "category", layout.getRecipeCategory().getRecipeType().getUid().toString());
    }

    static void clickTransfer(Minecraft mc, Screen screen, String key) {
        var layout = recipe(screen, key);
        var rect = layout.getRect();
        var button = layout.getSideButtonArea(0);
        int x = rect.getX() + button.getX() + button.getWidth() / 2;
        int y = rect.getY() + button.getY() + button.getHeight() / 2;
        var window = mc.getWindow();
        var pointer = (MousePositionAccess) mc.mouseHandler;
        pointer.testkitXpos((double) x * window.getScreenWidth() / window.getGuiScaledWidth());
        pointer.testkitYpos((double) y * window.getScreenHeight() / window.getGuiScaledHeight());
        screen.mouseMoved(x, y);
        var click = new MouseButtonInfo(InputConstants.MOUSE_BUTTON_LEFT, 0);
        mc.mouseHandler.onButton(window.handle(), click, 1);
        mc.mouseHandler.onButton(window.handle(), click, 0);
    }
}
