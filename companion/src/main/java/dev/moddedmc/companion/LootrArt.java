package dev.moddedmc.companion;

import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.Sheets;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.sprite.SpriteId;
import net.minecraft.data.AtlasIds;
import net.minecraft.resources.Identifier;

/** Optional release artwork from the verified server resource pack. */
public final class LootrArt {
    private LootrArt() {}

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
