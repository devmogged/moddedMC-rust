package dev.moddedmc.companion;

import java.util.List;
import mezz.jei.api.gui.builder.IRecipeLayoutBuilder;
import mezz.jei.api.gui.drawable.IDrawable;
import mezz.jei.api.gui.ingredient.ICraftingGridHelper;
import mezz.jei.api.gui.widgets.IRecipeExtrasBuilder;
import mezz.jei.api.helpers.IGuiHelper;
import mezz.jei.api.recipe.IFocusGroup;
import mezz.jei.api.recipe.category.IRecipeCategory;
import mezz.jei.api.recipe.types.IRecipeType;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.crafting.display.FurnaceRecipeDisplay;
import net.minecraft.world.item.crafting.display.RecipeDisplayEntry;
import net.minecraft.world.item.crafting.display.ShapedCraftingRecipeDisplay;
import net.minecraft.world.item.crafting.display.ShapelessCraftingRecipeDisplay;
import net.minecraft.world.item.crafting.display.SlotDisplay;

final class JeiBookCategory implements IRecipeCategory<JeiBookCategory.Recipe> {
    enum Station {
        CRAFTING("crafting", Items.CRAFTING_TABLE),
        SMELTING("smelting", Items.FURNACE),
        BLASTING("blasting", Items.BLAST_FURNACE),
        SMOKING("smoking", Items.SMOKER),
        CAMPFIRE("campfire_cooking", Items.CAMPFIRE);

        final IRecipeType<Recipe> type;
        final Item item;

        Station(String path, Item item) {
            this.type = IRecipeType.create("moddedmc", path, Recipe.class);
            this.item = item;
        }
    }

    record Recipe(Identifier key, Station station, RecipeDisplayEntry entry) {
        List<SlotDisplay> ingredients() {
            return switch (entry.display()) {
                case ShapedCraftingRecipeDisplay shaped -> shaped.ingredients();
                case ShapelessCraftingRecipeDisplay shapeless -> shapeless.ingredients();
                case FurnaceRecipeDisplay cooking -> List.of(cooking.ingredient());
                default -> List.of();
            };
        }
    }

    private final Station station;
    private final IDrawable icon;
    private final ICraftingGridHelper grid;

    JeiBookCategory(Station station, IGuiHelper gui) {
        this.station = station;
        this.icon = gui.createDrawableItemLike(station.item);
        this.grid = gui.createCraftingGridHelper();
    }

    @Override public IRecipeType<Recipe> getRecipeType() { return station.type; }
    @Override public Identifier getIdentifier(Recipe recipe) { return recipe.key(); }
    @Override public Component getTitle() { return station.item.getDefaultInstance().getHoverName(); }
    @Override public IDrawable getIcon() { return icon; }
    @Override public int getWidth() { return 116; }
    @Override public int getHeight() { return 54; }

    @Override
    public void setRecipe(IRecipeLayoutBuilder builder, Recipe recipe, IFocusGroup focuses) {
        var display = recipe.entry().display();
        if (display instanceof FurnaceRecipeDisplay cooking) {
            builder.addInputSlot(6, 19).setStandardSlotBackground().add(cooking.ingredient());
            builder.addOutputSlot(82, 19).setOutputSlotBackground().add(cooking.result());
        } else {
            if (display instanceof ShapedCraftingRecipeDisplay shaped) {
                grid.createAndSetIngredientsFromDisplays(builder, shaped.ingredients(), shaped.width(), shaped.height());
            } else {
                builder.setShapeless();
                grid.createAndSetIngredientsFromDisplays(builder, recipe.ingredients(), 0, 0);
            }
            grid.createAndSetOutputs(builder, display.result());
        }
    }

    @Override
    public void createRecipeExtras(IRecipeExtrasBuilder builder, Recipe recipe, IFocusGroup focuses) {
        if (recipe.entry().display() instanceof FurnaceRecipeDisplay cooking) {
            builder.addAnimatedRecipeArrowWidget(Math.max(1, cooking.duration())).setPosition(40, 19);
            if (cooking.experience() > 0) builder.addCookingExperienceText(cooking.experience(), getWidth(), 10);
            builder.addText(Component.translatable("gui.jei.category.smelting.time.seconds", cooking.duration() / 20f),
                    getWidth(), 10).setPosition(0, 42);
        } else {
            builder.addRecipeArrowWidget().setPosition(61, 19);
        }
    }
}
