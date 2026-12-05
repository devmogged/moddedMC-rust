package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.SoundVolumes;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.network.protocol.game.ClientboundSoundEntityPacket;
import net.minecraft.network.protocol.game.ClientboundSoundPacket;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(ClientPacketListener.class)
abstract class SoundVolumeMixin {
    @Redirect(method = "handleSoundEvent", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/network/protocol/game/ClientboundSoundPacket;getVolume()F"))
    private float moddedmc$blockSoundVolume(ClientboundSoundPacket packet) {
        return SoundVolumes.volume(packet.getSound().value().location(), packet.getSource(), packet.getVolume());
    }

    @Redirect(method = "handleSoundEntityEvent", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/network/protocol/game/ClientboundSoundEntityPacket;getVolume()F"))
    private float moddedmc$entitySoundVolume(ClientboundSoundEntityPacket packet) {
        return SoundVolumes.volume(packet.getSound().value().location(), packet.getSource(), packet.getVolume());
    }
}
