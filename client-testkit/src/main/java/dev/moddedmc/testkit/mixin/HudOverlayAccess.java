package dev.moddedmc.testkit.mixin;

import net.minecraft.client.gui.Hud;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;

@Mixin(Hud.class)
public interface HudOverlayAccess {
    @Accessor("overlayMessageString") Component testkitOverlayMessage();
    @Accessor("overlayMessageTime") int testkitOverlayTime();
}
