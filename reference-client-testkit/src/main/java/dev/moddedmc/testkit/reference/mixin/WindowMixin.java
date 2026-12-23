package dev.moddedmc.testkit.reference.mixin;

import com.mojang.blaze3d.platform.Window;
import dev.moddedmc.testkit.reference.ReferenceTestkit;
import org.lwjgl.glfw.GLFW;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Window.class)
abstract class WindowMixin {
    // NeoForge's early window is disabled by the launcher. Its fallback creates
    // the actual GLFW window at this call. Do not activate the owner's desktop.
    @Inject(method = "<init>", at = @At(value = "INVOKE", target =
            "Lnet/neoforged/fml/loading/ImmediateWindowHandler;setupMinecraftWindow(Ljava/util/function/IntSupplier;Ljava/util/function/IntSupplier;Ljava/util/function/Supplier;Ljava/util/function/LongSupplier;)J", remap = false))
    private void referenceWindowHints(CallbackInfo ci) {
        if (ReferenceTestkit.enabled()) {
            // A visible, unfocused window can still become the foreground window
            // during a run. Captures read the render target directly.
            GLFW.glfwWindowHint(GLFW.GLFW_VISIBLE, GLFW.GLFW_FALSE);
            GLFW.glfwWindowHint(GLFW.GLFW_FOCUSED, GLFW.GLFW_FALSE);
            GLFW.glfwWindowHint(GLFW.GLFW_FOCUS_ON_SHOW, GLFW.GLFW_FALSE);
        }
    }
}
