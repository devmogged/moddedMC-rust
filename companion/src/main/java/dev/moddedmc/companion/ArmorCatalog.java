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
import net.minecraft.world.item.ItemStack;
import org.slf4j.LoggerFactory;

import java.lang.ref.WeakReference;
import java.util.*;

public final class ArmorCatalog {
    private static final EquipmentSlot[] SLOTS = {EquipmentSlot.HEAD, EquipmentSlot.CHEST, EquipmentSlot.LEGS, EquipmentSlot.FEET};
    private static Map<Identifier, Definition> definitions = Map.of();
    private static final Map<HumanoidRenderState, WeakReference<LivingEntity>> wearers = new WeakHashMap<>();
    private record Flap(WeakReference<LivingEntity> wearer, long sequence, int tick) {}
    private static final Map<LivingEntity, Flap> flaps = new WeakHashMap<>();
    private static long flapSequence;

    public record Definition(List<Identifier> items, List<Identifier> textures, Identifier innerTexture,
                             int frameMs, Identifier geometry, Identifier animations, String headBone,
                             String glide, String flap, Identifier flapSound, Identifier glow,
                             Map<String, List<Float>> dive) {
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
        for (var resource : resources.listResources("moddedmc", id -> id.getPath().equals("moddedmc/armor.json")).entrySet()) {
            try (var reader = resource.getValue().openAsReader()) {
                for (var entry : JsonParser.parseReader(reader).getAsJsonObject().entrySet()) {
                    try {
                        var definition = parse(entry.getValue().getAsJsonObject(), resources);
                        for (var item : definition.items()) next.put(item, definition);
                    } catch (RuntimeException e) {
                        LoggerFactory.getLogger("moddedmc").warn("Invalid armor set {} in {}", entry.getKey(), resource.getKey(), e);
                    }
                }
            } catch (Exception e) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid armor catalog {}", resource.getKey(), e);
            }
        }
        definitions = Map.copyOf(next);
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
        var items = ids(json, "items");
        var textures = ids(json, "textures");
        var inner = id(json, "inner_texture");
        var glow = id(json, "glow");
        var geometry = id(json, "geometry");
        var animations = id(json, "animations");
        if (items.size() != 4 || new HashSet<>(items).size() != 4 || textures.isEmpty() ||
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
                string(json, "flap"), id(json, "flap_sound"), glow, Map.copyOf(dive));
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
