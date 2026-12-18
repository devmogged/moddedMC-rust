package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CompactEntityAnimation;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.network.protocol.game.ClientboundEntityPositionSyncPacket;
import net.minecraft.network.protocol.game.ClientboundMoveEntityPacket;
import net.minecraft.network.protocol.game.ClientboundRemoveEntitiesPacket;
import net.minecraft.network.protocol.game.ClientboundRespawnPacket;
import net.minecraft.network.protocol.game.ClientboundTeleportEntityPacket;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPacketListener.class)
abstract class CompactEntityAnimationMixin {
    @Shadow
    private ClientLevel level;

    @Inject(method = "handleMoveEntity", at = @At("TAIL"))
    private void moddedmc$trackCompactMove(ClientboundMoveEntityPacket packet, CallbackInfo ci) {
        if (Minecraft.getInstance().isSameThread() && this.level != null) {
            CompactEntityAnimation.onMovePacket(packet, packet.getEntity(this.level));
        }
    }

    @Inject(method = "handleTeleportEntity", at = @At("TAIL"))
    private void moddedmc$resetOnTeleport(ClientboundTeleportEntityPacket packet, CallbackInfo ci) {
        if (Minecraft.getInstance().isSameThread()) {
            CompactEntityAnimation.onResetEntity(packet.id());
        }
    }

    @Inject(method = "handleEntityPositionSync", at = @At("TAIL"))
    private void moddedmc$resetOnPositionSync(ClientboundEntityPositionSyncPacket packet, CallbackInfo ci) {
        if (Minecraft.getInstance().isSameThread()) {
            CompactEntityAnimation.onResetEntity(packet.id());
        }
    }

    @Inject(method = "handleRemoveEntities", at = @At("TAIL"))
    private void moddedmc$resetOnRemove(ClientboundRemoveEntitiesPacket packet, CallbackInfo ci) {
        if (Minecraft.getInstance().isSameThread()) {
            packet.entityIds().forEach(CompactEntityAnimation::onResetEntity);
        }
    }

    @Inject(method = "handleRespawn", at = @At("TAIL"))
    private void moddedmc$resetOnRespawn(ClientboundRespawnPacket packet, CallbackInfo ci) {
        if (Minecraft.getInstance().isSameThread()) {
            CompactEntityAnimation.onRespawn();
        }
    }
}
