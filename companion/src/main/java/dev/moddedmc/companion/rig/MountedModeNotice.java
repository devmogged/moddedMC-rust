package dev.moddedmc.companion.rig;

/** Presentation only: the native mount owns the mode. An unchanged or initial sample is not a notification. */
final class MountedModeNotice {
    record Frame(int x, int y, int width, int background, int border, int text) {}
    private Byte last;
    private long shown = -1;
    private boolean secondary;
    void sample(Byte value, long now) {
        if (value == null || value != 0 && value != 1) {
            last = null;
            shown = -1;
            return;
        }
        if (last != null && !last.equals(value)) {
            secondary = value == 1;
            shown = now;
        }
        last = value;
    }
    boolean secondary() { return secondary; }
    boolean showing(long now) {
        return shown >= 0 && now >= shown && now-shown < 3450;
    }
    Frame frame(long now, int guiWidth, int guiHeight, int textWidth) {
        long elapsed = now - shown;
        if (!showing(now)) return null;
        float ease;
        if (elapsed < 200) {
            float u = 1 - elapsed / 200f;
            ease = 1 - u*u*u;
        } else if (elapsed < 3200) {
            ease = 1;
        } else {
            float u = (3450 - elapsed) / 250f;
            ease = u*u*u;
        }
        int width = textWidth + 12;
        int x = guiWidth-width-10 + (int)((1-ease)*(width+20));
        int full = Math.round(255 * ease) << 24;
        return new Frame(x, guiHeight/2-40, width, Math.round(144*ease)<<24,
                full|0x555555, full|0xffffff);
    }
}
