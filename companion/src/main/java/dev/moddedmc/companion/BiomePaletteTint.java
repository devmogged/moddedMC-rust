package dev.moddedmc.companion;

import com.mojang.serialization.Codec;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import java.awt.Color;
import java.util.List;
import net.minecraft.client.color.item.ItemTintSource;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.util.ARGB;
import net.minecraft.world.attribute.EnvironmentAttributes;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;

/** A stack-selected biome color, with a cycling preview for unassigned items. */
public record BiomePaletteTint(String biomeKey, String rainbowKey, int periodMs,
                               List<Entry> colors) implements ItemTintSource {
    private static final int PLAINS_FOG_COLOR = 12638463;

    public record Entry(Identifier biome, int rgb) {
        static final Codec<Entry> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Identifier.CODEC.fieldOf("biome").forGetter(Entry::biome),
                Codec.intRange(0, 0xffffff).fieldOf("rgb").forGetter(Entry::rgb)
        ).apply(instance, Entry::new));
    }

    public static final MapCodec<BiomePaletteTint> CODEC = RecordCodecBuilder.mapCodec(instance -> instance.group(
            Codec.string(1, 128).fieldOf("biome_key").forGetter(BiomePaletteTint::biomeKey),
            Codec.string(1, 128).fieldOf("rainbow_key").forGetter(BiomePaletteTint::rainbowKey),
            Codec.intRange(1, 60000).fieldOf("period_ms").forGetter(BiomePaletteTint::periodMs),
            Entry.CODEC.listOf(1, 64).fieldOf("colors").forGetter(BiomePaletteTint::colors)
    ).apply(instance, BiomePaletteTint::new));

    @Override
    public MapCodec<BiomePaletteTint> type() {
        return CODEC;
    }

    @Override
    public int calculate(ItemStack stack, ClientLevel level, LivingEntity wearer) {
        var data = stack.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY).copyTag();
        long elapsed = System.currentTimeMillis() % periodMs;
        if (data.getBooleanOr(rainbowKey, false)) {
            return Color.HSBtoRGB((float) elapsed / periodMs, 1.0f, 0.8f);
        }
        String value = data.getStringOr(biomeKey, "");
        if (value.isEmpty()) {
            return 0xff000000 | colors.get((int) (colors.size() * elapsed / periodMs)).rgb();
        }
        var id = Identifier.tryParse(value);
        for (var entry : colors) {
            if (entry.biome().equals(id)) return 0xff000000 | entry.rgb();
        }
        if (level == null || id == null) return 0xff000000;
        var biome = level.registryAccess().lookupOrThrow(Registries.BIOME).getValue(id);
        if (biome == null) return 0xff000000;
        // 26.3 stores biome fog as an environment modifier. Plain fog uses the grass color.
        var fog = EnvironmentAttributes.FOG_COLOR;
        int rgb = biome.getAttributes().contains(fog)
                ? ARGB.colorFromVector3f(biome.getAttributes().applyModifier(fog, fog.defaultValue())) & 0xffffff
                : PLAINS_FOG_COLOR;
        if (rgb == PLAINS_FOG_COLOR) return 0xff000000 | biome.getGrassColor(0, 0);
        float[] hsb = Color.RGBtoHSB(rgb >> 16, rgb >> 8 & 255, rgb & 255, null);
        return Color.HSBtoRGB(hsb[0], hsb[1], Math.min(1.0f, hsb[2] * 3.0f));
    }
}
