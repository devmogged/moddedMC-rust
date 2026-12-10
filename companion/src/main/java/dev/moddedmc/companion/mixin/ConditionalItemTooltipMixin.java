package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ConditionalItemTooltips;
import java.util.List;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.TooltipFlag;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ItemStack.class)
abstract class ConditionalItemTooltipMixin {
    @Inject(method = "getTooltipLines", at = @At("RETURN"), cancellable = true)
    private void moddedmc$conditionalTooltip(Item.TooltipContext context, Player player, TooltipFlag flag,
            CallbackInfoReturnable<List<Component>> cir) {
        var lines = ConditionalItemTooltips.append((ItemStack) (Object) this, context, cir.getReturnValue());
        if (lines != null) cir.setReturnValue(lines);
    }
}
