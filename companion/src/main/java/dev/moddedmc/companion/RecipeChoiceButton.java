package dev.moddedmc.companion;

import dev.moddedmc.companion.mixin.CommandBoxAccessor;
import dev.moddedmc.companion.mixin.InventoryWidgetPosition;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Consumer;
import java.util.regex.Pattern;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.AbstractButton;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.components.Tooltip;
import net.minecraft.client.gui.narration.NarrationElementOutput;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.input.InputWithModifiers;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.chat.ClickEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.network.protocol.common.ServerboundCustomClickActionPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.server.dialog.Dialog;
import net.minecraft.server.dialog.MultiActionDialog;
import net.minecraft.server.dialog.action.StaticAction;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.AbstractCraftingMenu;
import net.minecraft.world.inventory.AbstractFurnaceMenu;
import net.minecraft.world.inventory.CrafterMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.inventory.SmithingMenu;
import net.minecraft.world.item.ItemStack;

public final class RecipeChoiceButton {
    private static final int CHOICE_SIZE = 24;
    private static final int MAX_CHOICES = 64;
    // Matches the Polymorph port's label suffix for the menu's active recipe.
    private static final String SELECTED = " (selected)";
    private static final int SELECTED_OUTLINE = 0xffffffff;
    private static final Pattern RESULT_LABEL = Pattern.compile("(?:(\\d+) x )?([a-z0-9_.-]+:[a-z0-9_./-]+) \\(");
    // The server's conflict reply to "polymorph probe": two actions mean more than one recipe matches.
    private static final String PROBE_TITLE = "Polymorph recipe probe";
    private static WeakReference<RecipeChoiceButton> pending = new WeakReference<>(null);
    private static WeakReference<RecipeChoiceButton> probing = new WeakReference<>(null);
    private static int unansweredProbes;

    private final AbstractContainerScreen<?> screen;
    private final Slot result;
    private final Button button;
    private final boolean inline;
    private final boolean probes;
    private final Consumer<AbstractWidget> add;
    private final Consumer<AbstractWidget> remove;
    private List<Choice> choices = List.of();
    private boolean removeChoices;
    private int probedState = -1;
    private boolean conflict;

    private RecipeChoiceButton(AbstractContainerScreen<?> screen, Slot result, Consumer<AbstractWidget> add,
                               Consumer<AbstractWidget> remove, boolean inline, boolean probes) {
        this.screen = screen;
        this.result = result;
        this.add = add;
        this.remove = remove;
        this.inline = inline;
        this.probes = probes;
        button = Button.builder(Component.literal("\u2194"), ignored -> toggle()).size(16, 15).build();
        button.setTooltip(Tooltip.create(Component.literal("Choose recipe")));
        updatePosition();
    }

    public static RecipeChoiceButton create(Screen screen, Consumer<AbstractWidget> add,
                                            Consumer<AbstractWidget> remove) {
        var connection = Minecraft.getInstance().getConnection();
        if (connection == null || !(screen instanceof AbstractContainerScreen<?> container)) {
            return null;
        }
        var command = ((CommandBoxAccessor) connection.commandSuggestions()).moddedmc$dispatcher().getRoot().getChild("polymorph");
        if (command == null || command.getChild("recipes") == null) {
            return null;
        }
        var result = resultSlot(container.getMenu());
        return result == null ? null
                : new RecipeChoiceButton(container, result, add, remove, command.getChild("inline") != null,
                        command.getChild("probe") != null);
    }

    static Slot resultSlot(AbstractContainerMenu menu) {
        return switch (menu) {
            case AbstractCraftingMenu crafting -> crafting.getResultSlot();
            case AbstractFurnaceMenu furnace -> furnace.getResultSlot();
            case SmithingMenu smithing -> smithing.getSlot(SmithingMenu.RESULT_SLOT);
            case CrafterMenu crafter -> crafter.getSlot(45);
            default -> null;
        };
    }

    private boolean current() {
        var client = Minecraft.getInstance();
        return client.gui.screen() == screen && client.player != null
                && client.player.containerMenu == screen.getMenu();
    }

    private void toggle() {
        if (dismiss()) return;
        var connection = Minecraft.getInstance().getConnection();
        if (connection != null && current()) {
            if (inline) pending = new WeakReference<>(this);
            connection.sendCommand(inline ? "polymorph inline" : "polymorph recipes");
        }
    }

    public static boolean showInline(Dialog dialog, Screen screen) {
        if (dialog instanceof MultiActionDialog menu && menu.common().title().getString().equals(PROBE_TITLE)) {
            unansweredProbes = Math.max(0, unansweredProbes - 1);
            var destination = probing.get();
            // Only the reply to the latest probe describes the current inputs.
            if (unansweredProbes == 0 && destination != null && destination.screen == screen) {
                destination.conflict = menu.actions().size() >= 2;
            }
            return true;
        }
        if (!(dialog instanceof MultiActionDialog menu)
                || !menu.common().title().getString().equals("Polymorph inline recipes")
                || menu.actions().size() < 2 || menu.actions().size() > MAX_CHOICES) {
            return false;
        }
        var destination = pending.get();
        pending.clear();
        if (destination == null || destination.screen != screen || !destination.current()
                || !screen.children().contains(destination.button)) return true;

        List<Choice> tiles = new ArrayList<>();
        for (var action : menu.actions()) {
            if (!(action.action().orElse(null) instanceof StaticAction callback)
                    || !(callback.value() instanceof ClickEvent.Custom choice)
                    || !choice.id().getNamespace().equals("polymorph")
                    || !choice.id().getPath().startsWith("choose/")) {
                return false;
            }
            tiles.add(destination.new Choice(action.button().label(), choice, tiles.size() + 1));
        }
        destination.clearChoices();
        destination.choices = tiles;
        destination.updatePosition();
        destination.choices.forEach(destination.add);
        return true;
    }

