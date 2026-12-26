package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ConditionalItemTooltips;
import dev.moddedmc.companion.GridHistory;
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
        var stack = (ItemStack) (Object) this;
        var lines = ConditionalItemTooltips.append(stack, context, cir.getReturnValue());
        var detailed = GridHistory.append(stack, lines == null ? cir.getReturnValue() : lines);
        if (detailed != null) lines = detailed;
        if (lines != null) cir.setReturnValue(lines);
    }
}
