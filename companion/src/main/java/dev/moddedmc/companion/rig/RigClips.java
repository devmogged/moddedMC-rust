package dev.moddedmc.companion.rig;

import com.geckolib.animation.RawAnimation;
import com.geckolib.animation.object.LoopType;
import com.google.gson.JsonElement;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;

final class RigClips {
    private RigClips() {}

    static Map<String, RawAnimation> compile(Set<String> names, JsonElement modes) {
        var clips = new HashMap<String, RawAnimation>();
        for (String name : names) {
            clips.put(name, RawAnimation.begin().thenPlay(name));
        }
        if (modes == null) return clips;
        if (!modes.isJsonObject()) {
            throw new IllegalArgumentException("clip_modes must be an object");
        }
        for (var entry : modes.getAsJsonObject().entrySet()) {
            String name = entry.getKey();
            JsonElement mode = entry.getValue();
            if (!names.contains(name)) {
                throw new IllegalArgumentException("Unknown rig clip " + name);
            }
            if (!mode.isJsonPrimitive() || !mode.getAsJsonPrimitive().isString()) {
                throw new IllegalArgumentException("Invalid playback mode for " + name);
            }
            RawAnimation raw = RawAnimation.begin();
            clips.put(name, switch (mode.getAsString()) {
                case "loop" -> raw.thenLoop(name);
                case "play_once" -> raw.then(name, LoopType.PLAY_ONCE);
                case "hold_on_last_frame" -> raw.thenPlayAndHold(name);
                default -> throw new IllegalArgumentException("Invalid playback mode for " + name);
            });
        }
        return clips;
    }
}
