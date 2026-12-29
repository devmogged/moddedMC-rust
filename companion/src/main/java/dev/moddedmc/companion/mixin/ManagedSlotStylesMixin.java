package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.platform.InputConstants;
import dev.moddedmc.companion.ManagedSlotStyles;
import net.minecraft.client.gui.components.inventory.SlotGroup;
import net.minecraft.client.gui.components.inventory.SlotWidget;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.ContainerInput;
import org.jspecify.annotations.Nullable;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(AbstractContainerScreen.class)
abstract class ManagedSlotStylesMixin extends Screen implements ManagedSlotStyles.View {
    @Shadow @Final protected AbstractContainerMenu menu;
    @Shadow protected abstract void slotClicked(@Nullable SlotWidget slot, int index, int button, ContainerInput action);
    @Unique private ManagedSlotStyles moddedmc$slotStyles;

    protected ManagedSlotStylesMixin(Component title) { super(title); }

    @Override public void moddedmc$attachSlotStyles(ManagedSlotStyles.Open open) {
        moddedmc$cancelSweep();
        moddedmc$slotStyles = new ManagedSlotStyles(open);
    }

    @Override public ManagedSlotStyles moddedmc$slotStyles() { return moddedmc$slotStyles; }

    @Unique private void moddedmc$cancelSweep() {
        if (moddedmc$slotStyles != null) moddedmc$slotStyles.settingsSweep().cancel();
    }

    @Unique private boolean moddedmc$sweepCurrent() {
        return moddedmc$slotStyles != null && minecraft != null && minecraft.player != null
                && minecraft.gui.screen() == this && minecraft.player.containerMenu == menu
                && !minecraft.player.isSpectator();
    }

    @Unique private int moddedmc$sweepButton(MouseButtonEvent event) {
        return event.button() == InputConstants.MOUSE_BUTTON_LEFT ? 0
                : event.button() == InputConstants.MOUSE_BUTTON_RIGHT ? 1 : -1;
    }

    @Unique private SlotWidget moddedmc$sweepHover(MouseButtonEvent event) {
        // A real widget hit, not interpolation, layout assumptions, or a title test.
        var child = getChildAt(event.x(), event.y()).orElse(null);
        if (!(child instanceof SlotGroup group)) return null;
        for (var widget : group.children()) {
            if (widget.isMouseOver(event.x(), event.y())
                    && moddedmc$slotStyles.settingsSweepState(menu.containerId, widget.slot()) != 0)
                return widget;
        }
        return null;
    }

    @Unique private SlotWidget moddedmc$sweepWidget(int index) {
        if (index < 0 || index >= menu.slots.size()) return null;
        var slot = menu.getSlot(index);
        for (var child : children()) {
            if (!(child instanceof SlotGroup group)) continue;
            for (var widget : group.children()) if (widget.slot() == slot) return widget;
        }
        return null;
    }

    @Unique private void moddedmc$nextSweep(boolean tick) {
        if (!moddedmc$sweepCurrent()) {
            if (moddedmc$slotStyles != null) moddedmc$slotStyles.settingsSweep().abort();
            return;
        }
        var next = moddedmc$slotStyles.settingsSweep().next(menu, tick);
        if (next == null) return;
        var widget = moddedmc$sweepWidget(next.slot());
        if (widget == null || !widget.slot().isActive()) {
            moddedmc$slotStyles.settingsSweep().abort();
            return;
        }
        // Keep the existing native read-only GhostClick/Pickup authority.
        // There is no vanilla QuickCraft, fake slot or new packet here.
        slotClicked(widget, next.slot(), next.button(), ContainerInput.PICKUP);
    }

    @Inject(method = "mouseClicked", at = @At("HEAD"), cancellable = true)
    private void moddedmc$beginSweep(MouseButtonEvent event, boolean twice, CallbackInfoReturnable<Boolean> cir) {
        if (!moddedmc$sweepCurrent()) {
            moddedmc$cancelSweep();
            return;
        }
        var sweep = moddedmc$slotStyles.settingsSweep();
        if (sweep.capturing()) {
            // A second simultaneous press must not abandon the captured drag
            // or leak a vanilla QuickCraft gesture before its release.
            cir.setReturnValue(true);
            return;
        }
        int button = moddedmc$sweepButton(event);
        if (button < 0 || twice || event.hasShiftDown() || event.hasControlDown()
                || event.hasAltDown() || !menu.getCarried().isEmpty()) {
            sweep.interrupt();
            return;
        }
        var widget = moddedmc$sweepHover(event);
        if (widget == null) {
            sweep.interrupt();
            return;
        }
        sweep.begin(button);
        sweep.visit(menu.containerId, widget.slot());
        moddedmc$nextSweep(false);
        cir.setReturnValue(true);
    }

    @Inject(method = "mouseDragged", at = @At("HEAD"), cancellable = true)
    private void moddedmc$dragSweep(MouseButtonEvent event, double dx, double dy, CallbackInfoReturnable<Boolean> cir) {
        if (!moddedmc$sweepCurrent()) {
            boolean captured = moddedmc$slotStyles != null
                    && moddedmc$slotStyles.settingsSweep().dragging(moddedmc$sweepButton(event));
            if (moddedmc$slotStyles != null) moddedmc$slotStyles.settingsSweep().abort();
            if (captured) cir.setReturnValue(true);
            return;
        }
        var sweep = moddedmc$slotStyles.settingsSweep();
        if (!sweep.dragging(moddedmc$sweepButton(event))) return;
        var widget = moddedmc$sweepHover(event);
        if (widget != null) sweep.visit(menu.containerId, widget.slot());
        cir.setReturnValue(true);
    }

    @Inject(method = "mouseReleased", at = @At("HEAD"), cancellable = true)
    private void moddedmc$finishSweep(MouseButtonEvent event, CallbackInfoReturnable<Boolean> cir) {
        if (moddedmc$slotStyles != null
                && moddedmc$slotStyles.settingsSweep().release(moddedmc$sweepButton(event))) {
            if (!moddedmc$sweepCurrent()) moddedmc$cancelSweep();
            cir.setReturnValue(true);
        }
    }

    @Inject(method = "containerTick", at = @At("TAIL"))
    private void moddedmc$tickSweep(CallbackInfo ci) { moddedmc$nextSweep(true); }

    @Inject(method = "onClose", at = @At("HEAD"))
    private void moddedmc$closingSweep(CallbackInfo ci) { moddedmc$cancelSweep(); }

    @Inject(method = "removed", at = @At("HEAD"))
    private void moddedmc$removedSweep(CallbackInfo ci) { moddedmc$cancelSweep(); }
}
