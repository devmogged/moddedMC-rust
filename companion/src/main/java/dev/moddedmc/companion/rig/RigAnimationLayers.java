package dev.moddedmc.companion.rig;

import com.geckolib.animation.AnimationProcessor;
import com.geckolib.animation.state.AnimationPoint;
import com.geckolib.animation.state.AnimationPoint.Axis;
import com.geckolib.animation.state.AnimationPoint.Transform;
import com.geckolib.animation.state.BoneSnapshot;
import com.geckolib.animation.state.ControllerState;
import com.geckolib.renderer.base.BoneSnapshots;

final class RigAnimationLayers {
    private RigAnimationLayers() {}

    static void apply(ControllerState state, BoneSnapshots snapshots) {
        var tracks = state.animationPoint().animation().boneAnimations();
        for (int i = 0; i < tracks.length; i++) {
            var track = tracks[i];
            BoneSnapshot bone = snapshots.get(track.boneName()).orElse(null);
            if (bone == null) continue;
            // GeckoLib 4 overrides only the transforms keyed by this controller.
            if (track.rotationKeyFrames().xKeyframes().length != 0) {
                bone.setRotation(sample(bone, state, i, Transform.ROTATION, Axis.X),
                        sample(bone, state, i, Transform.ROTATION, Axis.Y),
                        sample(bone, state, i, Transform.ROTATION, Axis.Z));
            }
            if (track.positionKeyFrames().xKeyframes().length != 0) {
                bone.setTranslation(sample(bone, state, i, Transform.TRANSLATION, Axis.X),
                        sample(bone, state, i, Transform.TRANSLATION, Axis.Y),
                        sample(bone, state, i, Transform.TRANSLATION, Axis.Z));
            }
            if (track.scaleKeyFrames().xKeyframes().length != 0) {
                bone.setScale(sample(bone, state, i, Transform.SCALE, Axis.X),
                        sample(bone, state, i, Transform.SCALE, Axis.Y),
                        sample(bone, state, i, Transform.SCALE, Axis.Z));
            }
        }
    }

    private static float sample(BoneSnapshot bone, ControllerState state, int index, Transform transform, Axis axis) {
        AnimationPoint point = state.animationPoint();
        return AnimationProcessor.findAnimationPointValue(bone, state, point, state.prevAnimationPoint(),
                index, transform, axis, state.easingOverride());
    }
}
