package dev.moddedmc.companion.mixin;

import com.mojang.serialization.MapCodec;
import dev.moddedmc.companion.BlockEntityFraction;
import dev.moddedmc.companion.EquipmentOverlays;
import net.minecraft.client.renderer.item.properties.numeric.RangeSelectItemModelProperties;
import net.minecraft.client.renderer.item.properties.numeric.RangeSelectItemModelProperty;
import net.minecraft.core.Registry;
import net.minecraft.core.WritableRegistry;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(RangeSelectItemModelProperties.class)
public abstract class RangeSelectItemModelPropertiesMixin {
    @Inject(method = "bootstrap", at = @At("TAIL"))
    private static void moddedmc$registerProperties(WritableRegistry<MapCodec<? extends RangeSelectItemModelProperty>> registry, CallbackInfo ci) {
        Registry.register(registry, Identifier.fromNamespaceAndPath("moddedmc", "block_entity_fraction"), BlockEntityFraction.CODEC);
        Registry.register(registry, Identifier.fromNamespaceAndPath("moddedmc", "configured_draw"), EquipmentOverlays.ConfiguredDraw.CODEC);
    }
}
