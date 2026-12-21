package dev.moddedmc.companion.ponder;

import com.google.gson.JsonObject;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.util.Mth;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.phys.AABB;
import org.joml.Quaternionf;
import org.joml.Vector3f;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Live scene state, advanced one 20 Hz tick at a time so seeking replays from the start. */
final class PonderPlayback {
    /** Ponder's section fly-in and fly-out length. */
    static final int SECTION_TICKS = 15;
    /** Ponder's camera turn length for `rotateCameraY`. */
    static final int CAMERA_TICKS = 20;
    /** Ponder's outline chase length when a slot moves to a new box. */
    static final int CHASE_TICKS = 4;
    /** How long an indicator's particles stay. */
    static final int INDICATOR_TICKS = 20;
    /** Super Glue's outline color in Create's glue scenes. */
    private static final int GLUE = 0xB9E07F;

    record Transform(int start, int ticks, Vector3f offset, Vector3f pivot, Vector3f degrees) {
        float progress(float time) {
            if (ticks == 0) return time >= start ? 1 : 0;
            return Math.clamp((time - start) / ticks, 0, 1);
        }
    }

    /** Section instructions add their delta per tick. Repeated turns about the
     * same pivot accumulate the Euler angles rather than replacing them. */
    static PonderWire.Placement sectionPlacement(Vector3f original, Vector3f revealed,
                                                  List<Transform> transforms, float time) {
        if (transforms.isEmpty()) return new PonderWire.Placement(original, revealed, null, null);
        var position = new Vector3f(revealed);
        Map<Vector3f, Vector3f> rotations = new LinkedHashMap<>();
        for (var transform : transforms) {
            if (time < transform.start()) continue;
            float progress = transform.progress(time);
            position.fma(progress, transform.offset());
            if (transform.degrees().lengthSquared() > 0) {
                rotations.computeIfAbsent(transform.pivot(), p -> new Vector3f())
                        .fma(progress, transform.degrees());
            }
        }
        Quaternionf orientation = null;
        for (var entry : rotations.entrySet()) {
            var d = new Vector3f(entry.getValue()).mul(Mth.DEG_TO_RAD);
            var rotation = new Quaternionf().rotateXYZ(d.x, d.y, d.z);
            var pivot = entry.getKey();
            position.sub(pivot).rotate(rotation).add(pivot);
            orientation = orientation == null ? rotation : rotation.mul(orientation);
        }
        // The position already includes the section's orbit. Rotate local
        // model coordinates (including wire sockets) around that position.
        return new PonderWire.Placement(original, position, orientation,
                orientation == null ? null : position);
    }

    static final class Live {
        final int x, y, z;
        int palette;
        float speed;
        float angle, previousAngle;
        boolean visible;
        int shownAt = Integer.MIN_VALUE, hiddenAt = Integer.MIN_VALUE;
        int showTicks = SECTION_TICKS, hideTicks = SECTION_TICKS;
        Direction direction = Direction.DOWN;
        final List<Transform> transforms = new ArrayList<>();
        /** `rotate_bearing` turns: start, ticks and degrees added on top of the kinetic spin. */
        final List<Transform> turns = new ArrayList<>();
        PonderPartAnimation animation;
        PonderCuboid cuboid;

        Live(int x, int y, int z, int palette, float speed) {
            this.x = x;
            this.y = y;
            this.z = z;
            this.palette = palette;
            this.speed = speed;
        }
    }

    record Text(int start, int ticks, Component text, Vector3f point, boolean near, int color) {}

    /** An outline; reusing a slot glides from the slot's previous box, like Ponder's chase. */
    record Outline(int start, int ticks, AABB box, AABB from, int color) {}

    /** An item resting on a block, dropped in from `direction` like Ponder's `createItemOnBeltLike`. */
    record ShownItem(int start, int ticks, Vector3f position, Direction direction, ItemStack item) {}

    /** Create's rotation indicator: particles orbiting a kinetic block, colored by its speed level. */
    record Indicator(int start, Vector3f center, char axis, float speed) {}

    /** A saved wire; the frame resolves its endpoints from the visible scene blocks. */
    record Wire(int start, PonderWire.Link link) {}

