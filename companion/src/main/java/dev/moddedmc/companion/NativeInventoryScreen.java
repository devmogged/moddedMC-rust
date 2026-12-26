package dev.moddedmc.companion;

import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.ContainerInput;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;

class NativeInventoryScreen extends AbstractContainerScreen<ChestMenu> {
    private static final Identifier[] ARMOR = {
        Identifier.withDefaultNamespace("container/slot/helmet"),
        Identifier.withDefaultNamespace("container/slot/chestplate"),
        Identifier.withDefaultNamespace("container/slot/leggings"),
        Identifier.withDefaultNamespace("container/slot/boots"),
    };
    private final NativeScreens.Layout layout;
    private final long token;
    private final long controls;
    private final int[] roles;
    private final Identifier background;
    private NativeScreens.State state;
    private int sequence;
    private String initialText;
    private EditBox textInput;
    // Only an explicitly attached, negotiated live field receives this mode. Names and item data never select it.
    private int liveConfirm = -1, awaiting;
    private DependencyTreeScreen.Graph graph;
    private Button fullscreen;
    private String lastSent;
    private boolean changed, invalid, ready = true;
    private com.google.common.util.concurrent.RateLimiter draftRate;

    NativeInventoryScreen(ChestMenu menu, Inventory inventory, Component title, NativeScreens.Message open) {
        this(menu, inventory, title, open, 0);
    }

    NativeInventoryScreen(ChestMenu menu, Inventory inventory, Component title, NativeScreens.Message open, long hiddenControls) {
        super(menu, inventory, title, open.layout().width(), open.layout().height());
        layout = open.layout();
        state = open.state();
        initialText = open.input();
        token = open.token();
        controls = layout.controls();
        var texture = layout.texture() == null ? null : Identifier.tryParse(layout.texture().resource());
        background = texture != null && net.minecraft.client.Minecraft.getInstance()
                .getResourceManager().getResource(texture).isPresent() ? texture : null;

        int count = menu.getRowCount() * 9;
        roles = new int[count];
        var positions = new NativeScreens.Position[count];
        for (var position : layout.slots()) positions[position.index()] = position;
        for (int i = 0; i < menu.slots.size(); i++) {
            var old = menu.slots.get(i);
            var position = i < count ? positions[i] : null;
            boolean hidden = i < count && (position == null || (hiddenControls & (1L << i)) != 0);
            int role = position == null ? 0 : position.role();
            if (i < count) roles[i] = role;
            int x = -1000, y = -1000;
            if (position != null) {
                x = position.x();
                y = position.y();
            } else if (!hidden) {
                int playerSlot = i - count;
                x = layout.inventory()[0] + playerSlot % 9 * 18;
                y = playerSlot < 27 ? layout.inventory()[1] + playerSlot / 9 * 18 : layout.inventory()[2];
            }
            var slot = new Slot(old.container, old.getContainerSlot(), x, y) {
                @Override public boolean isActive() { return !hidden && !replacedControl(index); }
                @Override public boolean mayPlace(ItemStack stack) {
                    return !hidden && role != NativeScreens.RESULT && !readOnly(role) && old.mayPlace(stack);
                }
                @Override public boolean mayPickup(Player player) {
                    return !hidden && !readOnly(role) && old.mayPickup(player);
                }
                @Override public Identifier getNoItemIcon() {
                    return role >= NativeScreens.HEAD && role <= NativeScreens.FEET
                            ? ARMOR[role - NativeScreens.HEAD] : old.getNoItemIcon();
                }
            };
            slot.index = old.index;
            menu.slots.set(i, slot);
        }
    }

    boolean replacedControl(int index) { return false; }

    void sendControl(int index) {
        if (index != liveConfirm || ready) NativeScreens.click(token, ++sequence, index);
    }

    final boolean hasBackgroundTexture() {
        return background != null;
    }

    boolean toolboxView(long expectedToken) {
        if (token != expectedToken || roles.length != 36 || layout.width() != 218
                || layout.height() != 255 || layout.slots().length != 8
                || background == null || !background.toString().equals("create:textures/gui/moddedmc_toolbox.png"))
            return false;
        int seen = 0;
        for (var position : layout.slots()) {
            if (position.index() < 0 || position.index() >= 32 || position.index() % 4 != 0) return false;
            seen |= 1 << (position.index() / 4);
        }
        return seen == 255;
    }

    /** Only a real visible representative stack gets the count of its four physical slots. */
    String toolboxCount(Slot front) {
        if (front.index < 0 || front.index >= 32 || front.index % 4 != 0
                || !front.isActive() || !front.hasItem() || !menu.getCarried().isEmpty()
                || ToolboxScreenPresentation.current(minecraft, this) == null) return null;
        int total = 0;
        for (int i = front.index; i < front.index + 4; i++) total += menu.getSlot(i).getItem().getCount();
        return Integer.toString(total);
    }

