package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import java.util.Map;
import net.minecraft.client.Minecraft;

/** Reads the companion's last HUD draw and mesh alpha submission, never its received packet. */
final class PlacementPresentationProbe {
    private PlacementPresentationProbe() {}

    static boolean installed() {
        try {
            Class<?> companion = Class.forName("dev.moddedmc.companion.PlacementPresentations");
            return Map.class.isAssignableFrom(companion.getMethod("probe").getReturnType());
        } catch (ReflectiveOperationException missing) {
            return false;
        }
    }

    static JsonObject sample() {
        try {
            var client = Minecraft.getInstance();
            boolean hudHidden = CaptureState.hideHud || client.gui.hud.isHidden() || client.gui.screen() != null;
            Object value = Class.forName("dev.moddedmc.companion.PlacementPresentations")
                    .getMethod("probe").invoke(null);
            if (!(value instanceof Map<?, ?> fields)) return null;
            var result = new JsonObject();
            for (var entry : fields.entrySet()) {
                Object field = entry.getValue();
                String key = String.valueOf(entry.getKey());
                if (field instanceof Boolean b) result.addProperty(key, b);
                else if (field instanceof Number n) result.addProperty(key, n);
                else if (field instanceof String s) result.addProperty(key, s);
            }
            if (hudHidden) {
                result.addProperty("visible", false);
                result.addProperty("hud_hidden", true);
            } else if (fields.isEmpty()) {
                result.addProperty("visible", false);
            }
            return result;
        } catch (ReflectiveOperationException missing) {
            return null;
        }
    }
}
