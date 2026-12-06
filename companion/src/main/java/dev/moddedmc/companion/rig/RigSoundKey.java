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
            }
        }
        return namespace + ":" + key;
    }

    static int ivyCooldown(String path) {
        return switch (path) {
            case "ivy_left_jab", "ivy_sword_quick_stab" -> 3;
            case "ivy_right_hook", "ivy_sword_swing" -> 4;
            case "ivy_drink", "ivy_eat" -> 8;
            case "ivy_about_to_die", "ivy_actually_die", "ivy_die", "ivy_embarrassed",
                    "ivy_hmm_gardener", "ivy_hmm_trader", "ivy_reaction_to_egg", "ivy_sigh",
                    "ivy_trade_start", "ivy_trade_stop" -> 20;
            default -> 5;
        };
    }
}
