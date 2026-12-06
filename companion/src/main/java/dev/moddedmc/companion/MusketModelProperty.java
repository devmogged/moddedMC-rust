package dev.moddedmc.companion;

import com.mojang.serialization.MapCodec;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperty;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;

public enum MusketModelProperty implements ConditionalItemModelProperty {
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
