package dev.moddedmc.companion;

import com.geckolib.animatable.GeoAnimatable;
import com.geckolib.animatable.instance.AnimatableInstanceCache;
import com.geckolib.animatable.manager.AnimatableManager;
import com.geckolib.animation.AnimationController;
import com.geckolib.animation.RawAnimation;
import com.geckolib.animation.object.PlayState;
import com.geckolib.cache.GeckoLibResources;
import com.geckolib.constant.DataTickets;
import com.geckolib.constant.dataticket.DataTicket;
import com.geckolib.model.GeoModel;
import com.geckolib.renderer.GeoArmorRenderer.ArmorSegment;
import com.geckolib.renderer.GeoObjectRenderer;
import com.geckolib.renderer.base.BoneSnapshots;
import com.geckolib.renderer.base.GeoRenderState;
import com.geckolib.renderer.base.RenderPassInfo;
import com.geckolib.util.GeckoLibUtil;
import com.mojang.blaze3d.vertex.PoseStack;
import net.minecraft.client.Minecraft;
import net.minecraft.client.model.HumanoidModel;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.state.HumanoidRenderState;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.rendertype.RenderTypes;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemStack;
import org.joml.Vector3f;

import java.lang.ref.WeakReference;
import java.util.*;

/** Render pack-owned armor on the normal humanoid armor layer without registering client items. */
public final class ArmorRigs {
    private static final DataTicket<Frame> FRAME = DataTicket.create("moddedmc_armor_frame", Frame.class);
    private static final Map<ArmorCatalog.Definition, Renderer> renderers = new HashMap<>();
    private static final Map<LivingEntity, Map<ArmorCatalog.Definition, Instance>> instances = new WeakHashMap<>();
    private static Object bakedModels;
    private static Object bakedAnimations;

    private ArmorRigs() {}

    private record Part(float x, float y, float z, float rx, float ry, float rz) {}
    private record Frame(EquipmentSlot slot, Map<ArmorSegment, Part> parts, double tick,
                         boolean flying, float dive, boolean glint, Identifier texture) {}

    public static boolean render(ArmorCatalog.Definition def, LivingEntity wearer, HumanoidRenderState state,
                                 HumanoidModel<HumanoidRenderState> model, EquipmentSlot slot, ItemStack stack,
                                 PoseStack pose, SubmitNodeCollector collector, int light) {
        var models = GeckoLibResources.getBakedModels();
        var animations = GeckoLibResources.getBakedAnimations();
        if (models != bakedModels || animations != bakedAnimations) {
            bakedModels = models;
            bakedAnimations = animations;
            renderers.clear();
            instances.clear();
        }
        if (!models.cache().containsKey(def.geometry())) return false;
        if (def.glide() != null && !animations.cache().containsKey(def.animations())) return false;
        var renderer = renderers.computeIfAbsent(def, Renderer::new);
        Instance instance;
        if (wearer == null) {
            instance = new Instance(null, def);
        } else {
            var sets = instances.computeIfAbsent(wearer, ignored -> new HashMap<>());
            instance = sets.get(def);
            if (instance == null || instance.owner.get() != wearer) {
                instance = new Instance(wearer, def);
                sets.put(def, instance);
            }
        }

        model.setupAnim(state);
        var parts = new EnumMap<ArmorSegment, Part>(ArmorSegment.class);
        for (var segment : ArmorSegment.values()) {
            if (segment.equipmentSlot != slot) continue;
            var part = segment.modelPartGetter.apply(model);
            var translation = segment.modelPartMatcher.apply(new Vector3f(part.x, part.y, part.z));
            parts.put(segment, new Part(translation.x, translation.y, translation.z, -part.xRot, -part.yRot, part.zRot));
        }
        boolean flying = wearer != null && wearer.isFallFlying() && def.fullSet(wearer);
        float dive = instance.update(wearer, flying, state.ageInTicks % 1);
        var frame = new Frame(slot, Map.copyOf(parts), state.ageInTicks, flying, dive, stack.hasFoil(), def.texture(slot));
        var renderState = renderer.createRenderState(instance, frame);
        renderState.addGeckolibData(DataTickets.PACKED_LIGHT, light);
        renderer.fillRenderState(instance, frame, renderState, state.ageInTicks % 1);
        renderer.performRenderPass(renderState, pose, collector,
                Minecraft.getInstance().gameRenderer.gameRenderState().levelRenderState.cameraRenderState);
        return true;
    }

    private static final class Instance implements GeoAnimatable {
        final WeakReference<LivingEntity> owner;
        final ArmorCatalog.Definition def;
        final AnimatableInstanceCache cache = GeckoLibUtil.createInstanceCache(this, false);
        long lastFlap;
        int lastTick = -1;
        float dive, previousDive;

        Instance(LivingEntity wearer, ArmorCatalog.Definition def) {
            this.owner = new WeakReference<>(wearer);
            this.def = def;
        }

