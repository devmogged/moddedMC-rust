package dev.moddedmc.companion.rig;

import com.geckolib.animatable.GeoAnimatable;
import com.geckolib.animatable.instance.AnimatableInstanceCache;
import com.geckolib.animatable.manager.AnimatableManager;
import com.geckolib.animation.AnimationController;
import com.geckolib.animation.RawAnimation;
import com.geckolib.animation.object.LoopType;
import com.geckolib.animation.object.PlayState;
import com.geckolib.cache.animation.Animation;
import com.geckolib.cache.animation.BoneAnimation;
import com.geckolib.model.GeoModel;
import com.geckolib.renderer.base.GeoRenderState;
import com.google.gson.JsonParser;
import java.util.Set;
import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class RigClipsTest {
    private static RawAnimation clip(String mode) {
        return RigClips.compile(Set.of("action"), mode == null ? null :
                JsonParser.parseString("{\"action\":\"" + mode + "\"}")).get("action");
    }

    @Test
    void modesAreScopedToTheDescriptorAndAbsentModesInherit() {
        var clips = RigClips.compile(Set.of("action", "idle"),
                JsonParser.parseString("{\"action\":\"play_once\"}"));
        assertSame(LoopType.PLAY_ONCE, clips.get("action").getAnimationStages().getFirst().loopType());
        assertSame(LoopType.DEFAULT, clips.get("idle").getAnimationStages().getFirst().loopType());
        assertSame(LoopType.DEFAULT, clip(null).getAnimationStages().getFirst().loopType());
        assertSame(LoopType.LOOP, clip("loop").getAnimationStages().getFirst().loopType());
        assertSame(LoopType.HOLD_ON_LAST_FRAME,
                clip("hold_on_last_frame").getAnimationStages().getFirst().loopType());
    }

    @Test
    void invalidDescriptorsFailClosed() {
        for (String invalid : new String[]{"null", "[]", "{\"missing\":\"loop\"}",
                "{\"action\":false}", "{\"action\":\"unknown\"}", "{\"action\":null}"}) {
            assertThrows(IllegalArgumentException.class, () ->
                    RigClips.compile(Set.of("action"), JsonParser.parseString(invalid)), invalid);
        }
    }

    // Synthetic baked animation, no release art or Minecraft renderer required.
    private static final class Actor extends GeoModel<Actor> implements GeoAnimatable {
        final Animation animation;
        RawAnimation selected;

        Actor(LoopType authored, String override) {
            animation = new Animation("action", 0.25, authored, new BoneAnimation[0],
                    Set.of(), Animation.KeyframeMarkers.EMPTY);
            selected = clip(override);
        }

        @Override public void registerControllers(AnimatableManager.ControllerRegistrar registrar) {}
        @Override public AnimatableInstanceCache getAnimatableInstanceCache() {
            throw new AssertionError("Unexpected instance cache access");
        }
        @Override public Identifier getModelResource(GeoRenderState state) {
            throw new AssertionError("Unexpected model access");
        }
        @Override public Identifier getTextureResource(GeoRenderState state) {
            throw new AssertionError("Unexpected texture access");
        }
        @Override public Identifier getAnimationResource(Actor actor) {
            throw new AssertionError("Unexpected file access");
        }
        @Override public Animation getBakedAnimation(Actor actor, String name) {
            assertEquals("action", name);
            return animation;
        }
    }

    private record Frame(double age) implements GeoRenderState {
        @Override public double getAnimatableAge() { return age; }
        @Override public float getPartialTick() { return 0; }
    }

    private static final class Clock extends AnimationController<Actor> {
        final Actor actor;
        final AnimatableManager<Actor> manager;

        Clock(LoopType authored, String override) {
            super("test", 0, test -> {
                var selected = test.animatable().selected;
                return selected == null ? PlayState.STOP : test.setAndContinue(selected);
            });
            actor = new Actor(authored, override);
            manager = new AnimatableManager<>(actor);
        }

        void at(int tick) {
            checkControllerState(actor, new Frame(tick), manager, actor);
        }
    }

    @Test
    void onceOverridesLoopAndHoldWithoutRetriggeringEveryFrame() {
        for (LoopType authored : new LoopType[]{LoopType.LOOP, LoopType.HOLD_ON_LAST_FRAME}) {
            var clock = new Clock(authored, "play_once");
            clock.at(0);
            clock.at(2);
            assertEquals(0.1, clock.getCurrentAnimationTime(), 1e-6);
            clock.at(6);
            clock.at(8);
            assertTrue(clock.getCurrentTimelineTime() < 0, "one-shot restarted");
            var same = clock.actor.selected;
            clock.actor.selected = null;
            clock.at(9);
            assertSame(PlayState.STOP, clock.getPlayState());
            clock.actor.selected = same;
            clock.at(10);
            assertEquals(0, clock.getCurrentTimelineTime(), 1e-6);
            clock.at(12);
            assertEquals(0.1, clock.getCurrentAnimationTime(), 1e-6);
        }
    }

    @Test
    void holdAndLoopReachDifferentPosesAndDefaultRetainsTheAuthoredHold() {
        var hold = new Clock(LoopType.PLAY_ONCE, "hold_on_last_frame");
        var inherited = new Clock(LoopType.HOLD_ON_LAST_FRAME, null);
        var loop = new Clock(LoopType.PLAY_ONCE, "loop");
        for (var clock : new Clock[]{hold, inherited, loop}) {
            clock.at(0);
            clock.at(5);
            clock.at(7);
        }
        assertEquals(0.25, hold.getCurrentTimelineTime(), 1e-6);
        assertEquals(0.25, inherited.getCurrentTimelineTime(), 1e-6);
        assertEquals(0.1, loop.getCurrentAnimationTime(), 1e-6);
        hold.actor.selected = null;
        hold.at(8);
        assertSame(PlayState.STOP, hold.getPlayState());
        hold.actor.selected = clip("hold_on_last_frame");
        hold.at(9);
        assertEquals(0, hold.getCurrentAnimationTime(), 1e-6);
    }
}
