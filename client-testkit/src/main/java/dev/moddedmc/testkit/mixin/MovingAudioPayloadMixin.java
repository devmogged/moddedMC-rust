package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.MovingAudioObservation;
import dev.moddedmc.testkit.Observations;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking.PlayPayloadHandler;
import net.fabricmc.fabric.impl.networking.client.ClientPlayNetworkAddon;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(value = ClientPlayNetworkAddon.class, remap = false)
abstract class MovingAudioPayloadMixin {
    @Inject(method = "receive(Lnet/fabricmc/fabric/api/client/networking/v1/ClientPlayNetworking$PlayPayloadHandler;Lnet/minecraft/network/protocol/common/custom/CustomPacketPayload;)V", at = @At("HEAD"))
    private void testkitEntityAudio(PlayPayloadHandler<?> handler, CustomPacketPayload packet, CallbackInfo ci) {
        if (Observations.ENABLED) MovingAudioObservation.payload(packet);
    }
}
