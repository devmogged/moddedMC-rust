package dev.moddedmc.companion.rig;

final class RigSoundKey {
    private RigSoundKey() {}

    /** GeckoLib supplies the effect from the keyframe reached on its controller clock. */
    static String resolve(String namespace, String animationPath, String key) {
        if (key == null || key.isBlank()) return null;
        if (key.indexOf(':') >= 0) return key;
        if (namespace.equals("saintsdragons")) {
            // The released dragon profiles consume their action/vocal keys without
            // playing them locally; entity abilities and vocals own those sounds.
            // Ivy's HumanSoundHandler, however, plays her animation cues locally.
            if (animationPath.contains("ivy_oleander")) {
                if (!key.startsWith("ivy_") || key.equals("ivy_sword_jab_swing")) return null;
            } else {
                if (animationPath.contains("cindervane")) {
                    key = CindervaneFlapSound.key(key, animationPath.contains("baby_cindervane"));
                    if (key == null) return null;
                }
                if (!key.endsWith("_step") && !key.endsWith("_flap")) return null;
                if (key.equals("volitans_step") || key.equals("ignivorus_step")) return null;
            }
        }
        return namespace + ":" + key;
    }
}
