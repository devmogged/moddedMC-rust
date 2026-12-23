package dev.moddedmc.companion;

import java.util.Arrays;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.tags.DamageTypeTags;
import net.minecraft.tags.FluidTags;
import net.minecraft.util.StringUtil;
import net.minecraft.world.effect.MobEffects;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;

/** Create's remaining-air display and subtitle from real synchronized armor stacks. */
public final class BacktankHud {
    private static final EquipmentSlot[] ARMOR = {
        EquipmentSlot.FEET, EquipmentSlot.LEGS, EquipmentSlot.CHEST, EquipmentSlot.HEAD
    };
    private static final Identifier COPPER_HELMET = Identifier.parse("create:copper_diving_helmet");
    private static final Identifier NETHERITE_HELMET = Identifier.parse("create:netherite_diving_helmet");
    private static final String AIR = "create:banktank_air";
    private static final String WARNING = "create:backtank_warning";
    private record Snapshot(int amount, ItemStack stack) {}
    private static final Snapshot[] previous = new Snapshot[ARMOR.length];
    private static LocalPlayer trackedPlayer;

    private BacktankHud() {}

    private static boolean fireResistant(ItemStack stack) {
        var resistance = stack.get(DataComponents.DAMAGE_RESISTANT);
        return resistance != null && resistance.types().stream().anyMatch(type -> type.is(DamageTypeTags.IS_FIRE));
    }

    private static boolean diving(LocalPlayer player) {
        if (player == null || player.isCreative() || player.isSpectator() || player.getAbilities().invulnerable) {
            return false;
        }
        var head = player.getItemBySlot(EquipmentSlot.HEAD);
        var helmet = head.get(DataComponents.ITEM_MODEL);
        if (!COPPER_HELMET.equals(helmet) && !NETHERITE_HELMET.equals(helmet)) return false;
        if (player.isInLava()) return fireResistant(head);
        return player.isEyeInFluid(FluidTags.WATER) && !player.hasEffect(MobEffects.WATER_BREATHING)
                && !player.hasEffect(MobEffects.CONDUIT_POWER);
    }

    private static ArmorCatalog.AirBar airBar(ItemStack stack) {
        var bar = ArmorCatalog.airBar(stack);
        return bar != null && AIR.equals(bar.dataKey()) ? bar : null;
    }

    private static ItemStack fingerprint(ItemStack stack) {
        var copy = stack.copy();
        var data = copy.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY).copyTag();
        data.remove(AIR);
        data.remove(WARNING);
        copy.set(DataComponents.CUSTOM_DATA, CustomData.of(data));
        return copy;
    }

    static void tick(Minecraft client) {
        var player = client.player;
        if (player == null || player.isCreative() || player.isSpectator()) {
            if (trackedPlayer != null) Arrays.fill(previous, null);
            trackedPlayer = null;
            return;
        }
        if (player != trackedPlayer) {
            trackedPlayer = player;
            Arrays.fill(previous, null);
        }
        // Pressure warnings are sent by paid tool use on land as well as
        // by diving. The *air counter* still belongs only to diving.
        boolean low = false;
        boolean depleted = false;
        for (int i = 0; i < ARMOR.length; ++i) {
            var stack = player.getItemBySlot(ARMOR[i]);
            var bar = airBar(stack);
            var before = previous[i];
            if (bar == null) {
                previous[i] = null;
                continue;
            }
            int pressure = bar.remainingAir(stack);
            if (before != null && before.amount == pressure
                    && ItemStack.isSameItemSameComponents(before.stack, stack)) continue;
            previous[i] = new Snapshot(pressure, stack.copy());
            if (before == null || before.amount <= pressure
                    || !ItemStack.isSameItemSameComponents(fingerprint(before.stack), fingerprint(stack))) continue;
            int cue = stack.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY)
                    .copyTag().getIntOr(WARNING, 0);
            low |= (cue & 1) != 0;
            depleted |= (cue & 2) != 0;
        }
        if (low || depleted) {
            // The server handles the sound after admission; the local client
            // applies only the visual cue when its real equipment changes.
            var warning = Component.translatableWithFallback(
                    depleted ? "create.backtank.depleted" : "create.backtank.low",
                    depleted ? "Backtank pressure depleted" : "Backtank pressure low").withStyle(ChatFormatting.GRAY);
            client.gui.hud.setTimes(10, 40, 10);
            client.gui.hud.setSubtitle(Component.literal("\u26a0 ")
                    .withStyle(depleted ? ChatFormatting.RED : ChatFormatting.GOLD).append(warning));
            client.gui.hud.setTitle(Component.empty());
        }
    }

    public static void draw(GuiGraphicsExtractor graphics) {
        var client = Minecraft.getInstance();
        var player = client.player;
        if (client.level == null || client.gui.hud.isHidden() || !diving(player)) return;
        var icon = ItemStack.EMPTY;
        boolean hasResistantSource = false;
        int least = Integer.MAX_VALUE;
        long total = 0;
        for (var snapshot : previous) {
            if (snapshot == null || snapshot.amount <= 0) continue;
            var stack = snapshot.stack;
            int air = snapshot.amount;
            total += air;
            hasResistantSource |= fireResistant(stack);
            if (air < least || icon.isEmpty()) {
                least = air;
                icon = stack;
            }
        }
        if (total == 0 || (player.isInLava() && !hasResistantSource)) return;
        int remaining = (int)Math.min(total, Integer.MAX_VALUE / 20);
        int ticks = Math.max(0, remaining - 1) * 20;
        var text = Component.literal(StringUtil.formatTickDuration(ticks, client.level.tickRateManager().tickrate()));
        int x = graphics.guiWidth() / 2 + 90;
        int y = graphics.guiHeight() - 53 + (fireResistant(icon) ? 9 : 0);
        int color = 0xffffffff;
        if (remaining < 60 && remaining % 2 == 0) {
            int channel = Math.round(255 * Math.max(0.25f, remaining / 60f));
            color = 0xffff0000 | (channel << 8) | channel;
        }
        graphics.item(icon, x, y);
        graphics.text(client.font, text, x + 16, y + 5, color, true);
    }
}
