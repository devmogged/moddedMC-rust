package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.math.BigDecimal;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Set;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.gui.components.Tooltip;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.InventoryScreen;
import net.minecraft.locale.Language;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;

/** A read-only view of the server's admitted machine recipe generation. */
public final class MachineRecipeGuide extends Screen {
    private static final byte VERSION = 1;
    private static final byte TYPED_VERSION = 2;
    private static final int HEADER = 5;
    private static final int MAX_BYTES = 256 * 1024;
    private static int nextRequest;
    private final Screen parent;
    private final int request = ++nextRequest;
    private final byte version = Companion.typedMachineRecipes() ? TYPED_VERSION : VERSION;
    private final List<Button> rows = new ArrayList<>();
    private List<Recipe> recipes = List.of();
    private List<Recipe> matches = List.of();
    private EditBox search;
    private Button previous;
    private Button next;
    private int page;
    private int rowsPerPage;
    private boolean requested;
    private boolean received;
    private boolean failed;

    private record Output(String item, int count, float chance) {
        String text() {
            String percent = new BigDecimal(Float.toString(chance)).movePointRight(2)
                    .stripTrailingZeros().toPlainString();
            return count + " × " + name(item) + " (" + percent + "%)";
        }
    }

    private static String quantity(String unit, int amount) {
        return amount + ("mB".equals(unit) ? " mB " : " x ");
    }

    private record Ingredient(String unit, int amount, List<String> alternatives) {
        String text() {
            return quantity(unit, amount) + String.join(" or ", alternatives.stream().map(MachineRecipeGuide::name).toList());
        }
    }

    private record Product(String id, String unit, int amount, float chance) {
        String text() {
            String percent = new BigDecimal(Float.toString(chance)).movePointRight(2)
                    .stripTrailingZeros().toPlainString();
            return quantity(unit, amount) + name(id) + " (" + percent + "%)";
        }
    }

    private record Measured(String heat, String cooking, List<Ingredient> groups, List<Product> products) {
        Component detail(String machine, String id, int ticks) {
            var text = new StringBuilder(name(machine));
            if (cooking == null) {
                text.append(ticks == 0 ? " | Speed dependent" : " | " + ticks + " base ticks");
                text.append("\nMinimum heat: ").append(heat);
            } else {
                text.append(" | ").append(cooking).append(" | ").append(ticks).append(" cook ticks");
            }
            text.append('\n').append(id).append("\nInputs (all):");
            for (var ingredient : groups) text.append('\n').append(ingredient.text());
            text.append("\nResults (independent rolls):");
            for (var product : products) text.append('\n').append(product.text());
            return Component.literal(text.toString());
        }

        void index(StringBuilder text) {
            text.append(' ').append(heat);
            if (cooking != null) text.append(' ').append(cooking);
            for (var group : groups) {
                for (String id : group.alternatives()) text.append(' ').append(id).append(' ').append(name(id));
            }
            for (var product : products) text.append(' ').append(product.id()).append(' ').append(name(product.id()));
        }
    }

    private record Recipe(String id, String machine, int ticks, List<String> inputs, List<Output> outputs,
                          Measured measured) {
        String label() {
            if (measured != null) return name(machine) + ": " + name(measured.products().getFirst().id());
            return name(inputs.getFirst()) + (inputs.size() == 1 ? "" : " + alternatives")
                    + " → " + name(outputs.getFirst().item());
        }

        Component detail() {
            if (measured != null) return measured.detail(machine, id, ticks);
            var text = new StringBuilder(name(machine)).append(" · ").append(ticks).append(" base ticks")
                    .append('\n').append(id).append("\nInput (one): ");
            text.append(String.join(", ", inputs.stream().map(MachineRecipeGuide::name).toList()));
            text.append("\nResults (independent rolls):");
            for (var out : outputs) text.append('\n').append(out.text());
            return Component.literal(text.toString());
        }

        boolean matches(String filter) {
            StringBuilder content = new StringBuilder(id).append(' ').append(machine).append(' ').append(name(machine));
            for (String s : inputs) content.append(' ').append(s).append(' ').append(name(s));
            for (Output out : outputs) content.append(' ').append(out.item()).append(' ').append(name(out.item()));
            if (measured != null) measured.index(content);
            String index = content.toString().toLowerCase(Locale.ROOT);
            for (String word : filter.toLowerCase(Locale.ROOT).strip().split("\\s+")) {
                if (!index.contains(word)) return false;
            }
            return true;
        }
    }

