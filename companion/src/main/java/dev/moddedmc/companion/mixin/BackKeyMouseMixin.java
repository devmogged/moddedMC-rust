package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import dev.moddedmc.companion.BackKey;
import net.minecraft.client.MouseHandler;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.MouseButtonEvent;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

@Mixin(MouseHandler.class)
abstract class BackKeyMouseMixin {
    @WrapOperation(method = "onButton", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/gui/screens/Screen;mouseClicked(Lnet/minecraft/client/input/MouseButtonEvent;Z)Z"))
    private boolean moddedmc$backButton(Screen screen, MouseButtonEvent event, boolean doubleClick,
                                       Operation<Boolean> original) {
        String before = BackKey.binding();
        boolean handled = original.call(screen, event, doubleClick);
        return BackKey.mouse(screen, event, before) || handled;
    }
}
