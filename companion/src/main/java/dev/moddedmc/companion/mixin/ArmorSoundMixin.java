package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ArmorCatalog;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.network.protocol.game.ClientboundSoundEntityPacket;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPacketListener.class)
public abstract class ArmorSoundMixin {
    @Inject(method = "handleSoundEntityEvent", at = @At("TAIL"))
    private void moddedmc$armorSound(ClientboundSoundEntityPacket packet, CallbackInfo ci) {
        ArmorCatalog.sound(packet);
    }
}
