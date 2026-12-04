package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.CaptureState;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.GameRenderer;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

/** Fabric's direct screenshot extraction skips the normal frame gizmo collector. */
@Mixin(targets = "net.fabricmc.fabric.impl.client.gametest.context.ClientGameTestContextImpl", remap = false)
abstract class GameTestScreenshotMixin {
    @Redirect(method = "lambda$doTakeScreenshot$2", at = @At(value = "INVOKE",
        target = "Lnet/minecraft/client/renderer/GameRenderer;extract(Lnet/minecraft/client/DeltaTracker;Z)V"),
        remap = false)
    private static void testkitCaptureHitboxes(GameRenderer renderer, DeltaTracker delta, boolean renderLevel) {
        if (!CaptureState.showHitboxes) {
            renderer.extract(delta, renderLevel);
            return;
        }
        try (var ignored = Minecraft.getInstance().levelExtractor.collectPerFrameMainThreadGizmos()) {
            renderer.extract(delta, renderLevel);
        }
    }
}
