package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.platform.InputConstants;
import dev.moddedmc.companion.ManagedSlotStyles;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.ContainerInput;
import net.minecraft.world.inventory.Slot;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(AbstractContainerScreen.class)
abstract class ManagedSlotStylesMixin implements ManagedSlotStyles.View {
    @Shadow @Final protected AbstractContainerMenu menu;
    @Shadow protected int leftPos;
    @Shadow protected int topPos;
    @Shadow protected abstract void slotClicked(Slot slot, int index, int button, ContainerInput input);
    @Unique private ManagedSlotStyles moddedmc$slotStyles;
    @Unique private ManagedSlotStyles moddedmc$sweepStyle;
    @Unique private int moddedmc$sweepButton = -1;
    @Unique private int moddedmc$sweepRevision;
    @Unique private long moddedmc$sweepSlots;

    @Override public void moddedmc$attachSlotStyles(ManagedSlotStyles.Open open) {
        if (moddedmc$sweepButton >= 0) moddedmc$sweepSlots = 0;
        moddedmc$slotStyles = new ManagedSlotStyles(open);
    }

    @Override public ManagedSlotStyles moddedmc$slotStyles() { return moddedmc$slotStyles; }

    @Unique private static int moddedmc$button(MouseButtonEvent event) {
        if (event.button() == InputConstants.MOUSE_BUTTON_LEFT) return 0;
        if (event.button() == InputConstants.MOUSE_BUTTON_RIGHT) return 1;
        return -1;
    }

    @Unique private boolean moddedmc$currentSweep() {
        var client = Minecraft.getInstance();
        return moddedmc$sweepStyle == moddedmc$slotStyles && moddedmc$sweepStyle != null
                && client.gui.screen() == (Object) this && client.player != null
                && client.player.containerMenu == menu && menu.getCarried().isEmpty()
                && menu.getStateId() == moddedmc$sweepRevision;
    }

    @Unique private int moddedmc$sweepSlot(MouseButtonEvent event) {
        if (moddedmc$slotStyles == null) return -1;
        for (var slot : menu.slots) {
            if (slot.isActive() && moddedmc$slotStyles.sweepSlot(menu.containerId, slot.index)
                    && event.x() >= leftPos + slot.x && event.x() < leftPos + slot.x + 16
                    && event.y() >= topPos + slot.y && event.y() < topPos + slot.y + 16)
                return slot.index;
        }
        return -1;
    }

    @Inject(method = "mouseClicked", at = @At("HEAD"), cancellable = true)
    private void moddedmc$beginSweep(MouseButtonEvent event, boolean twice,
            CallbackInfoReturnable<Boolean> cir) {
        if (moddedmc$sweepButton >= 0) {
            moddedmc$sweepSlots = 0;
            cir.setReturnValue(true);
            return;
        }
        int button = moddedmc$button(event);
        int slot = moddedmc$sweepSlot(event);
        if (button < 0 || slot < 0 || !menu.getCarried().isEmpty()) return;
        moddedmc$sweepStyle = moddedmc$slotStyles;
        moddedmc$sweepRevision = menu.getStateId();
        if (!moddedmc$currentSweep()) return;
        // The opted-in sample cannot be picked up. Wait for the actual release
        // so a real drag becomes one exact selection rather than cargo quick-craft.
        moddedmc$sweepButton = button;
        moddedmc$sweepSlots = 1L << slot;
        cir.setReturnValue(true);
    }

    @Inject(method = "mouseDragged", at = @At("HEAD"), cancellable = true)
    private void moddedmc$continueSweep(MouseButtonEvent event, double dragX, double dragY,
            CallbackInfoReturnable<Boolean> cir) {
        if (moddedmc$sweepButton < 0) return;
        if (!moddedmc$currentSweep() || moddedmc$button(event) != moddedmc$sweepButton)
            moddedmc$sweepSlots = 0;
        else if (moddedmc$sweepSlots != 0) {
            int slot = moddedmc$sweepSlot(event);
            if (slot >= 0) moddedmc$sweepSlots |= 1L << slot;
        }
        cir.setReturnValue(true);
    }

    @Inject(method = "mouseReleased", at = @At("HEAD"), cancellable = true)
    private void moddedmc$endSweep(MouseButtonEvent event, CallbackInfoReturnable<Boolean> cir) {
        if (moddedmc$sweepButton < 0) return;
        if (moddedmc$button(event) != moddedmc$sweepButton) {
            moddedmc$sweepSlots = 0;
            cir.setReturnValue(true);
            return;
        }
        long mask = moddedmc$currentSweep() ? moddedmc$sweepSlots : 0;
        int button = moddedmc$sweepButton;
        var style = moddedmc$sweepStyle;
        moddedmc$sweepButton = -1;
        moddedmc$sweepSlots = 0;
        moddedmc$sweepStyle = null;
        if (Long.bitCount(mask) == 1) {
            int index = Long.numberOfTrailingZeros(mask);
            var slot = menu.getSlot(index);
            if (slot.isActive() && style.sweepSlot(menu.containerId, index))
                slotClicked(slot, index, button, ContainerInput.PICKUP);
        } else if (mask != 0) {
            style.sendSweep(moddedmc$sweepRevision, mask, button);
        }
        cir.setReturnValue(true);
    }

    @Inject(method = "extractSlot", at = @At("HEAD"), cancellable = true)
    private void moddedmc$emptySample(GuiGraphicsExtractor graphics, Slot slot,
            int mouseX, int mouseY, CallbackInfo ci) {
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
