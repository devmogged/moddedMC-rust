package dev.moddedmc.companion.rig;

import com.geckolib.animation.object.LoopType;
import com.geckolib.animation.state.AnimationPoint;
import com.geckolib.animation.state.BoneSnapshot;
import com.geckolib.animation.state.ControllerState;
import com.geckolib.cache.animation.Animation;
import com.geckolib.cache.animation.BoneAnimation;
import com.geckolib.cache.animation.Keyframe;
import com.geckolib.cache.animation.KeyframeStack;
import com.geckolib.cache.model.GeoBone;
import com.geckolib.cache.model.GeoLocator;
import com.geckolib.cache.model.cuboid.CuboidGeoBone;
import com.geckolib.cache.model.cuboid.GeoCube;
import com.geckolib.loading.math.value.Constant;
import com.geckolib.renderer.base.BoneSnapshots;
import com.google.gson.JsonParser;
import com.mojang.serialization.JsonOps;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import net.minecraft.nbt.CompoundTag;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class RigAnimationLayersTest {
    @org.junit.jupiter.api.Test
    void textureCycleUsesTwoTickFramesAndKeepsLegacyTexture() {
        var playback = new DisplayRigs.Playback(0, java.util.List.of(), true,
                java.util.List.of("frame0", "frame1"), 2);
        org.junit.jupiter.api.Assertions.assertEquals("frame0", playback.textureFrame(1.99));
        org.junit.jupiter.api.Assertions.assertEquals("frame1", playback.textureFrame(2));
        org.junit.jupiter.api.Assertions.assertEquals("frame0", playback.textureFrame(4));
        org.junit.jupiter.api.Assertions.assertEquals("", new DisplayRigs.Playback(0,
                java.util.List.of()).textureFrame(20));
    }

    @Test
    void chargedFlashUsesReleasedEnvelopeAndPause() {
        var playback = DisplayRigs.Playback.CODEC.codec().parse(JsonOps.INSTANCE, JsonParser.parseString("""
                {"billboard_flash":{"texture":"star","half_size":7.5,"lifetime":4,"delay":1,
                "alpha":0.85,"turns":0.3,"red":0.5764706,"green":0.43137255,"blue":1}}
                """)).getOrThrow();
        var style = playback.billboardFlash().orElseThrow();
        long seed = 17;
        float phase = net.minecraft.util.RandomSource.create(seed).nextFloat() * 5;
        float middle = 7 - phase;
        var sample = BillboardFlash.sample(style, middle, seed);
        assertNotNull(sample);
        assertEquals(3.75f, sample.halfSize(), 0.0001f);
        assertEquals(.425f, sample.alpha(), 0.0001f);
        assertEquals(sample, BillboardFlash.sample(style, middle, seed));
        assertNull(BillboardFlash.sample(style, 9.5f - phase, seed));
        assertTrue(new DisplayRigs.Playback(3, List.of()).billboardFlash().isEmpty());
    }
    @Test
    void legacyAndNamedControllerDescriptorsDecode() {
        var codec = DisplayRigs.Playback.CODEC.codec();
        var legacy = codec.parse(JsonOps.INSTANCE, JsonParser.parseString("{\"transition_ticks\":2}")).getOrThrow();
        assertEquals(2, legacy.transitionTicks());
        assertTrue(legacy.controllers().isEmpty());

        var layered = codec.parse(JsonOps.INSTANCE, JsonParser.parseString("""
                {"controllers":[{"name":"movement"},{"name":"attack","transition_ticks":1}]}
                """)).getOrThrow();
        assertEquals(List.of(new DisplayRigs.Layer("movement", 3), new DisplayRigs.Layer("attack", 1)),
                layered.controllers());
        assertTrue(codec.parse(JsonOps.INSTANCE, JsonParser.parseString("""
                {"controllers":[{"name":"attack"},{"name":"attack"}]}
                """)).error().isPresent());
    }

    @Test
    void namedControllersRequireBothDescriptorAndCompoundOptIn() {
        var legacy = new DisplayRigs.Playback(3, List.of());
        var layered = new DisplayRigs.Playback(3, List.of(new DisplayRigs.Layer("movement", 2)));
        var tag = new CompoundTag();
        tag.putString("moddedmc:rig_clip", "idle");
        assertNull(legacy.layerClips(tag));
        assertNull(layered.layerClips(tag));

        tag.putString("moddedmc:rig_clips", "wrong NBT type");
        assertNull(layered.layerClips(tag));

        var clips = new CompoundTag();
        tag.put("moddedmc:rig_clips", clips);
        assertEquals(clips, layered.layerClips(tag));
        assertNull(legacy.layerClips(tag));
    }

    @Test
    void clipSlotsResolveIndependentlyAndStopWhenRemoved() {
        var movement = new DisplayRigs.Layer("movement", 3);
        var attack = new DisplayRigs.Layer("attack", 1);
        var available = Map.of("dodge", 1, "bite", 2);
        var clips = new CompoundTag();
        clips.putString("movement", "dodge");
        clips.putString("attack", "bite");
        assertEquals(1, DisplayRigs.selectLayer(clips, movement, available));
        assertEquals(2, DisplayRigs.selectLayer(clips, attack, available));

        clips.remove("attack");
        assertEquals(1, DisplayRigs.selectLayer(clips, movement, available));
        assertNull(DisplayRigs.selectLayer(clips, attack, available));
        clips.putString("attack", "unavailable");
        assertNull(DisplayRigs.selectLayer(clips, attack, available));
        assertNull(DisplayRigs.selectLayer(null, movement, available));
    }

    @Test
    void laterControllerReplacesOnlyItsKeyedTransforms() {
        BoneSnapshot body = bone("body");
        BoneSnapshot tail = bone("tail");
        Map<String, BoneSnapshot> byName = Map.of("body", body, "tail", tail);
        BoneSnapshots bones = name -> Optional.ofNullable(byName.get(name));
        RigAnimationLayers.apply(state(
                new BoneAnimation("body", keys(0.25), keys(3), keys(2)),
                new BoneAnimation("tail", keys(0.5), KeyframeStack.EMPTY, KeyframeStack.EMPTY)
        ), bones);
        RigAnimationLayers.apply(state(
                new BoneAnimation("body", keys(0.75), KeyframeStack.EMPTY, KeyframeStack.EMPTY)
        ), bones);
        assertEquals(0.75f, body.getRotX());
        assertEquals(3f, body.getTranslateX());
        assertEquals(2f, body.getScaleX());
        assertEquals(0.5f, tail.getRotX());
    }

    private static BoneSnapshot bone(String name) {
        return BoneSnapshot.create(new CuboidGeoBone(null, name, new GeoBone[0], new GeoCube[0],
                new GeoLocator[0], 0, 0, 0, 0, 0, 0));
    }

    private static KeyframeStack keys(double value) {
        var constant = new Constant(value);
        var frame = List.of(new Keyframe(0, 1, constant, constant));
        return new KeyframeStack(frame, frame, frame);
    }

    private static ControllerState state(BoneAnimation... tracks) {
        var animation = Animation.create("test", 1, LoopType.PLAY_ONCE, tracks, Animation.KeyframeMarkers.EMPTY);
        var point = AnimationPoint.createFor(animation, null, LoopType.PLAY_ONCE, 0.5);
        return new ControllerState(point, null, -1, 0, false, null, null, null);
    }
}
