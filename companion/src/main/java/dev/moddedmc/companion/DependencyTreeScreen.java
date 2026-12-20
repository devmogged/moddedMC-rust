package dev.moddedmc.companion;

import io.netty.buffer.Unpooled;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.world.item.ItemStack;

/** Local inspection of a current server-prepared quote. No graph input is sent to the server. */
final class DependencyTreeScreen extends Screen {
    private static final double[] LEVELS = {.5, 1, 2, 4};
    record Node(int parent, ItemStack icon, long needed, long available, long crafting, long missing) {}
    static final class Graph {
        final Node[] nodes;
        final int[] x, y;
        final int right, bottom;
        Graph(Node[] nodes) {
            this.nodes = nodes;
            x = new int[nodes.length]; y = new int[nodes.length];
            // Two iterative passes: a deep, valid recipe never recurses through the Java stack.
            int[] span = new int[nodes.length], next = new int[nodes.length];
            int[] first = new int[nodes.length], last = new int[nodes.length];
            java.util.Arrays.fill(first, -1);
            for (int i = nodes.length - 1; i >= 0; i--) {
                span[i] = Math.max(1, span[i]);
                if (i > 0) span[nodes[i].parent] += span[i];
            }
            int deepest = 0;
            for (int i = 1; i < nodes.length; i++) {
                int p = nodes[i].parent;
                next[i] = next[p]; next[p] += span[i];
                y[i] = y[p] + 41;
                deepest = Math.max(deepest, y[i]);
                if (first[p] < 0) first[p] = i;
                last[p] = i;
            }
            for (int i = nodes.length - 1; i >= 0; i--)
                x[i] = first[i] < 0 ? next[i] * 36 : (x[first[i]] + x[last[i]]) / 2;
            right = (span[0] - 1) * 36; bottom = deepest;
        }
    }

    private final NativeInventoryScreen parent;
    private Graph tree;
    private double zoom, targetZoom, panX, panY, targetX, targetY;
    private boolean dragging;

    DependencyTreeScreen(NativeInventoryScreen parent, Graph tree) {
        super(Component.literal("Crafting dependency tree"));
        this.parent = parent; this.tree = tree;
    }

    static NativeInventoryScreen liveParent(Minecraft client) {
        var screen = client.gui.screen();
        NativeInventoryScreen p = screen instanceof DependencyTreeScreen graph ? graph.parent
                : screen instanceof NativeInventoryScreen inventory ? inventory : null;
        return p != null && client.player != null && p.getMenu() == client.player.containerMenu ? p : null;
    }

    static void receive(Minecraft client, NativeInventoryScreen parent, byte[] bytes) {
        if (client.level == null || bytes.length < 13 || bytes.length > 512 * 1024) return;
        var buf = new RegistryFriendlyByteBuf(Unpooled.wrappedBuffer(bytes), client.level.registryAccess());
        try {
            buf.skipBytes(2);
            if (buf.readUnsignedByte() != parent.getMenu().containerId || !parent.matchesTree(buf.readLong())) return;
            int count = buf.readUnsignedShort();
            if (count > 2048 || count * 39 > buf.readableBytes()) return;
            var nodes = new Node[count];
            for (int i = 0; i < count; i++) {
                int p = buf.readUnsignedShort() - 1;
                long needed = buf.readLong(), available = buf.readLong(), crafting = buf.readLong(), missing = buf.readLong();
                int size = buf.readInt();
                if ((i == 0) != (p == -1) || p >= i || (needed | available | crafting | missing) < 0
                        || size < 1 || size > 160 * 1024 || size > buf.readableBytes()) return;
                var stackBuf = new RegistryFriendlyByteBuf(buf.readSlice(size), client.level.registryAccess());
                var stack = ItemStack.OPTIONAL_UNTRUSTED_STREAM_CODEC.decode(stackBuf);
                if (stack.isEmpty() || stackBuf.isReadable()) return;
                nodes[i] = new Node(p, stack, needed, available, crafting, missing);
            }
            if (buf.isReadable()) return;
            var replacement = count == 0 ? null : new Graph(nodes);
            parent.acceptTree(replacement);
            if (client.gui.screen() instanceof DependencyTreeScreen graph && graph.parent == parent) {
                if (replacement == null) graph.onClose();
                else { graph.tree = replacement; graph.center(); }
            }
        } catch (RuntimeException invalid) {
            // Malformed optional data never calls an inventory operation.
        } finally {
            buf.release();
        }
    }

    @Override protected void init() {
        addRenderableWidget(Button.builder(Component.literal("Back"), ignored -> onClose())
                .bounds(8, 5, 44, 17).build());
        center();
    }

    private void center() {
        zoom = targetZoom = Math.clamp(Math.min((width - 18.0) / (tree.right + 26),
                (height - 55.0) / (tree.bottom + 26)), .5, 1);
        panX = targetX = (width - tree.right * zoom) / 2;
        panY = targetY = (height + 8 - tree.bottom * zoom) / 2;
    }

