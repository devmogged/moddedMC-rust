package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.RecipeChoiceButton;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.multiplayer.ClientCommonPacketListenerImpl;
import net.minecraft.core.Holder;
import net.minecraft.server.dialog.Dialog;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientCommonPacketListenerImpl.class)
abstract class RecipeChoiceDialogMixin {
    @Inject(method = "showDialog(Lnet/minecraft/core/Holder;Lnet/minecraft/client/gui/screens/Screen;)V",
            at = @At("HEAD"), cancellable = true)
    private void moddedmc$openInlineRecipeChoices(Holder<Dialog> dialog, Screen screen, CallbackInfo ci) {
        if (RecipeChoiceButton.showInline(dialog.value(), screen)) ci.cancel();
    }
}