    record Controls(int start, int ticks, Vector3f point, Direction pointing, String action, ItemStack item, boolean sneak, boolean control) {}

    final PonderScene scene;
    final Map<Long, Live> blocks = new LinkedHashMap<>();
    final List<Text> texts = new ArrayList<>();
    final Map<String, Outline> outlines = new HashMap<>();
    final List<Controls> controls = new ArrayList<>();
    final List<PonderFilterSlot> filterSlots = new ArrayList<>();
    final List<ShownItem> items = new ArrayList<>();
    final List<Indicator> indicators = new ArrayList<>();
    final Map<String, Wire> wires = new LinkedHashMap<>();
    final PonderActors actors = new PonderActors();
    final PonderSceneEffects effects = new PonderSceneEffects(this);
    int tick;
    private int next;
    private int outlineSerial;
    float cameraYaw, cameraFrom, cameraTo;
    int cameraStart = Integer.MIN_VALUE;

    PonderPlayback(PonderScene scene) {
        this.scene = scene;
        for (var placed : scene.blocks) {
            blocks.put(key(placed.x(), placed.y(), placed.z()),
                    new Live(placed.x(), placed.y(), placed.z(), placed.palette(), placed.speed()));
        }
    }

    static long key(int x, int y, int z) {
        return ((long) x << 42) | ((long) (y & 0x1FFFFF) << 21) | (z & 0x1FFFFF);
    }

    void advanceTo(int target) {
        while (tick < target) step();
    }

    boolean finished() {
        return tick >= scene.length;
    }

    private void step() {
        // Ponder ticks visible block entities before executing the next scene instructions.
        for (Live live : blocks.values()) {
            if (!live.visible || live.hiddenAt != Integer.MIN_VALUE) continue;
            if (live.cuboid != null) live.cuboid.tick();
            if (live.animation != null && live.animation.ticksBeforeInstructions()) live.animation.tick();
        }
        effects.tick(tick);
        while (next < scene.steps.size() && scene.steps.get(next).start() <= tick) {
            var step = scene.steps.get(next++);
            try {
                apply(step.start(), step.op(), step.json());
            } catch (RuntimeException e) {
                PonderIndex.LOG.warn("Skipped Ponder step {} in {}", step.op(), scene.id, e);
            }
        }
        for (Live live : blocks.values()) {
            live.previousAngle = live.angle;
            // Create's kinetic visuals turn 0.3 degrees per tick per RPM.
            live.angle = (live.angle + live.speed * Mth.TWO_PI / 1200f) % Mth.TWO_PI;
            if (live.animation != null && !live.animation.ticksBeforeInstructions()) live.animation.tick();
        }
        actors.tick(blocks);
        effects.emit(tick);
        if (cameraStart != Integer.MIN_VALUE) {
            float progress = Math.min(1, (tick + 1 - cameraStart) / (float) CAMERA_TICKS);
            cameraYaw = Mth.lerp(ease(progress), cameraFrom, cameraTo);
        }
        tick++;
    }

