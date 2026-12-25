package dev.moddedmc.companion.mixin;

import com.mojang.serialization.MapCodec;
import dev.moddedmc.companion.MusketModelProperty;
import dev.moddedmc.companion.WornCargoModelProperty;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperties;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperty;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ConditionalItemModelProperties.class)
abstract class MusketModelPropertiesMixin {
    @Shadow @Final private static ExtraCodecs.LateBoundIdMapper<Identifier,
            MapCodec<? extends ConditionalItemModelProperty>> ID_MAPPER;

    @Inject(method = "bootstrap", at = @At("TAIL"))
    private static void moddedmc$musketProperties(CallbackInfo ci) {
        ID_MAPPER.put(Identifier.fromNamespaceAndPath("musketmod", "loaded"), MusketModelProperty.LOADED.type());
        ID_MAPPER.put(Identifier.fromNamespaceAndPath("musketmod", "loading"), MusketModelProperty.LOADING.type());
        ID_MAPPER.put(Identifier.fromNamespaceAndPath("musketmod", "aiming"), MusketModelProperty.AIMING.type());
        ID_MAPPER.put(Identifier.fromNamespaceAndPath("quark", "has_items"), WornCargoModelProperty.HAS_ITEMS.type());
    }
}
