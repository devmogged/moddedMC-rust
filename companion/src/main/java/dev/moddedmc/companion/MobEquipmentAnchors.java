package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.EnumSet;
import java.util.List;
import java.util.Set;
import java.util.function.Consumer;
import java.util.function.Function;
import java.util.function.Predicate;
import java.util.function.Supplier;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.world.entity.HumanoidArm;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;

/** Opt-in living hand equipment on the same sampled bones as native custom models. */
public final class MobEquipmentAnchors {
    private MobEquipmentAnchors() {}

    public enum Slot {
        MAINHAND, OFFHAND;

        ItemDisplayContext context(HumanoidArm mainArm) {
            var arm = this == MAINHAND ? mainArm : mainArm.getOpposite();
            return arm == HumanoidArm.RIGHT ? ItemDisplayContext.THIRD_PERSON_RIGHT_HAND
                    : ItemDisplayContext.THIRD_PERSON_LEFT_HAND;
        }

        ItemStack stack(LivingEntity entity) {
            return this == MAINHAND ? entity.getMainHandItem() : entity.getOffhandItem();
        }

        static Slot parse(String name) {
            return switch (name) {
                case "mainhand" -> MAINHAND;
                case "offhand" -> OFFHAND;
                default -> throw new IllegalArgumentException("equipment anchor slot");
            };
        }
    }

    public record Offset(float x, float y, float z) {}
    public record Anchor(Slot slot, String bone, Offset translation, Offset rotation) {}
    private static final Set<String> FIELDS = Set.of("slot", "bone", "translation", "rotation");

    static List<Anchor> parse(JsonObject json, Set<String> bones) {
        if (!json.has("equipment_anchors")) return List.of();
        var value = json.get("equipment_anchors");
        if (!value.isJsonArray()) throw new IllegalArgumentException("equipment anchors must be an array");
        var entries = value.getAsJsonArray();
        if (entries.isEmpty() || entries.size() > Slot.values().length)
            throw new IllegalArgumentException("equipment anchor count");
        var seen = EnumSet.noneOf(Slot.class);
        var anchors = new ArrayList<Anchor>();
        for (var entry : entries) {
            if (!entry.isJsonObject()) throw new IllegalArgumentException("equipment anchor entry");
            var object = entry.getAsJsonObject();
            if (!object.keySet().equals(FIELDS)) throw new IllegalArgumentException("equipment anchor fields");
            var slot = Slot.parse(string(object.get("slot")));
            if (!seen.add(slot)) throw new IllegalArgumentException("duplicate equipment anchor slot");
            String bone = string(object.get("bone"));
            if (!bones.contains(bone)) throw new IllegalArgumentException("equipment anchor bone");
            anchors.add(new Anchor(slot, bone, offset(object.get("translation"), 4),
                    offset(object.get("rotation"), 360)));
        }
        return List.copyOf(anchors);
    }

    private static String string(JsonElement value) {
        if (value == null || !value.isJsonPrimitive() || !value.getAsJsonPrimitive().isString())
            throw new IllegalArgumentException("equipment anchor string");
        return value.getAsString();
    }

    private static Offset offset(JsonElement value, float limit) {
        if (value == null || !value.isJsonArray() || value.getAsJsonArray().size() != 3)
            throw new IllegalArgumentException("equipment anchor vector");
        var axes = value.getAsJsonArray();
        float[] result = new float[3];
        for (int i = 0; i < result.length; i++) {
            var axis = axes.get(i);
            if (!axis.isJsonPrimitive() || !axis.getAsJsonPrimitive().isNumber())
                throw new IllegalArgumentException("equipment anchor vector number");
            double coordinate = axis.getAsDouble();
            if (!Double.isFinite(coordinate) || Math.abs(coordinate) > limit)
                throw new IllegalArgumentException("equipment anchor vector bounds");
            result[i] = (float) coordinate;
        }
        return new Offset(result[0], result[1], result[2]);
    }

    record Selection<T>(Anchor anchor, T item, ItemDisplayContext context) {}

    // Both production extraction and pure tests select the real slot, not the bone's name.
    static <T> List<Selection<T>> select(List<Anchor> anchors, HumanoidArm mainArm,
                                        Function<Slot, T> stack, Predicate<T> empty) {
        var selected = new ArrayList<Selection<T>>();
        for (var anchor : anchors) {
            T item = stack.apply(anchor.slot());
            if (item != null && !empty.test(item))
                selected.add(new Selection<>(anchor, item, anchor.slot().context(mainArm)));
        }
        return List.copyOf(selected);
    }

