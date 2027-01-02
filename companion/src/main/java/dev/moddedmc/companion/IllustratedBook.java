package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.minecraft.resources.Identifier;

/** Validated, localized book content for an optional version-two pack screen. */
record IllustratedBook(String key, String title, int last, List<Line> lines,
                       List<Portrait> entities, List<Picture> items, List<Recipe> recipes,
                       Map<String, Link> links, Map<String, Target> targets,
                       Set<Identifier> models, Map<Preview, Pose> defaultPoses, String back) {
    record Line(int page, int x, int y, String text) {}
    record Position(int page, int x, int y, float scale) {}
    record Link(String key, Identifier entity, int page, int x, int y, int size,
                float buttonScale, float scale, float dx, float dy, Identifier icon) {}
    record Target(String title, String action) {}
    record Portrait(Position at, Identifier entity, float pitch, float yaw, float roll,
                    boolean follow, int bodyModel) {}
    record Cycle(Identifier entity, float scale) {}
    record Picture(Position at, Identifier item, List<Cycle> cycle, int period) {}
    record Cell(Identifier tag, List<Identifier> choices) {}
    record Recipe(Position at, Identifier id, boolean shapeless, List<Cell> cells,
                  Identifier result, int count) {}
    record Preview(Identifier kind, int variant) {}
    record Pose(String part, String variant, float scale) {}
    private record Template(Map<String, Link> links, Set<Identifier> models,
                            Map<Preview, Pose> defaultPoses) {}

    boolean index() { return back == null; }

    int initialSpread(int remembered) {
        return index() ? Math.clamp(remembered, 0, last) : 0;
    }

    static int cycleIndex(int ticks, int period, int count) {
        return Math.floorMod(Math.floorDiv(ticks, period), count);
    }

    static float titleScale(int width) {
        return 2f - Math.clamp((width - 80) * .011f, 0f, 1.95f);
    }

    static boolean validTemplate(JsonObject book) {
        try {
            template(book, null);
            return true;
        } catch (RuntimeException invalid) {
            return false;
        }
    }

    static IllustratedBook read(Identifier screen, JsonObject book, JsonObject state) {
        try {
            return decode(screen, book, state);
        } catch (RuntimeException invalid) {
            return null;
        }
    }

    private static void check(boolean condition) {
        if (!condition) throw new IllegalArgumentException("invalid illustrated book");
    }

    private static JsonObject object(JsonElement value) {
        check(value != null && value.isJsonObject());
        return value.getAsJsonObject();
    }

    private static JsonArray array(JsonElement value, int min, int max) {
        check(value != null && value.isJsonArray());
        var result = value.getAsJsonArray();
        check(result.size() >= min && result.size() <= max);
        return result;
    }

    private static String text(JsonElement value, int max, boolean empty) {
        check(value != null && value.isJsonPrimitive() && value.getAsJsonPrimitive().isString());
        String result = value.getAsString();
        check(result.length() <= max && (empty || !result.isBlank()));
        check(result.codePoints().noneMatch(c -> c == 0 || c == '\r' || c == '\n'));
        return result;
    }

    private static String key(JsonElement value) {
        String name = text(value, 64, false);
        check(name.matches("[a-z0-9_.-]+") && !name.equals(".") && !name.equals(".."));
        return name;
    }

    private static Identifier id(JsonElement value) {
        String name = text(value, 160, false);
        int colon = name.indexOf(':');
        check(colon > 0 && colon < name.length() - 1);
        var result = Identifier.tryParse(name);
        check(result != null && result.toString().equals(name));
        for (var part : result.getPath().split("/", -1))
            check(!part.isEmpty() && !part.equals(".") && !part.equals(".."));
        return result;
    }

    private static boolean flag(JsonElement value) {
        check(value != null && value.isJsonPrimitive()
                && value.getAsJsonPrimitive().isBoolean());
        return value.getAsBoolean();
    }

    private static int integer(JsonElement value, int min, int max) {
        check(value != null && value.isJsonPrimitive()
                && value.getAsJsonPrimitive().isNumber());
        String raw = value.getAsString();
        check(raw.length() <= 12 && raw.matches("-?[0-9]+"));
        int result = Integer.parseInt(raw);
        check(result >= min && result <= max);
        return result;
    }

    private static float number(JsonElement value, float min, float max) {
        check(value != null && value.isJsonPrimitive()
                && value.getAsJsonPrimitive().isNumber()
                && value.getAsString().length() <= 64);
        float result = value.getAsFloat();
        check(Float.isFinite(result) && result >= min && result <= max);
        return result;
    }

    private static float scale(JsonElement value) {
        float result = number(value, 0, 16);
        check(result > 0);
        return result;
    }

    private static Position position(JsonObject row, int last) {
        return new Position(integer(row.get("page"), 0, last),
                integer(row.get("x"), 0, 389), integer(row.get("y"), 0, 193),
                scale(row.get("scale")));
    }

    private static Template template(JsonObject book, String namespace) {
        check(book != null);
        var models = new HashSet<Identifier>();
        for (var raw : array(book.get("models"), 0, 256)) {
            var model = id(raw);
            check((namespace == null || model.getNamespace().equals(namespace))
                    && models.add(model));
        }
        var poses = new LinkedHashMap<Preview, Pose>();
        if (book.has("default_poses")) {
            var entries = object(book.get("default_poses"));
            check(entries.size() <= models.size());
            for (var entry : entries.entrySet()) {
                var kind = Identifier.tryParse(entry.getKey());
                check(kind != null && kind.toString().equals(entry.getKey()) && models.contains(kind));
                int variant = 0;
                for (var item : array(entry.getValue(), 1, 4)) {
                    var row = object(item);
                    check(row.size() == 3);
                    poses.put(new Preview(kind, variant++), new Pose(key(row.get("part")),
                            key(row.get("variant")), scale(row.get("scale"))));
                }
            }
        }
        // An old empty placeholder is harmless. Inline geometry is disallowed.
        if (book.has("portraits")) check(object(book.get("portraits")).size() == 0);
        var links = new LinkedHashMap<String, Link>();
        for (var raw : array(book.get("links"), 1, 512)) {
            var row = object(raw);
            String name = key(row.get("key"));
            int page = integer(row.get("page"), 0, 63);
            int x = integer(row.get("x"), 0, 389);
            int y = integer(row.get("y"), 0, 193);
            int size = integer(row.get("size"), 8, 64);
            float buttonScale = scale(row.get("buttonScale"));
            check(size == (int) (24 * buttonScale)
                    && x <= 390 - size && y <= 194 - size);
            var link = new Link(name, id(row.get("entity")), page, x, y, size,
                    buttonScale, scale(row.get("scale")),
                    number(row.get("dx"), -128, 128),
                    number(row.get("dy"), -128, 128),
                    row.has("icon") ? id(row.get("icon")) : null);
            check(links.put(name, link) == null);
        }
        return new Template(java.util.Collections.unmodifiableMap(links), Set.copyOf(models), Map.copyOf(poses));
    }

    private static Cell cell(JsonElement value) {
        if (value.isJsonNull()) return new Cell(null, List.of());
        var row = object(value);
        if (row.has("item")) {
            check(row.size() == 1);
            return new Cell(null, List.of(id(row.get("item"))));
        }
        check(row.size() == 2 && row.has("tag") && row.has("fallback"));
        var choices = new ArrayList<Identifier>();
        for (var raw : array(row.get("fallback"), 1, 64)) {
            var choice = id(raw);
            check(!choices.contains(choice));
            choices.add(choice);
        }
        return new Cell(id(row.get("tag")), List.copyOf(choices));
    }

    private static IllustratedBook decode(Identifier screen, JsonObject book, JsonObject state) {
        var template = template(book, screen.getNamespace());
        String key = key(state.get("key"));
        String title = text(state.get("title"), 512, false);
        var content = object(state.get("content"));
        check(integer(content.get("version"), 1, 1) == 1
                && key.equals(key(content.get("key"))));
        int last = integer(content.get("last"), 0, 63);

        var lines = new ArrayList<Line>();
        int characters = 0;
        for (var raw : array(content.get("lines"), 0, 2048)) {
            var row = array(raw, 4, 4);
            String value = text(row.get(3), 65536, true);
            characters += value.length();
            check(characters <= 65536);
            lines.add(new Line(integer(row.get(0), 0, last),
                    integer(row.get(1), 0, 389),
                    integer(row.get(2), 0, 511), value));
        }

        var entities = new ArrayList<Portrait>();
        for (var raw : array(content.get("entities"), 0, 32)) {
            var row = object(raw);
            int variant = 0;
            if (row.has("variant")) {
                var data = object(row.get("variant"));
                check(data.size() == 1 && data.has("BodyModel"));
                variant = integer(data.get("BodyModel"), 1, 3);
            }
            entities.add(new Portrait(position(row, last), id(row.get("entity")),
                    number(row.get("pitch"), -360, 360),
                    number(row.get("yaw"), -360, 360),
                    number(row.get("roll"), -360, 360),
                    flag(row.get("follow")), variant));
        }

        var items = new ArrayList<Picture>();
        for (var raw : array(content.get("items"), 0, 16)) {
            var row = object(raw);
            var cycle = new ArrayList<Cycle>();
            int period = 1;
            if (row.has("cycle")) {
                for (var entry : array(row.get("cycle"), 1, 256)) {
                    var step = object(entry);
                    cycle.add(new Cycle(id(step.get("entity")), scale(step.get("scale"))));
                }
                period = integer(row.get("period"), 1, 1200);
            } else check(!row.has("period"));
            var at = position(row, last);
            check(at.x() * at.scale() < 390 && at.y() * at.scale() < 194);
            items.add(new Picture(at, id(row.get("item")), List.copyOf(cycle), period));
        }

        var recipes = new ArrayList<Recipe>();
        for (var raw : array(content.get("recipes"), 0, 16)) {
            var row = object(raw);
            var cells = new ArrayList<Cell>();
            for (var entry : array(row.get("cells"), 1, 9)) cells.add(cell(entry));
            var result = object(row.get("result"));
            check(result.size() == 2);
            recipes.add(new Recipe(position(row, last), id(row.get("id")),
                    flag(row.get("shapeless")), List.copyOf(cells),
                    id(result.get("item")), integer(result.get("count"), 1, 99)));
        }

        check(state.has("links") != state.has("back"));
        var targets = new LinkedHashMap<String, Target>();
        String back = null;
        if (state.has("links")) {
            var allowed = object(state.get("links"));
            check(allowed.size() > 0 && allowed.size() <= 512);
            var actions = new HashSet<String>();
            for (var entry : allowed.entrySet()) {
                var link = template.links().get(entry.getKey());
                check(link != null && link.page() <= last);
                var row = object(entry.getValue());
                String action = id(row.get("action")).toString();
                check(actions.add(action));
                targets.put(entry.getKey(), new Target(text(row.get("title"), 512, false), action));
            }
        } else {
            back = id(state.get("back")).toString();
        }
        return new IllustratedBook(key, title, last, List.copyOf(lines),
                List.copyOf(entities), List.copyOf(items), List.copyOf(recipes),
                template.links(), Map.copyOf(targets), template.models(), template.defaultPoses(), back);
    }
}
