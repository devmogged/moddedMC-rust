package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.Companion;
import net.minecraft.core.BlockPos;
import net.minecraft.world.InteractionResult;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.NoteBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.BlockHitResult;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(NoteBlock.class)
abstract class NoteBlockCarrierMixin {
    @Inject(method = "useWithoutItem", at = @At("HEAD"), cancellable = true)
    private void moddedmc$passCarrierUse(BlockState state, Level level, BlockPos pos, Player player,
            BlockHitResult hit, CallbackInfoReturnable<InteractionResult> result) {
        if (level.isClientSide() && Companion.isNoteCarrier(state)) {
            // Vanilla still sends the ordinary main-hand block request. Let its
            // normal hand loop continue; the server owns precedence and deduplication.
            result.setReturnValue(InteractionResult.PASS);
        }
    }
}
