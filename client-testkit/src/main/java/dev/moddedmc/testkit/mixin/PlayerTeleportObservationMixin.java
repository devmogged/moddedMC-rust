package dev.moddedmc.testkit.mixin;

import dev.moddedmc.testkit.Observations;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.network.protocol.game.ClientboundPlayerPositionPacket;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPacketListener.class)
public abstract class PlayerTeleportObservationMixin {
    // The real client skips this invocation entirely while still riding.
    // Sample only the position actually applied to the local player, before
    // either subsequent movement or an unrelated packet can change it.
    @Inject(method = "handleMovePlayer(Lnet/minecraft/network/protocol/game/ClientboundPlayerPositionPacket;)V",
            at = @At(value = "INVOKE",
                    target = "Lnet/minecraft/client/multiplayer/ClientPacketListener;setValuesFromPositionPacket(Lnet/minecraft/world/entity/PositionMoveRotation;Ljava/util/Set;Lnet/minecraft/world/entity/Entity;Z)Z",
                    shift = At.Shift.AFTER), require = 1)
    private void moddedmc$observeAppliedPlayerMove(ClientboundPlayerPositionPacket packet, CallbackInfo ci) {
        Observations.playerTeleportApplied(Minecraft.getInstance());
    }
}
