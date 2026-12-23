package dev.moddedmc.companion;

import java.util.ArrayList;
import java.util.Collections;
import java.util.EnumSet;
import java.util.List;
import net.minecraft.ChatFormatting;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.CommonComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.contents.TranslatableContents;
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
    private static final Identifier ENDER_LINKER = Identifier.fromNamespaceAndPath("sophisticatedcore", "ender_linker");
    private static final String LINKER_TOOLTIP = "item.sophisticatedcore.ender_linker.tooltip.";
    private static final EnumSet<ChatFormatting> COLORS = EnumSet.range(ChatFormatting.BLACK, ChatFormatting.WHITE);

    private ConditionalItemTooltips() {}

    public static List<Component> append(ItemStack stack, Item.TooltipContext context, List<Component> original) {
        if (!Companion.negotiated() || original.isEmpty()) return null;
        var data = stack.get(DataComponents.CUSTOM_DATA);
        boolean isLinker = isLinker(stack);
        if (data == null) return isLinker ? linkerRows(new CompoundTag(), original) : null;
        var tag = data.copyTag();
        var linker = isLinker ? linkerRows(tag, original) : null;
        var ordered = tag.getBooleanOr("moddedmc:lore_before_dye", false)
                ? loreBeforeDye(stack, original) : null;
        if (linker != null) ordered = linker;
        var spec = tag.getCompound(KEY).orElse(null);
        if (spec == null || spec.getIntOr("version", 0) != 1) return ordered;
        var result = appendRows(context, ordered == null ? original : ordered, spec);
        return result == null ? ordered : result;
    }

    private enum LinkerState { BLANK, PENDING, BOUND, UNKNOWN }

    private static boolean isLinker(ItemStack stack) {
        var model = stack.get(DataComponents.ITEM_MODEL);
        return ENDER_LINKER.equals(model == null ? BuiltInRegistries.ITEM.getKey(stack.getItem()) : model);
    }

    private static LinkerState linkerState(CompoundTag tag) {
        var payload = tag.getByteArray("moddedmc:data").orElse(null);
        if (payload != null && nativeLinkTarget(payload)) return LinkerState.BOUND;
        if (tag.contains("moddedmc:data")) return LinkerState.UNKNOWN;
        return tag.getBooleanOr("moddedmc:linker_craft_preview", false)
                ? LinkerState.PENDING : LinkerState.BLANK;
    }

    /** A stock pearl distinguishes a blank key without redistributing release assets. */
    public static ItemStack renderLinker(ItemStack stack) {
        if (stack.isEmpty() || !Companion.negotiated() || !isLinker(stack)) return stack;
        var data = stack.get(DataComponents.CUSTOM_DATA);
        var state = data == null ? LinkerState.BLANK : linkerState(data.copyTag());
        // The registered lit eye is already used for both valid bound states.
        // Do not edit the real stack, preview payload, or the registered model ID.
        if (state != LinkerState.BLANK) return stack;
        var projected = stack.copy();
        projected.set(DataComponents.ITEM_MODEL, Identifier.withDefaultNamespace("ender_pearl"));
        return projected;
    }

    private static List<Component> linkerRows(CompoundTag tag, List<Component> lines) {
        var state = linkerState(tag);
        if (state == LinkerState.UNKNOWN) return null;
        boolean bound = state == LinkerState.BOUND;
        boolean pending = state == LinkerState.PENDING;
        var result = new ArrayList<>(lines);
        result.add(1, Component.translatable(LINKER_TOOLTIP + (pending || bound ? "bound" : "blank"))
                .withStyle(ChatFormatting.DARK_GRAY));
        if (bound) {
            var name = tag.getStringOr("moddedmc:linker_target_name", "");
            if (!name.isEmpty() && name.codePointCount(0, name.length()) <= 256) {
                result.add(2, Component.translatable(LINKER_TOOLTIP + "linker_target",
                            Component.literal(name).withStyle(style -> style.withColor(0xAE8BC7)))
                        .withStyle(ChatFormatting.GRAY));
            }
        } else if (pending) {
            result.add(2, Component.translatable(LINKER_TOOLTIP + "linker_pending")
                    .withStyle(ChatFormatting.GRAY));
        }
        return result;
    }

    private static boolean nativeLinkTarget(byte[] payload) {
        int start;
        if (payload.length == 8) {
            start = 0; // historical Backpack keys had only their little-endian identity
        } else if (payload.length == 12 && payload[3] == '1'
                && ((payload[0] == 'B' && payload[1] == 'K' && payload[2] == 'B')
                || (payload[0] == 'S' && payload[1] == 'S' && (payload[2] == 'B' || payload[2] == 'T')))) {
            start = 4;
        } else {
            return false;
        }
        for (int i = start; i < payload.length; i++) {
            if (payload[i] != 0) return true;
        }
        return false;
    }

    private static List<Component> loreBeforeDye(ItemStack stack, List<Component> lines) {
        var lore = stack.get(DataComponents.LORE);
        if (lore == null || lore.lines().isEmpty() || !stack.has(DataComponents.DYED_COLOR)) return null;
        int index = Collections.indexOfSubList(lines, lore.styledLines());
        if (index < 1 || !(lines.get(index - 1).getContents() instanceof TranslatableContents label)
                || !(label.getKey().equals("item.dyed") || label.getKey().equals("item.color"))) return null;
        // Reuse the actual dye row, including the RGB value in advanced tooltips.
        var result = new ArrayList<>(lines);
        var dye = result.remove(index - 1);
        result.add(index - 1 + lore.lines().size(), dye);
        return result;
    }

    private static List<Component> appendRows(Item.TooltipContext context, List<Component> original, CompoundTag spec) {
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
        if (!ClientVisualPreferences.enabled(namespace, option)) return null;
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