    @Override public void onClose() {
        if (minecraft.gui.screen() == this)
            minecraft.gui.setScreen(liveParent(minecraft) == parent ? parent : null);
    }

    @Override public void tick() {
        if (liveParent(minecraft) != parent) onClose();
    }
    @Override public boolean isPauseScreen() { return false; }

    @Override public boolean mouseScrolled(double mx, double my, double horizontal, double vertical) {
        if (vertical == 0 || my <= 26) return super.mouseScrolled(mx, my, horizontal, vertical);
        int level = 0;
        for (int i = 1; i < LEVELS.length; i++)
            if (Math.abs(LEVELS[i] - targetZoom) < Math.abs(LEVELS[level] - targetZoom)) level = i;
        int next = (int)Math.clamp((long)level + Math.round(vertical), 0L, 3L);
        double ratio = LEVELS[next] / targetZoom;
        targetX = mx + (targetX - mx) * ratio;
        targetY = my + (targetY - my) * ratio;
        targetZoom = LEVELS[next];
        return true;
    }

    @Override public boolean mouseClicked(MouseButtonEvent event, boolean twice) {
        if (super.mouseClicked(event, twice)) return true;
        return dragging = event.y() > 26;
    }
    @Override public boolean mouseDragged(MouseButtonEvent event, double dx, double dy) {
        if (!dragging) return super.mouseDragged(event, dx, dy);
        targetX += dx; targetY += dy;
        return true;
    }
    @Override public boolean mouseReleased(MouseButtonEvent event) {
        if (dragging) { dragging = false; return true; }
        return super.mouseReleased(event);
    }

    @Override public void extractBackground(GuiGraphicsExtractor g, int mx, int my, float delta) {
        g.fillGradient(0, 0, width, height, 0xff19232b, 0xff10161b);
    }

    @Override public void extractRenderState(GuiGraphicsExtractor g, int mx, int my, float delta) {
        super.extractRenderState(g, mx, my, delta);
        zoom += .15 * (targetZoom - zoom); panX += .15 * (targetX - panX); panY += .15 * (targetY - panY);
        g.text(font, title, (width - font.width(title)) / 2, 9, 0xffedf4f4, false);
        String status = Math.round(targetZoom * 100) + "%";
        g.text(font, status, width - 10 - font.width(status), 9, 0xff9cbfc3, false);
        double hitX = (mx - panX) / zoom, hitY = (my - panY) / zoom;
        int hovered = -1;
        if (my > 26 && my < height - 16) {
            for (int i = 0; i < tree.nodes.length; i++)
                if (Math.abs(tree.x[i] - hitX) < 13 && Math.abs(tree.y[i] - hitY) < 13) { hovered = i; break; }
        }
        boolean[] highlighted = new boolean[tree.nodes.length];
        g.enableScissor(0, 26, width, Math.max(27, height - 17));
        var pose = g.pose();
        pose.pushMatrix();
        try {
            pose.translate((float)panX, (float)panY); pose.scale((float)zoom, (float)zoom);
            for (int i = 0; i < tree.nodes.length; i++) {
                int p = tree.nodes[i].parent;
                highlighted[i] = i == hovered || p >= 0 && highlighted[p];
                if (p < 0) continue;
                int x = tree.x[i], y = tree.y[i], px = tree.x[p], py = tree.y[p];
                int mid = (y + py) / 2, color = highlighted[i] && highlighted[p] ? 0xffa2e6cf : 0xff6a7d86;
                g.fill(px, py + 13, px + 1, mid + 1, color);
                g.fill(Math.min(x, px), mid, Math.max(x, px) + 1, mid + 1, color);
                g.fill(x, mid, x + 1, y - 12, color);
            }
            for (int i = 0; i < tree.nodes.length; i++) {
                int x = tree.x[i], y = tree.y[i];
                if (panX + (x + 13) * zoom < 0 || panX + (x - 13) * zoom > width
                        || panY + (y + 13) * zoom < 26 || panY + (y - 13) * zoom >= height - 16) continue;
                var n = tree.nodes[i];
                int fill = n.missing > 0 ? 0xff603b41 : n.crafting > 0 ? 0xff395451 : 0xff34414b;
                int rim = highlighted[i] ? 0xffd2fae8 : n.missing > 0 ? 0xffbd777b : 0xff749295;
                g.fill(x - 13, y - 13, x + 13, y + 13, rim);
                g.fill(x - 12, y - 12, x + 12, y + 12, fill);
                g.item(n.icon, x - 8, y - 8);
            }
        } finally { pose.popMatrix(); g.disableScissor(); }
        String help = "Drag to pan  |  Scroll to zoom";
        g.text(font, help, (width - font.width(help)) / 2, height - 13, 0xffb0bfc4, false);
        if (hovered >= 0) g.setTooltipForNextFrame(font, tree.nodes[hovered].icon, mx, my);
    }
}
