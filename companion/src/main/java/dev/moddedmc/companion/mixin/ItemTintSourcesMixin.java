package dev.moddedmc.companion.mixin;

import com.mojang.serialization.MapCodec;
import dev.moddedmc.companion.BiomePaletteTint;
import dev.moddedmc.companion.EquipmentOverlays;
import net.minecraft.client.color.item.ItemTintSource;
import net.minecraft.client.color.item.ItemTintSources;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ExtraCodecs;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ItemTintSources.class)
abstract class ItemTintSourcesMixin {
    @Shadow @Final private static ExtraCodecs.LateBoundIdMapper<Identifier,
            MapCodec<? extends ItemTintSource>> ID_MAPPER;

    @Inject(method = "bootstrap", at = @At("TAIL"))
    private static void moddedmc$registerTints(CallbackInfo ci) {
        ID_MAPPER.put(Identifier.fromNamespaceAndPath("moddedmc", "biome_palette"), BiomePaletteTint.CODEC);
        ID_MAPPER.put(Identifier.fromNamespaceAndPath("moddedmc", "decoration"), EquipmentOverlays.DecorationTint.CODEC);
    }
}
