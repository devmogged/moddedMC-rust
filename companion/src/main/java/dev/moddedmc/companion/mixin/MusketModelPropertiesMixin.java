package dev.moddedmc.companion.mixin;

import com.mojang.serialization.MapCodec;
import dev.moddedmc.companion.MusketModelProperty;
import dev.moddedmc.companion.WornCargoModelProperty;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperties;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperty;
import net.minecraft.core.Registry;
import net.minecraft.core.WritableRegistry;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ConditionalItemModelProperties.class)
abstract class MusketModelPropertiesMixin {
    @Inject(method = "bootstrap", at = @At("TAIL"))
    private static void moddedmc$musketProperties(WritableRegistry<MapCodec<? extends ConditionalItemModelProperty>> registry, CallbackInfo ci) {
        Registry.register(registry, Identifier.fromNamespaceAndPath("musketmod", "loaded"), MusketModelProperty.LOADED.type());
        Registry.register(registry, Identifier.fromNamespaceAndPath("musketmod", "loading"), MusketModelProperty.LOADING.type());
        Registry.register(registry, Identifier.fromNamespaceAndPath("musketmod", "aiming"), MusketModelProperty.AIMING.type());
        Registry.register(registry, Identifier.fromNamespaceAndPath("quark", "has_items"), WornCargoModelProperty.HAS_ITEMS.type());
    }
}
