package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.resources.server.DownloadedPackSource;
import net.minecraft.client.resources.server.ServerPackManager;
import java.lang.reflect.Field;
import java.util.*;

/** Read the pinned vanilla pack manager on the client thread after its reload callback. */
public final class ResourcePacks {
    private ResourcePacks() {}
    private static Field field(Class<?> owner, String name) throws ReflectiveOperationException {
        Field field = owner.getDeclaredField(name);
        field.setAccessible(true);
        return field;
    }
    public static JsonObject observe(Minecraft mc, UUID expected, boolean required) throws ReflectiveOperationException {
        var source = mc.getDownloadedPackSource();
        Object manager = field(DownloadedPackSource.class, "manager").get(source);
        boolean complete = field(DownloadedPackSource.class, "pendingReload").get(source) == null;
        List<?> packs = (List<?>) field(ServerPackManager.class, "packs").get(manager);
        List<String> active = new ArrayList<>();
        for (Object pack : packs) {
            Class<?> type = pack.getClass();
            if (field(type, "removalReason").get(pack) != null) continue;
            UUID id = (UUID)field(type, "id").get(pack);
            var status = (Enum<?>)field(type, "activationStatus").get(pack);
            if (status.name().equals("ACTIVE")) active.add(id.toString());
            else complete = false;
        }
        Collections.sort(active);
        boolean matched = expected == null ? !active.isEmpty() : active.contains(expected.toString());
        // The loading overlay still blocks gameplay input after the reload callback.
        boolean inputReady = mc.gui.overlay() == null;
        return Wire.object("loaded", complete && matched, "pack_ids", active,
            "reload_completed", complete, "satisfied", complete && inputReady && (matched || (!required && expected == null)));
    }
}
