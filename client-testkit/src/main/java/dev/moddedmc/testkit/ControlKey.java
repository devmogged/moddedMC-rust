package dev.moddedmc.testkit;

/** Control state injected only into the isolated client game test input. */
public final class ControlKey {
    private static boolean down;

    private ControlKey() {}

    public static void set(boolean value) { down = value; }

    public static void clear() { down = false; }

    public static boolean down() { return down; }
}
