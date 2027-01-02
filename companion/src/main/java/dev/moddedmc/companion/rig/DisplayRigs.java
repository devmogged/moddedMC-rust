package dev.moddedmc.companion.rig;

import com.geckolib.animatable.GeoAnimatable;
import com.geckolib.animatable.instance.AnimatableInstanceCache;
import com.geckolib.animatable.manager.AnimatableManager;
import com.geckolib.animation.AnimationController;
import com.geckolib.animation.RawAnimation;
import com.geckolib.animation.object.PlayState;
import com.geckolib.animation.state.ControllerState;
import com.geckolib.cache.BakedAnimationCache;
import com.geckolib.cache.BakedModelCache;
import com.geckolib.cache.GeckoLibResources;
import com.geckolib.constant.DataTickets;
import com.geckolib.constant.dataticket.DataTicket;
import com.geckolib.model.GeoModel;
import com.geckolib.renderer.GeoObjectRenderer;
import com.geckolib.renderer.base.BoneSnapshots;
import com.geckolib.renderer.base.GeoRenderState;
import com.geckolib.renderer.base.RenderPassInfo;
import com.geckolib.util.GeckoLibUtil;
import com.geckolib.util.RenderUtil;
import com.google.gson.JsonParser;
import com.google.gson.JsonElement;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.math.Axis;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.MapCodec;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import dev.moddedmc.companion.PlayerActions;
import java.io.IOException;
import java.lang.ref.WeakReference;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import java.util.WeakHashMap;
import java.util.function.Consumer;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.special.SpecialModelRenderer;
import net.minecraft.client.resources.model.cuboid.ItemTransform;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.FileToIdConverter;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.entity.Display.BillboardConstraints;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.component.CustomData;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.joml.Vector3fc;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

public final class DisplayRigs {
    private static final Logger LOGGER = LoggerFactory.getLogger("moddedmc-companion");
    private static final FileToIdConverter FILES = FileToIdConverter.json("moddedmc/rigs");
    private static final DataTicket<Identifier> TEXTURE = DataTicket.create("moddedmc_rig_texture", Identifier.class);
    private static final DataTicket<Identifier> OVERLAY = DataTicket.create("moddedmc_rig_overlay", Identifier.class);
    private static final DataTicket<Identifier> GEOMETRY = DataTicket.create("moddedmc_rig_geometry", Identifier.class);
    private static final DataTicket<Boolean> PREVIEW = DataTicket.create("moddedmc_rig_preview", Boolean.class);
    private static final DataTicket<Boolean> HIDE_GEOMETRY = DataTicket.create("moddedmc_rig_hidden", Boolean.class);
    private static final DataTicket<Integer> EQUIPMENT = DataTicket.create("moddedmc_rig_equipment", Integer.class);
    private static final DataTicket<SeatFrame> SEATS = DataTicket.create("moddedmc_rig_seats", SeatFrame.class);
    private static final DataTicket<Boolean> LAYERED = DataTicket.create("moddedmc_rig_layered", Boolean.class);
    private static final DataTicket<CompoundTag> BONE_POSE = DataTicket.create("moddedmc_rig_bone_pose", CompoundTag.class);
    private static final RigFrame HIDDEN = (pose, collector, camera) -> {};
    private static final Map<ItemDisplay, RigInstance> INSTANCES = new WeakHashMap<>();
    private static BakedModelCache modelCache;
    private static BakedAnimationCache animationCache;
    private static Map<Identifier, RigRenderer> rigs = Map.of();
    private static final MountedBodyCache<MountedAbilityHud.Tracked> HUD_BODY = new MountedBodyCache<>();
    private static Set<String> hudToggles = Set.of();
    private static Set<Identifier> hiddenParts = Set.of();

    private DisplayRigs() {}

    private static boolean validAngle(float value) {
        return Float.isFinite(value) && Math.abs(value) <= 64;
    }

    /** Opt-in item models use the same release geometry and authored display transforms. */
    public static boolean appendItem(ItemStackRenderState state, ItemStack stack, ItemDisplayContext context) {
        var id = stack.get(DataComponents.ITEM_MODEL);
        if (id == null) return false;
        refresh();
        var renderer = rigs.get(id);
        if (renderer == null || renderer.itemTransforms.isEmpty()) return false;
        state.appendModelIdentityElement(id);
        state.appendModelIdentityElement(renderer);
        var layer = state.newLayer();
        layer.setUsesBlockLight(true);
        layer.setItemTransform(renderer.itemTransforms.getOrDefault(context.getSerializedName(), ItemTransform.NO_TRANSFORM));
        layer.setExtents(() -> RigItem.BOUNDS);
        layer.setupSpecialModel(RigItem.INSTANCE, id);
        return true;
    }

    private static final class RigItem implements SpecialModelRenderer<Identifier> {
        private static final RigItem INSTANCE = new RigItem();
        private static final Vector3fc[] BOUNDS = {
                new Vector3f(-1, -1, -1), new Vector3f(1, 1, 1)
        };

        @Override public Identifier extractArgument(ItemStack stack) {
            return stack.get(DataComponents.ITEM_MODEL);
        }

        @Override public void submit(Identifier id, PoseStack poses, SubmitNodeCollector collector,
                                     int light, int overlay, boolean foil, int outline) {
            if (id == null) return;
            var renderer = rigs.get(id);
            if (renderer == null || renderer.itemTransforms.isEmpty()) return;
            var frame = new Preview().extractStatic(id, 0, light);
            if (frame == null) return;
            poses.pushPose();
            try {
                poses.rotate(Axis.YP.rotationDegrees(renderer.itemYaw));
                frame.submit(poses, collector, new CameraRenderState());
            } finally {
                poses.popPose();
            }
        }

