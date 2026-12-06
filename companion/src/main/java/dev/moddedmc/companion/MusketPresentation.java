package dev.moddedmc.companion;

import java.io.IOException;
import java.nio.file.Files;
import java.util.Properties;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvents;
import net.minecraft.tags.FluidTags;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Mob;
import net.minecraft.world.entity.monster.illager.Pillager;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;

public final class MusketPresentation {
    private static final Identifier SCOPED = Identifier.fromNamespaceAndPath("musketmod", "musket_with_scope");
    private static final class Settings {
        private static final Properties OPTIONS = options();
        private static final boolean ALWAYS_AIM = Boolean.parseBoolean(OPTIONS.getProperty("alwaysAim"));
        private static final String ZOOM = OPTIONS.getProperty("scopeZoom");
    }

    private static LocalPlayer reloadingPlayer;
    private static LocalPlayer scopedPlayer;
    private static boolean firing;
    private static int recoilTicks;
    private static float scopeFov;

    private MusketPresentation() {}

    private static Properties options() {
        var settings = new Properties();
        var path = FabricLoader.getInstance().getConfigDir().resolve("musketmod.properties");
        try (var reader = Files.newBufferedReader(path)) {
            settings.load(reader);
        } catch (IOException | IllegalArgumentException ignored) {
            return new Properties();
        }
        return settings;
    }

    static float zoom(String value, float fallback) {
        try {
            float zoom = Float.parseFloat(value == null ? "" : value);
            if (zoom > 0 && Float.isFinite(zoom) && Float.isFinite(1 / zoom)) return zoom;
        } catch (NumberFormatException ignored) {
        }
        return fallback;
    }

