package dev.moddedmc.companion;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.ChatFormatting;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.CommonComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.util.StringUtil;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.effect.MobEffectUtil;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.ItemAttributeModifiers;

/** Optional, client-configurable text and effect rows declared by a content pack. */
public final class ConditionalItemTooltips {
    private static final String KEY = "moddedmc:conditional_tooltip";
    private static final EnumSet<ChatFormatting> COLORS = EnumSet.range(ChatFormatting.BLACK, ChatFormatting.WHITE);
    private static final Map<String, Properties> CONFIGS = new HashMap<>();

    private ConditionalItemTooltips() {}

    private static boolean enabled(String namespace, String option) {
        if (!CONFIGS.containsKey(namespace) && CONFIGS.size() >= 64) return true;
        var config = CONFIGS.computeIfAbsent(namespace, name -> {
            var properties = new Properties();
            var path = FabricLoader.getInstance().getConfigDir().resolve(name + "-client.properties");
            try (var stream = Files.newInputStream(path)) {
                byte[] bytes = stream.readNBytes(65537);
                if (bytes.length <= 65536) properties.load(new ByteArrayInputStream(bytes));
            } catch (IOException | IllegalArgumentException ignored) {
                properties.clear();
            }
            return properties;
        });
        return !"false".equalsIgnoreCase(config.getProperty(option));
    }

    public static List<Component> append(ItemStack stack, Item.TooltipContext context, List<Component> original) {
        if (!Companion.negotiated() || original.isEmpty()) return null;
        var data = stack.get(DataComponents.CUSTOM_DATA);
        if (data == null) return null;
        var spec = data.copyTag().getCompound(KEY).orElse(null);
        if (spec == null || spec.getIntOr("version", 0) != 1) return null;
        String namespace = spec.getStringOr("namespace", "");
        String option = spec.getStringOr("option", "");
        if (!namespace.matches("[a-z0-9_][a-z0-9_.-]{0,63}") || namespace.contains("..")
                || !option.matches("[a-zA-Z0-9_.-]{1,128}")) return null;
        var rows = spec.getListOrEmpty("rows");
        if (rows.isEmpty() || rows.size() > 16) return null;
        var additions = new ArrayList<Component>();
        var attributes = new ArrayList<Component>();
        for (int i = 0; i < rows.size(); i++) {
            var row = rows.getCompound(i).orElse(null);
            if (row == null) return null;
            switch (row.getStringOr("type", "")) {
                case "text" -> {
                    String key = row.getStringOr("key", "");
                    var color = textColor(row.getStringOr("color", ""));
                    if (!key.matches("[a-zA-Z0-9_.-]{1,256}") || color == null) return null;
                    additions.add(Component.translatable(key).withStyle(color));
                }
                case "effect" -> {
                    var effect = effect(row, context, spec.getBooleanOr("attributes", false), attributes);
                    if (effect == null) return null;
                    additions.add(effect);
                }
                default -> { return null; }
            }
        }
        if (!attributes.isEmpty()) {
            additions.add(CommonComponents.EMPTY);
            additions.add(Component.translatable("potion.whenDrank").withStyle(ChatFormatting.DARK_PURPLE));
            additions.addAll(attributes);
        }
        if (!enabled(namespace, option)) return null;
        var result = new ArrayList<>(original);
        result.addAll(1, additions);
        return result;
    }

    private static ChatFormatting textColor(String name) {
        for (var format : COLORS) {
            if (format.name().equalsIgnoreCase(name)) return format;
        }
        return null;
    }

    private static Component effect(CompoundTag row, Item.TooltipContext context, boolean showAttributes,
            List<Component> attributes) {
        String effectId = row.getStringOr("id", "");
        if (effectId.length() > 256) return null;
        var id = Identifier.tryParse(effectId);
        int duration = row.getIntOr("duration", -1);
        int amplifier = row.getIntOr("amplifier", -1);
        if (id == null || duration < 0 || amplifier < 0 || amplifier > 255) return null;
        var holder = BuiltInRegistries.MOB_EFFECT.get(id).orElse(null);
        Component name;
        Component time = null;
        ChatFormatting color;
        float tickRate = context.tickRate();
        if (!Float.isFinite(tickRate) || tickRate <= 0) tickRate = 20f;
        if (holder != null) {
            var instance = new MobEffectInstance(holder, duration, amplifier);
            name = Component.translatable(instance.getDescriptionId());
            color = holder.value().getCategory().getTooltipFormatting();
            if (duration > 20) time = MobEffectUtil.formatDuration(instance, 1f, tickRate);
            if (showAttributes) holder.value().createModifiers(amplifier, (attribute, modifier) -> {
                double amount = modifier.amount();
                if (amount == 0) return;
                double display = Math.abs(amount) * (modifier.operation() == AttributeModifier.Operation.ADD_VALUE ? 1 : 100);
                attributes.add(Component.translatable(
                        "attribute.modifier." + (amount > 0 ? "plus." : "take.") + modifier.operation().id(),
                        ItemAttributeModifiers.ATTRIBUTE_MODIFIER_FORMAT.format(display),
                        Component.translatable(attribute.value().getDescriptionId()))
                        .withStyle(amount > 0 ? ChatFormatting.BLUE : ChatFormatting.RED));
            });
        } else {
            if ("minecraft".equals(id.getNamespace())) return null;
            color = switch (row.getStringOr("category", "")) {
                case "beneficial", "neutral" -> ChatFormatting.BLUE;
                case "harmful" -> ChatFormatting.RED;
                default -> null;
            };
            if (color == null) return null;
            name = Component.translatable("effect." + id.getNamespace() + "." + id.getPath().replace('/', '.'));
            if (duration > 20) time = Component.literal(StringUtil.formatTickDuration(duration, tickRate));
        }
        if (amplifier > 0) {
            name = Component.translatable("potion.withAmplifier", name,
                    Component.translatable("potion.potency." + amplifier));
        }
        if (time != null) name = Component.translatable("potion.withDuration", name, time);
        var line = row.getBooleanOr("indent", false) ? Component.literal(" ").append(name) : name.copy();
        return line.withStyle(color);
    }
}
