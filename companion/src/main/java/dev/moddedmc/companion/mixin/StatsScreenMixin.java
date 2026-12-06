package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.NamedStatistics;
import net.minecraft.client.gui.screens.achievement.StatsScreen;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(StatsScreen.class)
abstract class StatsScreenMixin {
    @Inject(method = "init", at = @At("HEAD"))
    private void moddedmc$requestNamedStatistics(CallbackInfo ci) {
        NamedStatistics.request((StatsScreen)(Object)this);
    }
}
