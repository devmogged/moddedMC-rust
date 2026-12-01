package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import net.minecraft.client.Minecraft;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.ChestMenu;

/** Read-only metadata for a single open menu; never changes vanilla ItemStacks. */
public final class WideMenuCounts {
    private static AbstractContainerMenu owner;
    private static long[] counts;

    record Packet(int syncId, long[] counts) {}

    static Packet decode(byte[] bytes) {
        if (bytes.length < 4 || bytes[0] != 1 || bytes[1] != 32) return null;
        int slots = Byte.toUnsignedInt(bytes[3]);
        if (slots < 9 || slots > 54 || slots % 9 != 0 || bytes.length != 4 + slots * 4) return null;
        var data = ByteBuffer.wrap(bytes, 4, slots * 4);
        long[] counts = new long[slots];
        for (int i = 0; i < slots; i++) counts[i] = Integer.toUnsignedLong(data.getInt());
        return new Packet(Byte.toUnsignedInt(bytes[2]), counts);
    }

    static void receive(Minecraft client, byte[] bytes) {
        var packet = decode(bytes);
        if (packet == null || client.player == null
                || !(client.player.containerMenu instanceof ChestMenu menu)
                || menu.containerId != packet.syncId()
                || menu.getRowCount() * 9 != packet.counts().length) return;
        owner = menu;
        counts = packet.counts();
    }

    public static void clear() {
        owner = null;
        counts = null;
    }

    public static long count(AbstractContainerMenu menu, int index) {
        return owner == menu && counts != null && index >= 0 && index < counts.length
                ? counts[index] : -1;
    }
}
