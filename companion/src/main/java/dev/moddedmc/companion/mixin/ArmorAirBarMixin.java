package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.ArmorCatalog;
import dev.moddedmc.companion.Companion;
import java.util.function.Consumer;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.TooltipFlag;
import net.minecraft.world.item.component.TooltipDisplay;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ItemStack.class)
abstract class ArmorAirBarMixin {
    @Inject(method = "isBarVisible", at = @At("HEAD"), cancellable = true)
    private void moddedmc$airBarVisible(CallbackInfoReturnable<Boolean> result) {
        ItemStack stack = (ItemStack) (Object) this;
        if (ArmorCatalog.airBar(stack) != null || ArmorCatalog.toolAirBar(stack) != null) {
            result.setReturnValue(true);
        } else {
            var energy = Companion.itemEnergyGauge(stack);
            var gauge = Companion.itemGauge(stack);
            if (energy != null) result.setReturnValue(energy.amount(stack).isPresent());
            else if (gauge != null) result.setReturnValue(gauge.amount(stack) > 0);
        }
    }

    @Inject(method = "getBarWidth", at = @At("HEAD"), cancellable = true)
    private void moddedmc$airBarWidth(CallbackInfoReturnable<Integer> result) {
        ItemStack stack = (ItemStack) (Object) this;
        var bar = ArmorCatalog.airBar(stack);
        var tool = ArmorCatalog.toolAirBar(stack);
        if (bar != null) {
            result.setReturnValue(bar.width(stack));
        } else if (tool != null) {
            result.setReturnValue(tool.width());
        } else {
            var energy = Companion.itemEnergyGauge(stack);
            var gauge = Companion.itemGauge(stack);
            if (energy != null) {
                var amount = energy.amount(stack);
                result.setReturnValue(amount.isPresent() ? energy.width(amount.getAsLong()) : 0);
            } else if (gauge != null) result.setReturnValue(gauge.width(gauge.amount(stack)));
        }
    }

    @Inject(method = "getBarColor", at = @At("HEAD"), cancellable = true)
    private void moddedmc$airBarColor(CallbackInfoReturnable<Integer> result) {
        ItemStack stack = (ItemStack) (Object) this;
        var bar = ArmorCatalog.airBar(stack);
        var tool = ArmorCatalog.toolAirBar(stack);
        if (bar != null) {
            result.setReturnValue(bar.color());
        } else if (tool != null) {
            result.setReturnValue(tool.color());
        } else {
            var energy = Companion.itemEnergyGauge(stack);
            var gauge = Companion.itemGauge(stack);
            if (energy != null) {
                var amount = energy.amount(stack);
                result.setReturnValue(amount.isPresent() ? energy.color(amount.getAsLong()) : 0);
            } else if (gauge != null) result.setReturnValue(gauge.color(gauge.amount(stack)));
        }
    }

    @Inject(method = "addDetailsToTooltip", at = @At("HEAD"))
    private void moddedmc$gaugeTooltip(Item.TooltipContext context, TooltipDisplay display,
            Player player, TooltipFlag flag, Consumer<Component> tooltip, CallbackInfo ci) {
        ItemStack stack = (ItemStack) (Object) this;
        var energy = Companion.itemEnergyGauge(stack);
        var gauge = Companion.itemGauge(stack);
        if (energy != null) {
            energy.amount(stack).ifPresent(amount -> tooltip.accept(energy.tooltip(amount)));
        } else if (gauge != null && gauge.wear() == null) {
            tooltip.accept(gauge.tooltip(gauge.amount(stack)));
        }
    }
}
