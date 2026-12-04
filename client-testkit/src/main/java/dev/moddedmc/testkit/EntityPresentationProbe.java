package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.entity.EntityRenderDispatcher;
import net.minecraft.client.renderer.entity.LivingEntityRenderer;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.world.entity.Entity;
import java.util.ArrayList;
import java.util.Locale;

/** Observe one requested entity during the normal world render, never force extraction. */
public final class EntityPresentationProbe {
    private EntityPresentationProbe() {}
    private static Entity target;
    private static EntityRenderState extracted;
    private static Object renderer;
    private static boolean bodySubmitted;
    private static final ArrayList<String> layers = new ArrayList<>();
    private static JsonObject pending, completed;
    private static String error;

    static void start(Entity entity) {
        stop();
        target = entity;
    }

    static void stop() {
        target = null;
        extracted = null;
        renderer = null;
        layers.clear();
        pending = completed = null;
        error = null;
    }

    public static void extracted(EntityRenderDispatcher dispatcher, Entity entity, EntityRenderState state) {
        if (target != entity) return;
        extracted = state;
        renderer = dispatcher.getRenderer(entity);
        bodySubmitted = false;
        layers.clear();
    }

    public static void body(EntityRenderState state, boolean submitted) {
        if (state == extracted) bodySubmitted = submitted;
    }

    public static void layer(EntityRenderState state, Object layer) {
        if (state == extracted) layers.add(layer.getClass().getName());
    }

    @SuppressWarnings({"rawtypes", "unchecked"})
    public static void submitted(EntityRenderState state) {
        if (target == null || extracted != state) return;
        if (!(state instanceof LivingEntityRenderState living)
                || !(renderer instanceof LivingEntityRenderer carrier)) {
            error = "Living entity renderer required";
            return;
        }
        try {
            String carrierName = carrier.getClass().getName();
            JsonObject result = Wire.object("entity", target.getUUID().toString(), "runtime_id", target.getId(),
                    "renderer", carrierName, "carrier_renderer", carrierName,
                    "texture", carrier.getTextureLocation(living).toString(),
                    "model", carrier.getModel().getClass().getName(),
                    "custom", false, "pose", living.pose.name().toLowerCase(Locale.ROOT),
                    "animation", null, "elapsed_ticks", null, "duration_ticks", null,
                    "animation_progress", null, "keyframe_index", null, "keyframe_progress", null,
                    "visible", bodySubmitted, "invisible", living.isInvisible,
                    "invisible_to_player", living.isInvisibleToPlayer, "hurt_overlay", living.hasRedOverlay,
                    "layers", layers, "hidden_parts", null, "client_tick", Observations.clientTick());
            try {
                Class<?> holder = Class.forName("dev.moddedmc.companion.MobModels$Holder");
                if (holder.isInstance(state)) {
                    Object frame = holder.getMethod("moddedmc$mobFrame").invoke(state);
                    if (frame != null) custom(result, frame);
                }
            } catch (ClassNotFoundException ignored) {
                // The companion is optional for the vanilla control.
            }
            pending = result;
        } catch (ReflectiveOperationException | RuntimeException e) {
            error = "Entity presentation unavailable: " + e.getClass().getSimpleName();
        }
    }

    private static Object value(Object object, String field) throws ReflectiveOperationException {
        return object.getClass().getMethod(field).invoke(object);
    }

    private static void custom(JsonObject result, Object frame) throws ReflectiveOperationException {
        Object definition = value(frame, "definition");
        Object model = value(definition, "model");
        String pose = (String) value(frame, "pose");
        result.addProperty("custom", true);
        result.addProperty("renderer", value(frame, "kind").toString());
        result.addProperty("texture", value(frame, "texture").toString());
        result.addProperty("model", model.getClass().getName());
        result.addProperty("pose", pose);
        result.addProperty("elapsed_ticks", (Number) value(frame, "age"));
        result.add("hidden_parts", Wire.GSON.toJsonTree(value(definition, "hidden")));
        Object sample = model.getClass().getMethod("animationSample", frame.getClass()).invoke(model, frame);
        if (sample != null) {
            result.addProperty("animation", pose);
            result.addProperty("duration_ticks", (Number) value(sample, "duration"));
            result.addProperty("animation_progress", (Number) value(sample, "progress"));
            result.addProperty("keyframe_index", (Number) value(sample, "index"));
            result.addProperty("keyframe_progress", (Number) value(sample, "keyframeProgress"));
        }
    }

    public static void frameCompleted(boolean renderLevel) {
        if (target == null) return;
        var level = Minecraft.getInstance().level;
        if (level == null || level.getEntity(target.getId()) != target || target.isRemoved()) {
            completed = null;
            error = "Requested entity is no longer loaded";
        } else completed = renderLevel ? pending : null;
        extracted = null;
        renderer = null;
        pending = null;
        layers.clear();
    }

    static JsonObject sample() { return completed; }
    static String error() { return error; }
}
