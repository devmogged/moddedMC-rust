package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ponder.PonderIndex;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.TooltipFlag;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

import java.util.List;

/** Adds Ponder's hold-to-open line under items that have scenes. */
@Mixin(ItemStack.class)
abstract class PonderTooltipMixin {
    @Inject(method = "getTooltipLines", at = @At("RETURN"), cancellable = true)
    private void moddedmc$ponderHint(Item.TooltipContext context, Player player, TooltipFlag flag,
            CallbackInfoReturnable<List<Component>> cir) {
        List<Component> lines = PonderIndex.tooltip((ItemStack) (Object) this, cir.getReturnValue());
        if (lines != null) cir.setReturnValue(lines);
    }
}
