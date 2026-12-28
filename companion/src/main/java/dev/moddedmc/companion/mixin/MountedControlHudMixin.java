package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.BacktankHud;
import dev.moddedmc.companion.PlayerActions;
import dev.moddedmc.companion.TrainCabHud;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class MountedControlHudMixin {
    @Inject(method = "extractRenderState", at = @At("TAIL"))
    private void moddedmc$mountTips(GuiGraphicsExtractor graphics, CallbackInfo ci) {
        BacktankHud.draw(graphics);
        PlayerActions.drawMountTips(graphics);
        TrainCabHud.draw(graphics, graphics.partialTicks());
        dev.moddedmc.companion.rig.MountedAbilityHud.draw(graphics, graphics.partialTicks());
    }
}
