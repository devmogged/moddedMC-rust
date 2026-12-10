package dev.moddedmc.companion.ponder;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import net.minecraft.core.Direction;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.jspecify.annotations.Nullable;

import java.util.ArrayList;
import java.util.List;

/** One compiled storyboard (docs/PONDER.md), split into timed steps. */
final class PonderScene {
    /** A display part: its item model, blockstate orientation, and whether it needs the Fixed transform. */
    record Model(Identifier id, Quaternionf orientation, boolean fixed) {}

    /** A carrier state with the spinning `overlay` and static `body` parts the world draws as displays. */
    record Palette(BlockState state, @Nullable Model overlay, @Nullable Model body, char axis) {}

    record Placed(int x, int y, int z, int palette, float speed) {}

    /** A step with its start tick on the scene timeline. */
    record Timed(int start, String op, JsonObject json) {}

    final Identifier id;
    final String title;
    final int[] size;
    final int[] basePlate;
    final float scale;
    /** Ponder's `setSceneOffsetY`: shifts the whole scene vertically, in blocks. */
    final float offsetY;
    final List<Palette> palette;
    final List<Placed> blocks;
    final List<Timed> steps;
    final List<Integer> keyframes;
    final int length;

    private PonderScene(Identifier id, String title, int[] size, int[] basePlate, float scale, float offsetY,
                        List<Palette> palette, List<Placed> blocks, List<Timed> steps, List<Integer> keyframes, int length) {
        this.id = id;
        this.title = title;
        this.size = size;
        this.basePlate = basePlate;
        this.scale = scale;
        this.offsetY = offsetY;
        this.palette = palette;
        this.blocks = blocks;
        this.steps = steps;
        this.keyframes = keyframes;
        this.length = length;
    }

    static PonderScene load(ResourceManager resources, Identifier id) {
        Identifier file = Identifier.fromNamespaceAndPath(id.getNamespace(), "moddedmc/ponder/" + id.getPath() + ".json");
        var resource = resources.getResource(file);
        if (resource.isEmpty()) return null;
        try (var reader = resource.get().openAsReader()) {
            return parse(id, JsonParser.parseReader(reader).getAsJsonObject());
        } catch (Exception e) {
            PonderIndex.LOG.warn("Invalid Ponder scene {}", file, e);
            return null;
        }
    }

    private static PonderScene parse(Identifier id, JsonObject json) {
        int[] size = ints(json.getAsJsonArray("size"));
        int[] plate = {0, 0, Math.max(size[0], size[2])};
        if (json.get("base_plate") instanceof JsonObject base) {
            plate = new int[]{integer(base, "x", 0), integer(base, "z", 0), integer(base, "size", plate[2])};
        }
        List<Palette> palette = new ArrayList<>();
        for (JsonElement element : json.getAsJsonArray("palette")) {
            JsonObject entry = element.getAsJsonObject();
            BlockState state = Block.stateById(entry.get("state").getAsInt());
            char axis = entry.has("axis") ? entry.get("axis").getAsString().charAt(0) : 'y';
            palette.add(new Palette(state, model(entry.get("overlay")), model(entry.get("body")), axis));
        }
        List<Placed> blocks = new ArrayList<>();
        for (JsonElement element : json.getAsJsonArray("blocks")) {
            JsonArray b = element.getAsJsonArray();
            float speed = b.size() > 4 ? b.get(4).getAsFloat() : 0;
            blocks.add(new Placed(b.get(0).getAsInt(), b.get(1).getAsInt(), b.get(2).getAsInt(), b.get(3).getAsInt(), speed));
        }
        List<Timed> steps = new ArrayList<>();
        List<Integer> keyframes = new ArrayList<>();
        int time = 0;
        int end = 0;
        for (JsonElement element : json.getAsJsonArray("steps")) {
            JsonObject step = element.getAsJsonObject();
            String op = step.has("op") ? step.get("op").getAsString() : "";
            switch (op) {
                case "idle" -> time += Math.max(0, integer(step, "ticks", 0));
                case "keyframe" -> keyframes.add(time);
                default -> {
                    steps.add(new Timed(time, op, step));
                    if (step.has("keyframe") && step.get("keyframe").getAsBoolean()) keyframes.add(time);
                    end = Math.max(end, time + Math.max(1, integer(step, "ticks", 0)));
                }
            }
        }
        return new PonderScene(id, json.get("title").getAsString(), size, plate,
                json.has("scale") ? json.get("scale").getAsFloat() : 1,
                json.has("offset_y") ? json.get("offset_y").getAsFloat() : 0, List.copyOf(palette), List.copyOf(blocks),
                List.copyOf(steps), List.copyOf(keyframes), Math.max(time, end));
    }

    private static @Nullable Model model(@Nullable JsonElement element) {
        if (!(element instanceof JsonObject json)) return null;
        JsonArray q = json.getAsJsonArray("orientation");
        return new Model(Identifier.parse(json.get("model").getAsString()),
                new Quaternionf(q.get(0).getAsFloat(), q.get(1).getAsFloat(), q.get(2).getAsFloat(), q.get(3).getAsFloat()),
                json.has("fixed") && json.get("fixed").getAsBoolean());
    }

    static int integer(JsonObject json, String key, int fallback) {
        return json.has(key) ? json.get(key).getAsInt() : fallback;
    }

    static int[] ints(JsonArray array) {
        int[] values = new int[array.size()];
        for (int i = 0; i < values.length; i++) values[i] = array.get(i).getAsInt();
        return values;
    }

    static float[] floats(JsonArray array) {
        float[] values = new float[array.size()];
        for (int i = 0; i < values.length; i++) values[i] = array.get(i).getAsFloat();
        return values;
    }

    static Vector3f vec(JsonObject json, String key) {
        float[] v = floats(json.getAsJsonArray(key));
        return new Vector3f(v[0], v[1], v[2]);
    }

    static Direction direction(JsonObject json) {
        Direction direction = json.has("dir") ? Direction.byName(json.get("dir").getAsString()) : null;
        return direction == null ? Direction.DOWN : direction;
    }
}
