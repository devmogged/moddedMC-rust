package dev.moddedmc.companion;

import java.util.Locale;
import java.util.function.Predicate;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.item.MissingItemModel;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;

/** Local model selection for Quark's optional Tiny Potato item. */
public final class TinyPotatoArt {
    private static final Identifier ITEM = Identifier.parse("quark:tiny_potato");
    private static final Identifier LABEL = Identifier.parse("quark:moddedmc/parts/tiny_potato_name_label");
    private static final String PART = "moddedmc/parts/tiny_potato/";
    private static final String[] ENCHANTMENTS = {"enchanted", "glowy", "shiny", "gay"};
    private static final String[] COLORS = {"light blue", "light gray", "light grey", "white",
            "orange", "magenta", "yellow", "lime", "pink", "gray", "grey", "cyan", "purple",
            "blue", "brown", "green", "red", "black", "blank", "rainbow", "gay homosexual",
            "lgbtq+", "lgbtq", "lgbt", "gay"};

    record Name(String model, boolean enchanted, String rune) {}

    private TinyPotatoArt() {}

    private static boolean matches(String text, String prefix) {
        return text.equals(prefix) || text.startsWith(prefix + " ");
    }

    static Name parse(String text) {
        String name = ChatFormatting.stripFormatting(text).trim().toLowerCase(Locale.ROOT);
        boolean enchanted = false;
        String rune = null;
        for (String prefix : ENCHANTMENTS) {
            if (!matches(name, prefix)) continue;
            enchanted = true;
            name = name.substring(prefix.length()).trim();
            for (String color : COLORS) {
                if (matches(name, color)) {
                    name = name.substring(color.length()).trim();
                    rune = switch (color) {
                        case "gay homosexual", "lgbtq+", "lgbtq", "lgbt", "gay" -> "rainbow";
                        case "grey" -> "gray";
                        case "light grey" -> "light_gray";
                        default -> color.replace(' ', '_');
                    };
                    break;
                }
            }
            break;
        }
        return new Name(name.replaceAll("[^a-z0-9/._-]", "_"), enchanted, rune);
    }

    static Identifier model(Name name, boolean angry, Predicate<Identifier> available) {
        if (!name.model().isEmpty() && !name.model().startsWith("fallback/")) {
            var named = Identifier.fromNamespaceAndPath("quark", PART + name.model());
            if (available.test(named)) return named;
        }
        var fallback = Identifier.fromNamespaceAndPath("quark", PART + (angry ? "fallback/angry" : "fallback/default"));
        return available.test(fallback) ? fallback : null;
    }

    public static ItemStack renderStack(ItemStack stack) {
        if (!Companion.negotiated() || !ITEM.equals(stack.get(DataComponents.ITEM_MODEL))) return stack;
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        boolean angry = custom != null && custom.copyTag().getBooleanOr("quark:is_angry", false);
        var component = stack.get(DataComponents.CUSTOM_NAME);
        if (component == null && !angry) return stack;
        var name = parse(component == null ? "" : component.getString());
        var models = Minecraft.getInstance().getModelManager();
        var id = model(name, angry, candidate -> !(models.getItemModel(candidate) instanceof MissingItemModel));
        if (id == null) return stack;
        var copy = stack.copy();
        copy.set(DataComponents.ITEM_MODEL, id);
        if (name.enchanted()) copy.set(DataComponents.ENCHANTMENT_GLINT_OVERRIDE, true);
        return copy;
    }

    public static boolean isLabel(ItemStack stack) {
        return Companion.negotiated() && LABEL.equals(stack.get(DataComponents.ITEM_MODEL));
    }

    public static String runeColor(ItemStack stack) {
        var model = stack.get(DataComponents.ITEM_MODEL);
        if (!Companion.negotiated() || !stack.hasFoil() || model == null
                || !model.getNamespace().equals("quark")
                || !(model.equals(ITEM) || model.getPath().startsWith(PART))) return null;
        var name = stack.get(DataComponents.CUSTOM_NAME);
        if (name != null) return parse(name.getString()).rune();
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        return custom == null ? null : parse(custom.copyTag().getStringOr("quark:potato_glint_name", "")).rune();
    }

    public static Component subtitle(Component name) {
        return switch (parse(name.getString()).model()) {
            case "pahimar" -> Component.literal("[WIP]");
            case "soaryn" -> Component.literal("(soon)");
            default -> null;
        };
    }
}