    public interface Holder {
        Captured moddedmc$equipmentAnchors();
        void moddedmc$equipmentAnchors(Captured equipment);
    }

    /** A capture belongs to one render Frame and the exact client entity/world/connection. */
    record Identity(Object frame, WeakReference<Object> entity, WeakReference<Object> level,
                    WeakReference<Object> connection) {
        Identity(Object frame, Object entity, Object level, Object connection) {
            this(frame, new WeakReference<>(entity), new WeakReference<>(level), new WeakReference<>(connection));
        }

        boolean matches(Object currentFrame, Object currentEntity, Object currentLevel, Object currentConnection) {
            return frame != null && frame == currentFrame && currentEntity != null && entity.get() == currentEntity
                    && currentLevel != null && level.get() == currentLevel
                    && currentConnection != null && connection.get() == currentConnection;
        }
    }

    private record Rendered(Anchor anchor, ItemStackRenderState item) {}
    public static final class Captured {
        private final Identity identity;
        private final List<Rendered> items;

        private Captured(Identity identity, List<Rendered> items) {
            this.identity = identity;
            this.items = List.copyOf(items);
        }
    }

    // A reused render state must forget the prior capture even if the next capture
    // is empty, unavailable, or fails during resolution.
    static <T> void replace(Consumer<T> store, Supplier<T> capture) {
        store.accept(null);
        T next = capture.get();
        if (next != null) store.accept(next);
    }

    public static void extract(Holder holder, MobModels.Frame frame, LivingEntity entity) {
        replace(holder::moddedmc$equipmentAnchors, () -> capture(frame, entity));
    }

    private static Captured capture(MobModels.Frame frame, LivingEntity entity) {
        if (frame == null || frame.definition().equipmentAnchors().isEmpty() || !Companion.negotiated())
            return null;
        var client = Minecraft.getInstance();
        var level = client.level;
        var connection = client.getConnection();
        if (level == null || connection == null || entity.isRemoved() || level.getEntity(entity.getId()) != entity)
            return null;
        var selected = select(frame.definition().equipmentAnchors(), entity.getMainArm(),
                slot -> slot.stack(entity), ItemStack::isEmpty);
        if (selected.isEmpty()) return null;
        var items = new ArrayList<Rendered>(selected.size());
        var resolver = client.getItemModelResolver();
        for (var item : selected) {
            var rendering = new ItemStackRenderState();
            // The native resolver receives the tracked stack and living owner, not an
            // artificial stand-in. Only the resolved display state survives extraction.
            resolver.updateForLiving(rendering, item.item(), item.context(), entity);
            items.add(new Rendered(item.anchor(), rendering));
        }
        return new Captured(new Identity(frame, entity, level, connection), items);
    }

    static boolean applyPose(MobModels.NativeModel model, Anchor anchor, PoseStack pose) {
        if (!model.applyBonePose(anchor.bone(), pose)) return false;
        var t = anchor.translation();
        var r = anchor.rotation();
        pose.translate(t.x(), t.y(), t.z());
        pose.rotate(Axis.XP.rotationDegrees(r.x()));
        pose.rotate(Axis.YP.rotationDegrees(r.y()));
        pose.rotate(Axis.ZP.rotationDegrees(r.z()));
        return true;
    }

    public static void submit(Captured captured, MobModels.Frame frame, PoseStack pose,
                              SubmitNodeCollector collector, int light, int overlay, int outline) {
        if (captured == null || frame == null || !Companion.negotiated()) return;
        var client = Minecraft.getInstance();
        var level = client.level;
        if (level == null || !(captured.identity.entity().get() instanceof LivingEntity entity)
                || entity.isRemoved()
                || !captured.identity.matches(frame, level.getEntity(entity.getId()), level, client.getConnection()))
            return;
        var model = frame.definition().model();
        // The base model is deferred, so sample precisely its submitted Frame for
        // the hand matrices now, just as the static overlay attachments do.
        model.setupAnim(frame);
        for (var item : captured.items) {
            pose.pushPose();
            try {
                if (applyPose(model, item.anchor(), pose))
                    item.item().submit(pose, collector, light, overlay, outline);
            } finally {
                pose.popPose();
            }
        }
    }
}
