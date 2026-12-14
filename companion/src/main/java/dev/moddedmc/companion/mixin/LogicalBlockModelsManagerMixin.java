package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.LogicalBlockModels;
import java.util.concurrent.Executor;
import net.minecraft.client.resources.model.ModelManager;
import net.minecraft.server.packs.resources.PreparableReloadListener;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ModelManager.class)
abstract class LogicalBlockModelsManagerMixin {
    @Inject(method = "reload", at = @At("HEAD"))
    private void moddedmc$prepareLogicalModels(
            PreparableReloadListener.SharedState sharedState,
            Executor backgroundExecutor,
            PreparableReloadListener.PreparationBarrier barrier,
            Executor gameExecutor,
            CallbackInfoReturnable<?> cir) {
        LogicalBlockModels.prepare(sharedState.resourceManager());
    }

    @Inject(method = "apply", at = @At("TAIL"))
    private void moddedmc$applyLogicalModels(CallbackInfo ci) {
        LogicalBlockModels.applyStaged();
    }
}
