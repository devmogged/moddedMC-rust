package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ManagedSlotStyles;
import dev.moddedmc.companion.ToolboxScreenPresentation;
import dev.moddedmc.companion.WideMenuCounts;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(AbstractContainerScreen.class)
public abstract class WideMenuCountMixin {
    @Shadow @Final protected AbstractContainerMenu menu;

    @Redirect(method = "extractSlot", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/gui/GuiGraphicsExtractor;itemDecorations(Lnet/minecraft/client/gui/Font;Lnet/minecraft/world/item/ItemStack;IILjava/lang/String;)V"))
    private void moddedmc$exactCount(GuiGraphicsExtractor graphics, Font font, ItemStack stack,
            int x, int y, String label, GuiGraphicsExtractor originalGraphics, Slot slot,
            int mouseX, int mouseY) {
        // View-only samples use the original full item art without a paid stack-count decoration.
        if (this instanceof ManagedSlotStyles.View view && view.moddedmc$slotStyles() != null
                && view.moddedmc$slotStyles().get(slot) != null) return;
        String toolbox = stack.isEmpty() ? null : ToolboxScreenPresentation.count(this, slot, label);
        if (toolbox != null) {
            graphics.itemDecorations(font, stack, x, y, toolbox);
            ToolboxScreenPresentation.decorated(this, slot, toolbox, mouseX, mouseY);
            return;
        }
        long count = WideMenuCounts.count(menu, slot.index);
        if (stack.isEmpty() || count <= stack.getCount() || label != null) {
            graphics.itemDecorations(font, stack, x, y, label);
            return;
        }
        // Preserve durability and other decorations, replacing only the quantity.
        graphics.itemDecorations(font, stack, x, y, "");
        String exact = Long.toString(count);
        int width = font.width(exact);
        float scale = Math.min(1f, 16f / Math.max(1, width));
        var pose = graphics.pose();
        pose.pushMatrix();
        pose.translate(x + 17 - width * scale, y + 16 - 9 * scale);
        pose.scale(scale, scale);
        graphics.text(font, exact, 0, 0, 0xffffffff, true);
        pose.popMatrix();
    }
}
