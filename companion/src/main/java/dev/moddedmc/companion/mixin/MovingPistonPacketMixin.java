package dev.moddedmc.companion.mixin;

import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.network.protocol.game.ClientboundBlockEntityDataPacket;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntityTypes;
import net.minecraft.world.level.block.piston.PistonMovingBlockEntity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPacketListener.class)
abstract class MovingPistonPacketMixin {
    @Inject(method = "handleBlockEntityData", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/client/multiplayer/ClientLevel;getBlockEntity(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/entity/BlockEntityType;)Ljava/util/Optional;"))
    private void moddedmc$createMovingPiston(ClientboundBlockEntityDataPacket packet, CallbackInfo ci) {
        if (packet.getType() != BlockEntityTypes.PISTON) return;
        var level = Minecraft.getInstance().level;
        var pos = packet.getPos();
        if (level == null || !level.getChunkSource().hasChunk(pos.getX() >> 4, pos.getZ() >> 4)) return;

        var state = level.getBlockState(pos);
        if (state.is(Blocks.MOVING_PISTON) && level.getBlockEntity(pos) == null) {
            // A server-side move can succeed without a matching client-side block event.
            level.setBlockEntity(new PistonMovingBlockEntity(pos, state));
        }
    }
}