        @Override public void getExtents(Consumer<Vector3fc> points) {
            for (var point : BOUNDS) points.accept(point);
        }
    }

    private static Vector3f itemVector(JsonElement raw, float fallback, float multiplier, float limit) {
        if (raw == null) return new Vector3f(fallback);
        var array = raw.getAsJsonArray();
        if (array.size() != 3) throw new IllegalArgumentException("Expected three item transform components");
        var result = new Vector3f(array.get(0).getAsFloat(), array.get(1).getAsFloat(), array.get(2).getAsFloat()).mul(multiplier);
        if (!result.isFinite() || Math.abs(result.x) > limit || Math.abs(result.y) > limit || Math.abs(result.z) > limit)
            throw new IllegalArgumentException("Invalid item transform");
        return result;
    }

    private static Map<String, ItemTransform> itemTransforms(JsonElement raw) {
        if (raw == null) return Map.of();
        var entries = raw.getAsJsonObject();
        if (entries.size() > 10) throw new IllegalArgumentException("Too many item transforms");
        var result = new HashMap<String, ItemTransform>();
        for (var entry : entries.entrySet()) {
            var transform = entry.getValue().getAsJsonObject();
            result.put(entry.getKey(), new ItemTransform(itemVector(transform.get("rotation"), 0, 1, 360),
                    itemVector(transform.get("translation"), 0, 1f / 16, 5),
                    itemVector(transform.get("scale"), 1, 1, 4)));
        }
        return Map.copyOf(result);
    }

    /** Suppress a carrier only while its released rig is available and tracked. */
    public static boolean hasCarrierRig(Entity carrier) {
        var level = Minecraft.getInstance().level;
        if (level == null) return false;
        refresh();
        for (Entity entity : level.entitiesForRendering()) {
            if (!(entity instanceof ItemDisplay display) || display.itemRenderState() == null) continue;
            var stack = display.itemRenderState().itemStack();
            var model = stack.get(DataComponents.ITEM_MODEL);
            if (model == null || !rigs.containsKey(model)) continue;
            var data = stack.get(DataComponents.CUSTOM_DATA);
            if (data == null) continue;
            var tag = data.copyTag();
            if (tag.getIntOr("moddedmc:rig_owner", tag.getIntOr("moddedmc:rig_mount", -1)) == carrier.getId()) return true;
        }
        return false;
    }

    public static RigFrame extract(ItemDisplay display, int light, float delta) {
        var itemState = display.itemRenderState();
        if (itemState == null) return null;
        var stack = itemState.itemStack();
        var itemModel = stack.get(DataComponents.ITEM_MODEL);
        if (itemModel == null) return null;

        refresh();

        RigRenderer renderer = rigs.get(itemModel);
        if (renderer == null) return hiddenParts.contains(itemModel) ? HIDDEN : null;
        var state = renderState(display, renderer, light, delta);
        var flash = renderer.definition.playback().billboardFlash().orElse(null);
        if (flash == null) return (RigFrame.Animated) (pose, collector, camera) ->
                renderer.performRenderPass(state, pose, collector, camera);
        var texture = renderer.textures.get(flash.texture());
        var sample = BillboardFlash.sample(flash, display.tickCount + delta,
                display.getUUID().getLeastSignificantBits() ^ 0x6A09E667F3BCC909L);
        return (RigFrame.Animated) (pose, collector, camera) -> {
            BillboardFlash.submit(pose, collector, camera, texture, flash, sample);
            renderer.performRenderPass(state, pose, collector, camera);
        };
    }

    private static GeoRenderState renderState(ItemDisplay display, RigRenderer renderer, int light, float delta) {
        RigInstance rig = INSTANCES.get(display);
        if (rig == null || rig.owner.get() != display || rig.renderer != renderer) {
            // Entity equality uses the network ID, which a server can reuse.
            INSTANCES.remove(display);
            rig = new RigInstance(display, renderer, false, false);
            INSTANCES.put(display, rig);
        }
        rig.selectAppearance(display.itemRenderState().itemStack().get(DataComponents.CUSTOM_DATA));

        var state = renderer.createRenderState(rig, display);
        state.addGeckolibData(DataTickets.PACKED_LIGHT, renderer.definition.playback().fullBright() ? 0xf000f0 : light);
        renderer.fillRenderState(rig, display, state, delta);
        return state;
    }

    /** Fixed displays can resolve their seat before either the camera or rider is rendered. */
    static boolean prepareRiderSeats(Entity mount, ItemDisplay previous, float delta) {
        var level = Minecraft.getInstance().level;
        if (level == null || mount.level() != level) return false;
        refresh();
        if (rigs.isEmpty()) return false;
        if (previous != null && sampleFixedSeats(previous, mount, delta)) return true;
        for (Entity entity : level.entitiesForRendering()) {
            if (entity instanceof ItemDisplay display && display != previous
                    && sampleFixedSeats(display, mount, delta)) return true;
        }
        return false;
    }

