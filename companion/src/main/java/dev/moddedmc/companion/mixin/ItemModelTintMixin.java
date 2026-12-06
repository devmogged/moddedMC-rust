package dev.moddedmc.companion.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import com.llamalad7.mixinextras.sugar.Local;
import dev.moddedmc.companion.Companion;
import it.unimi.dsi.fastutil.ints.IntList;
import net.minecraft.client.color.item.ItemTintSource;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.CuboidItemModelWrapper;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemStack;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

/** Keep the vanilla constant fallback; substitute contextual colors before model identity is recorded. */
@Mixin(CuboidItemModelWrapper.class)
abstract class ItemModelTintMixin {
    @WrapOperation(method = "update", at = @At(value = "INVOKE", target =
            "Lnet/minecraft/client/color/item/ItemTintSource;calculate(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/client/multiplayer/ClientLevel;Lnet/minecraft/world/entity/LivingEntity;)I"))
    private int moddedmc$itemTint(ItemTintSource source, ItemStack stack, ClientLevel level,
            LivingEntity wearer, Operation<Integer> original, @Local IntList tintLayers) {
        Integer color = Companion.itemModelTint(stack, tintLayers.size(), level);
        return color == null ? original.call(source, stack, level, wearer) : color;
    }
}
