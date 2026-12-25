package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.protocol.game.ClientboundSoundEntityPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.util.Mth;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;
import net.minecraft.world.item.enchantment.ItemEnchantments;
import org.slf4j.LoggerFactory;

import java.lang.ref.WeakReference;
import java.util.*;

public final class ArmorCatalog {
    private static final EquipmentSlot[] SLOTS = {EquipmentSlot.HEAD, EquipmentSlot.CHEST, EquipmentSlot.LEGS, EquipmentSlot.FEET};
    private static Map<Identifier, Definition> definitions = Map.of();
    private static Set<Identifier> airPoweredTools = Set.of();
    private static final Map<HumanoidRenderState, WeakReference<LivingEntity>> wearers = new WeakHashMap<>();
    private record Flap(WeakReference<LivingEntity> wearer, long sequence, int tick) {}
    private static final Map<LivingEntity, Flap> flaps = new WeakHashMap<>();
    private static long flapSequence;

    private static final Identifier EMPTY_SLOT = Identifier.withDefaultNamespace("air");

    public enum Bone { BODY, HEAD, LEFT_ARM, RIGHT_ARM, LEFT_LEG, RIGHT_LEG }

    public record ItemPart(Identifier model, Bone bone, List<Float> offset, float yaw,
                           List<Float> pivot, float spinX, List<String> tintKeys) {}

    public record AirBar(String dataKey, int base, int perLevel, Identifier enchantment, int color) {
        public int width(ItemStack stack) {
            int maximum = maximum(stack);
            return airWidth(air(stack, maximum), maximum);
        }

        public int remainingAir(ItemStack stack) {
            return Math.max(0, stack.getOrDefault(DataComponents.CUSTOM_DATA, CustomData.EMPTY)
                    .copyTag().getIntOr(dataKey, 0));
        }

        private int air(ItemStack stack, int maximum) {
            return Math.min(remainingAir(stack), maximum);
        }

        private int maximum(ItemStack stack) {
            int maximum = base;
            if (enchantment != null) {
                var enchantments = stack.getOrDefault(DataComponents.ENCHANTMENTS, ItemEnchantments.EMPTY);
                for (var entry : enchantments.entrySet()) {
                    if (entry.getKey().is(enchantment)) {
                        maximum += perLevel * entry.getIntValue();
                        break;
                    }
                }
            }
            return maximum;
        }
    }

    private static int airWidth(int air, int maximum) {
        return Math.round(13.0f * (air / (float) maximum));
    }

    public record ToolAirBar(int width, int color) {}

    public record Definition(List<Identifier> items, List<Identifier> textures, Identifier innerTexture,
                             int frameMs, Identifier geometry, Identifier animations, String headBone,
                             String glide, String flap, Identifier flapSound, Identifier glow,
                             Map<String, List<Float>> dive, List<ItemPart> itemParts, AirBar airBar) {
        public Identifier texture(EquipmentSlot slot) {
            if (slot == EquipmentSlot.LEGS && innerTexture != null) return innerTexture;
            int frame = (int) Math.floorMod(System.nanoTime() / 1_000_000 / frameMs, textures.size());
            return textures.get(frame);
        }

        public boolean fullSet(LivingEntity wearer) {
            for (int i = 0; i < SLOTS.length; i++) {
                if (!items.get(i).equals(wearer.getItemBySlot(SLOTS[i]).get(DataComponents.ITEM_MODEL))) return false;
            }
            return true;
        }
    }

    private ArmorCatalog() {}