    private static boolean sampleFixedSeats(ItemDisplay display, Entity mount, float delta) {
        var visual = display.renderState();
        var item = display.itemRenderState();
        if (display.isRemoved() || display.level() != mount.level() || item == null || visual == null
                || visual.billboardConstraints() != BillboardConstraints.FIXED) return false;
        var stack = item.itemStack();
        var id = stack.get(DataComponents.ITEM_MODEL);
        var renderer = id == null ? null : rigs.get(id);
        if (renderer == null || renderer.definition.riderSeats().isEmpty()
                || !RiderSeats.matches(display, mount)) return false;

        var state = renderState(display, renderer, 0, delta);
        var pose = new PoseStack();
        // Build the same root as DisplayRenderer, relative to the display for precision.
        pose.rotate(new Quaternionf().rotationYXZ(
                (float) Math.toRadians(-display.getYRot(delta)), (float) Math.toRadians(display.getXRot(delta)), 0));
        pose.mulPose(visual.transformation().get(display.calculateInterpolationProgress(delta)));
        var camera = new CameraRenderState();
        camera.pos = RiderSeats.renderOrigin(display, delta);
        var pass = RenderPassInfo.create(renderer, state, pose, camera, false);
        renderer.scaleModelForRender(pass, 1, 1);
        renderer.adjustRenderPose(pass);
        pass.captureModelRenderPose();
        pass.renderPosed(() -> renderer.sampleSeats(pass, new SeatFrame(display, mount, delta), true));
        return true;
    }

    private static void refresh() {
        var models = GeckoLibResources.getBakedModels();
        var animations = GeckoLibResources.getBakedAnimations();
        if (modelCache != models || animationCache != animations) {
            modelCache = models;
            animationCache = animations;
            rigs = load(Minecraft.getInstance().getResourceManager(), models, animations);
            var toggles = new HashSet<String>();
            for (var renderer : rigs.values()) {
                if (renderer.abilityHud != null) toggles.add(renderer.abilityHud.toggle());
            }
            hudToggles = Set.copyOf(toggles);
            clearHudBody();
            INSTANCES.clear();
            RiderSeats.clear();
            RigLocators.clear();
        }

    }

    static Set<String> mountedHudToggles() {
        refresh();
        return hudToggles;
    }

    static void clearHudBody() {
        HUD_BODY.clear();
    }

    /** Resolve one linked body; never carry its state between ticks or to another mount. */
    static MountedAbilityHud.Tracked mountedHud(Entity vehicle) {
        var client = Minecraft.getInstance();
        var level = client.level;
        var rider = client.player;
        if (level == null || rider == null || vehicle == null || vehicle.level() != level
                || rider.getVehicle() != vehicle || !MountedHudState.eligibleSeat(vehicle.getFirstPassenger() == rider,
                    vehicle.isAlive(), rider.isAlive(), rider.isSpectator())) {
            clearHudBody();
            return null;
        }
        refresh();
        if (hudToggles.isEmpty()) return null;
        return HUD_BODY.find(level, vehicle.getUUID(), level.getGameTime(), body -> {
            var live = level.getEntity(body.id());
            if (!(live instanceof ItemDisplay display) || !body.uuid().equals(live.getUUID())) return null;
            return trackedHud(display, vehicle);
        }, () -> {
            for (Entity entity : level.entitiesForRendering()) {
                if (!(entity instanceof ItemDisplay display)) continue;
                var result = trackedHud(display, vehicle);
                if (result != null) return new MountedBodyCache.Found<>(
                        new MountedBodyCache.Body(display.getId(), display.getUUID()), result);
            }
            return null;
        });
    }

    private static MountedAbilityHud.Tracked trackedHud(ItemDisplay display, Entity vehicle) {
        if (display.isRemoved() || display.level() != vehicle.level() || display.itemRenderState() == null) return null;
        var stack = display.itemRenderState().itemStack();
        var model = stack.get(DataComponents.ITEM_MODEL);
        var renderer = model == null ? null : rigs.get(model);
        if (renderer == null || renderer.abilityHud == null) return null;
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        if (custom == null) return null;
        var tag = custom.copyTag();
        if (!MountedHudState.linkedTo(vehicle.getId(), tag.getIntOr("moddedmc:rig_owner", -1),
                tag.getIntOr("moddedmc:rig_mount", -1))) return null;
        return new MountedAbilityHud.Tracked(renderer.abilityHud, tag);
    }

    public static boolean hasMountedInventory(Entity vehicle) {
        return mountedInventoryDisplay(vehicle) != null;
    }

    private static ItemDisplay mountedInventoryDisplay(Entity vehicle) {
        var level = Minecraft.getInstance().level;
        if (level == null || vehicle == null || vehicle.level() != level) return null;
        refresh();
        for (Entity entity : level.entitiesForRendering()) {
            if (!(entity instanceof ItemDisplay display) || display.itemRenderState() == null) continue;
            var stack = display.itemRenderState().itemStack();
            var model = stack.get(DataComponents.ITEM_MODEL);
            var renderer = model == null ? null : rigs.get(model);
            if (renderer == null || !renderer.definition.mountedInventory()) continue;
            var data = stack.get(DataComponents.CUSTOM_DATA);
            if (data != null && data.copyTag().getIntOr("moddedmc:rig_mount", -1) == vehicle.getId())
                return display;
        }
        return null;
    }

    /** A screen owns its preview animation cache; never touches a world's animation instance or seats. */
    public static final class Preview {
        private RigInstance rig;
        private String entityId;

        public RigFrame extract(Identifier model, String texture, String id, float delta) {
            return extract(model, texture, id, delta, 0xf000f0);
        }

        private RigFrame extract(Identifier model, String texture, String id, float delta, int light) {
            refresh();
            RigRenderer renderer = rigs.get(model);
            if (renderer == null) return null;
            return extractFrame(renderer, findDisplay(model, id), texture, id, delta, light);
        }

        public RigFrame extractMounted(Entity vehicle, float delta) {
            var live = mountedInventoryDisplay(vehicle);
            if (live == null || live.itemRenderState() == null) return null;
            var model = live.itemRenderState().itemStack().get(DataComponents.ITEM_MODEL);
            var renderer = model == null ? null : rigs.get(model);
            if (renderer == null || !renderer.definition.mountedInventory()) return null;
            return extractFrame(renderer, live, "", vehicle.getUUID().toString(), delta, 0xf000f0);
        }