    private void apply(int start, String op, JsonObject json) {
        switch (op) {
            case "scene_entity" -> effects.entity(json);
            case "scene_particles" -> effects.emitter(json, start);
            case "show_base_plate" -> {
                int[] plate = scene.basePlate;
                for (Live live : select(plate[0], 0, plate[1], plate[0] + plate[2] - 1, 0, plate[1] + plate[2] - 1)) {
                    show(live, start, Direction.UP);
                }
            }
            case "show_section" -> {
                Direction direction = PonderScene.direction(json);
                for (Live live : select(json)) {
                    show(live, start, direction);
                    live.showTicks = Math.max(0, PonderScene.integer(json, "fade_ticks", SECTION_TICKS));
                }
            }
            case "hide_section" -> {
                Direction direction = PonderScene.direction(json);
                for (Live live : select(json)) {
                    live.hiddenAt = start;
                    live.direction = direction;
                    live.hideTicks = Math.max(0, PonderScene.integer(json, "fade_ticks", SECTION_TICKS));
                }
            }
            case "set_blocks" -> {
                for (var element : json.getAsJsonArray("blocks")) {
                    int[] b = PonderScene.ints(element.getAsJsonArray());
                    Live live = blocks.computeIfAbsent(key(b[0], b[1], b[2]), k -> new Live(b[0], b[1], b[2], 0, 0));
                    live.palette = b[3];
                    if (!live.visible) show(live, start - SECTION_TICKS, Direction.DOWN);
                }
            }
            case "set_block", "pipe_change" -> {
                int[] pos = PonderScene.ints(json.getAsJsonArray("pos"));
                Live live = blocks.computeIfAbsent(key(pos[0], pos[1], pos[2]), k -> new Live(pos[0], pos[1], pos[2], 0, 0));
                live.palette = json.get("palette").getAsInt();
                if (!live.visible) show(live, start - SECTION_TICKS, Direction.DOWN);
            }
            case "destroy_block" -> {
                int[] pos = PonderScene.ints(json.getAsJsonArray("pos"));
                blocks.remove(key(pos[0], pos[1], pos[2]));
            }
            case "kinetic_speed" -> {
                for (Live live : select(json)) {
                    if (json.has("rpm")) live.speed = json.get("rpm").getAsFloat();
                    else if (json.has("multiply")) live.speed *= json.get("multiply").getAsFloat();
                }
            }
            case "block_entity_data" -> {
                JsonObject data = json.getAsJsonObject("data");
                if (data != null) {
                    for (Live live : select(json)) {
                        if (data.has("Speed")) live.speed = data.get("Speed").getAsFloat();
                        if (live.animation != null) live.animation.update(data);
                        if (live.cuboid != null) live.cuboid.update(data);
                    }
                }
            }
            case "animate_cuboid" -> {
                int[] pos = PonderScene.ints(json.getAsJsonArray("pos"));
                Live live = blocks.get(key(pos[0], pos[1], pos[2]));
                if (live != null) live.cuboid = new PonderCuboid(json);
            }
            case "animate_parts", "orient_parts", "clear_parts" -> {
                int[] pos = PonderScene.ints(json.getAsJsonArray("pos"));
                Live live = blocks.get(key(pos[0], pos[1], pos[2]));
                if (live != null) {
                    if (op.equals("animate_parts")) live.animation = PonderPartAnimation.parse(json);
                    else if (op.equals("clear_parts")) live.animation = null;
                    else if (live.animation != null) live.animation.orient(json);
                }
            }
            case "rotate_bearing" -> {
                int[] pos = PonderScene.ints(json.getAsJsonArray("pos"));
                Live live = blocks.get(key(pos[0], pos[1], pos[2]));
                if (live != null) {
                    live.turns.add(new Transform(start, Math.max(1, PonderScene.integer(json, "ticks", 1)),
                            new Vector3f(), new Vector3f(), new Vector3f(json.get("degrees").getAsFloat(), 0, 0)));
                }
            }
            case "show_item" -> {
                int[] pos = PonderScene.ints(json.getAsJsonArray("pos"));
                Direction from = PonderScene.direction(json);
                items.add(new ShownItem(start, PonderScene.integer(json, "ticks", Integer.MAX_VALUE / 2),
                        new Vector3f(pos[0] + 0.5f, pos[1] + 13 / 16f, pos[2] + 0.5f), from, stack(json.get("item").getAsString())));
            }
            case "wire" -> {
                int[] a = PonderScene.ints(json.getAsJsonArray("from"));
                int[] b = PonderScene.ints(json.getAsJsonArray("to"));
                String id = Math.min(key(a[0], a[1], a[2]), key(b[0], b[1], b[2])) + "/" + Math.max(key(a[0], a[1], a[2]), key(b[0], b[1], b[2]));
                if (json.has("connected") && !json.get("connected").getAsBoolean()) {
                    wires.remove(id);
                } else {
                    Vector3f from = json.has("from_point") ? PonderScene.vec(json, "from_point") : new Vector3f(a[0] + 0.5f, a[1] + 0.5f, a[2] + 0.5f);
                    Vector3f to = json.has("to_point") ? PonderScene.vec(json, "to_point") : new Vector3f(b[0] + 0.5f, b[1] + 0.5f, b[2] + 0.5f);
                    // Release wires sag by the distance between block centers, not connector tips.
                    float distance = (float) Math.sqrt(Math.pow(b[0] - a[0], 2) + Math.pow(b[1] - a[1], 2) + Math.pow(b[2] - a[2], 2));
                    String material = json.has("material") ? json.get("material").getAsString() : "copper";
                    String namespace = scene.id.getNamespace();
                    Identifier texture = json.has("texture") ? Identifier.parse(json.get("texture").getAsString())
                            : Identifier.fromNamespaceAndPath(namespace, "textures/wire/" + material + ".png");
                    PonderWire.Catenary catenary = json.has("curve") && json.get("curve").getAsString().equals("catenary")
                            ? new PonderWire.Catenary(PonderScene.integer(json, "max_length", 16),
                                    PonderScene.integer(json, "sections_per_block", 10))
                            : null;
                    wires.put(id, new Wire(start, new PonderWire.Link(
                            new PonderWire.Endpoint(key(a[0], a[1], a[2]), from),
                            new PonderWire.Endpoint(key(b[0], b[1], b[2]), to), distance, texture, catenary)));
                }
            }
            case "move_section", "rotate_section" -> {
                int ticks = Math.max(0, PonderScene.integer(json, "ticks", 1));
                List<Live> selected = select(json);
                Vector3f offset = json.has("offset") ? PonderScene.vec(json, "offset") : new Vector3f();
                Vector3f degrees = json.has("degrees") ? PonderScene.vec(json, "degrees") : new Vector3f();
                int[] from = PonderScene.ints(json.getAsJsonArray("from"));
                int[] to = PonderScene.ints(json.getAsJsonArray("to"));
                Vector3f pivot = json.has("pivot") ? PonderScene.vec(json, "pivot")
                        : new Vector3f((from[0] + to[0] + 1) / 2f, (from[1] + to[1] + 1) / 2f, (from[2] + to[2] + 1) / 2f);
                for (Live live : selected) live.transforms.add(new Transform(start, ticks, offset, pivot, degrees));
            }
            case "filter_slot" -> filterSlots.add(PonderFilterSlot.at(start,
                    PonderScene.integer(json, "ticks", 0), PonderScene.vec(json, "point"), PonderScene.direction(json)));
            case "text" -> {
                Component text = json.has("key") ? Component.translatable(json.get("key").getAsString())
                        : Component.literal(json.get("text").getAsString());
                Vector3f point = json.has("point") ? PonderScene.vec(json, "point") : null;
                boolean near = json.has("place_near") && json.get("place_near").getAsBoolean();
                texts.add(new Text(start, PonderScene.integer(json, "ticks", 60), text, point, near, color(json, 0xEEEEEE)));
            }
            case "outline" -> {
                AABB box;
                if (json.has("box")) {
                    float[] b = PonderScene.floats(json.getAsJsonArray("box"));
                    box = new AABB(b[0], b[1], b[2], b[3], b[4], b[5]);
                } else {
                    int[] from = PonderScene.ints(json.getAsJsonArray("from"));
                    int[] to = PonderScene.ints(json.getAsJsonArray("to"));
                    box = new AABB(Math.min(from[0], to[0]), Math.min(from[1], to[1]), Math.min(from[2], to[2]),
                            Math.max(from[0], to[0]) + 1, Math.max(from[1], to[1]) + 1, Math.max(from[2], to[2]) + 1);
                }
                String slot = json.has("slot") ? json.get("slot").getAsString() : "#" + outlineSerial++;
                Outline previous = outlines.get(slot);
                AABB from = previous != null && start < previous.start() + previous.ticks() ? previous.box() : box;
                outlines.put(slot, new Outline(start, PonderScene.integer(json, "ticks", 60), box, from, color(json, 0xEEEEEE)));
            }
            case "super_glue" -> {
                int[] from = PonderScene.ints(json.getAsJsonArray("from"));
                int[] to = json.has("to") ? PonderScene.ints(json.getAsJsonArray("to")) : from;
                AABB box = new AABB(Math.min(from[0], to[0]), Math.min(from[1], to[1]), Math.min(from[2], to[2]),
                        Math.max(from[0], to[0]) + 1, Math.max(from[1], to[1]) + 1, Math.max(from[2], to[2]) + 1);
                outlines.put("glue", new Outline(start, PonderScene.integer(json, "ticks", 40), box, box, GLUE));
            }
            case "controls" -> {
                ItemStack item = json.has("item") ? stack(json.get("item").getAsString()) : ItemStack.EMPTY;
                Direction pointing = json.has("pointing") ? Direction.byName(json.get("pointing").getAsString()) : Direction.DOWN;
                controls.add(new Controls(start, PonderScene.integer(json, "ticks", 60), PonderScene.vec(json, "point"),
                        pointing == null ? Direction.DOWN : pointing,
                        json.has("action") ? json.get("action").getAsString() : "",
                        item, json.has("sneak") && json.get("sneak").getAsBoolean(),
                        json.has("control") && json.get("control").getAsBoolean()));
            }
            case "rotate_camera" -> {
                cameraFrom = cameraYaw;
                cameraTo = cameraYaw + json.get("degrees").getAsFloat();
                cameraStart = start;
            }
            case "indicator" -> {
                int[] pos = PonderScene.ints(json.getAsJsonArray("pos"));
                Live live = blocks.get(key(pos[0], pos[1], pos[2]));
                if (live != null && live.speed != 0) {
                    indicators.add(new Indicator(start, new Vector3f(pos[0] + 0.5f, pos[1] + 0.5f, pos[2] + 0.5f),
                            scene.palette.get(live.palette).axis(), live.speed));
                }
            }
            default -> {
                if (!actors.apply(op, json, start))
                    PonderIndex.LOG.debug("Unknown Ponder step {} in {}", op, scene.id);
            }
        }
    }

