package dev.moddedmc.companion;

import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtOps;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.RegistryOps;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.level.Level;

/** A server-declared, visual-only ingredient and active-use animation. */
public final class HeldIngredientPresentation {
    public static final String KEY = "moddedmc:held_ingredient";

    private HeldIngredientPresentation() {}

    public record Spec(CompoundTag ingredient, Identifier bodyModel, long startedAt, int duration,
                       long flipTimestamp, boolean flipping, boolean flipped, int flipTicks,
                       float ingredientY, float ingredientScale, float ingredientRotation,
                       float flipDegrees, float hopHeight, float bodyPitch, float bodyPivotZ,
                       float bodyDepth, float armPitch, float armAmplitude, int barColor) {
        public float phase(Level level, float partial) {
            if (!flipping || level == null) return 0;
            return (float) Math.clamp((level.getGameTime() - (double) flipTimestamp + partial) / flipTicks, 0, 1);
        }

        public int barWidth(Level level) {
            if (level == null) return 0;
            return (int) Math.round(13 * Math.clamp((level.getGameTime() - (double) startedAt) / duration, 0, 1));
        }

        public ItemStack ingredientStack(Level level) {
            if (level == null) return ItemStack.EMPTY;
            var id = Identifier.tryParse(ingredient.getStringOr("id", ""));
            if (id == null) return ItemStack.EMPTY;
            var tag = ingredient.copy();
            // Custom registry entries are carried as vanilla items on the client.
            if (!id.getNamespace().equals("minecraft")) tag.putString("id", "minecraft:paper");
            var ops = RegistryOps.create(NbtOps.INSTANCE, level.registryAccess());
            var stack = ItemStack.CODEC.parse(ops, tag).result().orElse(ItemStack.EMPTY);
            if (!stack.isEmpty() && !id.getNamespace().equals("minecraft")) {
                stack.set(DataComponents.ITEM_MODEL, id);
            }
            return stack;
        }
    }

    public static Spec read(ItemStack stack) {
        if (!Companion.negotiated() || stack.isEmpty()) return null;
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        if (custom == null) return null;
        var root = custom.copyTag();
        var spec = root.getCompound(KEY).orElse(null);
        if (spec == null || spec.getIntOr("version", 0) != 1) return null;
        String ingredientKey = spec.getStringOr("ingredient_key", "");
        String flipKey = spec.getStringOr("flip_timestamp_key", "");
        String flippedKey = spec.getStringOr("flipped_key", "");
        if (!validKey(ingredientKey) || !validKey(flipKey) || !validKey(flippedKey)) return null;
        var ingredient = root.getCompound(ingredientKey).orElse(null);
        if (ingredient == null || ingredient.sizeInBytes() > 16384) return null;
        int duration = spec.getIntOr("duration", 0);
        int flipTicks = spec.getIntOr("flip_ticks", 0);
        int color = spec.getIntOr("bar_color", -1);
        if (duration < 1 || duration > 65535 || flipTicks < 1 || flipTicks > 120
                || color < 0 || color > 0xffffff) return null;
        String bodyModel = spec.getStringOr("body_model", "");
        var bodyId = bodyModel.length() <= 128 && bodyModel.contains(":")
                ? Identifier.tryParse(bodyModel) : null;
        if (bodyId == null) return null;
        return new Spec(ingredient, bodyId, spec.getLongOr("started_at", 0), duration,
                root.getLongOr(flipKey, 0), root.contains(flipKey),
                root.getBooleanOr(flippedKey, false), flipTicks,
                bounded(spec, "ingredient_y", 0.0625f, -2, 2),
                bounded(spec, "ingredient_scale", 0.5f, 0.01f, 2),
                bounded(spec, "ingredient_rotation", 0, -360, 360),
                bounded(spec, "flip_degrees", 180, -360, 360),
                bounded(spec, "hop_height", 0, 0, 2),
                bounded(spec, "body_pitch", 0, -90, 90),
                bounded(spec, "body_pivot_z", 0, -2, 2),
                bounded(spec, "body_depth", 0, -2, 2),
                bounded(spec, "arm_pitch", 0, -180, 180),
                bounded(spec, "arm_amplitude", 0, -90, 90), color);
    }

    private static boolean validKey(String key) {
        return key.length() <= 128 && key.contains(":") && Identifier.tryParse(key) != null
                && !KEY.equals(key);
    }

    private static float bounded(CompoundTag tag, String key, float fallback, float min, float max) {
        float value = tag.getFloatOr(key, fallback);
        return Float.isFinite(value) ? Math.clamp(value, min, max) : fallback;
    }
}
