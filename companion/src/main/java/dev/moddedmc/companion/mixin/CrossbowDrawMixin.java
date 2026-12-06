package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.EquipmentOverlays;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.CrossbowItem;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.Constant;
import org.spongepowered.asm.mixin.injection.ModifyConstant;

@Mixin(CrossbowItem.class)
public abstract class CrossbowDrawMixin {
    @ModifyConstant(method = "getChargeDuration", constant = @Constant(floatValue = 1.25f))
    private static float moddedmc$configuredChargeSeconds(float original, ItemStack stack, LivingEntity shooter) {
        int ticks = EquipmentOverlays.drawTicks(stack);
        return ticks > 0 ? ticks / 20.0f : original;
    }
}