    boolean toolboxHovered(Slot front, int mx, int my) {
        int x = leftPos + front.x, y = topPos + front.y;
        return mx >= x && my >= y && mx < x + 16 && my < y + 16;
    }

    private static boolean readOnly(int role) {
        return role == NativeScreens.CONTROL || role == NativeScreens.CURSOR_CONTROL || role == NativeScreens.DISPLAY;
    }

    void update(NativeScreens.Message update) {
        if (update.token() != token || !update.state().valid(controls)) return;
        state = update.state();
        Integer confirm = update.live_confirm();
        if (confirm != null && confirm >= 0 && confirm < roles.length && (controls & (1L << confirm)) != 0) {
            liveConfirm = confirm;
            if (draftRate == null) draftRate = com.google.common.util.concurrent.RateLimiter.create(1.0);
        }
        if (initialText == null && update.input() != null) {
            initialText = update.input();
            installText(initialText);
        }
    }

    @Override protected void init() {
        super.init();
        // The released Toolbox window shifts eleven pixels left to leave
        // space for its separate live model beside the compartment panel.
        if (toolboxView(token)) leftPos -= 11;
        if (initialText != null) installText(textInput == null ? initialText : textInput.getValue());
        // This tool is outside the server's slot grid: no hidden container clicks or slot replacement.
        fullscreen = addRenderableWidget(Button.builder(Component.literal("Full tree"), ignored -> {
            if (graphUsable() && minecraft.player != null && minecraft.player.containerMenu == menu)
                minecraft.gui.setScreen(new DependencyTreeScreen(this, graph));
        }).bounds(Math.max(0, Math.min(width - 49, leftPos + imageWidth + 3)), 3, 46, 16).build());
        syncGraphButton();
    }

    boolean matchesTree(long frameToken) { return token == frameToken; }

    void acceptTree(DependencyTreeScreen.Graph replacement) {
        graph = replacement;
        syncGraphButton();
    }

    private boolean graphUsable() {
        return graph != null && !changed && awaiting == 0 && !invalid;
    }

    private void syncGraphButton() {
        if (fullscreen != null) fullscreen.visible = graphUsable();
    }

    private void installText(String value) {
        textInput = addRenderableWidget(new EditBox(font, leftPos + 8, topPos + 15,
                imageWidth - 65, 14, Component.literal("Name")));
        textInput.setMaxLength(50);
        textInput.setValue(value);
        if (liveConfirm >= 0) {
            textInput.setResponder(text -> {
                changed = true;
                ready = false;
                invalid = !positive(text);
                syncGraphButton();
                textInput.setTextColor(invalid ? 0xffff5555 : 0xffe0e0e0);
            });
            return;
        }
        addRenderableWidget(Button.builder(Component.literal("Apply"),
                button -> NativeScreens.submit(token, ++sequence, textInput.getValue()))
                .bounds(leftPos + imageWidth - 52, topPos + 15, 44, 14).build());
    }

    private static boolean positive(String text) {
        try {
            double value = Double.parseDouble(text.trim());
            return value > 0 && Double.isFinite(value);
        } catch (NumberFormatException invalid) { return false; }
    }

    @Override protected void containerTick() {
        super.containerTick();
        if (liveConfirm >= 0 && changed && awaiting == 0 && textInput != null && !invalid && draftRate.tryAcquire()) {
            changed = false;
            lastSent = textInput.getValue();
            awaiting = ++sequence;
            NativeScreens.submit(token, awaiting, lastSent);
        }
    }

    void acknowledgeDraft(long current, int revision, boolean accepted) {
        if (current == token && revision == awaiting && liveConfirm >= 0 && textInput != null) {
            awaiting = 0;
            ready = accepted && !changed && textInput.getValue().equals(lastSent);
            if (!ready && !changed) {
                invalid = true;
                textInput.setTextColor(0xffff5555);
            }
            syncGraphButton();
        }
    }

    @Override public Component getTitle() {
        // The vanilla window is not reopened while typing: keep focus, caret and any newer text.
        return liveConfirm >= 0 && state != null && !state.text().isEmpty() ? Component.literal(state.text()) : super.getTitle();
    }

    @Override public void extractBackground(GuiGraphicsExtractor graphics, int mx, int my, float delta) {
        super.extractBackground(graphics, mx, my, delta);
        extractPanel(graphics, mx, my);
        var toolbox = ToolboxScreenPresentation.current(minecraft, this);
        if (toolbox != null) {
            toolbox.receipt.beginDecorations();
            ToolboxGuiRender.extract(minecraft, graphics, leftPos, topPos, toolbox, delta);
        }
    }

