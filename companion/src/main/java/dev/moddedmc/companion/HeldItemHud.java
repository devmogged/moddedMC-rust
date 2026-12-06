package dev.moddedmc.companion;

import java.io.IOException;
import java.nio.file.Files;
import java.time.Duration;
import java.util.Locale;
import java.util.Properties;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.ChatScreen;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.contents.TranslatableContents;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;

public final class HeldItemHud {
    private static final long TIMEOUT = Duration.ofMillis(900).toNanos();
    private static final Properties CONFIG = load();
    private static Overlay overlay;
    private record Overlay(LocalPlayer player, Identifier item, String[] lines, long expires) {}

    private HeldItemHud() {}

    private static Properties load() {
        var properties = new Properties();
        var path = FabricLoader.getInstance().getConfigDir().resolve("moddedmc-held-item-hud.properties");
        try (var input = Files.newInputStream(path)) {
            properties.load(input);
        } catch (IOException | IllegalArgumentException ignored) {
            return new Properties();
        }
        return properties;
    }

    public static boolean intercept(Component message) {
        if (!(message.getContents() instanceof TranslatableContents content)
                || !content.getKey().equals("moddedmc.held_hud") || content.getArgs().length != 4) {
            return false;
        }
        var args = content.getArgs();
        var item = Identifier.tryParse(value(args[0]));
        var client = Minecraft.getInstance();
        if (item == null || client.player == null) return false;
        String target = value(args[1]);
        String status = value(args[2]);
        String details = value(args[3]);
        if (target.length() > 160 || status.length() > 80 || details.length() > 512) return false;
        String[] lines = (status + "\n" + targetName(item.getNamespace(), target) + "\n" + details).strip().split("\n");
        if (lines.length > 8) return false;
        overlay = new Overlay(client.player, item, lines, System.nanoTime() + TIMEOUT);
        return true;
    }

    private static String value(Object argument) {
        return argument instanceof Component component ? component.getString() : String.valueOf(argument);
    }

    private static String targetName(String namespace, String target) {
        if (namespace.equals("naturescompass") && !option(namespace, "fixBiomeNames", true)) return target;
        if (!namespace.equals("naturescompass") && !namespace.equals("explorerscompass")) return target;
        var id = Identifier.tryParse(target);
        if (id == null) return target;
        var name = id.getPath().replace('_', ' ').replace('/', ' ');
        var words = name.split(" ");
        for (int i = 0; i < words.length; i++) {
            if (!words[i].isEmpty()) words[i] = words[i].substring(0, 1).toUpperCase(Locale.ROOT) + words[i].substring(1);
        }
        String readable = String.join(" ", words);
        if (namespace.equals("explorerscompass") && !option(namespace, "translateStructureNames", true)) {
            return readable;
        }
        String kind = namespace.equals("naturescompass") ? "biome" : "structure";
        return Component.translatableWithFallback(
            kind + "." + id.getNamespace() + "." + id.getPath(), readable).getString();
    }

    private static boolean option(String namespace, String name, boolean fallback) {
        String value = CONFIG.getProperty(namespace + "." + name);
        return value == null ? fallback : Boolean.parseBoolean(value);
    }

    private static int lineOffset(String namespace) {
        try {
            return Math.clamp(Integer.parseInt(CONFIG.getProperty(namespace + ".overlayLineOffset", "1")), 0, 50);
        } catch (NumberFormatException invalid) {
            return 1;
        }
    }

    private static boolean held(ItemStack stack, Identifier item) {
        return item.equals(stack.get(DataComponents.ITEM_MODEL));
    }

    public static void draw(GuiGraphicsExtractor graphics) {
        var client = Minecraft.getInstance();
        var current = overlay;
        if (current == null || client.player != current.player || System.nanoTime() - current.expires >= 0
                || client.gui.hud.isHidden()
                || !(held(current.player.getMainHandItem(), current.item) || held(current.player.getOffhandItem(), current.item))) {
            return;
        }
        String namespace = current.item.getNamespace();
        if (client.gui.screen() != null && !(client.gui.screen() instanceof ChatScreen
                && option(namespace, "displayWithChatOpen", true))) return;
        boolean right = "RIGHT".equalsIgnoreCase(CONFIG.getProperty(namespace + ".overlaySide", "LEFT"));
        int y = 2 + 9 * lineOffset(namespace);
        for (String line : current.lines) {
            int x = right ? client.getWindow().getGuiScaledWidth() - client.font.width(line) - 2 : 2;
            graphics.text(client.font, line, x, y, 0xFFFFFFFF);
            y += 9;
        }
    }
}
