package dev.moddedmc.testkit.mixin;

import com.mojang.blaze3d.platform.Window;
import dev.moddedmc.testkit.Observations;
import org.lwjgl.sdl.SDLHints;
import org.lwjgl.sdl.SDLVideo;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/** Prevent native activation before the window is created, not after focus is stolen. */
@Mixin(Window.class)
abstract class WindowMixin {
    @ModifyArg(method = "createWindow", at = @At(value = "INVOKE",
        target = "Lcom/mojang/renderpearl/api/device/GpuBackend;createWindow(Ljava/lang/String;IIJ)J"), index = 3)
    private long testkitNonActivating(long flags) {
        if (System.getenv("MODDEDMC_TESTKIT_TOKEN") == null ||
                System.getenv("MODDEDMC_TESTKIT_RUN_DIR") == null) return flags;
        if (!SDLHints.SDL_SetHint(SDLHints.SDL_HINT_WINDOW_ACTIVATE_WHEN_SHOWN, "0") ||
                !SDLHints.SDL_SetHint(SDLHints.SDL_HINT_WINDOW_ACTIVATE_WHEN_RAISED, "0")) {
            throw new IllegalStateException("Cannot establish non-activating test window");
        }
        return flags | SDLVideo.SDL_WINDOW_NOT_FOCUSABLE;
    }

    @Inject(method = "createWindow", at = @At("RETURN"))
    private void testkitWindowCreated(CallbackInfoReturnable<Long> cir) {
        if (Observations.ENABLED) Observations.window(cir.getReturnValue());
    }
}
