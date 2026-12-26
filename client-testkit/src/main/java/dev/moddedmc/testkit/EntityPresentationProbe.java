package dev.moddedmc.testkit;

import com.google.gson.JsonObject;
import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.entity.EntityRenderDispatcher;
import net.minecraft.client.renderer.entity.LivingEntityRenderer;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.entity.state.FelineRenderState;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.entity.state.WolfRenderState;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.renderer.feature.ModelFeatureRenderer;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.Interaction;
import net.minecraft.world.entity.LivingEntity;
import java.util.ArrayList;
import java.util.Locale;
import java.util.Map;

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
    private static Object targetFrame;
    private static ActorSubmission actorSubmission;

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
        targetFrame = null;
        actorSubmission = null;
    }

    public static void extracted(EntityRenderDispatcher dispatcher, Entity entity, EntityRenderState state) {
        if (target != entity) return;
        if (entity instanceof Interaction) {
            // A new extraction cannot reuse a previous named actor's queued receipt.
            pending = null;
            targetFrame = null;
            actorSubmission = null;
        }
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
        if (target instanceof Interaction) {
            namedActor(state);
            return;
        }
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
                    "layers", layers, "hidden_parts", null, "client_tick", Observations.clientTick(),
                    "effect_glow_mask_passes", 0, "shadow_radius", living.shadowRadius,
                    "shadow_piece_count", living.shadowPieces.size(),
                    "ambient_particle_count", Observations.ambientParticleCount(target));
            if (living instanceof WolfRenderState wolf)
                result.addProperty("tamable_sitting", wolf.isSitting);
            else if (living instanceof FelineRenderState cat)
                result.addProperty("tamable_sitting", cat.isSitting);
            // Use the tracked client entity whose normal world render submitted this frame.
            if (target instanceof LivingEntity tracked) {
                recordClientHealth(result, tracked.getHealth(), tracked.getMaxHealth());
            }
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

    /** Reuse the normal nonliving Interaction extraction, never synthesize a model frame. */
    private static void namedActor(EntityRenderState state) {
        try {
            Class<?> holder = Class.forName("dev.moddedmc.companion.MobModels$ProjectileHolder");
            if (!holder.isInstance(state)) return;
            Object projectile = holder.getMethod("moddedmc$projectileFrame").invoke(state);
            if (projectile == null) return;
            Object frame = value(projectile, "model");
            var texture = (Identifier) value(frame, "texture");
            Object style = value(projectile, "style");
            boolean outline = state.isInvisible;
            String selectedPass = projectile.getClass().getMethod("pass", boolean.class)
                    .invoke(projectile, outline).toString();
            int selectedColor = (Integer) projectile.getClass().getMethod("color", boolean.class)
                    .invoke(projectile, outline);
            var expectedType = switch (selectedPass) {
                case "OUTLINE" -> RenderTypes.outline(texture);
                case "TRANSLUCENT" -> RenderTypes.entityTranslucent(texture);
                case "CUTOUT" -> RenderTypes.entityCutout(texture);
                default -> throw new IllegalArgumentException("Unexpected named actor pass");
            };
            float yaw = ((Number) value(projectile, "yaw")).floatValue();
            float pitch = ((Number) value(projectile, "pitch")).floatValue();
            if (!Float.isFinite(yaw) || !Float.isFinite(pitch))
                throw new IllegalArgumentException("Nonfinite named actor orientation");

            String carrierName = renderer.getClass().getName();
            var result = Wire.object("entity", target.getUUID().toString(), "runtime_id", target.getId(),
                    "renderer", carrierName, "carrier_renderer", carrierName, "custom", false,
                    "animation", null, "elapsed_ticks", null, "duration_ticks", null,
                    "animation_progress", null, "keyframe_index", null, "keyframe_progress", null,
                    "visible", false, "invisible", state.isInvisible, "layers", layers,
                    "hidden_parts", null, "client_tick", Observations.clientTick(),
                    "effect_glow_mask_passes", 0);
            custom(result, frame);
            result.addProperty("actor_selected_orientation", value(style, "orientation").toString().toLowerCase(Locale.ROOT));
            result.addProperty("actor_selected_material", value(style, "material").toString().toLowerCase(Locale.ROOT));
            result.addProperty("actor_selected_pass", selectedPass.toLowerCase(Locale.ROOT));
            result.addProperty("actor_selected_yaw", yaw);
            result.addProperty("actor_selected_pitch", pitch);
            result.addProperty("actor_style_argb", Integer.toUnsignedLong((Integer) value(style, "argb")));
            result.addProperty("actor_selected_argb", Integer.toUnsignedLong(selectedColor));
            result.addProperty("actor_model_prepared", false);
            Object expectedModel = value(value(frame, "definition"), "model");
            actorSubmission = new ActorSubmission(frame, expectedModel, expectedType, selectedColor);
            pending = result;
        } catch (ClassNotFoundException ignored) {
            // A stock client or legacy companion cannot observe a named model.
        } catch (ReflectiveOperationException | RuntimeException e) {
            error = "Named actor presentation unavailable: " + e.getClass().getSimpleName();
        }
    }

    /** A receipt is for this exact queued model state, not merely the same kind or equal data. */
    static final class ActorSubmission {
        enum Match { UNRELATED, MISMATCH, MATCH }

        private final Object frame, model, renderType;
        private final int color;
        private boolean complete;

        ActorSubmission(Object frame, Object model, Object renderType, int color) {
            this.frame = frame;
            this.model = model;
            this.renderType = renderType;
            this.color = color;
        }

        Match observe(JsonObject result, Object submittedFrame, Object submittedModel,
                Object submittedType, int submittedColor) {
            if (result == null || frame == null || frame != submittedFrame) return Match.UNRELATED;
            boolean modelMatches = model == submittedModel;
            boolean typeMatches = renderType.equals(submittedType);
            boolean colorMatches = color == submittedColor;
            result.addProperty("actor_model_prepared", true);
            result.addProperty("actor_submitted_render_type", String.valueOf(submittedType));
            result.addProperty("actor_submitted_argb", Integer.toUnsignedLong(submittedColor));
            result.addProperty("actor_model_matches", modelMatches);
            result.addProperty("actor_render_type_matches", typeMatches);
            result.addProperty("actor_color_matches", colorMatches);
            complete = modelMatches && typeMatches && colorMatches;
            result.addProperty("visible", complete);
            return complete ? Match.MATCH : Match.MISMATCH;
        }

        boolean complete() { return complete; }
    }

    static void recordClientHealth(JsonObject result, float health, float maxHealth) {
        result.addProperty("client_health", health);
        result.addProperty("client_max_health", maxHealth);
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
        targetFrame = frame;
        result.add("model_passes", new JsonObject());
        result.add("model_render_types", new JsonObject());
        // The optional companion attachment declaration is sampled from this
        // exact extracted frame. Framebuffer inspection verifies its actual geometry.
        try {
            var attachments = new ArrayList<String>();
            for (Object attachment : (Iterable<?>) value(frame, "attachments")) {
                attachments.add(value(attachment, "model").toString());
            }
            result.add("attachment_models", Wire.GSON.toJsonTree(attachments));
        } catch (NoSuchMethodException ignored) {
            // Older companion versions have no pack-authored attachment support.
        }
        Object sample = model.getClass().getMethod("animationSample", frame.getClass()).invoke(model, frame);
        if (sample != null) {
            result.addProperty("animation", pose);
            result.addProperty("duration_ticks", (Number) value(sample, "duration"));
            result.addProperty("animation_progress", (Number) value(sample, "progress"));
            result.addProperty("keyframe_index", (Number) value(sample, "index"));
            result.addProperty("keyframe_progress", (Number) value(sample, "keyframeProgress"));
        }
    }

    /** Called after the actual queued model has been posed and rendered. */
    @SuppressWarnings("unchecked")
    public static void prepared(ModelFeatureRenderer.Submit<?> submit) {
        if (actorSubmission != null) {
            var match = actorSubmission.observe(pending, submit.state(), submit.model(),
                    submit.renderType(), submit.tintedColor());
            if (match == ActorSubmission.Match.UNRELATED) return;
            if (match == ActorSubmission.Match.MISMATCH) {
                error = "Prepared named actor model, render type or tint differs from extracted frame";
                return;
            }
        } else if (submit.renderType().toString().contains("moddedmc_effect_glow")) {
            if (pending == null) return;
            Object state = submit.state();
            boolean matches = state == extracted;
            if (!matches && targetFrame != null && state != null && state.getClass() == targetFrame.getClass()) {
                try {
                    matches = state == targetFrame || value(state, "baseFrame") == targetFrame;
                } catch (ReflectiveOperationException e) {
                    error = "Glow model observation unavailable: " + e.getClass().getSimpleName();
                }
            }
            if (matches) {
                int color = submit.tintedColor();
                pending.addProperty("effect_glow_mask_passes", pending.get("effect_glow_mask_passes").getAsInt() + 1);
                pending.addProperty("effect_glow_mask_alpha", color >>> 24);
                pending.addProperty("effect_glow_mask_red", (color >>> 16) & 255);
                pending.addProperty("effect_glow_mask_green", (color >>> 8) & 255);
                pending.addProperty("effect_glow_mask_blue", color & 255);
            }
            return;
        }
        if (pending != null && submit.state() == extracted
                && submit.state() instanceof HumanoidRenderState humanoid
                && submit.model().getClass().getName().equals("dev.moddedmc.companion.EquipmentOverlays$FollowingArmor")) {
            preparedWornArmor(submit.model().root(), humanoid);
        }
        if (targetFrame == null || pending == null) return;
        var frame = submit.state();
        if (frame == null || frame.getClass() != targetFrame.getClass()) return;
        try {
            String material = (String) value(frame, "material");
            if (frame != targetFrame && value(frame, "baseFrame") != targetFrame) return;
            var field = submit.model().getClass().getDeclaredField("parts");
            field.setAccessible(true);
            Map<String, ModelPart> parts = (Map<String, ModelPart>) field.get(submit.model());
            var visible = new ArrayList<String>();
            for (var entry : parts.entrySet()) {
                ModelPart part = entry.getValue();
                boolean shown = part.visible;
                ModelPart current = part;
                String name = entry.getKey();
                while (shown) {
                    ModelPart parent = null;
                    String parentName = null;
                    for (var candidate : parts.entrySet()) {
                        if (candidate.getValue() != current && candidate.getValue().hasChild(name)
                                && candidate.getValue().getChild(name) == current) {
                            parent = candidate.getValue();
                            parentName = candidate.getKey();
                            break;
                        }
                    }
                    if (parent == null) break;
                    shown = parent.visible;
                    current = parent;
                    name = parentName;
                }
                if (shown && !part.skipDraw && !part.isEmpty()) visible.add(entry.getKey());
                if (material.isEmpty()) {
                    pending.add("part_pose." + entry.getKey(), Wire.GSON.toJsonTree(
                            new float[]{part.x, part.y, part.z, part.xRot, part.yRot, part.zRot,
                                    part.xScale, part.yScale, part.zScale}));
                }
            }
            var scattered = (java.util.List<String>) value(submit.model(), "renderedScatterParts");
            visible.addAll(scattered);
            visible.sort(String::compareTo);
            var pass = Wire.object("parts", visible);
            if (!material.isEmpty()) {
                var definition = value(frame, "definition");
                var layer = ((Map<?, ?>) value(definition, "materials")).get(material);
                pass.addProperty("mode", value(layer, "mode").toString());
                pass.addProperty("correct_type", submit.renderType().equals(value(layer, "renderType")));
            }
            String passName = material.isEmpty() ? "base" : material;
            pending.getAsJsonObject("model_passes").add(passName, pass);
            // Keep the existing exact-object assertions stable; expose individual pass fields separately.
            String prefix = "model_pass." + passName + ".";
            for (var fieldEntry : pass.entrySet()) pending.add(prefix + fieldEntry.getKey(), fieldEntry.getValue());
            pending.addProperty(prefix + "part_count", visible.size());
            pending.addProperty(prefix + "scatter_rendered", scattered.size());
            pending.addProperty(prefix + "scatter_declared", (Number) value(submit.model(), "declaredScatterCount"));
            pending.addProperty(prefix + "vertex_wave", (Boolean) value(submit.model(), "hasVertexWave"));
            pending.getAsJsonObject("model_render_types").addProperty(material.isEmpty() ? "base" : material,
                    submit.renderType().toString());
            if (!material.isEmpty() && submit.uvMapping() != null) {
                pending.add("material_uv_scale." + material, Wire.GSON.toJsonTree(
                        new float[]{submit.uvMapping().getU(1), submit.uvMapping().getV(1)}));
            }
        } catch (ReflectiveOperationException | RuntimeException e) {
            error = "Prepared model observation unavailable: " + e.getClass().getSimpleName();
        }
    }

    private static void preparedWornArmor(ModelPart root, HumanoidRenderState state) {
        // Multiple armor slots can submit the same baked mesh. Sample only visible parts
        // from each prepared pass, and accumulate the actual child transforms in this frame.
        if (!pending.has("worn_armor_parts")) pending.add("worn_armor_parts", new JsonObject());
        JsonObject parts = pending.getAsJsonObject("worn_armor_parts");
        pending.addProperty("worn_armor_age", state.ageInTicks);
        pending.addProperty("worn_armor_head_yaw", root.getChild("head").yRot);
        pending.addProperty("worn_armor_body_yaw", root.getChild("body").yRot);
        pending.addProperty("worn_armor_relative_yaw_abs", Math.abs(root.getChild("head").yRot - root.getChild("body").yRot));
        root.visit(new PoseStack(), (pose, path, index, cube) -> {
            if (path.isEmpty()) return;
            ModelPart part = root;
            String name = path.startsWith("/") ? path.substring(1) : path;
            for (String child : name.split("/")) {
                if (!part.visible || !part.hasChild(child)) return;
                part = part.getChild(child);
            }
            if (!part.visible || part.skipDraw) return;
            parts.add(name, Wire.object("yaw", part.yRot, "x_scale", part.xScale,
                    "y_scale", part.yScale, "z_scale", part.zScale));
        });
    }

    public static void frameCompleted(boolean renderLevel) {
        if (target == null) return;
        var level = Minecraft.getInstance().level;
        if (level == null || level.getEntity(target.getId()) != target || target.isRemoved()) {
            completed = null;
            error = "Requested entity is no longer loaded";
        } else {
            boolean actorComplete = !(target instanceof Interaction)
                    || actorSubmission != null && actorSubmission.complete();
            completed = renderLevel && actorComplete ? pending : null;
        }
        extracted = null;
        renderer = null;
        pending = null;
        targetFrame = null;
        actorSubmission = null;
        layers.clear();
    }

    static JsonObject sample() { return completed; }
    static String error() { return error; }
}
