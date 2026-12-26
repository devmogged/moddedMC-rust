package dev.moddedmc.companion;

import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.options.controls.KeyBindsScreen;
import net.minecraft.client.input.InputWithModifiers;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.resources.language.I18n;

public final class BackKey {
    static final String ACTION = "quark:back";
    private static final String[] BUTTONS = {
        "gui.back", "gui.done", "gui.cancel", "gui.toTitle", "gui.toMenu", "quark.gui.config.save"
    };
    private static KeyMapping mapping;

    private BackKey() {}

    static void bind(KeyMapping key) {
        mapping = key;
    }

    public static String binding() {
        return mapping == null ? "" : mapping.saveString();
    }

    public static boolean keyboard(Screen screen, KeyEvent key) {
        return mapping != null && mapping.matches(key) && goBack(screen, key);
    }

    public static boolean mouse(Screen screen, MouseButtonEvent button, String before) {
        if (mapping == null || button.button() == 0 || !mapping.matchesMouse(button)
                || screen instanceof KeyBindsScreen && !before.equals(mapping.saveString())) {
            return false;
        }
        return goBack(screen, button);
    }

    private static boolean goBack(Screen screen, InputWithModifiers input) {
        var client = Minecraft.getInstance();
        if (client.gui.screen() != screen) return false;
        for (String key : BUTTONS) {
            String label = I18n.get(key);
            for (var child : screen.children()) {
                if (child instanceof Button button && button.active && button.isVisible()
                        && button.getMessage().getString().equals(label)) {
                    button.onPress(input);
                    return true;
                }
            }
        }
        if (client.level == null) return false;
        screen.onClose();
        return true;
    }
}