    public static boolean gun(ItemStack stack) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        return id != null && id.getNamespace().equals("musketmod") && switch (id.getPath()) {
            case "musket", "musket_with_bayonet", "musket_with_scope", "blunderbuss", "pistol" -> true;
            default -> false;
        };
    }

    public static boolean pistol(ItemStack stack) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        return id != null && id.getNamespace().equals("musketmod") && id.getPath().equals("pistol");
    }

    public static boolean canUseHand(ItemStack stack, ItemStack main, boolean mainHand) {
        return mainHand || (pistol(stack) && (!gun(main) || pistol(main)));
    }

    public static InteractionHand gunHand(LivingEntity entity) {
        if (gun(entity.getMainHandItem())) return InteractionHand.MAIN_HAND;
        return pistol(entity.getOffhandItem()) ? InteractionHand.OFF_HAND : null;
    }

    public static HumanoidArm arm(LivingEntity entity, InteractionHand hand) {
        return hand == InteractionHand.MAIN_HAND ? entity.getMainArm() : entity.getMainArm().getOpposite();
    }

    public static boolean aiming(LivingEntity entity, ItemStack stack) {
        if (entity == null || entity.isUsingItem() || !gun(stack)) return false;
        boolean main = stack == entity.getMainHandItem();
        if (!main && stack != entity.getOffhandItem()) return false;
        if (entity instanceof Mob mob) return mob.isAggressive() || mob instanceof Pillager;
        return canUseHand(stack, entity.getMainHandItem(), main) && (loaded(stack) || Settings.ALWAYS_AIM);
    }

    public static boolean loaded(ItemStack stack) {
        return reloadStage(stack) == -1;
    }

    public static int reloadStage(ItemStack stack) {
        return reloadStage(customData(stack).getByteArray("moddedmc:data").orElse(null));
    }

    private static net.minecraft.nbt.CompoundTag customData(ItemStack stack) {
        return stack.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY).copyTag();
    }

    static int reloadStage(byte[] bytes) {
        if (bytes == null) return 0;
        if (bytes.length == 1) return bytes[0] == 1 ? -1 : 0;
        if (bytes.length != 9 || bytes[0] != 'M' || bytes[1] != 'S' || bytes[2] != 'R' || bytes[3] != 'L'
                || bytes[4] != 1) return 0;
        byte checksum = 0x5a;
        for (int i = 0; i < 8; i++) checksum ^= bytes[i];
        if (bytes[8] != checksum) return 0;
        int stage = Byte.toUnsignedInt(bytes[5]);
        if (stage == 0) return bytes[6] == 1 && bytes[7] == 1 ? -1 : 0;
        return bytes[7] == 0 && bytes[6] == (stage == 1 ? 0 : 1) ? stage : 0;
    }

    private static boolean canScope(Minecraft client, LocalPlayer player) {
        return player != null && player.isAlive() && !player.isSpectator() && client.gui.screen() == null
                && client.options.getCameraType().isFirstPerson() && client.getCameraEntity() == player
                && SCOPED.equals(player.getMainHandItem().get(DataComponents.ITEM_MODEL))
                && (player.isCreative() || (!player.isEyeInFluid(FluidTags.WATER)
                && !player.isEyeInFluid(FluidTags.LAVA)));
    }

    public static boolean suppressUse(LocalPlayer player, InteractionHand hand) {
        var client = Minecraft.getInstance();
        if (firing || !client.options.keyUse.isDown()) return false;
        var main = player.getMainHandItem();
        var stack = player.getItemInHand(hand);
        boolean mainHand = hand == InteractionHand.MAIN_HAND;
        if (!gun(stack) || !canUseHand(stack, main, mainHand)) return false;
        if (!loaded(stack)) {
            var off = player.getOffhandItem();
            if (mainHand && pistol(stack) && pistol(off) && loaded(off)) return reloadingPlayer == player;
            // Vanilla retries a held Use after the server ends the reload.
            reloadingPlayer = player;
            return false;
        }
        if (!mainHand || !canScope(client, player) || player.isUsingItem()) return reloadingPlayer == player;
        if (scopedPlayer != player) {
            scopedPlayer = player;
            scopeFov = scopeFov(player.getMainHandItem());
            player.setSprinting(false);
            player.playSound(SoundEvents.SPYGLASS_USE, 1, 1);
        }
        return true;
    }

    public static void tick(Minecraft client) {
        var player = client.player;
        if (reloadingPlayer != player || !client.options.keyUse.isDown()) reloadingPlayer = null;
        if (scopedPlayer == null) return;
        if (scopedPlayer != player || !canScope(client, player) || !client.options.keyUse.isDown()
                || (!loaded(player.getMainHandItem()) && !client.options.keyAttack.isDown())) {
            if (scopedPlayer == player) player.playSound(SoundEvents.SPYGLASS_STOP_USING, 1, 1);
            scopedPlayer = null;
            recoilTicks = 0;
        } else if (recoilTicks > 0) {
            recoilTicks--;
        }
    }

    public static boolean scoped(LivingEntity entity) {
        if (scopedPlayer == null || scopedPlayer != entity) return false;
        var client = Minecraft.getInstance();
        return scopedPlayer == client.player && canScope(client, scopedPlayer) && client.options.keyUse.isDown();
    }

    public static boolean fire(Minecraft client) {
        var player = client.player;
        if (!scoped(player)) return false;
        if (client.gameMode != null && loaded(player.getMainHandItem()) && recoilTicks == 0) {
            firing = true;
            try {
                client.gameMode.useItem(player, InteractionHand.MAIN_HAND);
                recoilTicks = 12;
            } finally {
                firing = false;
            }
        }
        return true;
    }

    public record ReloadTiming(int stages, int ticks) {
        public int duration(ItemStack stack) {
            int stage = Math.max(1, reloadStage(stack));
            return stage >= stages ? 1 : (stages - stage + 1) * ticks;
        }
    }

    public static ReloadTiming reloadTiming(ItemStack stack) {
        var tag = customData(stack);
        int stages = Math.clamp(tag.getIntOr("musketmod:loading_stages", 3), 2, 255);
        float seconds = tag.getFloatOr("musketmod:loading_stage_duration", 0.5f);
        float reduction = tag.getFloatOr("musketmod:quick_charge_reduction", 0.15f);
        int level = stack.getEnchantments().entrySet().stream()
                .filter(entry -> entry.getKey().is(net.minecraft.world.item.enchantment.Enchantments.QUICK_CHARGE))
                .mapToInt(entry -> entry.getIntValue()).findFirst().orElse(0);
        return new ReloadTiming(stages - (level == 3 ? 1 : 0),
                Math.clamp((int)(20 * Math.max(0.25f, (stages * seconds - level * reduction) / stages)), 5, 65535));
    }

    private static float scopeFov(ItemStack stack) {
        float fallback = customData(stack).getFloatOr("musketmod:scope_zoom", 3);
        if (!(fallback > 0 && Float.isFinite(fallback) && Float.isFinite(1 / fallback))) fallback = 3;
        return 1 / zoom(Settings.ZOOM, fallback);
    }

    public static float fieldOfView() {
        return scopeFov;
    }

    public static float recoil(LivingEntity player, float partialTick) {
        return scoped(player) ? Math.max(0, recoilTicks - partialTick) * -0.25f : 0;
    }
}