    public Button button() {
        return button;
    }

    public boolean dismiss() {
        if (choices.isEmpty() || removeChoices) return false;
        choices.forEach(choice -> choice.setVisible(false));
        removeChoices = true;
        return true;
    }

    private void clearChoices() {
        choices.forEach(remove);
        choices = List.of();
        removeChoices = false;
    }

    public void updatePosition() {
        if (removeChoices) clearChoices();
        var origin = (InventoryWidgetPosition) screen;
        button.setX(origin.moddedmc$left() + result.x);
        button.setY(origin.moddedmc$top() + result.y - 17);
        boolean filled = !result.getItem().isEmpty()
                || screen.getMenu() instanceof AbstractFurnaceMenu furnace && furnace.getSlot(0).hasItem();
        if (probes) {
            if (!filled) {
                probedState = -1;
                conflict = false;
            } else if (probedState != screen.getMenu().getStateId()) {
                probe();
            }
        }
        button.setVisible(filled && (!probes || conflict));
        if (!button.isVisible()) clearChoices();
        if (choices.isEmpty()) return;

        int columns = Math.min(choices.size(), Math.max(1, (screen.width - 8) / CHOICE_SIZE));
        int panelWidth = columns * CHOICE_SIZE;
        int panelHeight = ((choices.size() + columns - 1) / columns) * CHOICE_SIZE;
        int x = Math.clamp(button.getX() + button.getWidth() / 2 - panelWidth / 2,
                0, Math.max(0, screen.width - panelWidth));
        int y = Math.clamp(button.getY() - panelHeight, 0, Math.max(0, screen.height - panelHeight));
        for (int index = 0; index < choices.size(); index++) {
            var choice = choices.get(index);
            choice.setX(x + (index % columns) * CHOICE_SIZE);
            choice.setY(y + (index / columns) * CHOICE_SIZE);
        }
    }

    // Each confirmed server state change re-asks whether the inputs have conflicting recipes.
    private void probe() {
        var connection = Minecraft.getInstance().getConnection();
        if (connection == null || !current()) return;
        probedState = screen.getMenu().getStateId();
        conflict = false;
        probing = new WeakReference<>(this);
        unansweredProbes++;
        connection.sendCommand("polymorph probe");
    }

    private static ItemStack resultStack(Component label) {
        var result = RESULT_LABEL.matcher(label.getString());
        if (!result.lookingAt()) return ItemStack.EMPTY;
        var id = Identifier.tryParse(result.group(2));
        if (id == null) return ItemStack.EMPTY;
        try {
            int count = result.group(1) == null ? 1 : Integer.parseInt(result.group(1));
            return BuiltInRegistries.ITEM.getOptional(id)
                    .map(item -> new ItemStack(item, count)).orElse(ItemStack.EMPTY);
        } catch (NumberFormatException invalidCount) {
            return ItemStack.EMPTY;
        }
    }

    private final class Choice extends AbstractButton {
        private final ClickEvent.Custom action;
        private final ItemStack stack;
        private final Component number;
        private final boolean selected;

        private Choice(Component label, ClickEvent.Custom action, int index) {
            super(0, 0, CHOICE_SIZE, CHOICE_SIZE, label);
            this.action = action;
            stack = resultStack(label);
            selected = label.getString().endsWith(SELECTED);
            number = Component.literal(Integer.toString(index));
            setTooltip(Tooltip.create(label));
        }

        @Override public void onPress(InputWithModifiers input) {
            var connection = Minecraft.getInstance().getConnection();
            if (connection != null && current()) {
                connection.send(new ServerboundCustomClickActionPacket(action.id(), action.payload()));
            }
            dismiss();
        }

        @Override protected void updateWidgetNarration(NarrationElementOutput narration) {
            defaultButtonNarrationText(narration);
        }

        @Override protected void extractContents(GuiGraphicsExtractor graphics) {
            var font = Minecraft.getInstance().font;
            graphics.nextStratum();
            extractDefaultSprite(graphics);
            if (selected) {
                int left = getX(), top = getY(), right = left + CHOICE_SIZE, bottom = top + CHOICE_SIZE;
                graphics.fill(left, top, right, top + 1, SELECTED_OUTLINE);
                graphics.fill(left, bottom - 1, right, bottom, SELECTED_OUTLINE);
                graphics.fill(left, top + 1, left + 1, bottom - 1, SELECTED_OUTLINE);
                graphics.fill(right - 1, top + 1, right, bottom - 1, SELECTED_OUTLINE);
            }
            if (stack.isEmpty()) {
                graphics.centeredText(font, number, getX() + CHOICE_SIZE / 2, getY() + 8, 0xffffffff);
            } else {
                graphics.item(stack, getX() + 4, getY() + 4);
                graphics.itemDecorations(font, stack, getX() + 4, getY() + 4);
            }
        }
    }
}