        private RigFrame extractFrame(RigRenderer renderer, ItemDisplay live, String texture,
                                      String id, float delta, int light) {
            boolean still = live == null;
            if (rig == null || rig.renderer != renderer || rig.still != still || !id.equals(entityId)
                    || rig.owner.get() != live) {
                rig = new RigInstance(live, renderer, true, still);
                entityId = id;
            }
            if (live != null) rig.selectAppearance(live.itemRenderState().itemStack().get(DataComponents.CUSTOM_DATA));
            else rig.texture = renderer.textures.getOrDefault(texture, renderer.definition.texture());
            var state = renderer.createRenderState(rig, live);
            state.addGeckolibData(DataTickets.PACKED_LIGHT, light);
            renderer.fillRenderState(rig, live, state, delta);
            return (pose, collector, camera) -> renderer.performRenderPass(state, pose, collector, camera);
        }

        /** Static previews can use the original renderer's origin and scale without a live actor. */
        public RigFrame extractStatic(Identifier model, float delta) {
            return extractStatic(model, delta, 0xf000f0);
        }

        private RigFrame extractStatic(Identifier model, float delta, int light) {
            var frame = extract(model, "", "", delta, light);
            if (frame == null) return null;
            var definition = rig.renderer.definition;
            return (pose, collector, camera) -> {
                pose.pushPose();
                try {
                    pose.translate(0, definition.yOffset(), 0);
                    if (definition.yawOffset() != 0) pose.rotate(Axis.YP.rotationDegrees(definition.yawOffset()));
                    pose.scale(definition.scale(), definition.scale(), definition.scale());
                    frame.submit(pose, collector, camera);
                } finally {
                    pose.popPose();
                }
            };
        }

        private static ItemDisplay findDisplay(Identifier model, String id) {
            var level = Minecraft.getInstance().level;
            if (level == null || id.isEmpty()) return null;
            for (Entity entity : level.entitiesForRendering()) {
                if (!(entity instanceof ItemDisplay display) || display.itemRenderState() == null) continue;
                var stack = display.itemRenderState().itemStack();
                if (!model.equals(stack.get(DataComponents.ITEM_MODEL))) continue;
                var data = stack.get(DataComponents.CUSTOM_DATA);
                if (data == null) continue;
                var mount = level.getEntity(data.copyTag().getIntOr("moddedmc:rig_mount", -1));
                if (mount != null && mount.getUUID().toString().replace("-", "").equals(id)) return display;
            }
            return null;
        }
    }

    private static Map<Identifier, RigRenderer> load(
            ResourceManager resources, BakedModelCache models, BakedAnimationCache animations) {
        var loaded = new HashMap<Identifier, RigRenderer>();
        var cloths = new HashMap<Identifier, ClothModels.Model>();
        var hidden = new HashSet<Identifier>();
        FILES.listMatchingResources(resources).forEach((file, resource) -> {
            try (var reader = resource.openAsReader()) {
                var json = JsonParser.parseReader(reader);
                var definition = Definition.CODEC.parse(JsonOps.INSTANCE, json).getOrThrow();
                var cloth = json.getAsJsonObject().get("cloth");
                if (cloth != null) {
                    try {
                        var model = ClothModels.parse(cloth);
                        cloths.put(Identifier.fromNamespaceAndPath(file.getNamespace(), model.id()), model);
                    } catch (RuntimeException error) {
                        LOGGER.warn("Ignoring invalid cloth on rig {}: {}", file, error.getMessage());
                    }
                }
                var clips = animations.cache().get(definition.animations());
                if (!models.cache().containsKey(definition.geometry())
                        || clips == null || !clips.animations().containsKey(definition.clip())
                        || resources.getResource(definition.texture()).isEmpty()) {
                    LOGGER.warn("Ignoring rig {} with missing geometry, clip, or texture", file);
                    return;
                }
                var playback = RigClips.compile(clips.animations().keySet(),
                        json.getAsJsonObject().get("clip_modes"));
                var textures = new HashMap<String, Identifier>();
                definition.textures().forEach((name, id) -> {
                    if (resources.getResource(id).isPresent()) textures.put(name, id);
                });
                var itemDisplay = itemTransforms(json.getAsJsonObject().get("item_display"));
                var itemYaw = json.getAsJsonObject().has("item_yaw") ? json.getAsJsonObject().get("item_yaw").getAsFloat() : 0f;
                if (!Float.isFinite(itemYaw) || Math.abs(itemYaw) > 360) throw new IllegalArgumentException("Invalid item yaw");
                var membrane = RigMembraneRenderer.load(json.getAsJsonObject().get("membrane"),
                        resources, file, models.cache().get(definition.geometry()));
                loaded.put(FILES.fileToId(file), new RigRenderer(definition, Map.copyOf(playback),
                        Map.copyOf(textures), itemDisplay, itemYaw,
                        MountedAbilityHud.read(json.getAsJsonObject(), resources, file.getNamespace()), membrane));
                hidden.addAll(definition.hideParts());
            } catch (IOException | RuntimeException error) {
                LOGGER.warn("Ignoring invalid rig {}: {}", file, error.getMessage());
            }
        });
        ClothModels.install(cloths);
        hiddenParts = Set.copyOf(hidden);
        return loaded;
    }

