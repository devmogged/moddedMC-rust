package dev.moddedmc.companion.mixin;

import com.mojang.serialization.MapCodec;
import dev.moddedmc.companion.BlockEntityFraction;
import dev.moddedmc.companion.EquipmentOverlays;
import net.minecraft.client.renderer.item.properties.numeric.RangeSelectItemModelProperties;
import net.minecraft.client.renderer.item.properties.numeric.RangeSelectItemModelProperty;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(RangeSelectItemModelProperties.class)
public abstract class RangeSelectItemModelPropertiesMixin {
    @Shadow @Final
    private static ExtraCodecs.LateBoundIdMapper<Identifier, MapCodec<? extends RangeSelectItemModelProperty>> ID_MAPPER;

    @Inject(method = "bootstrap", at = @At("TAIL"))
    private static void moddedmc$registerProperties(CallbackInfo ci) {
        ID_MAPPER.put(Identifier.fromNamespaceAndPath("moddedmc", "block_entity_fraction"), BlockEntityFraction.CODEC);
        ID_MAPPER.put(Identifier.fromNamespaceAndPath("moddedmc", "configured_draw"), EquipmentOverlays.ConfiguredDraw.CODEC);
    }
}