    public static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "armor"),
                (ResourceManagerReloadListener) ArmorCatalog::reload);
    }

    private static void reload(ResourceManager resources) {
        var next = new HashMap<Identifier, Definition>();
        var poweredTools = new HashSet<Identifier>();
        for (var resource : resources.listResources("moddedmc", id -> id.getPath().equals("moddedmc/armor.json")).entrySet()) {
            try (var reader = resource.getValue().openAsReader()) {
                for (var entry : JsonParser.parseReader(reader).getAsJsonObject().entrySet()) {
                    try {
                        var json = entry.getValue().getAsJsonObject();
                        var definition = parse(json, resources);
                        if (json.has("powered_tools")) {
                            var ids = ids(json, "powered_tools");
                            if (definition.airBar() == null || ids.size() > 64 || ids.contains(EMPTY_SLOT))
                                throw new IllegalArgumentException("invalid air-powered tools");
                            poweredTools.addAll(ids);
                        }
                        for (var item : definition.items()) {
                            if (!EMPTY_SLOT.equals(item)) next.put(item, definition);
                        }
                    } catch (RuntimeException e) {
                        LoggerFactory.getLogger("moddedmc").warn("Invalid armor set {} in {}", entry.getKey(), resource.getKey(), e);
                    }
                }
            } catch (Exception e) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid armor catalog {}", resource.getKey(), e);
            }
        }
        definitions = Map.copyOf(next);
        airPoweredTools = Set.copyOf(poweredTools);
        flaps.clear();
    }

    private static List<Identifier> ids(JsonObject json, String key) {
        var result = new ArrayList<Identifier>();
        for (var value : json.getAsJsonArray(key)) result.add(Identifier.parse(value.getAsString()));
        return List.copyOf(result);
    }

    private static String string(JsonObject json, String key) {
        return json.has(key) ? json.get(key).getAsString() : null;
    }

    private static Identifier id(JsonObject json, String key) {
        String value = string(json, key);
        return value == null ? null : Identifier.parse(value);
    }

    private static Definition parse(JsonObject json, ResourceManager resources) {
        if (json.has("version") && json.get("version").getAsInt() != 1)
            throw new IllegalArgumentException("unsupported armor version");
        var items = ids(json, "items");
        var textures = json.has("textures") ? ids(json, "textures") : List.<Identifier>of();
        var itemParts = new ArrayList<ItemPart>();
        if (json.has("item_parts")) {
            var parts = json.getAsJsonArray("item_parts");
            if (parts.isEmpty() || parts.size() > 16) throw new IllegalArgumentException("invalid armor item parts");
            for (var value : parts) {
                var part = value.getAsJsonObject();
                var bone = part.has("bone") ? Bone.valueOf(part.get("bone").getAsString().toUpperCase(Locale.ROOT)) : Bone.BODY;
                List<String> tintKeys = part.has("tint_keys")
                    ? ids(part, "tint_keys").stream().map(Identifier::toString).toList()
                    : List.of();
                if (tintKeys.size() > 4) throw new IllegalArgumentException("too many armor tint keys");
                itemParts.add(new ItemPart(Identifier.parse(part.get("model").getAsString()),
                    bone, vector(part, "offset"), bounded(part, "yaw", 360),
                    vector(part, "pivot"), bounded(part, "spin_x", 360), tintKeys));
            }
        }
        var inner = id(json, "inner_texture");
        var glow = id(json, "glow");
        var geometry = id(json, "geometry");
        var animations = id(json, "animations");
        var used = items.stream().filter(item -> !EMPTY_SLOT.equals(item)).toList();
        if (items.size() != 4 || used.isEmpty() || new HashSet<>(used).size() != used.size() ||
                (itemParts.isEmpty() && textures.isEmpty()) ||
                (!itemParts.isEmpty() && (used.size() != 1 || geometry != null)) ||
                (!itemParts.isEmpty() && inner != null && (textures.isEmpty() || EMPTY_SLOT.equals(items.get(1)))) ||
                textures.stream().anyMatch(texture -> resources.getResource(texture).isEmpty()) ||
                (inner != null && resources.getResource(inner).isEmpty()) ||
                (glow != null && resources.getResource(glow).isEmpty()) ||
                (geometry != null && animations == null)) throw new IllegalArgumentException("missing armor assets or invalid slots");
        var dive = new HashMap<String, List<Float>>();
        if (json.has("dive")) for (var entry : json.getAsJsonObject("dive").entrySet()) {
            var angles = entry.getValue().getAsJsonArray();
            if (angles.size() != 3) throw new IllegalArgumentException("invalid dive rotation");
            dive.put(entry.getKey(), List.of(angles.get(0).getAsFloat(), angles.get(1).getAsFloat(), angles.get(2).getAsFloat()));
        }
        int frameMs = json.has("frame_ms") ? json.get("frame_ms").getAsInt() : 150;
        if (frameMs <= 0) throw new IllegalArgumentException("invalid frame interval");
        return new Definition(items, textures, inner, frameMs, geometry, animations,
                json.has("head_bone") ? string(json, "head_bone") : "armorHead", string(json, "glide"),
                string(json, "flap"), id(json, "flap_sound"), glow, Map.copyOf(dive), List.copyOf(itemParts), airBar(json));
    }

    private static List<Float> vector(JsonObject json, String key) {
        if (!json.has(key)) return List.of(0f, 0f, 0f);
        var array = json.getAsJsonArray(key);
        if (array.size() != 3) throw new IllegalArgumentException("invalid armor part " + key);
        var result = new ArrayList<Float>(3);
        for (var value : array) {
            float coordinate = value.getAsFloat();
            if (!Float.isFinite(coordinate) || Math.abs(coordinate) > 4)
                throw new IllegalArgumentException("invalid armor part coordinate");
            result.add(coordinate);
        }
        return List.copyOf(result);
    }

    private static float bounded(JsonObject json, String key, float bound) {
        float value = json.has(key) ? json.get(key).getAsFloat() : 0;
        if (!Float.isFinite(value) || Math.abs(value) > bound)
            throw new IllegalArgumentException("invalid armor part " + key);
        return value;
    }

    private static AirBar airBar(JsonObject json) {
        if (!json.has("air_bar")) return null;
        var bar = json.getAsJsonObject("air_bar");
        String key = Identifier.parse(bar.get("data_key").getAsString()).toString();
        int base = bar.get("base").getAsInt();
        int perLevel = bar.get("per_level").getAsInt();
        int color = bar.get("color").getAsInt();
        if (base <= 0 || perLevel < 0 || perLevel > (Integer.MAX_VALUE - base) / 255
                || color < 0 || color > 0xffffff) throw new IllegalArgumentException("invalid armor air bar");
        return new AirBar(key, base, perLevel, id(bar, "enchantment"), color);
    }

    public static AirBar airBar(ItemStack stack) {
        var item = stack.get(DataComponents.ITEM_MODEL);
        var definition = item == null ? null : definitions.get(item);
        return definition == null ? null : definition.airBar();
    }

    public static ToolAirBar toolAirBar(ItemStack stack) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        var player = Minecraft.getInstance().player;
        if (id == null || !airPoweredTools.contains(id) || player == null) return null;
        int width = 0, count = 0, leastAir = Integer.MAX_VALUE, color = 0;
        for (int i = SLOTS.length - 1; i >= 0; --i) {
            var tank = player.getItemBySlot(SLOTS[i]);
            var bar = airBar(tank);
            if (bar == null) continue;
            int maximum = bar.maximum(tank);
            int air = bar.air(tank, maximum);
            if (air <= 0) continue;
            width += airWidth(air, maximum);
            ++count;
            if (air < leastAir) {
                leastAir = air;
                color = bar.color();
            }
        }
        return count == 0 ? null : new ToolAirBar(Math.round((float) width / count), color);
    }

    public static Definition get(ItemStack stack, EquipmentSlot slot) {
        var item = stack.get(DataComponents.ITEM_MODEL);
        if (item == null) return null;
        var def = definitions.get(item);
        if (def == null) return null;
        for (int i = 0; i < SLOTS.length; i++) {
            if (SLOTS[i] == slot && def.items().get(i).equals(item)) return def;
        }
        return null;
    }

    public static void remember(Entity entity, EntityRenderState state) {
        if (state instanceof HumanoidRenderState humanoid && entity instanceof LivingEntity living)
            wearers.put(humanoid, new WeakReference<>(living));
    }

    public static LivingEntity wearer(HumanoidRenderState state) {
        var ref = wearers.get(state);
        return ref == null ? null : ref.get();
    }

    public static long flap(LivingEntity entity) {
        var flap = flaps.get(entity);
        return flap != null && flap.wearer().get() == entity && entity.tickCount - flap.tick() <= 10
                ? flap.sequence() : 0;
    }

    public static void sound(ClientboundSoundEntityPacket packet) {
        var level = Minecraft.getInstance().level;
        if (level == null) return;
        if (!(level.getEntity(packet.getId()) instanceof LivingEntity wearer)) return;
        var def = get(wearer.getItemBySlot(EquipmentSlot.CHEST), EquipmentSlot.CHEST);
        if (def != null && packet.getSound().value().location().equals(def.flapSound()) && def.fullSet(wearer))
            flaps.put(wearer, new Flap(new WeakReference<>(wearer), ++flapSequence, wearer.tickCount));
    }
}