        float update(LivingEntity wearer, boolean flying, float partial) {
            if (wearer == null) return 0;
            long flap = ArmorCatalog.flap(wearer);
            if (flap != 0 && flap != lastFlap && flying) {
                lastFlap = flap;
                if (def.flap() != null) cache.getManagerForId(0).tryTriggerAnimation("flight", "flap");
            }
            int tick = wearer.tickCount;
            if (!flying) {
                dive = previousDive = 0;
            }
            else if (tick != lastTick) {
                var velocity = wearer.getDeltaMovement();
                double length = velocity.length();
                float target = length < 1e-5 ? 0 : (float) Math.min(1,
                        Math.pow(Math.max(0, -velocity.y / length) / Math.sin(Math.PI / 3), 1.5));
                if (lastTick > tick) dive = previousDive = 0;
                int steps = lastTick < 0 ? 1 : Math.clamp(tick - lastTick, 1, 5);
                for (int i = 0; i < steps; i++) {
                    previousDive = dive;
                    dive += (target - dive) * .5f;
                }
            }
            lastTick = tick;
            return previousDive + (dive - previousDive) * partial;
        }

        @Override
        public void registerControllers(AnimatableManager.ControllerRegistrar registrar) {
            if (def.glide() == null) return;
            var glide = RawAnimation.begin().thenLoop(def.glide());
            var controller = new AnimationController<Instance>("flight", 3, test ->
                    test.getData(FRAME).flying() ? test.setAndContinue(glide) : PlayState.STOP);
            if (def.flap() != null) controller.triggerableAnim("flap", RawAnimation.begin().thenPlay(def.flap()));
            registrar.add(controller);
        }

        @Override
        public AnimatableInstanceCache getAnimatableInstanceCache() { return cache; }
    }

    private static String bone(ArmorCatalog.Definition def, ArmorSegment segment) {
        return switch (segment) {
            case HEAD -> def.headBone();
            case CHEST -> "armorBody";
            case LEFT_ARM -> "armorLeftArm";
            case RIGHT_ARM -> "armorRightArm";
            case LEFT_LEG -> "armorLeftLeg";
            case RIGHT_LEG -> "armorRightLeg";
            case LEFT_FOOT -> "armorLeftBoot";
            case RIGHT_FOOT -> "armorRightBoot";
        };
    }

    private static final class Renderer extends GeoObjectRenderer<Instance, Frame, GeoRenderState> {
        final ArmorCatalog.Definition def;
        Renderer(ArmorCatalog.Definition def) {
            super(new GeoModel<>() {
                @Override public Identifier getModelResource(GeoRenderState state) { return def.geometry(); }
                @Override public Identifier getTextureResource(GeoRenderState state) { return state.getGeckolibData(FRAME).texture(); }
                @Override public Identifier getAnimationResource(Instance instance) { return def.animations(); }
            });
            this.def = def;
        }

        @Override public long getInstanceId(Instance instance, Frame frame) { return 0; }

        @Override public void addRenderData(Instance instance, Frame frame, GeoRenderState state, float delta) {
            state.addGeckolibData(FRAME, frame);
            state.addGeckolibData(DataTickets.TICK, frame.tick());
        }

        @Override public void adjustRenderPose(RenderPassInfo<GeoRenderState> pass) {
            pass.poseStack().translate(0, 1.5f, 0);
            pass.poseStack().scale(-1, -1, 1);
        }

        @Override public void adjustModelBonesForRender(RenderPassInfo<GeoRenderState> pass, BoneSnapshots bones) {
            var frame = pass.getGeckolibData(FRAME);
            for (var segment : ArmorSegment.values()) {
                bones.ifPresent(bone(def, segment), snapshot -> {
                    var part = frame.parts().get(segment);
                    if (part == null) {
                        snapshot.skipRender(true).skipChildrenRender(true);
                    } else {
                        snapshot.setTranslation(part.x(), part.y(), part.z());
                        snapshot.setRotation(part.rx(), part.ry(), part.rz());
                    }
                });
            }
            if (frame.dive() != 0) def.dive().forEach((name, angles) -> bones.ifPresent(name, snapshot -> {
                float radians = (float) Math.toRadians(frame.dive());
                snapshot.setRotation(snapshot.getRotX() - angles.get(0) * radians,
                        snapshot.getRotY() - angles.get(1) * radians,
                        snapshot.getRotZ() + angles.get(2) * radians);
            }));
        }

        @Override public RenderType getRenderType(GeoRenderState state, Identifier texture) {
            return state.getGeckolibData(FRAME).glint() ? RenderTypes.armorCutoutNoCullGlint(texture) : RenderTypes.armorCutoutNoCull(texture);
        }

        @Override public void submitRenderTasks(RenderPassInfo<GeoRenderState> pass, OrderedSubmitNodeCollector collector, RenderType type) {
            super.submitRenderTasks(pass, collector, type);
            if (def.glow() != null) super.submitRenderTasks(pass, collector, RenderTypes.entityTranslucentEmissive(def.glow()));
        }
    }
}
