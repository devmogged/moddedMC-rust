package dev.moddedmc.companion;

import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.properties.numeric.RangeSelectItemModelProperty;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.world.entity.ItemOwner;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomModelData;

/** Selects an inventory model from a portable block's saved amount and server-configured capacity. */
public record BlockEntityFraction(String key, int capacityIndex, float empty) implements RangeSelectItemModelProperty {
    public static final MapCodec<BlockEntityFraction> CODEC = RecordCodecBuilder.mapCodec(instance -> instance.group(
            Codec.string(1, 128).fieldOf("key").forGetter(BlockEntityFraction::key),
            Codec.intRange(0, 63).fieldOf("capacity_index").forGetter(BlockEntityFraction::capacityIndex),
            Codec.floatRange(0f, 1f).fieldOf("empty").forGetter(BlockEntityFraction::empty)
    ).apply(instance, BlockEntityFraction::new));

    @Override
    public float get(ItemStack stack, ClientLevel level, ItemOwner owner, int seed) {
        var data = stack.get(DataComponents.BLOCK_ENTITY_DATA);
        if (data == null) return empty;
        return fraction(data.copyTagWithoutId(), stack.getOrDefault(DataComponents.CUSTOM_MODEL_DATA, CustomModelData.EMPTY));
    }

    float fraction(CompoundTag wire, CustomModelData model) {
        var payload = wire.getCompound("moddedmc:native_block_entity_data").orElse(null);
        if (payload == null) return empty;
        long amount = payload.getLongOr(key, 0L);
        Float capacity = model.getFloat(capacityIndex);
        if (amount <= 0 || capacity == null || !(capacity > 0) || !Float.isFinite(capacity)) return empty;
        return Math.min(1f, (float) amount / capacity);
    }

    @Override
    public MapCodec<BlockEntityFraction> type() {
        return CODEC;
    }
}