    void extractPanel(GuiGraphicsExtractor graphics, int mx, int my) {
        if (background != null) {
            var texture = layout.texture();
            for (var r : texture.regions()) {
                graphics.blit(RenderPipelines.GUI_TEXTURED, background, leftPos + r[0], topPos + r[1],
                        r[2], r[3], r[4], r[5], texture.width(), texture.height(), 0xffffffff);
            }
            for (var slot : menu.slots) {
                if (slot.index < roles.length && (state.disabled() & (1L << slot.index)) != 0) {
                    int x = leftPos + slot.x, y = topPos + slot.y;
                    graphics.fill(x, y, x + 16, y + 16, 0x88737373);
                }
            }
        } else {
            extractDefaultBackground(graphics);
        }
        if (liveConfirm >= 0 && !ready) {
            var confirm = menu.getSlot(liveConfirm);
            int x = leftPos + confirm.x, y = topPos + confirm.y;
            graphics.fill(x, y, x + 16, y + 16, 0x88737373);
        }
        if (state.progress() >= 0) {
            int x = leftPos + imageWidth - 58;
            graphics.fill(x, topPos + 7, x + 50, topPos + 13, 0xff525252);
            graphics.fill(x + 1, topPos + 8, x + 1 + 48 * state.progress() / 100, topPos + 12, 0xff77a257);
        }
    }

    private void extractDefaultBackground(GuiGraphicsExtractor graphics) {
        graphics.fill(leftPos, topPos, leftPos + imageWidth, topPos + imageHeight, 0xff373737);
        graphics.fill(leftPos + 1, topPos + 1, leftPos + imageWidth - 1, topPos + imageHeight - 1, 0xffc6c6c6);
        for (var slot : menu.slots) {
            if (!slot.isActive()) continue;
            int role = slot.index < roles.length ? roles[slot.index] : 0;
            int color = switch (role) {
                case NativeScreens.CONTROL, NativeScreens.CURSOR_CONTROL ->
                        (state.disabled() & (1L << slot.index)) == 0 ? 0xffadbbcb : 0xff737373;
                case NativeScreens.RESULT -> 0xffd5c9a9;
                default -> 0xff8b8b8b;
            };
            int x = leftPos + slot.x, y = topPos + slot.y;
            graphics.fill(x - 1, y - 1, x + 17, y + 17, 0xff525252);
            graphics.fill(x, y, x + 17, y + 17, color);
        }
    }

    @Override protected void extractLabels(GuiGraphicsExtractor graphics, int mx, int my) {
        int width = imageWidth - (state.progress() < 0 ? 16 : 68);
        graphics.text(font, font.plainSubstrByWidth(getTitle().getString(), width), 8, 6, 0xff404040, false);
        if (background != null) {
            graphics.text(font, playerInventoryTitle, layout.inventory()[0], layout.inventory()[1] - 11,
                    0xff404040, false);
        }
        if (liveConfirm >= 0 && !ready) {
            String pending = invalid ? "Invalid" : "Pending";
            graphics.text(font, pending, imageWidth - 51, 18, 0xff505050, false);
        }
        if (textInput == null && !state.text().isEmpty()) {
            int y = layout.texture() == null ? 17 : layout.texture().status_y();
            graphics.text(font, font.plainSubstrByWidth(state.text(), imageWidth - 16), 8, y, 0xff404040, false);
        }
    }

    @Override protected void slotClicked(Slot slot, int index, int button, ContainerInput action) {
        if (index == liveConfirm && !ready) return;
        if (ManagedSlotStyles.nativeGesture(this, index)) {
            if (slot != null && slot.isActive() && action == ContainerInput.PICKUP
                    && (button == 0 || button == 1) && menu.getCarried().isEmpty())
                super.slotClicked(slot, index, button, action);
            return;
        }
        if (index >= 0 && index < roles.length) {
            int role = roles[index];
            if (role == NativeScreens.CONTROL || role == NativeScreens.CURSOR_CONTROL) {
                if (action == ContainerInput.QUICK_MOVE && button == 0
                        && (state.disabled() & (1L << index)) == 0 && menu.getCarried().isEmpty()) {
                    // Result controls can also accept a matching carried stack on ordinary click.
                    // For either role only an explicitly registered result handles this quick move on the server.
                    super.slotClicked(slot, index, button, action);
                    return;
                }
                if (action == ContainerInput.PICKUP && button == 0
                        && (state.disabled() & (1L << index)) == 0
                        && (role == NativeScreens.CURSOR_CONTROL || menu.getCarried().isEmpty())) {
                    sendControl(index);
                }
                return;
            }
            if (role == NativeScreens.RESULT && action != ContainerInput.PICKUP && action != ContainerInput.QUICK_MOVE) return;
        }
        super.slotClicked(slot, index, button, action);
    }
}
