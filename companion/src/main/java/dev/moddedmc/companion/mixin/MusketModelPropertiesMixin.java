package dev.moddedmc.companion.mixin;

import com.mojang.serialization.MapCodec;
import dev.moddedmc.companion.MusketPresentation;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperties;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperty;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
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
    }
}

enum MusketModelProperty implements ConditionalItemModelProperty {
    LOADED, LOADING, AIMING;

    private final MapCodec<MusketModelProperty> codec = MapCodec.unit(this);

    @Override public boolean get(ItemStack stack, ClientLevel level, LivingEntity entity, int seed, ItemDisplayContext context) {
        return switch (this) {
            case LOADED -> MusketPresentation.loaded(stack);
            case LOADING -> entity != null && entity.isUsingItem() && entity.getUseItem() == stack;
            case AIMING -> MusketPresentation.aiming(entity, stack);
        };
    }

    @Override public MapCodec<MusketModelProperty> type() {
        return codec;
    }
}
