package dev.moddedmc.companion.mixin;

import com.mojang.serialization.MapCodec;
import dev.moddedmc.companion.BiomePaletteTint;
import dev.moddedmc.companion.EquipmentOverlays;
import net.minecraft.client.color.item.ItemTintSource;
import net.minecraft.client.color.item.ItemTintSources;
import net.minecraft.core.Registry;
import net.minecraft.core.WritableRegistry;
import net.minecraft.resources.Identifier;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ItemTintSources.class)
abstract class ItemTintSourcesMixin {
    @Inject(method = "bootstrap", at = @At("TAIL"))
    private static void moddedmc$registerTints(WritableRegistry<MapCodec<? extends ItemTintSource>> registry, CallbackInfo ci) {
        Registry.register(registry, Identifier.fromNamespaceAndPath("moddedmc", "biome_palette"), BiomePaletteTint.CODEC);
        Registry.register(registry, Identifier.fromNamespaceAndPath("moddedmc", "decoration"), EquipmentOverlays.DecorationTint.CODEC);
    }
}
