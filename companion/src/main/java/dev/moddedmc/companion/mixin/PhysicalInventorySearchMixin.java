package dev.moddedmc.companion.mixin;

import com.mojang.blaze3d.platform.InputConstants;
import dev.moddedmc.companion.PhysicalInventorySearch;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.ChestMenu;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.ModifyArgs;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;
import org.spongepowered.asm.mixin.injection.invoke.arg.Args;

@Mixin(AbstractContainerScreen.class)
abstract class PhysicalInventorySearchMixin extends Screen implements PhysicalInventorySearch.View {
    @Shadow @Final protected AbstractContainerMenu menu;
    @Shadow protected int leftPos;
    @Shadow protected int topPos;
    @Shadow @Final protected int imageWidth;
    @Shadow protected abstract void updateSlotWidgets();
    @Unique private PhysicalInventorySearch moddedmc$physicalSearch;

    protected PhysicalInventorySearchMixin(Component title) {
        super(title);
    }

    @Override public void moddedmc$attachPhysicalSearch(PhysicalInventorySearch.Open open) {
        if (moddedmc$physicalSearch != null || !(menu instanceof ChestMenu chest)) return;
        var search = new PhysicalInventorySearch(chest, open, this::updateSlotWidgets);
        if (!search.supported()) return;
        moddedmc$physicalSearch = search;
        moddedmc$installSearch();
    }

    @Unique private void moddedmc$installSearch() {
        if (moddedmc$physicalSearch != null) {
            addRenderableWidget(moddedmc$physicalSearch.widget(font, leftPos + 7, topPos + 5, imageWidth - 14));
            addRenderableWidget(moddedmc$physicalSearch.noResultsLabel(font, leftPos + 7, topPos + 18));
        }
    }

    @Inject(method = "init", at = @At("TAIL"))
    private void moddedmc$restoreSearch(CallbackInfo ci) {
        moddedmc$installSearch();
    }

    // Use the actual vanilla title label coordinates. Never change a screen
    // without this exact physical-search attachment.
    @ModifyArgs(method = "extractLabels", at = @At(value = "INVOKE", ordinal = 0,
            target = "Lnet/minecraft/client/gui/GuiGraphicsExtractor;text(Lnet/minecraft/client/gui/Font;Lnet/minecraft/network/chat/Component;IIIZ)V"))
    private void moddedmc$physicalSearchTitle(Args args) {
        if (moddedmc$physicalSearch != null)
            args.set(1, moddedmc$physicalSearch.visibleTitle(font, args.get(1), leftPos, args.get(2)));
    }

    @Inject(method = "containerTick", at = @At("TAIL"))
    private void moddedmc$tickSearch(CallbackInfo ci) {
        if (moddedmc$physicalSearch != null) moddedmc$physicalSearch.tick();
    }

    @Inject(method = "onClose", at = @At("HEAD"))
    private void moddedmc$flushSearchBeforeClose(CallbackInfo ci) {
        if (moddedmc$physicalSearch != null) moddedmc$physicalSearch.current().submit();
    }

    @Inject(method = "removed", at = @At("HEAD"))
    private void moddedmc$removeSearch(CallbackInfo ci) {
        if (moddedmc$physicalSearch != null) {
            moddedmc$physicalSearch.restore();
            moddedmc$physicalSearch = null;
        }
    }

    @Inject(method = "keyPressed", at = @At("HEAD"), cancellable = true)
    private void moddedmc$searchKey(KeyEvent event, CallbackInfoReturnable<Boolean> cir) {
        if (moddedmc$physicalSearch != null && moddedmc$physicalSearch.current().capture(event))
            cir.setReturnValue(true);
    }

    @Inject(method = "mouseClicked", at = @At("HEAD"), cancellable = true)
    private void moddedmc$searchClick(MouseButtonEvent event, boolean twice, CallbackInfoReturnable<Boolean> cir) {
        if (moddedmc$physicalSearch == null) return;
        var search = moddedmc$physicalSearch.current();
        if (!search.physicalContains(event.x(), event.y())) {
            if (search.isFocused()) {
                search.submit();
                setFocused(null);
            }
        } else if (event.button() == InputConstants.MOUSE_BUTTON_LEFT) {
            setFocused(search);
            search.setFocused(true);
            cir.setReturnValue(true);
        } else if (event.button() == InputConstants.MOUSE_BUTTON_RIGHT) {
            search.clearSearch();
            cir.setReturnValue(true);
        }
    }
}
