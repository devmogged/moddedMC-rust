package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.CustomEffects;
import java.io.IOException;
import java.nio.file.Files;
import java.util.Properties;
import java.util.Random;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.world.effect.MobEffects;
import net.minecraft.world.entity.player.Player;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
abstract class FarmersDelightHudMixin {
    @Unique private static final Identifier moddedmc$icons = Identifier.fromNamespaceAndPath(
            "farmersdelight", "textures/gui/fd_icons.png");
    @Unique private static final Identifier moddedmc$nourishment = Identifier.fromNamespaceAndPath(
            "farmersdelight", "nourishment");
    @Unique private static final Identifier moddedmc$comfort = Identifier.fromNamespaceAndPath(
            "farmersdelight", "comfort");
    @Unique private static final Properties moddedmc$config = moddedmc$loadConfig();

    @Shadow public abstract int getGuiTicks();

    @Unique
    private static Properties moddedmc$loadConfig() {
        var path = FabricLoader.getInstance().getConfigDir().resolve("farmersdelight-client.properties");
        var config = new Properties();
        try (var input = Files.newInputStream(path)) {
            config.load(input);
        } catch (IOException | IllegalArgumentException ignored) {
            config.clear();
        }
        return config;
    }

    @Inject(method = "extractFood", at = @At("TAIL"))
    private void moddedmc$nourishment(GuiGraphicsExtractor graphics, Player player, int top, int right,
            CallbackInfo callback) {
        if ("false".equalsIgnoreCase(moddedmc$config.getProperty("enableNourishmentHungerOverlay"))
                || !CustomEffects.isActive(moddedmc$nourishment, player.level().getGameTime())) return;
        var stats = player.getFoodData();
        int food = stats.getFoodLevel();
        int tick = getGuiTicks();
        boolean shake = stats.getSaturationLevel() <= 0 && tick % (food * 3 + 1) == 0;
        boolean healing = CustomEffects.naturalRegeneration() && player.canHealNaturally() && stats.getSaturationLevel() > 0;
        var random = new Random(tick * 312871);
        for (int i = 0; i < 10; i++) {
            int x = right - i * 8 - 9;
            int y = shake ? top + random.nextInt(3) - 1 : top;
            moddedmc$drawIcon(graphics, x, y, 0, 0, 9);
            int halves = Math.clamp(food - i * 2, 0, 2);
            if (halves != 0) moddedmc$drawIcon(graphics, x, y, halves * 9 + (healing ? 18 : 0), 0, 9);
        }
    }

    @Inject(method = "extractHearts", at = @At("TAIL"))
    private void moddedmc$comfort(GuiGraphicsExtractor graphics, Player player, int left, int top,
            int rowHeight, int heartOffset, float maxHealth, int health, int previousHealth,
            int absorption, boolean blink, CallbackInfo callback) {
        if ("false".equalsIgnoreCase(moddedmc$config.getProperty("enableComfortHealthOverlay"))
                || !player.canHealNaturally() || player.getFoodData().getSaturationLevel() != 0
                || player.hasEffect(MobEffects.REGENERATION)
                || !CustomEffects.isActive(moddedmc$comfort, player.level().getGameTime())) return;
        int tick = getGuiTicks();
        int sheen = tick % 50;
        int hearts = Mth.ceil(Math.min(maxHealth, 20) / 2);
        var random = new Random(tick * 312871);
        for (int i = 0; i < hearts; i++) {
            int x = left + i * 8;
            int y = health <= 4 ? top + random.nextInt(2) : top;
            if (i == sheen / 2) moddedmc$drawIcon(graphics, x, y, 0, 9, sheen % 2 == 0 ? 5 : 9);
            if (i == sheen / 2 - 1 && sheen % 2 == 0) moddedmc$drawIcon(graphics, x + 5, y, 5, 9, 4);
        }
    }

    @Unique
    private static void moddedmc$drawIcon(GuiGraphicsExtractor graphics, int x, int y, int u, int v, int width) {
        graphics.blit(GuiPipeline.TEXTURED, moddedmc$icons, x, y, u, v, width, 9, 256, 256);
    }
}
