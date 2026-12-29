package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ManagedSlotStyles;
import dev.moddedmc.companion.WideMenuCounts;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.inventory.SlotWidget;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(SlotWidget.class)
public abstract class WideMenuCountMixin {
    @Shadow @Final private Slot slot;
    @Shadow @Final protected Minecraft minecraft;

    @Unique private ManagedSlotStyles.Decoration moddedmc$style() {
        if (!slot.isActive() || !(minecraft.gui.screen() instanceof ManagedSlotStyles.View view)) return null;
        var styles = view.moddedmc$slotStyles();
        return styles == null ? null : styles.get(slot);
    }

    @Inject(method = "extractWidgetRenderState", at = @At("HEAD"), cancellable = true)
    private void moddedmc$emptySample(GuiGraphicsExtractor graphics, CallbackInfo ci) {
        var style = moddedmc$style();
        if (style != null && style.sampleOnly()) {
            moddedmc$drawStyle(graphics, style);
            ci.cancel();
        }
    }

    @Inject(method = "extractWidgetRenderState", at = @At("TAIL"))
    private void moddedmc$overlay(GuiGraphicsExtractor graphics, CallbackInfo ci) {
        var style = moddedmc$style();
        if (style != null && !style.sampleOnly()) moddedmc$drawStyle(graphics, style);
    }

    @Unique private void moddedmc$drawStyle(GuiGraphicsExtractor graphics, ManagedSlotStyles.Decoration style) {
        var widget = (SlotWidget) (Object) this;
        int x = widget.getX() + 1;
        int y = widget.getY() + 1;
        int inset = style.inset();
        graphics.fill(x + inset, y + inset, x + 16 - inset, y + 16 - inset, style.color());
    }

    @Redirect(method = "extractWidgetRenderState", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/gui/GuiGraphicsExtractor;itemDecorations(Lnet/minecraft/client/gui/Font;Lnet/minecraft/world/item/ItemStack;IILjava/lang/String;)V"))
    private void moddedmc$exactCount(GuiGraphicsExtractor graphics, Font font, ItemStack stack,
            int x, int y, String label) {
        // View-only samples show the item art without a quantity.
        if (moddedmc$style() != null) return;
        long count = WideMenuCounts.count(minecraft.player.containerMenu, slot.index);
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
