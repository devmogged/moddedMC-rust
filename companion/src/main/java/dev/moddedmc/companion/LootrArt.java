package dev.moddedmc.companion;

import java.util.regex.Pattern;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.Sheets;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.sprite.SpriteId;
import net.minecraft.core.component.DataComponents;
import net.minecraft.data.AtlasIds;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;

/** Optional release artwork from the verified server resource pack. */
public final class LootrArt {
    private static final Pattern QUARK_CHEST = Pattern.compile("(trapped_)?lootr_([a-z_]+)_chest");

    private LootrArt() {}

    /** The release's special chest/shulker and barrel models select the vanilla
     * texture for every display context when the local option is enabled. */
    static Identifier vanillaItemModel(Identifier model) {
        if (model == null || !model.getNamespace().equals("lootr")) return null;
        return switch (model.getPath()) {
            case "chest", "trapped_chest", "copper_chest", "exposed_copper_chest",
                    "weathered_copper_chest", "oxidized_copper_chest", "shulker_box", "barrel" ->
                    Identifier.fromNamespaceAndPath("minecraft", model.getPath());
            default -> null;
        };
    }

    public static ItemStack renderStack(ItemStack stack) {
        if (!Companion.negotiated() || !BlockEntityPresentation.vanillaLootrTextures()) return stack;
        var model = vanillaItemModel(stack.get(DataComponents.ITEM_MODEL));
        if (model == null) return stack;
        var copy = stack.copy();
        copy.set(DataComponents.ITEM_MODEL, model);
        return copy;
    }

    static boolean hasBlockTexture(String path) {
        var id = Identifier.fromNamespaceAndPath("lootr", path);
        return Minecraft.getInstance().getAtlasManager().getAtlasOrThrow(AtlasIds.BLOCKS)
                .getSprite(id).contents().name().equals(id);
    }

    public static TextureAtlasSprite texture(Identifier atlas, String path) {
        var id = Identifier.fromNamespaceAndPath("lootr", path);
        var sprite = Minecraft.getInstance().getAtlasManager().get(new SpriteId(atlas, id));
        return sprite.contents().name().equals(id) ? sprite : null;
    }

    public static SpriteId sprite(Identifier atlas, String path) {
        return texture(atlas, path) == null ? null
                : new SpriteId(atlas, Identifier.fromNamespaceAndPath("lootr", path));
    }

    public static SpriteId chest(String kind, boolean claimed) {
        String skin = switch (kind) {
            case "trapped_chest" -> "trapped";
            case "copper_chest" -> "copper";
            case "exposed_copper_chest" -> "copper_exposed";
            case "weathered_copper_chest" -> "copper_weathered";
            case "oxidized_copper_chest" -> "copper_oxidized";
            default -> "normal";
        };
        return sprite(Sheets.CHEST_SHEET, "entity/chest/" + skin + (claimed ? "_opened" : ""));
    }

    record QuarkChest(String material, boolean trapped) {
        SpriteId sprite(boolean claimed, boolean vanilla) {
            String skin;
            if (vanilla) skin = trapped ? "trap" : "normal";
            else if (trapped) skin = claimed ? "lootr_trap_opened" : "lootr_trap";
            else skin = claimed ? "lootr_opened" : "lootr_normal";
            String folder = vanilla ? "entity/chest/quark_variant_chests/" : "quark_variant_chests/";
            var id = Identifier.fromNamespaceAndPath("quark", folder + material + "/" + skin);
            var sprite = new SpriteId(Sheets.CHEST_SHEET, id);
            var actual = Minecraft.getInstance().getAtlasManager().get(sprite);
            return actual.contents().name().equals(id) ? sprite : null;
        }
    }

    static QuarkChest quarkChest(Identifier kind) {
        if (!kind.getNamespace().equals("quark")) return null;
        var match = QUARK_CHEST.matcher(kind.getPath());
        return match.matches() ? new QuarkChest(match.group(2), match.group(1) != null) : null;
    }

    public static SpriteId shulker(boolean claimed) {
        return sprite(Sheets.SHULKER_SHEET, "entity/shulker_box/normal" + (claimed ? "_opened" : ""));
    }

    public static SpriteId pot(boolean claimed) {
        return sprite(Sheets.DECORATED_POT_SHEET, "entity/pot/normal" + (claimed ? "_opened" : ""));
    }

    static BakedQuad replace(BakedQuad quad, String path) {
        var replacement = texture(quad.materialInfo().sprite().atlasLocation(), path);
        return replacement == null ? quad : ConnectedTextures.retile(quad, replacement, 0, 1);
    }
}
