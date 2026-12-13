package dev.moddedmc.companion;

import dev.moddedmc.companion.JeiBookCategory.Recipe;
import dev.moddedmc.companion.JeiBookCategory.Station;
import java.util.ArrayList;
import java.util.EnumMap;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import mezz.jei.api.constants.VanillaTypes;
import mezz.jei.api.runtime.IJeiRuntime;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.recipebook.RecipeCollection;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.util.context.ContextMap;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.crafting.display.FurnaceRecipeDisplay;
import net.minecraft.world.item.crafting.display.RecipeDisplayEntry;
import net.minecraft.world.item.crafting.display.ShapedCraftingRecipeDisplay;
import net.minecraft.world.item.crafting.display.ShapelessCraftingRecipeDisplay;
import net.minecraft.world.item.crafting.display.SlotDisplayContext;
import org.slf4j.LoggerFactory;

/** One JEI runtime. The recipe book owns the stacks, alternatives, counts and display order. */
final class JeiBookCatalog {
    private final IJeiRuntime runtime;
    private final Set<Identifier> models = new HashSet<>();
    private final Map<Integer, Recipe> known = new HashMap<>();
    private Set<Integer> visible = Set.of();
    private RecipeKeys keys;
    private List<RecipeCollection> collections;
    private byte[] creative;

    JeiBookCatalog(IJeiRuntime runtime) {
        this.runtime = runtime;
        for (var stack : runtime.getIngredientManager().getAllItemStacks()) models.add(model(stack));
        RecipeKeys.request();
    }

    static Identifier model(ItemStack stack) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        return id == null || id.getNamespace().equals("minecraft") ? null : id;
    }

    private void include(ItemStack stack, List<ItemStack> extra) {
        var id = model(stack);
        if (id != null && !stack.isEmpty() && models.add(id)) extra.add(stack.copyWithCount(1));
    }

    private static Station station(RecipeDisplayEntry entry, ContextMap context) {
        var display = entry.display();
        if (display instanceof ShapedCraftingRecipeDisplay shaped) {
            return shaped.width() <= 3 && shaped.height() <= 3 ? Station.CRAFTING : null;
        }
        if (display instanceof ShapelessCraftingRecipeDisplay shapeless) {
            return shapeless.ingredients().size() <= 9 ? Station.CRAFTING : null;
        }
        if (display instanceof FurnaceRecipeDisplay cooking) {
            var item = cooking.craftingStation().resolveForFirstStack(context);
            for (var station : Station.values()) {
                if (station != Station.CRAFTING && item.is(station.item)) return station;
            }
        }
        return null;
    }

    boolean active(Recipe recipe) {
        var client = Minecraft.getInstance();
        int id = recipe.entry().id().index();
        return Companion.negotiated() && client.player != null && keys == RecipeKeys.current()
                && collections == client.player.getRecipeBook().getCollections()
                && visible.contains(id) && known.get(id) == recipe;
    }

    void update(Minecraft client) {
        if (!Companion.negotiated() || client.player == null || client.level == null) return;
        var names = RecipeKeys.current();
        var book = client.player.getRecipeBook().getCollections();
        byte[] items = Companion.creativeCatalog();
        if (names == keys && collections == book && items == creative) return;
        var extra = new ArrayList<ItemStack>();
        if (creative != items && items != null) {
            CreativeCatalog.decode(items, client.level.registryAccess()).forEach(stack -> include(stack, extra));
        }
        creative = items;
        var additions = new EnumMap<Station, List<Recipe>>(Station.class);
        if (names != null && (names != keys || collections != book)) {
            var context = SlotDisplayContext.fromLevel(client.level);
            var next = new HashSet<Integer>();
            var manager = runtime.getRecipeManager();
            for (var collection : book) {
                for (var entry : collection.getRecipes()) {
                    int index = entry.id().index();
                    var key = names.get(index);
                    if (key == null) continue;
                    var old = known.get(index);
                    if (old != null && old.key().equals(key) && old.entry().display().equals(entry.display())) {
                        if (!visible.contains(index)) manager.unhideRecipes(old.station().type, List.of(old));
                        next.add(index);
                        continue;
                    }
                    var station = station(entry, context);
                    if (station == null) continue;
                    var result = entry.display().result().resolveForFirstStack(context);
                    if (result.isEmpty()) continue;
                    if (old != null) manager.hideRecipes(old.station().type, List.of(old));
                    var recipe = new Recipe(key, station, entry);
                    known.put(index, recipe);
                    next.add(index);
                    include(result, extra);
                    for (var ingredient : recipe.ingredients()) {
                        for (var stack : ingredient.resolveForStacks(context)) include(stack, extra);
                    }
                    additions.computeIfAbsent(station, ignored -> new ArrayList<>()).add(recipe);
                }
            }
            for (int removed : visible) {
                if (!next.contains(removed)) {
                    var recipe = known.get(removed);
                    manager.hideRecipes(recipe.station().type, List.of(recipe));
                }
            }
            visible = next;
        }
        collections = book;
        keys = names;
        if (!extra.isEmpty()) runtime.getIngredientManager().addIngredientsAtRuntime(VanillaTypes.ITEM_STACK, extra);
        additions.forEach((station, recipes) -> runtime.getRecipeManager().addRecipes(station.type, recipes));
        if (!additions.isEmpty()) {
            LoggerFactory.getLogger("moddedmc-companion").info("JEI indexed {} server recipes", visible.size());
        }
    }
}
