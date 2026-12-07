package dev.moddedmc.testkit;

import net.minecraft.util.FormattedCharSequence;

/** Observes actual world text submissions in a completed frame, never HUD text. */
public final class WorldTextProbe {
    private static String watched;
    private static boolean submitted;
    private static boolean visible;
    private static int stableFrames;

    private WorldTextProbe() {}

    static void start(String text) {
        watched = text;
        submitted = false;
        stableFrames = 0;
    }

    static void stop() { watched = null; }

    public static void submitted(FormattedCharSequence text) {
        if (watched == null || submitted) return;
        var value = new StringBuilder();
        text.accept((index, style, codePoint) -> {
            value.appendCodePoint(codePoint);
            return true;
        });
        submitted = watched.contentEquals(value);
    }

    public static void frameCompleted(boolean renderLevel) {
        if (watched == null) return;
        stableFrames = !renderLevel ? 0 : visible == submitted ? stableFrames + 1 : 1;
        visible = submitted;
        submitted = false;
    }

    static Boolean sample() { return stableFrames >= 2 ? visible : null; }
}
