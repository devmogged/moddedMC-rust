package dev.moddedmc.companion;

import com.mojang.serialization.MapCodec;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.properties.conditional.ConditionalItemModelProperty;
import net.minecraft.core.component.DataComponents;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;

/** Original Quark locked appearance condition: actual contents and server config. */
public enum WornCargoModelProperty implements ConditionalItemModelProperty {
    HAS_ITEMS;

    private final MapCodec<WornCargoModelProperty> codec = MapCodec.unit(this);

    @Override public boolean get(ItemStack stack, ClientLevel level, LivingEntity entity,
                                 int seed, ItemDisplayContext context) {
        if (!PlayerActions.wornInventoryLocks(stack)) return false;
        var contents = stack.get(DataComponents.CONTAINER);
        return contents != null && contents.nonEmptyItems().iterator().hasNext();
    }

    @Override public MapCodec<WornCargoModelProperty> type() {
        return codec;
    }
}
