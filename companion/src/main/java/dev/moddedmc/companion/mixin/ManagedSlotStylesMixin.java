package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ManagedSlotStyles;
import dev.moddedmc.companion.PackScreen;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.world.inventory.Slot;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(AbstractContainerScreen.class)
abstract class ManagedSlotStylesMixin implements ManagedSlotStyles.View {
    @Unique private ManagedSlotStyles moddedmc$slotStyles;

    @Override public void moddedmc$attachSlotStyles(ManagedSlotStyles.Open open) {
        moddedmc$slotStyles = new ManagedSlotStyles(open);
    }

    @Override public ManagedSlotStyles moddedmc$slotStyles() { return moddedmc$slotStyles; }

    @Inject(method = "extractSlot", at = @At("HEAD"), cancellable = true)
    private void moddedmc$emptySample(GuiGraphicsExtractor graphics, Slot slot,
            int mouseX, int mouseY, CallbackInfo ci) {
        if ((Object) this instanceof PackScreen pack && pack.hidesFluidGaugeMarker(slot)) {
            ci.cancel();
            return;
        }
        var style = moddedmc$slotStyles == null ? null : moddedmc$slotStyles.get(slot);
        if (style != null && style.sampleOnly()) {
            moddedmc$drawStyle(graphics, slot, style);
            ci.cancel();
        }
    }

    @Inject(method = "extractSlot", at = @At("TAIL"))
    private void moddedmc$overlay(GuiGraphicsExtractor graphics, Slot slot,
            int mouseX, int mouseY, CallbackInfo ci) {
        var style = moddedmc$slotStyles == null ? null : moddedmc$slotStyles.get(slot);
        if (style != null && !style.sampleOnly()) moddedmc$drawStyle(graphics, slot, style);
    }

    @Unique private static void moddedmc$drawStyle(GuiGraphicsExtractor graphics, Slot slot,
            ManagedSlotStyles.Decoration style) {
        int inset = style.inset();
        graphics.fill(slot.x + inset, slot.y + inset, slot.x + 16 - inset, slot.y + 16 - inset, style.color());
    }
}
