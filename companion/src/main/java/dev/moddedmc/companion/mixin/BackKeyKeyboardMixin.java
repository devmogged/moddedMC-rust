package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import dev.moddedmc.companion.BackKey;
import dev.moddedmc.companion.PlayerActions;
import net.minecraft.client.KeyboardHandler;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(KeyboardHandler.class)
abstract class BackKeyKeyboardMixin {
    @WrapOperation(method = "keyPress", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/gui/screens/Screen;keyPressed(Lnet/minecraft/client/input/KeyEvent;)Z"))
    private boolean moddedmc$backKey(Screen screen, KeyEvent event, Operation<Boolean> original) {
        if (PlayerActions.merchantKey(screen, event) || PlayerActions.inventoryHoverKey(screen, event)) return true;
        boolean handled = original.call(screen, event);
        return BackKey.keyboard(screen, event) || handled;
    }
}