    /** A display stack for an item model id, as the pack serves mod items. */
    static ItemStack stack(String model) {
        ItemStack item = new ItemStack(Items.PAPER);
        item.set(DataComponents.ITEM_MODEL, Identifier.parse(model));
        return item;
    }

    private static void show(Live live, int start, Direction direction) {
        live.visible = true;
        live.shownAt = start;
        live.hiddenAt = Integer.MIN_VALUE;
        live.direction = direction;
        live.showTicks = SECTION_TICKS;
        live.hideTicks = SECTION_TICKS;
    }

    private List<Live> select(JsonObject json) {
        int[] from = PonderScene.ints(json.getAsJsonArray("from"));
        int[] to = PonderScene.ints(json.getAsJsonArray("to"));
        return select(from[0], from[1], from[2], to[0], to[1], to[2]);
    }

    private List<Live> select(int x0, int y0, int z0, int x1, int y1, int z1) {
        List<Live> selected = new ArrayList<>();
        for (Live live : blocks.values()) {
            if (live.x >= Math.min(x0, x1) && live.x <= Math.max(x0, x1)
                    && live.y >= Math.min(y0, y1) && live.y <= Math.max(y0, y1)
                    && live.z >= Math.min(z0, z1) && live.z <= Math.max(z0, z1)) {
                selected.add(live);
            }
        }
        return selected;
    }

    /** Ponder's palette, by its lowercase names, or an RGB hex string. */
    static int color(JsonObject json, int fallback) {
        if (!json.has("color")) return fallback;
        String name = json.get("color").getAsString();
        return switch (name) {
            case "white" -> 0xEEEEEE;
            case "black" -> 0x221111;
            case "red" -> 0xFF5D6C;
            case "green" -> 0x8CBA51;
            case "blue" -> 0x5F6CAF;
            case "slow" -> 0x22FF22;
            case "medium" -> 0x0084FF;
            case "fast" -> 0xFF55FF;
            case "input" -> 0x7FCDE0;
            case "output" -> 0xDDC166;
            default -> {
                try {
                    yield Integer.parseInt(name.replace("#", ""), 16);
                } catch (NumberFormatException e) {
                    yield fallback;
                }
            }
        };
    }

    /** Create's speed level colors: slow below 30 RPM, medium below 100, fast above. */
    static int speedColor(float speed) {
        float rpm = Math.abs(speed);
        return rpm < 30 ? 0x22FF22 : rpm < 100 ? 0x0084FF : 0xFF55FF;
    }

    static float ease(float progress) {
        float t = Math.clamp(progress, 0, 1);
        return t * t * (3 - 2 * t);
    }
}
