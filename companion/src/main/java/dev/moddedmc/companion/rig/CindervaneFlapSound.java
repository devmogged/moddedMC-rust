package dev.moddedmc.companion.rig;

final class CindervaneFlapSound {
    private CindervaneFlapSound() {}

    static String key(String key, boolean baby) {
        if (key.startsWith("cindervane_flap")) {
            return baby && !key.equals("cindervane_flap") ? null : "cindervane_flap";
        }
        return key.startsWith("flap") ? "cindervane_flap" : key;
    }

    static float volume(boolean baby) {
        return baby ? 0.6f : 1.1f;
    }

    static float pitch(float roll) {
        return 0.98f + (roll - 0.5f) * 0.1f;
    }
}