    private MachineRecipeGuide(Screen parent) {
        super(Component.literal("Machine recipes"));
        this.parent = parent;
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> context.client().execute(() -> {
            if (context.client().getConnection() == context.player().connection
                    && context.client().gui.screen() instanceof MachineRecipeGuide guide) {
                guide.receive(packet.bytes());
            }
        }));
    }

    public static Button button(Screen screen) {
        if (!(screen instanceof InventoryScreen) || !Companion.machineRecipes()) return null;
        return Button.builder(Component.literal("Machine recipes"),
                unused -> {
                    if (ready(screen)) Minecraft.getInstance().gui.setScreen(new MachineRecipeGuide(screen));
                })
                .bounds(screen.width - 110, 6, 104, 20).build();
    }

    private static boolean ready(Screen screen) {
        if (!(screen instanceof InventoryScreen inventory)) return false;
        var menu = inventory.getMenu();
        return menu.getCarried().isEmpty() && menu.getCraftSlots().isEmpty();
    }

    public static void refreshButton(Button button, Screen screen) {
        boolean active = ready(screen);
        if (button.active == active) return;
        button.active = active;
        button.setTooltip(active ? null : Tooltip.create(Component.literal(
                "Empty the crafting grid and cursor before opening machine recipes.")));
    }

    @Override
    protected void init() {
        String query = search == null ? "" : search.getValue();
        int panel = Math.min(320, width - 24);
        int left = (width - panel) / 2;
        rows.clear();
        rowsPerPage = Math.max(1, (height - 90) / 22);
        search = new EditBox(font, left, 30, panel, 20, Component.literal("Search machine recipes"));
        search.setMaxLength(96);
        search.setValue(query);
        search.setResponder(ignored -> {
            page = 0;
            filter();
        });
        addRenderableWidget(search);
        setInitialFocus(search);
        for (int i = 0; i < rowsPerPage; i++) {
            final int row = i;
            rows.add(addRenderableWidget(Button.builder(Component.empty(), ignored -> {
                int index = page * rowsPerPage + row;
                if (index < matches.size()) minecraft.gui.setScreen(new RecipeDetails(this, matches.get(index)));
            }).bounds(left, 56 + i * 22, panel, 20).build()));
        }
        previous = addRenderableWidget(Button.builder(Component.literal("<"), ignored -> movePage(-1))
                .bounds(width / 2 - 74, height - 26, 24, 20).build());
        next = addRenderableWidget(Button.builder(Component.literal(">"), ignored -> movePage(1))
                .bounds(width / 2 + 50, height - 26, 24, 20).build());
        addRenderableWidget(Button.builder(Component.literal("Back"), ignored -> onClose())
                .bounds(width / 2 - 40, height - 26, 80, 20).build());
        filter();
        if (!requested) {
            requested = true;
            var connection = minecraft.getConnection();
            if (connection != null && Companion.machineRecipes()) {
                connection.send(new ServerboundCustomPayloadPacket(
                        new Packet(ByteBuffer.allocate(HEADER).put(version).putInt(request).array())));
            }
        }
    }

    private void receive(byte[] data) {
        if (data.length < HEADER || data[0] != version || ByteBuffer.wrap(data).getInt(1) != request) return;
        received = true;
        try {
            recipes = decode(data);
        } catch (RuntimeException invalid) {
            failed = true;
            recipes = List.of();
        }
        filter();
    }

    private static List<Recipe> decode(byte[] bytes) {
        var array = JsonParser.parseString(new String(bytes, HEADER, bytes.length - HEADER, StandardCharsets.UTF_8))
                .getAsJsonArray();
        if (array.size() > 512) throw new IllegalArgumentException("Too many machine recipes");
        var entries = new ArrayList<Recipe>();
        for (var row : array) {
            var object = row.getAsJsonObject();
            int ticks = object.get("ticks").getAsBigDecimal().intValueExact();
            if (ticks < 0) throw new IllegalArgumentException("Invalid recipe duration");
            if (object.has("measured") && bytes[0] == TYPED_VERSION) {
                entries.add(new Recipe(id(object.get("id")), id(object.get("machine")), ticks,
                        List.of(), List.of(), measured(object.getAsJsonObject("measured"))));
                continue;
            }
            var input = object.getAsJsonArray("inputs");
            var products = object.getAsJsonArray("outputs");
            if (input.isEmpty() || input.size() > 32 || products.isEmpty() || products.size() > 12) {
                throw new IllegalArgumentException("Invalid machine recipe");
            }
            var inputs = new ArrayList<String>();
            for (var alt : input) inputs.add(id(alt));
            var outputs = new ArrayList<Output>();
            for (var product : products) {
                var out = product.getAsJsonObject();
                int count = out.get("count").getAsInt();
                float chance = out.get("chance").getAsFloat();
                if (count <= 0 || count > 65535 || !(chance >= 0 && chance <= 1)) {
                    throw new IllegalArgumentException("Invalid result");
                }
                outputs.add(new Output(id(out.get("item")), count, chance));
            }
            entries.add(new Recipe(id(object.get("id")), id(object.get("machine")), ticks,
                    List.copyOf(inputs), List.copyOf(outputs), null));
        }
        return List.copyOf(entries);
    }

    private static Measured measured(JsonObject row) {
        String heat = row.get("heat").getAsString();
        if (!Set.of("None", "Heated", "Superheated", "Cooled", "Frozen").contains(heat)) {
            throw new IllegalArgumentException("Unknown heat");
        }
        String cooking = row.get("cooking").isJsonNull() ? null : row.get("cooking").getAsString();
        if (cooking != null && !Set.of("Smelting", "Blasting", "Smoking", "Campfire cooking").contains(cooking)) {
            throw new IllegalArgumentException("Unknown cooking family");
        }
        var groups = row.getAsJsonArray("groups");
        var products = row.getAsJsonArray("products");
        if (groups.isEmpty() || groups.size() > 12 || products.isEmpty() || products.size() > 12) {
            throw new IllegalArgumentException("Invalid measured recipe");
        }
        var inputs = new ArrayList<Ingredient>();
        for (var entry : groups) {
            var group = entry.getAsJsonObject();
            String unit = group.get("unit").getAsString();
            var ids = group.getAsJsonArray("alternatives");
            if (ids.isEmpty() || ids.size() > 32) throw new IllegalArgumentException("Invalid choices");
            var alternatives = new ArrayList<String>();
            for (var value : ids) alternatives.add(id(value));
            inputs.add(new Ingredient(unit, amount(group, unit), List.copyOf(alternatives)));
        }
        var outputs = new ArrayList<Product>();
        for (var entry : products) {
            var product = entry.getAsJsonObject();
            String unit = product.get("unit").getAsString();
            float chance = product.get("chance").getAsFloat();
            if (!(chance >= 0 && chance <= 1)) throw new IllegalArgumentException("Invalid result roll");
            outputs.add(new Product(id(product.get("id")), unit, amount(product, unit), chance));
        }
        return new Measured(heat, cooking, List.copyOf(inputs), List.copyOf(outputs));
    }

    private static int amount(JsonObject row, String unit) {
        int result = row.get("amount").getAsBigDecimal().intValueExact();
        int max = switch (unit) {
            case "item" -> 65535;
            case "mB" -> Integer.MAX_VALUE;
            default -> 0;
        };
        if (result <= 0 || result > max) throw new IllegalArgumentException("Invalid measured amount");
        return result;
    }

    private static String id(JsonElement value) {
        String raw = value.getAsString();
        var id = Identifier.tryParse(raw);
        if (id == null || raw.length() > 255 || !raw.equals(id.toString())) {
            throw new IllegalArgumentException("Invalid recipe identifier");
        }
        return raw;
    }

    private static String name(String id) {
        String path = id.replace(':', '.');
        var language = Language.getInstance();
        if (language.has("item." + path)) return language.getOrDefault("item." + path);
        if (language.has("block." + path)) return language.getOrDefault("block." + path);
        String pathName = id.substring(id.lastIndexOf(':') + 1);
        var label = new StringBuilder();
        for (String word : pathName.split("_")) {
            if (word.isEmpty()) continue;
            if (!label.isEmpty()) label.append(' ');
            label.append(Character.toUpperCase(word.charAt(0))).append(word.substring(1));
        }
        return label.isEmpty() ? id : label.toString();
    }

    private void filter() {
        String query = search.getValue().strip().toLowerCase(Locale.ROOT);
        // A complete recipe ID selects that recipe, not similarly prefixed IDs
        // such as mixing/chocolate_melting. Broader text searches still show both.
        matches = recipes.stream().filter(row -> row.id().equals(query)).toList();
        if (matches.isEmpty()) matches = recipes.stream().filter(row -> row.matches(query)).toList();
        showPage();
    }

    private void movePage(int direction) {
        page += direction;
        showPage();
    }

    private void showPage() {
        int last = Math.max(0, (matches.size() - 1) / rowsPerPage);
        page = Math.clamp(page, 0, last);
        for (int i = 0; i < rows.size(); i++) {
            var button = rows.get(i);
            int index = page * rowsPerPage + i;
            button.visible = index < matches.size();
            if (button.visible) {
                var recipe = matches.get(index);
                button.setMessage(Component.literal(recipe.label()));
                button.setTooltip(Tooltip.create(recipe.detail()));
            }
        }
        previous.active = page > 0;
        next.active = page < last;
    }

    @Override
    public void extractBackground(GuiGraphicsExtractor graphics, int mouseX, int mouseY, float partial) {
        graphics.fillGradient(0, 0, width, height, 0xff101419, 0xff1a2029);
    }

    @Override
    public void extractRenderState(GuiGraphicsExtractor graphics, int mouseX, int mouseY, float partial) {
        super.extractRenderState(graphics, mouseX, mouseY, partial);
        graphics.text(font, title, (width - font.width(title)) / 2, 12, 0xfff2f2f2, false);
        if (matches.isEmpty()) {
            String message = !received ? "Loading recipes…" : failed ? "Guide unavailable. Reopen to retry."
                    : recipes.isEmpty() ? "No machine recipes are available." : "No matches.";
            graphics.text(font, message, (width - font.width(message)) / 2, 58, 0xffb9c5d3, false);
        }
    }

    @Override public void onClose() { minecraft.gui.setScreen(parent); }
    @Override public boolean isPauseScreen() { return false; }

    private static final class RecipeDetails extends Screen {
        private final MachineRecipeGuide parent;
        private final Recipe row;
        private List<net.minecraft.util.FormattedCharSequence> lines = List.of();
        private int offset;

        RecipeDetails(MachineRecipeGuide parent, Recipe row) {
            super(Component.literal(row.label()));
            this.parent = parent;
            this.row = row;
        }

        @Override protected void init() {
            lines = font.split(row.detail(), Math.max(30, width - 36));
            addRenderableWidget(Button.builder(Component.literal("Back"), ignored -> onClose())
                    .bounds(width / 2 - 40, height - 26, 80, 20).build());
        }

        private int capacity() { return Math.max(1, (height - 62) / 12); }

        @Override
        public boolean mouseScrolled(double mx, double my, double horizontal, double vertical) {
            if (vertical == 0) return false;
            offset = Math.clamp(offset + (vertical < 0 ? 1 : -1), 0, Math.max(0, lines.size() - capacity()));
            return true;
        }

        @Override
        public void extractRenderState(GuiGraphicsExtractor graphics, int mouseX, int mouseY, float partial) {
            super.extractRenderState(graphics, mouseX, mouseY, partial);
            graphics.text(font, title, (width - font.width(title)) / 2, 12, 0xfff2f2f2, false);
            for (int i = 0; i < capacity() && offset + i < lines.size(); i++) {
                graphics.text(font, lines.get(offset + i), 18, 31 + 12 * i, 0xffdde4ed, false);
            }
        }

        @Override public void onClose() { minecraft.gui.setScreen(parent); }
        @Override public boolean isPauseScreen() { return false; }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "machine_recipes"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > MAX_BYTES) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    var bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
