package dev.moddedmc.companion;

import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;

/** Sprite and hit box for an existing, server-authorized catalogue control. */
record CatalogueButton(int slot, String kind, boolean selected, int x, int y, int width, int height,
                       Identifier texture, int atlasWidth, int atlasHeight, int u, int v,
                       int backgroundU, int backgroundV, int hoverU) {
    static CatalogueButton read(NativeScreens.Position position, ItemStack item, NativeScreens.Layout layout) {
        if (position.role() != NativeScreens.CONTROL) return null;
        var data = item.get(DataComponents.CUSTOM_DATA);
        if (data == null) return null;
        var tag = data.copyTag().getCompoundOrEmpty("moddedmc:catalogue_button");
        String kind = tag.getStringOr("kind", "");
        if (!kind.equals("action") && !kind.equals("focus") && !kind.equals("viewer")) return null;
        int offset = tag.getIntOr("offset_x", 0);
        int w = tag.getIntOr("width", 0), h = tag.getIntOr("height", 0);
        int aw = tag.getIntOr("atlas_width", 0), ah = tag.getIntOr("atlas_height", 0);
        int u = tag.getIntOr("u", -1), v = tag.getIntOr("v", -1);
        int bg = tag.getIntOr("background_u", -1), row = tag.getIntOr("background_v", -1);
        int hover = tag.getIntOr("hover_u", -1);
        if (offset < 0 || w < 1 || h < 1 || offset + (long)w > 16 || h > 16
                || aw < 1 || ah < 1 || aw > 4096 || ah > 4096
                || u < 0 || v < 0 || u > aw - w || v > ah - h
                || bg < 0 || hover < 0 || row < 0 || bg > aw - w || hover > aw - w || row > ah - h) return null;
        String resource = tag.getStringOr("texture", "");
        Identifier texture = resource.length() <= 256 ? Identifier.tryParse(resource) : null;
        if (texture == null || !texture.getPath().startsWith("textures/gui/")
                || !texture.getPath().endsWith(".png") || texture.getPath().contains("..")
                || layout.texture() == null || !layout.texture().resource().startsWith(texture.getNamespace() + ":")) {
            return null;
        }
        if (Minecraft.getInstance().getResourceManager().getResource(texture).isEmpty()) texture = null;
        return new CatalogueButton(position.index(), kind, tag.getBooleanOr("selected", false),
                position.x() + offset, position.y(), w, h, texture, aw, ah, u, v, bg, row, hover);
    }

    boolean visible() {
        return !kind.equals("viewer") || CatalogueSearch.hasViewer();
    }

    boolean contains(double mx, double my) {
        return visible() && mx >= x && mx < x + width && my >= y && my < y + height;
    }

    void draw(GuiGraphicsExtractor graphics, int left, int top, boolean hovered, ItemStack fallback) {
        if (!visible()) return;
        if (texture == null) {
            if (width < 16 || height < 16) {
                int color = hovered ? 0xffffffff : selected ? 0xffbc3333 : 0xff787878;
                graphics.fill(left + x, top + y, left + x + width, top + y + height, color);
            } else {
                graphics.item(fallback, left + x, top + y);
            }
            return;
        }
        graphics.blit(RenderPipelines.GUI_TEXTURED, texture, left + x, top + y, hovered ? hoverU : backgroundU,
                backgroundV, width, height, atlasWidth, atlasHeight, 0xffffffff);
        graphics.blit(RenderPipelines.GUI_TEXTURED, texture, left + x, top + y, u, v,
                width, height, atlasWidth, atlasHeight, 0xffffffff);
    }
}
