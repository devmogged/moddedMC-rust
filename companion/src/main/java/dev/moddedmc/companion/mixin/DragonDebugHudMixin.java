package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.DragonDebug;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class DragonDebugHudMixin {
    @Inject(method="extractRenderState",at=@At("TAIL"))
    private void moddedmc$debug(GuiGraphicsExtractor graphics,DeltaTracker delta,CallbackInfo ci) {
        DragonDebug.drawHud(graphics);
    }
}
