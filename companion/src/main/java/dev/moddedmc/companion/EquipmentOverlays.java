package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.serialization.MapCodec;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.color.item.ItemTintSource;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.model.Model;
import net.minecraft.client.model.animal.equine.HorseModel;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.model.geom.PartPose;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.item.properties.numeric.RangeSelectItemModelProperty;
import net.minecraft.client.renderer.item.properties.numeric.UseDuration;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.state.HorseRenderState;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.util.ARGB;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.EntityTypes;
import net.minecraft.world.entity.ItemOwner;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemStack;
import org.slf4j.LoggerFactory;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

public final class EquipmentOverlays {
    private static final List<String> HUMANOID_PARTS = List.of("head", "body", "right_arm", "left_arm");
    private static final EquipmentSlot[] ATTACHMENT_SLOTS = {EquipmentSlot.CHEST, EquipmentSlot.HEAD};
    private static List<Catalog> catalogs = List.of();
    private static Map<Identifier, List<EquipmentParticleEmitter>> headParticles = Map.of();

    private record Decoration(List<Part> parts, Identifier texture, Identifier overlay) {}
    private record Garment(List<Part> parts, LayeredModel.Surfaces surfaces) {}
    private record HorseGarment(HorseModel model, LayeredModel.Surfaces surfaces) {}
    private record Part(String name, ModelPart geometry) {}
    private record WornArmor(HumanoidModel<?> model, List<WornPartMotion> motion) {}
    private record Catalog(String decorationKey, Map<String, Decoration> decorations,
                           Garment humanoid, HorseGarment horse, Map<Identifier, WornArmor> armor,
                           Set<Identifier> modelBlockingPose, Map<Identifier, Integer> rangedDrawTicks,
                           Map<Identifier, List<EquipmentParticleEmitter>> headParticles) {}
    private record Attached(Decoration decoration, boolean dyeable, int color) {}

    private EquipmentOverlays() {}

