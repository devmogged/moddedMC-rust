package dev.moddedmc.companion;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.animation.AnimationChannel;
import net.minecraft.client.animation.AnimationDefinition;
import net.minecraft.client.animation.Keyframe;
import net.minecraft.client.animation.KeyframeAnimation;
import net.minecraft.client.animation.KeyframeAnimations;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.util.Mth;

/** Vanilla animation channels baked onto the same parts as the mob's base and material passes. */
record MobClips(Map<String, KeyframeAnimation> poses, KeyframeAnimation walk, float stride, float intensity,
                ModelPart root, float rootScale, ModelPart head, float yawLimit, float minPitch, float maxPitch,
                float yawScale, float pitchScale) {
    static MobClips read(JsonObject data, Map<String, ModelPart> parts) {
        if (data == null) return null;
        var root = part(parts, data.get("root"));
        var lookup = root.createPartLookup();
        var clips = data.getAsJsonObject("clips");
        if (clips.isEmpty() || clips.size() > 128) throw new IllegalArgumentException("clip count");
        var poses = new HashMap<String, KeyframeAnimation>();
        int total = 0;
        for (var entry : clips.entrySet()) {
            String id = entry.getKey();
            if (!id.matches("[A-Za-z0-9_.-]{1,64}")) throw new IllegalArgumentException("clip name");
            var clip = entry.getValue().getAsJsonObject();
            float length = bounded(clip.get("length"), 0, 600);
            boolean looping = clip.get("loop").getAsBoolean();
            if (looping && length == 0) throw new IllegalArgumentException("zero length loop");
            var channels = clip.getAsJsonArray("channels");
            if (channels.isEmpty() || channels.size() > 512) throw new IllegalArgumentException("channel count");
            Map<String, List<AnimationChannel>> bones = new HashMap<>();
            for (var element : channels) {
                var channel = element.getAsJsonObject();
                String bone = channel.get("bone").getAsString();
                if (part(parts, channel.get("bone")) != lookup.apply(bone))
                    throw new IllegalArgumentException("bone outside animation root");
                var frames = channel.getAsJsonArray("frames");
                if (frames.isEmpty() || frames.size() > 1024 || (total += frames.size()) > 32768)
                    throw new IllegalArgumentException("animation frames");
                var target = channel.get("target").getAsString();
                bones.computeIfAbsent(bone, unused -> new ArrayList<>()).add(channel(target, frames));
            }
            poses.put(id, new AnimationDefinition(length, looping, bones).bake(root));
        }
        ModelPart head = null;
        float rootScale = data.has("root_scale") ? bounded(data.get("root_scale"), 0.01f, 16) : 0;
        float yaw = 0, minPitch = 0, maxPitch = 0, yawScale = 1, pitchScale = 1;
        if (data.has("look")) {
            var look = data.getAsJsonObject("look");
            head = part(parts, look.get("bone"));
            yaw = bounded(look.get("yaw"), 0, 360);
            maxPitch = bounded(look.get("pitch"), -360, 360);
            minPitch = look.has("pitch_min") ? bounded(look.get("pitch_min"), -360, 360) : -maxPitch;
            if (look.has("yaw_scale")) yawScale = bounded(look.get("yaw_scale"), -4, 4);
            if (look.has("pitch_scale")) pitchScale = bounded(look.get("pitch_scale"), -4, 4);
        }
        KeyframeAnimation walk = null;
        float stride = 0, intensity = 0;
        if (data.has("walk")) {
            var movement = data.getAsJsonObject("walk");
            walk = poses.get(movement.get("clip").getAsString());
            if (walk == null) throw new IllegalArgumentException("unknown walk clip");
            stride = bounded(movement.get("stride"), 0, 16);
            intensity = bounded(movement.get("intensity"), 0, 16);
        }
        return new MobClips(Map.copyOf(poses), walk, stride, intensity, root, rootScale, head, yaw,
                minPitch, maxPitch, yawScale, pitchScale);
    }

    private static ModelPart part(Map<String, ModelPart> parts, JsonElement name) {
        var result = parts.get(name.getAsString());
        if (result == null) throw new IllegalArgumentException("unknown animation part");
        return result;
    }

    private static float bounded(JsonElement value, float min, float max) {
        float number = value.getAsFloat();
        if (!Float.isFinite(number) || number < min || number > max)
            throw new IllegalArgumentException("animation value");
        return number;
    }

    private static AnimationChannel channel(String kind, JsonArray frames) {
        var target = switch (kind) {
            case "POSITION" -> AnimationChannel.Targets.POSITION;
            case "ROTATION" -> AnimationChannel.Targets.ROTATION;
            case "SCALE" -> AnimationChannel.Targets.SCALE;
            default -> throw new IllegalArgumentException("animation target");
        };
        var result = new Keyframe[frames.size()];
        for (int i = 0; i < frames.size(); i++) {
            var values = frames.get(i).getAsJsonArray();
            if (values.size() != 5) throw new IllegalArgumentException("keyframe tuple");
            // Vanilla permits coincident keys and control points past the loop boundary.
            float time = bounded(values.get(0), 0, 600);
            if (i > 0 && time < result[i - 1].timestamp())
                throw new IllegalArgumentException("unordered animation channel");
            float x = bounded(values.get(1), -65536, 65536);
            float y = bounded(values.get(2), -65536, 65536);
            float z = bounded(values.get(3), -65536, 65536);
            var vector = switch (kind) {
                case "POSITION" -> KeyframeAnimations.posVec(x, y, z);
                case "ROTATION" -> KeyframeAnimations.degreeVec(x, y, z);
                default -> KeyframeAnimations.scaleVec(x, y, z);
            };
            var interpolation = switch (values.get(4).getAsString()) {
                case "LINEAR" -> AnimationChannel.Interpolations.LINEAR;
                case "CATMULLROM" -> AnimationChannel.Interpolations.CATMULLROM;
                default -> throw new IllegalArgumentException("keyframe interpolation");
            };
            result[i] = new Keyframe(time, vector, interpolation);
        }
        return new AnimationChannel(target, result);
    }

    void apply(MobModels.Frame frame) {
        if (head != null) {
            if (yawLimit > 0) head.yRot = Math.clamp(frame.headYaw(), -yawLimit, yawLimit) * Mth.DEG_TO_RAD * yawScale;
            if (minPitch != 0 || maxPitch != 0) {
                // A release can pass reversed endpoints to the original Mth.clamp.
                float pitch = frame.headPitch() < minPitch ? minPitch : Math.min(frame.headPitch(), maxPitch);
                head.xRot = pitch * Mth.DEG_TO_RAD * pitchScale;
            }
        }
        String pose = frame.pose().isEmpty() ? "idle" : frame.pose();
        if (walk != null && pose.equals("idle")) walk.applyWalk(frame.walk(), frame.speed(), stride, intensity);
        var clip = poses.get(pose);
        if (clip != null) clip.apply((long) (frame.age() * 50), 1);
        if (rootScale != 0) root.xScale = root.yScale = root.zScale = rootScale;
    }
}