    private record Definition(Identifier geometry, Identifier animations, Identifier texture, String clip,
                              float scale, float yOffset, float yawOffset, List<Identifier> hideParts,
                              Map<String, Identifier> textures, List<Seat> riderSeats, Optional<Identifier> previewGeometry, Playback playback,
                              String reportBone, boolean mountedInventory, List<Identifier> equipmentLayers,
                              boolean translucent) {
        private static final Codec<Definition> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Identifier.CODEC.fieldOf("geometry").forGetter(Definition::geometry),
                Identifier.CODEC.fieldOf("animations").forGetter(Definition::animations),
                Identifier.CODEC.fieldOf("texture").forGetter(Definition::texture),
                Codec.STRING.fieldOf("clip").forGetter(Definition::clip),
                Codec.floatRange(0.01f, 16f).optionalFieldOf("scale", 1f).forGetter(Definition::scale),
                Codec.floatRange(-8f, 8f).optionalFieldOf("y_offset", 0f).forGetter(Definition::yOffset),
                Codec.floatRange(-180f, 180f).optionalFieldOf("yaw_offset", 0f).forGetter(Definition::yawOffset),
                Identifier.CODEC.listOf().optionalFieldOf("hide_parts", List.of()).forGetter(Definition::hideParts),
                Codec.unboundedMap(Codec.STRING, Identifier.CODEC).optionalFieldOf("textures", Map.of()).forGetter(Definition::textures),
                Seat.CODEC.listOf().optionalFieldOf("rider_seats", List.of()).forGetter(Definition::riderSeats),
                Identifier.CODEC.optionalFieldOf("preview_geometry").forGetter(Definition::previewGeometry),
                Playback.CODEC.forGetter(Definition::playback),
                Codec.STRING.optionalFieldOf("report_bone", "").forGetter(Definition::reportBone),
                Codec.BOOL.optionalFieldOf("mounted_inventory", false).forGetter(Definition::mountedInventory),
                Identifier.CODEC.listOf().optionalFieldOf("equipment_layers", List.of()).forGetter(Definition::equipmentLayers),
                Codec.BOOL.optionalFieldOf("translucent", false).forGetter(Definition::translucent)
        ).apply(instance, Definition::new));
    }

    record Playback(int transitionTicks, List<Layer> controllers, boolean fullBright,
                    List<String> textureCycle, int textureCycleTicks,
                    Optional<BillboardFlash.Style> billboardFlash) {
        Playback(int transitionTicks, List<Layer> controllers, boolean fullBright,
                 List<String> textureCycle, int textureCycleTicks) {
            this(transitionTicks, controllers, fullBright, textureCycle, textureCycleTicks, Optional.empty());
        }

        Playback(int transitionTicks, List<Layer> controllers) {
            this(transitionTicks, controllers, false, List.of(), 1);
        }

        static final MapCodec<Playback> CODEC = RecordCodecBuilder.<Playback>mapCodec(instance -> instance.group(
                Codec.intRange(0, 20).optionalFieldOf("transition_ticks", 3).forGetter(Playback::transitionTicks),
                Layer.CODEC.listOf(0, 16).optionalFieldOf("controllers", List.of()).forGetter(Playback::controllers),
                Codec.BOOL.optionalFieldOf("full_bright", false).forGetter(Playback::fullBright),
                Codec.STRING.listOf(0, 32).optionalFieldOf("texture_cycle", List.of()).forGetter(Playback::textureCycle),
                Codec.intRange(1, 1200).optionalFieldOf("texture_cycle_ticks", 1).forGetter(Playback::textureCycleTicks),
                BillboardFlash.Style.CODEC.optionalFieldOf("billboard_flash").forGetter(Playback::billboardFlash)
        ).apply(instance, Playback::new)).validate(playback -> {
            var names = new HashSet<String>();
            names.add("display");
            for (Layer layer : playback.controllers()) {
                if (layer.name().isBlank() || !names.add(layer.name())) {
                    return DataResult.error(() -> "Invalid rig controller " + layer.name());
                }
            }
            return DataResult.success(playback);
        });

        CompoundTag layerClips(CompoundTag tag) {
            return tag == null || controllers.isEmpty() ? null : tag.getCompound("moddedmc:rig_clips").orElse(null);
        }

        String textureFrame(double age) {
            if (textureCycle.isEmpty()) return "";
            int frame = (int)(Math.max(0, age) / textureCycleTicks) % textureCycle.size();
            return textureCycle.get(frame);
        }
    }

    record Layer(String name, int transitionTicks) {
        private static final Codec<Layer> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Codec.STRING.fieldOf("name").forGetter(Layer::name),
                Codec.intRange(0, 20).optionalFieldOf("transition_ticks", 3).forGetter(Layer::transitionTicks)
        ).apply(instance, Layer::new));
    }

    static <T> T selectLayer(CompoundTag clips, Layer layer, Map<String, T> available) {
        return clips == null ? null : available.get(clips.getStringOr(layer.name(), ""));
    }

    private record RiderTransform(float x, float y, float z, float yaw) {
        private static final Codec<RiderTransform> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Codec.FLOAT.fieldOf("x").forGetter(RiderTransform::x),
                Codec.FLOAT.fieldOf("y").forGetter(RiderTransform::y),
                Codec.FLOAT.fieldOf("z").forGetter(RiderTransform::z),
                Codec.FLOAT.fieldOf("yaw").forGetter(RiderTransform::yaw)
        ).apply(instance, RiderTransform::new));
    }

    private record Seat(String bone, float x, float y, float z, float height, int maxAge,
                        Optional<RiderTransform> riderTransform) {
        private static final Codec<Seat> CODEC = RecordCodecBuilder.create(instance -> instance.group(
                Codec.STRING.fieldOf("bone").forGetter(Seat::bone),
                Codec.FLOAT.optionalFieldOf("x", 0f).forGetter(Seat::x),
                Codec.FLOAT.optionalFieldOf("y", 0f).forGetter(Seat::y),
                Codec.FLOAT.optionalFieldOf("z", 0f).forGetter(Seat::z),
                Codec.FLOAT.optionalFieldOf("height", 0f).forGetter(Seat::height),
                Codec.intRange(0, Integer.MAX_VALUE).optionalFieldOf("max_age", Integer.MAX_VALUE).forGetter(Seat::maxAge),
                RiderTransform.CODEC.optionalFieldOf("rider_transform").forGetter(Seat::riderTransform)
        ).apply(instance, Seat::new));
    }

    private record SeatFrame(ItemDisplay display, Entity mount, float delta) {}

    private static final class RigInstance implements GeoAnimatable {
        private final AnimatableInstanceCache cache = GeckoLibUtil.createInstanceCache(this, false);
        private final WeakReference<ItemDisplay> owner;
        private final RigRenderer renderer;
        private final boolean preview, still;
        private Map<Identifier, Integer> soundReady;
        private RawAnimation clip;
        private CompoundTag layerClips;
        private CompoundTag bonePose;
        private Identifier texture, overlay;
        private CustomData appearanceData;
        private int mountId = -1;
        private int ownerId = -1;
        private boolean dying;
        private boolean hidden;
        private int equipment;

        private RigInstance(ItemDisplay display, RigRenderer renderer, boolean preview, boolean still) {
            this.owner = new WeakReference<>(display);
            this.renderer = renderer;
            this.preview = preview;
            this.still = still;
            this.clip = renderer.defaultClip;
            this.texture = renderer.definition.texture();
        }

        private void selectAppearance(CustomData data) {
            if (appearanceData == data) return;
            appearanceData = data;
            var tag = data == null ? null : data.copyTag();
            mountId = tag == null ? -1 : tag.getIntOr("moddedmc:rig_mount", -1);
            ownerId = tag == null ? -1 : tag.getIntOr("moddedmc:rig_owner", mountId);
            dying = tag != null && tag.getIntOr("moddedmc:rig_dying", 0) != 0;
            hidden = tag != null && tag.getIntOr("moddedmc:rig_hidden", 0) != 0;
            equipment = tag == null ? 0 : tag.getIntOr("moddedmc:rig_equipment", 0);
            clip = tag == null ? renderer.defaultClip : renderer.clips.getOrDefault(
                    tag.getStringOr("moddedmc:rig_clip", ""), renderer.defaultClip);
            layerClips = preview ? null : renderer.definition.playback().layerClips(tag);
            bonePose = preview || tag == null ? null : tag.getCompound("moddedmc:rig_bones").orElse(null);
            texture = tag == null ? renderer.definition.texture() : renderer.textures.getOrDefault(
                    tag.getStringOr("moddedmc:rig_texture", ""), renderer.definition.texture());
            overlay = tag == null ? null : renderer.textures.get(tag.getStringOr("moddedmc:rig_overlay", ""));
        }

        @Override
        public void registerControllers(AnimatableManager.ControllerRegistrar registrar) {
            if (still) return;
            Playback playback = renderer.definition.playback();
            registrar.add(new AnimationController<RigInstance>("display", playback.transitionTicks(),
                    test -> layerClips == null ? test.setAndContinue(clip) : PlayState.STOP)
                    .setSoundKeyframeHandler(event -> animationSound(event.keyframeData().getSound())));
            if (preview) return;
            for (Layer layer : playback.controllers()) {
                registrar.add(new AnimationController<RigInstance>(layer.name(), layer.transitionTicks(), test -> {
                    RawAnimation selected = selectLayer(layerClips, layer, renderer.clips);
                    return selected == null ? PlayState.STOP : test.setAndContinue(selected);
                }).setSoundKeyframeHandler(event -> animationSound(event.keyframeData().getSound())));
            }
        }

        /** The released animation's sound keys, fired on the same timeline as its bones. */
        private void animationSound(String key) {
            // Never replay world sounds when a screen renders a separate preview.
            if (preview || hidden) return;
            var animations = renderer.definition.animations();
            String animationPath = animations.getPath();
            String soundKey = RigSoundKey.resolve(animations.getNamespace(), animationPath, key);
            if (soundKey == null) return;
            var sound = Identifier.tryParse(soundKey);
            if (sound == null) return;
            boolean babyCindervane = animationPath.contains("baby_cindervane");
            var client = Minecraft.getInstance();
            var display = owner.get();
            if (display == null || client.level == null || client.isPaused() || display.isRemoved()) return;
            var entity = client.level.getEntity(ownerId);
            if (entity == null) entity = client.level.getEntity(mountId);
            if (entity == null) entity = display;
            if (animationPath.contains("ivy_oleander") && sound.getNamespace().equals("saintsdragons")
                    && sound.getPath().startsWith("ivy_")) {
                if (soundReady == null) soundReady = new HashMap<>();
                if (entity.tickCount < soundReady.getOrDefault(sound, 0)) return;
                soundReady.put(sound, entity.tickCount + RigSoundKey.ivyCooldown(sound.getPath()));
            }
            float volume = 1f, pitch = 1f;
            float roll = entity.getRandom().nextFloat();
            float variation = (roll - 0.5f) * 0.1f;
            switch (sound.getNamespace().equals("saintsdragons") ? sound.getPath() : "") {
                case "cindervane_flap" -> {
                    volume = CindervaneFlapSound.volume(babyCindervane);
                    pitch = CindervaneFlapSound.pitch(roll);
                }
                case "ignivorus_flap" -> {
                    volume = renderer.definition.animations().getPath().contains("baby_ignivorus") ? 0.7f : 1.2f;
                    pitch = 0.95f + variation;
                }
                case "volitans_flap" -> {
                    volume = renderer.definition.animations().getPath().contains("baby_volitans") ? 0.7f : 1f;
                    pitch = 0.96f + variation;
                }
                case "raevyx_flap" -> {
                    float speed = (float) entity.getDeltaMovement().horizontalDistance();
                    volume = Math.max(0.6f, 0.9f + speed * 0.2f);
                    pitch = 1f + speed * 0.3f;
                }
                default -> {}
            }
            client.level.playLocalSound(entity, SoundEvent.createVariableRangeEvent(sound), SoundSource.NEUTRAL, volume, pitch);
        }

        @Override
        public AnimatableInstanceCache getAnimatableInstanceCache() {
            return cache;
        }
    }

    private static final class RigRenderer extends GeoObjectRenderer<RigInstance, ItemDisplay, GeoRenderState> {
        private final Definition definition;
        private final Map<String, RawAnimation> clips;
        private final RawAnimation defaultClip;
        private final Map<String, Identifier> textures;
        private final Map<String, ItemTransform> itemTransforms;
        private final float itemYaw;
        private final MountedAbilityHud.Definition abilityHud;
        private final RigMembraneRenderer membrane;

        private RigRenderer(Definition definition, Map<String, RawAnimation> clips, Map<String, Identifier> textures,
                            Map<String, ItemTransform> itemTransforms, float itemYaw, MountedAbilityHud.Definition abilityHud,
                            RigMembraneRenderer membrane) {
            super(new GeoModel<>() {
                @Override
                public Identifier getModelResource(GeoRenderState state) {
                    return state.getOrDefaultGeckolibData(GEOMETRY, definition.geometry());
                }

                @Override
                public Identifier getTextureResource(GeoRenderState state) {
                    return state.getOrDefaultGeckolibData(TEXTURE, definition.texture());
                }

                @Override
                public Identifier getAnimationResource(RigInstance rig) {
                    return definition.animations();
                }
            });
            this.definition = definition;
            this.clips = clips;
            this.textures = textures;
            this.itemTransforms = itemTransforms;
            this.itemYaw = itemYaw;
            this.abilityHud = abilityHud;
            this.membrane = membrane;
            this.defaultClip = clips.get(definition.clip());
        }

        @Override
        public int getPackedOverlay(RigInstance rig, ItemDisplay display, float u, float delta) {
            if (rig.preview) return OverlayTexture.NO_OVERLAY;
            var level = Minecraft.getInstance().level;
            Entity owner = level == null ? null : level.getEntity(rig.ownerId);
            // Same hurt/death overlay as GeoEntityRenderer, including all equipment layers.
            boolean red = owner instanceof LivingEntity living
                    ? living.hurtTime > 0 || living.deathTime > 0
                    : rig.dying;
            return OverlayTexture.pack(OverlayTexture.u(u), OverlayTexture.v(red));
        }

        @Override
        public void addRenderData(RigInstance rig, ItemDisplay display, GeoRenderState state, float delta) {
            state.addGeckolibData(DataTickets.TICK, display == null ? 0d : display.tickCount + (double) delta);
            String frame = definition.playback().textureFrame(display == null ? 0 : display.tickCount + (double)delta);
            state.addGeckolibData(TEXTURE, textures.getOrDefault(frame, rig.texture));
            if (!rig.preview && rig.overlay != null) state.addGeckolibData(OVERLAY, rig.overlay);
            state.addGeckolibData(PREVIEW, rig.preview);
            if (rig.still) definition.previewGeometry().filter(modelCache.cache()::containsKey)
                    .ifPresent(geometry -> state.addGeckolibData(GEOMETRY, geometry));
            state.addGeckolibData(HIDE_GEOMETRY, !rig.preview && rig.hidden);
            state.addGeckolibData(EQUIPMENT, rig.equipment);
            if (rig.layerClips != null) state.addGeckolibData(LAYERED, true);
            if (rig.bonePose != null) state.addGeckolibData(BONE_POSE, rig.bonePose);
            if (!rig.preview && (!definition.riderSeats().isEmpty() || !definition.reportBone().isEmpty()) && rig.mountId >= 0
                    && Minecraft.getInstance().level != null) {
                Entity mount = Minecraft.getInstance().level.getEntity(rig.mountId);
                if (mount != null && (mount.isVehicle() || !definition.reportBone().isEmpty())) {
                    state.addGeckolibData(SEATS, new SeatFrame(display, mount, delta));
                }
            }
        }

        @Override
        public void applyAnimationControllers(RenderPassInfo<GeoRenderState> pass, BoneSnapshots bones) {
            if (!pass.getOrDefaultGeckolibData(LAYERED, false)) {
                super.applyAnimationControllers(pass, bones);
            } else {
                ControllerState[] states = pass.getGeckolibData(DataTickets.ANIMATION_CONTROLLER_STATES);
                if (states != null) for (ControllerState state : states) RigAnimationLayers.apply(state, bones);
            }
            var pose = pass.getGeckolibData(BONE_POSE);
            if (pose == null || pose.keySet().size() > 64) return;
            for (String name : pose.keySet()) {
                if (name.length() > 64) continue;
                var bone = bones.get(name).orElse(null);
                var transform = pose.getCompound(name).orElse(null);
                if (bone == null || transform == null) continue;
                // Absolute rotations in the baked rig's coordinate system.
                transform.getFloat("x").filter(DisplayRigs::validAngle)
                        .ifPresent(value -> bone.setRotX(value - bone.getBone().baseRotX()));
                transform.getFloat("y").filter(DisplayRigs::validAngle)
                        .ifPresent(value -> bone.setRotY(value - bone.getBone().baseRotY()));
                transform.getFloat("z").filter(DisplayRigs::validAngle)
                        .ifPresent(value -> bone.setRotZ(value - bone.getBone().baseRotZ()));
                transform.getBoolean("visible").ifPresent(visible -> {
                    bone.skipRender(!visible);
                    bone.skipChildrenRender(!visible);
                });
            }
        }

        @Override
        public void submitRenderTasks(RenderPassInfo<GeoRenderState> pass,
                                      OrderedSubmitNodeCollector collector, RenderType renderType) {
            SeatFrame frame = pass.getGeckolibData(SEATS);
            if (frame != null) {
                // The pose already includes the interpolated item-display transform and rig
                // adjustments. Evaluate the same GeckoLib snapshots as the geometry submission.
                pass.renderPosed(() -> {
                    var visual = frame.display().renderState();
                    if (frame.mount().isVehicle() && visual != null
                            && visual.billboardConstraints() != BillboardConstraints.FIXED) {
                        sampleSeats(pass, frame, false);
                    }
                    if (!definition.reportBone().isEmpty()) {
                        var bone = pass.model().getBone(definition.reportBone()).orElse(null);
                        if (bone != null) {
                            var pose = pass.poseStack();
                            pose.pushPose();
                            try {
                                RenderUtil.transformToBone(pose, bone);
                                var point = pose.last().pose().transformPosition(new Vector3f());
                                Vec3 world = pass.cameraState().pos.add(point.x, point.y, point.z);
                                RigLocators.sample(frame.display(), frame.mount(), definition.reportBone(), frame.delta(), world);
                                PlayerActions.reportRigBone(frame.mount(), definition.reportBone(), world);
                            } finally {
                                pose.popPose();
                            }
                        }
                    }
                });
            }
            if (!Boolean.TRUE.equals(pass.getGeckolibData(HIDE_GEOMETRY))) {
                submitRig(pass, collector, definition.translucent()
                        ? RenderTypes.entityTranslucent(pass.getOrDefaultGeckolibData(TEXTURE, definition.texture()))
                        : renderType);
                var overlay = pass.getGeckolibData(OVERLAY);
                if (overlay != null) {
                    submitRig(pass, collector, RenderTypes.entityTranslucent(overlay));
                }
                int equipment = pass.getOrDefaultGeckolibData(EQUIPMENT, 0);
                var layers = definition.equipmentLayers();
                for (int i = 0; i < Math.min(layers.size(), 2); i++) {
                    if ((equipment & (1 << i)) != 0) {
                        submitRig(pass, collector, RenderTypes.entityCutout(layers.get(i)));
                    }
                }
            }
        }

        private void submitRig(RenderPassInfo<GeoRenderState> pass, OrderedSubmitNodeCollector collector,
                               RenderType type) {
            if (membrane == null || type == null || !membrane.matches(pass.model())) {
                super.submitRenderTasks(pass, collector, type);
            } else {
                membrane.submit(pass, collector, type);
            }
        }

        private void sampleSeats(RenderPassInfo<GeoRenderState> pass, SeatFrame frame, boolean fixed) {
            var seats = definition.riderSeats();
            var positions = new RiderSeats.Anchor[seats.size()];
            float yaw = RiderSeats.bodyYaw(frame.mount(), frame.delta());
            for (int i = 0; i < seats.size(); i++) {
                Seat seat = seats.get(i);
                var bone = pass.model().getBone(seat.bone()).orElse(null);
                if (bone == null) continue;
                var pose = pass.poseStack();
                pose.pushPose();
                try {
                    RenderUtil.transformToBone(pose, bone);
                    var matrix = pose.last().pose();
                    if (!matrix.isFinite() || Math.abs(matrix.determinant3x3()) < 1e-8f) continue;
                    var basis = new Matrix4f(matrix).normalize3x3();
                    var render = seat.riderTransform().orElse(null);
                    // Locator coordinates include model scale; the rider's visual pose keeps its own scale.
                    var locator = (render == null ? basis : matrix).transformPosition(
                            new Vector3f(seat.x() / 16f, seat.y() / 16f, seat.z() / 16f));
                    Vec3 origin = pass.cameraState().pos;
                    Vec3 logical = origin.add(locator.x, locator.y + seat.height(), locator.z);
                    Vec3 visual = logical;
                    Quaternionf rotation = null;
                    if (render != null) {
                        basis.translate(render.x(), render.y(), render.z())
                                .rotateY((float) Math.toRadians(yaw + render.yaw()));
                        visual = origin.add(basis.m30(), basis.m31(), basis.m32());
                        rotation = basis.getNormalizedRotation(new Quaternionf()).normalize();
                    }
                    var up = basis.transformDirection(new Vector3f(0, 1, 0)).normalize();
                    positions[i] = RiderSeats.anchor(frame.mount(), frame.delta(), logical, visual,
                            new Vec3(up.x, up.y, up.z), rotation, seat.maxAge());
                } finally {
                    pose.popPose();
                }
            }
            RiderSeats.sample(frame.display(), frame.mount(), frame.delta(), fixed, positions);
        }

        @Override
        public void adjustRenderPose(RenderPassInfo<GeoRenderState> pass) {
            if (Boolean.TRUE.equals(pass.getGeckolibData(PREVIEW))) return;
            var pose = pass.poseStack();
            pose.translate(0, definition.yOffset(), 0);
            if (definition.yawOffset() != 0) pose.rotate(Axis.YP.rotationDegrees(definition.yawOffset()));
            float scale = definition.scale();
            pose.scale(scale, scale, scale);
        }
    }
}