    public static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.fromNamespaceAndPath("moddedmc", "equipment_overlays"),
                (ResourceManagerReloadListener) EquipmentOverlays::reload);
        ClientTickEvents.END_CLIENT_TICK.register(client -> EquipmentParticleEmitter.tick(client, headParticles));
    }

    private static void reload(ResourceManager resources) {
        var next = new ArrayList<Catalog>();
        for (var entry : resources.listResources("moddedmc", id -> id.getPath().equals("moddedmc/equipment_overlays.json")).entrySet()) {
            try (var reader = entry.getValue().openAsReader()) {
                next.add(read(JsonParser.parseReader(reader).getAsJsonObject()));
            } catch (Exception e) {
                LoggerFactory.getLogger("moddedmc").warn("Invalid equipment overlays {}", entry.getKey(), e);
            }
        }
        catalogs = List.copyOf(next);
        var particles = new HashMap<Identifier, List<EquipmentParticleEmitter>>();
        for (var catalog : catalogs) catalog.headParticles().forEach(particles::putIfAbsent);
        headParticles = Map.copyOf(particles);
    }

    static Catalog read(JsonObject json) {
        var key = json.get("decoration_key").getAsString();
        Identifier.parse(key);
        var meshes = json.getAsJsonObject("meshes");
        var entries = json.getAsJsonObject("decorations");
        if (meshes.size() > 64 || entries.size() > 128) throw new IllegalArgumentException("too many equipment overlays");
        var models = new HashMap<String, List<Part>>();
        var decorations = new HashMap<String, Decoration>();
        for (var entry : entries.entrySet()) {
            Identifier.parse(entry.getKey());
            var def = entry.getValue().getAsJsonObject();
            var parts = models.computeIfAbsent(def.get("mesh").getAsString(), name -> parts(meshes.getAsJsonObject(name)));
            var texture = LayeredModel.texture(def, "texture");
            if (texture == null) throw new IllegalArgumentException("missing decoration texture");
            decorations.put(entry.getKey(), new Decoration(parts, texture, LayeredModel.texture(def, "overlay")));
        }
        var armorModels = new HashMap<String, WornArmor>();
        var armor = new HashMap<Identifier, WornArmor>();
        if (json.has("armor")) {
            var ordered = json.getAsJsonObject("armor");
            if (ordered.size() > 256) throw new IllegalArgumentException("too many worn armor models");
            ordered.entrySet().forEach(entry -> armor.put(Identifier.parse(entry.getKey()),
                    armorModels.computeIfAbsent(entry.getValue().getAsString(), name -> {
                        var mesh = meshes.getAsJsonObject(name);
                        var model = new HumanoidModel<>(LayeredModel.bake(mesh));
                        return new WornArmor(model, WornPartMotion.read(mesh, model.root()));
                    })));
        }
        var modelBlockingPose = new HashSet<Identifier>();
        if (json.has("model_blocking_pose")) {
            var entriesWithPose = json.getAsJsonArray("model_blocking_pose");
            if (entriesWithPose.size() > 256) throw new IllegalArgumentException("too many blocking models");
            for (var value : entriesWithPose) modelBlockingPose.add(Identifier.parse(value.getAsString()));
        }
        var rangedDrawTicks = new HashMap<Identifier, Integer>();
        if (json.has("ranged_draw_ticks")) {
            var ranges = json.getAsJsonObject("ranged_draw_ticks");
            if (ranges.size() > 64) throw new IllegalArgumentException("too many draw profiles");
            for (var entry : ranges.entrySet()) {
                int ticks = entry.getValue().getAsInt();
                if (ticks < 1) throw new IllegalArgumentException("invalid draw duration");
                rangedDrawTicks.put(Identifier.parse(entry.getKey()), ticks);
            }
        }
        var humanoid = json.getAsJsonObject("humanoid");
        var horse = json.getAsJsonObject("horse");
        return new Catalog(key, Map.copyOf(decorations),
                humanoid == null ? null : new Garment(parts(meshes.getAsJsonObject(humanoid.get("mesh").getAsString())),
                        LayeredModel.Surfaces.read(humanoid)),
                horse == null ? null : new HorseGarment(new HorseModel(LayeredModel.bake(meshes.getAsJsonObject(horse.get("mesh").getAsString()))),
                        LayeredModel.Surfaces.read(horse)), Map.copyOf(armor), Set.copyOf(modelBlockingPose), Map.copyOf(rangedDrawTicks),
                EquipmentParticleEmitter.read(json));
    }

    public static boolean hasBlockingPose(ItemStack stack) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        if (id == null) return false;
        for (var catalog : catalogs) {
            if (catalog.modelBlockingPose().contains(id)) return true;
        }
        return false;
    }

    public static int drawTicks(ItemStack stack) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        if (id == null) return 0;
        for (var catalog : catalogs) {
            var ticks = catalog.rangedDrawTicks().get(id);
            if (ticks == null) continue;
            var data = stack.get(DataComponents.CUSTOM_DATA);
            if (data == null) return ticks;
            int configured = data.copyTag().getIntOr("moddedmc:draw_ticks", ticks);
            return configured > 0 ? configured : ticks;
        }
        return 0;
    }

    /** An optional icon layer backed by the same attachment as the worn model. */
    public record DecorationTint(Identifier decoration) implements ItemTintSource {
        public static final MapCodec<DecorationTint> CODEC = Identifier.CODEC.fieldOf("decoration")
                .xmap(DecorationTint::new, DecorationTint::decoration);

        @Override
        public int calculate(ItemStack stack, ClientLevel level, LivingEntity wearer) {
            var data = stack.get(DataComponents.CUSTOM_DATA);
            if (data == null) return 0;
            var name = decoration.toString();
            for (var catalog : catalogs) {
                if (!catalog.decorations().containsKey(name)) continue;
                var entries = data.copyTag().getCompoundOrEmpty(catalog.decorationKey()).getListOrEmpty("Items");
                for (int i = 0; i < Math.min(8, entries.size()); i++) {
                    var entry = entries.getCompoundOrEmpty(i);
                    if (name.equals(entry.getStringOr("name", ""))) {
                        return entry.getBooleanOr("dyeable", false) ? ARGB.opaque(entry.getIntOr("color", -1)) : -1;
                    }
                }
            }
            return 0;
        }

        @Override
        public MapCodec<DecorationTint> type() {
            return CODEC;
        }
    }

    public static final class ConfiguredDraw implements RangeSelectItemModelProperty {
        public static final MapCodec<ConfiguredDraw> CODEC = MapCodec.unit(new ConfiguredDraw());

        @Override
        public float get(ItemStack stack, ClientLevel level, ItemOwner owner, int seed) {
            var shooter = owner == null ? null : owner.asLivingEntity();
            if (shooter == null || shooter.getUseItem() != stack) return 0;
            int ticks = drawTicks(stack);
            return ticks > 0 ? (float) UseDuration.useDuration(stack, shooter) / ticks : 0;
        }

        @Override
        public MapCodec<ConfiguredDraw> type() {
            return CODEC;
        }
    }

    public static Model<?> armorModel(ItemStack stack, Model<?> original) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        var equipment = stack.get(DataComponents.EQUIPPABLE);
        if (id == null || equipment == null || !(original instanceof HumanoidModel<?> source)) return original;
        for (var catalog : catalogs) {
            var target = catalog.armor().get(id);
            if (target != null) return new FollowingArmor(source, target, equipment.slot());
        }
        return original;
    }

    private static final class FollowingArmor extends Model<HumanoidRenderState> {
        private final HumanoidModel<?> source;
        private final HumanoidModel<?> target;
        private final List<WornPartMotion> motion;
        private final EquipmentSlot slot;

        FollowingArmor(HumanoidModel<?> source, WornArmor armor, EquipmentSlot slot) {
            super(armor.model().root(), armor.model()::renderType);
            this.source = source;
            this.target = armor.model();
            this.motion = armor.motion();
            this.slot = slot;
        }

        @Override
        public void setupAnim(HumanoidRenderState state) {
            super.setupAnim(state);
            setupHumanoid(source, state);
            target.root().loadPose(source.root().storePose());
            target.head.loadPose(source.head.storePose());
            target.hat.loadPose(source.hat.storePose());
            target.body.loadPose(source.body.storePose());
            target.rightArm.loadPose(source.rightArm.storePose());
            target.leftArm.loadPose(source.leftArm.storePose());
            target.rightLeg.loadPose(source.rightLeg.storePose());
            target.leftLeg.loadPose(source.leftLeg.storePose());
            if (slot == EquipmentSlot.HEAD && state.entityType == EntityTypes.WITHER_SKELETON) {
                target.head.xScale *= 1.05f;
                target.head.yScale *= 1.05f;
                target.head.zScale *= 1.05f;
                target.head.y -= 0.5f;
            }
            target.head.visible = target.hat.visible = slot == EquipmentSlot.HEAD;
            target.body.visible = slot == EquipmentSlot.CHEST || slot == EquipmentSlot.LEGS;
            target.rightArm.visible = target.leftArm.visible = slot == EquipmentSlot.CHEST;
            target.rightLeg.visible = target.leftLeg.visible = slot == EquipmentSlot.LEGS || slot == EquipmentSlot.FEET;
            for (var animation : motion) {
                animation.apply(source.head.yRot, source.body.yRot, state.ageInTicks,
                        state.entityType == EntityTypes.ARMOR_STAND);
            }
        }
    }

    private static List<Part> parts(JsonObject mesh) {
        var root = LayeredModel.bake(mesh);
        var parts = new ArrayList<Part>();
        for (String name : HUMANOID_PARTS) {
            if (!root.hasChild(name)) continue;
            var part = root.getChild(name);
            part.loadPose(PartPose.ZERO);
            if (!part.isEmpty() || part.getAllParts().stream().anyMatch(p -> !p.isEmpty())) {
                parts.add(new Part(name, part));
            }
        }
        return List.copyOf(parts);
    }

    public static void humanoid(HumanoidModel<?> source, HumanoidRenderState state, PoseStack pose,
                                SubmitNodeCollector collector) {
        if (catalogs.isEmpty()) return;
        var wearer = ArmorCatalog.wearer(state);
        var head = wearer == null ? state.headEquipment : wearer.getItemBySlot(EquipmentSlot.HEAD);
        var chest = wearer == null ? state.chestEquipment : wearer.getItemBySlot(EquipmentSlot.CHEST);
        boolean heraldic = hasHeraldry(chest);
        if (!heraldic && !chest.has(DataComponents.CUSTOM_DATA) && !head.has(DataComponents.CUSTOM_DATA)) return;

        setupHumanoid(source, state);
        pose.pushPose();
        source.root().translateAndRotate(pose);
        for (var slot : ATTACHMENT_SLOTS) {
            var stack = slot == EquipmentSlot.HEAD ? head : chest;
            var custom = stack.get(DataComponents.CUSTOM_DATA);
            int light = state.lightCoords;
            for (var catalog : catalogs) {
                if (custom != null) {
                    for (var item : decorations(catalog, custom.copyTag().getCompoundOrEmpty(catalog.decorationKey())
                            .getListOrEmpty("Items"))) {
                        for (var part : item.decoration().parts()) {
                            var geometry = follow(source, part, pose);
                            drawDecoration(geometry, item, pose, collector, light);
                            pose.popPose();
                        }
                    }
                }
                if (slot == EquipmentSlot.CHEST && heraldic && catalog.humanoid() != null) {
                    for (var part : catalog.humanoid().parts()) {
                        var geometry = follow(source, part, pose);
                        catalog.humanoid().surfaces().submit(geometry, true, stack, pose, collector,
                                light, OverlayTexture.NO_OVERLAY);
                        pose.popPose();
                    }
                }
            }
        }
        pose.popPose();
    }

    private static boolean hasHeraldry(ItemStack stack) {
        var equipment = stack.get(DataComponents.EQUIPPABLE);
        return equipment != null && equipment.slot().isArmor() && stack.has(DataComponents.BANNER_PATTERNS);
    }

    private static List<Attached> decorations(Catalog catalog, net.minecraft.nbt.ListTag entries) {
        var result = new ArrayList<Attached>();
        for (int i = 0; i < Math.min(8, entries.size()); i++) {
            var entry = entries.getCompoundOrEmpty(i);
            var model = catalog.decorations().get(entry.getStringOr("name", ""));
            if (model != null) {
                result.add(new Attached(model, entry.getBooleanOr("dyeable", false), entry.getIntOr("color", -1)));
            }
        }
        return result;
    }

    @SuppressWarnings("unchecked")
    private static void setupHumanoid(HumanoidModel<?> source, HumanoidRenderState state) {
        ((HumanoidModel<HumanoidRenderState>) source).setupAnim(state);
    }

    private static ModelPart follow(HumanoidModel<?> source, Part part, PoseStack pose) {
        pose.pushPose();
        source.root().getChild(part.name()).translateAndRotate(pose);
        return part.geometry();
    }

    private static void drawDecoration(ModelPart part, Attached item, PoseStack pose, SubmitNodeCollector collector, int light) {
        var model = item.decoration();
        int color = item.dyeable() && model.overlay() != null ? item.color() : -1;
        collector.submitModelPart(part, pose, RenderTypes.entityCutout(model.texture()),
                light, OverlayTexture.NO_OVERLAY, null, color, 0);
        if (item.dyeable() && model.overlay() != null) {
            collector.order(1).submitModelPart(part, pose, RenderTypes.entityCutout(model.overlay()),
                    light, OverlayTexture.NO_OVERLAY, null);
        }
    }

    public static void horse(HorseRenderState state, PoseStack pose, SubmitNodeCollector collector) {
        if (catalogs.isEmpty() || !hasHeraldry(state.bodyArmorItem)) return;
        for (var catalog : catalogs) {
            var garment = catalog.horse();
            if (garment == null) continue;
            // The garment owns its equine model and pose; the carrier's baked
            // scale and body transform would distort the exported geometry.
            garment.model().setupAnim(state);
            garment.surfaces().submit(garment.model().root().getChild("body"), true, state.bodyArmorItem, pose, collector,
                    state.lightCoords, OverlayTexture.NO_OVERLAY);
        }
    }
}
