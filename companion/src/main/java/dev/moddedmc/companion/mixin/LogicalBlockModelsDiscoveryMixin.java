package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.LogicalBlockModels;
import net.minecraft.client.resources.model.ModelDiscovery;
import net.minecraft.client.resources.model.ResolvableModel;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ModelDiscovery.class)
abstract class LogicalBlockModelsDiscoveryMixin {
    @Shadow
    public abstract void addRoot(ResolvableModel model);

    @Inject(method = "resolve", at = @At("HEAD"))
    private void moddedmc$addLogicalModelRoots(CallbackInfoReturnable<?> cir) {
        LogicalBlockModels.addRoots(this::addRoot);
    }
}
