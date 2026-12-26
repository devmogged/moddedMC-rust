package dev.moddedmc.companion;

import java.nio.charset.StandardCharsets;
import java.io.IOException;
import java.util.HashMap;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import com.mojang.blaze3d.platform.InputConstants;
import dev.moddedmc.companion.rig.DisplayRigs;
import dev.moddedmc.companion.rig.GuiRigState;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.narration.NarrationElementOutput;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.renderer.RenderPipelines;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.effect.MobEffectUtil;
import net.minecraft.world.effect.MobEffects;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.entity.player.Player;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.ContainerInput;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.material.Fluids;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/** Repositions a vanilla chest menu; packet slot ids and normal inventory prediction remain intact. */
public final class PackScreen extends AbstractContainerScreen<ChestMenu> {
    public static final String PREFIX = "moddedmc:screen/";
    private final ScreenLayout layout;
    private final Identifier texture;
    private final Identifier menuIdentity;
    private final Component namedTitle;
    private DisplayRigs.Preview preview;
    private DisplayRigs.Preview rotatingPreview;
    private boolean rotatingPreviewShown;
    private ManagedRecipeBook.Panel recipeBook;
    private NativeScreens.Message input;
    private CatalogueSearch number;
    private boolean recipeClick;
    private boolean gaugeCaptured;
    private record GaugePress(int revision, ItemStack cursor, ItemStack marker) {}
    private GaugePress gaugePress;

    public static ScreenLayout load(Minecraft client, Identifier id) {
        var manager = client.getResourceManager();
        var catalog = manager.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), "moddedmc/screens.json"));
        if (catalog.isEmpty()) return null;
        try (var stream = catalog.get().open()) {
            var bytes = stream.readNBytes(256 * 1024 + 1);
            if (bytes.length > 256 * 1024) return null;
            var layout = ScreenLayout.parse(new String(bytes, StandardCharsets.UTF_8), id.getPath());
            if (layout == null || (layout.texture() != null
                    && manager.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), layout.texture())).isEmpty())) return null;
            if (layout.atlases() != null && layout.atlases().values().stream().anyMatch(atlas ->
                    manager.getResource(Identifier.fromNamespaceAndPath(id.getNamespace(), atlas.texture())).isEmpty())) return null;
            return layout;
        } catch (IOException | RuntimeException ignored) {
            return null;
        }
    }

    public PackScreen(ChestMenu menu, Inventory inventory, Identifier id, ScreenLayout layout, Component namedTitle) {
        super(menu, inventory, namedTitle == null ? Component.literal(layout.title()) : namedTitle, layout.width(), layout.height());
        this.namedTitle = namedTitle;
        this.layout = layout;
        this.texture = layout.texture() == null ? null : Identifier.fromNamespaceAndPath(id.getNamespace(), layout.texture());
        var declaredMenu = layout.menuId() == null ? null : Identifier.tryParse(layout.menuId());
        this.menuIdentity = declaredMenu != null && declaredMenu.getNamespace().equals(id.getNamespace())
                ? declaredMenu : id;
        var positions = new HashMap<Integer, ScreenLayout.Position>();
        for (var position : layout.slots()) positions.put(position.index(), position);
        int count = layout.containerSlots();
        for (int i = 0; i < menu.slots.size(); i++) {
            var old = menu.slots.get(i);
            var position = positions.get(i);
            int x = -1000, y = -1000;
            if (position != null) {
                x = position.x();
                y = position.y();
            } else if (i >= count) {
                int playerSlot = i - count;
                x = layout.inventory().x() + playerSlot % 9 * 18;
                y = playerSlot < 27 ? layout.inventory().y() + playerSlot / 9 * 18 : layout.inventory().hotbarY();
            }
            final boolean hidden = i < count && position == null;
            var slot = new Slot(old.container, old.getContainerSlot(), x, y) {
                @Override public boolean isActive() {
                    return !hidden && (recipeBook == null || !recipeBook.hideMenu())
                            && (position == null || !flag(position.hideWhen()))
                            && !(rotatingPreviewShown && layout.rotatingPreview() != null
                            && index == layout.rotatingPreview().slot());
                }
                @Override public boolean mayPlace(ItemStack stack) { return isActive() && old.mayPlace(stack); }
                @Override public boolean mayPickup(Player player) { return isActive() && old.mayPickup(player); }
            };
            slot.index = old.index;
            menu.slots.set(i, slot);
        }
    }

    /** Pack menu identity, independently of the vanilla chest packet type. */
    public Identifier registryIdentity() { return menuIdentity; }

    private CompoundTag state() {
        if (layout.stateSlot() < 0) return new CompoundTag();
        var data = menu.slots.get(layout.stateSlot()).getItem().get(DataComponents.CUSTOM_DATA);
        return data == null ? new CompoundTag() : data.copyTag().getCompoundOrEmpty("moddedmc:screen_state");
    }

    private boolean flag(String key) { return key != null && state().getIntOr(key, 0) != 0; }

    private FluidGaugeState gaugeState() {
        var gauge = layout.fluidGauge();
        if (gauge == null) return null;
        var slot = menu.getSlot(gauge.slot());
        var marker = slot.getItem();
        if (!slot.isActive() || marker.getCount() != 1) return null;
        var data = FluidGaugeState.read(state());
        if (data == null) return null;
        var expected = switch (data.fluid()) {
            case "minecraft:water" -> Items.WATER_BUCKET;
            case "minecraft:lava" -> Items.LAVA_BUCKET;
            default -> Items.BUCKET;
        };
        return marker.is(expected) ? data : null;
    }

    private record GaugeTexture(TextureAtlasSprite sprite, int width, int height, int u, int v, int color) {}

    /** Use only the actual stock model's expected vanilla still sprite and
     * one complete 16x16 animation frame. Missing or altered frame geometry
     * retains the bounded authored solid gauge, never the neighboring atlas.
     */
    private GaugeTexture gaugeTexture(FluidGaugeState gauge) {
        boolean water = gauge.fluid().equals("minecraft:water");
        var fluid = (water ? Fluids.WATER : Fluids.LAVA).defaultFluidState();
        var expected = Identifier.withDefaultNamespace(water ? "block/water_still" : "block/lava_still");
        var model = minecraft.getModelManager().getFluidStateModelSet().get(fluid);
        if (model == null || model.stillMaterial() == null) return null;
        var sprite = model.stillMaterial().sprite();
        if (sprite == null || !expected.equals(sprite.contents().name())
                || sprite.contents().width() != 16 || sprite.contents().height() != 16) return null;
        float u0 = sprite.getU0(), u1 = sprite.getU1(), v0 = sprite.getV0(), v1 = sprite.getV1();
        if (!(u0 >= 0 && u1 <= 1 && u1 > u0 && v0 >= 0 && v1 <= 1 && v1 > v0)) return null;
        // This is the released Core tiling formula for the in-range current
        // vanilla still model. The native stock tint is not an assertion
        // about the original NeoForge FluidTintSource specialization.
        double sw = sprite.contents().width() / ((double) u1 - u0);
        double sh = sprite.contents().height() / ((double) v1 - v0);
        if (!Double.isFinite(sw) || !Double.isFinite(sh) || sw < 16 || sh < 16
                || sw > Integer.MAX_VALUE || sh > Integer.MAX_VALUE
                || sw != Math.rint(sw) || sh != Math.rint(sh)
                || sw != (double) (float) sw || sh != (double) (float) sh) return null;
        double u = sw * u0, v = sh * v0;
        if (u < 0 || v < 0 || u + 16 > sw || v + 16 > sh
                || u != Math.rint(u) || v != Math.rint(v)
                || u != (double) (float) u || v != (double) (float) v
                || sw * u1 != u + 16 || sh * v1 != v + 16) return null;
        var tint = model.tintSource();
        // Native tint supplies RGB; GUI blit expects an opaque packed color.
        int color = tint == null ? -1 : 0xff000000 | (tint.color(fluid.createLegacyBlock()) & 0xffffff);
        return new GaugeTexture(sprite, (int) sw, (int) sh, (int) u, (int) v, color);
    }

    /** The live gauge draws this same control without the old marker item art. */
    public boolean hidesFluidGaugeMarker(Slot slot) {
        var gauge = layout.fluidGauge();
        return gauge != null && slot.index == gauge.slot() && menu.getSlot(gauge.slot()) == slot
                && gaugeState() != null;
    }

    private boolean gaugeAt(double mouseX, double mouseY) {
        return layout.fluidGauge() != null && gaugeState() != null
                && layout.fluidGauge().contains(mouseX - leftPos, mouseY - topPos);
    }

    private boolean currentGaugePlayer() {
        return minecraft.player != null && minecraft.gameMode != null
                && minecraft.gui.screen() == this && minecraft.player.containerMenu == menu
                && !minecraft.player.isSpectator();
    }

    private boolean enabled(ScreenLayout.Button button) {
        if ((button.enabledWhen() != null && !flag(button.enabledWhen()))
                || !button.acceptsCursor(menu.getCarried().isEmpty(), flag(button.cursorWhen()))) return false;
        if (button.requiredSlots() != null) {
            // The display slots describe materials; only the player's real inventory counts.
            // Accumulate identical materials so multiple requirement slots cannot spend the same items.
            var required = new HashMap<net.minecraft.world.item.Item, Integer>();
            for (int index : button.requiredSlots()) {
                var stack = menu.getSlot(index).getItem();
                if (!stack.isEmpty()) required.merge(stack.getItem(), stack.getCount(), Integer::sum);
            }
            for (int index = layout.containerSlots(); index < menu.slots.size(); index++) {
                var stack = menu.getSlot(index).getItem();
                if (!stack.isEmpty()) required.computeIfPresent(stack.getItem(), (item, count) -> count - stack.getCount());
            }
            if (required.values().stream().anyMatch(count -> count > 0)) return false;
        }
        return true;
    }

    @Override protected void init() {
        super.init();
        if (recipeBook == null && layout.recipeBook() != null)
            recipeBook = new ManagedRecipeBook.Panel(layout.recipeBook(), menu, font, this::rebuildWidgets);
        if (recipeBook != null) leftPos = recipeBook.left(width, imageWidth);
        if (recipeBook == null || !recipeBook.hideMenu()) {
            for (var button : layout.buttons()) addRenderableWidget(new TextureButton(button));
            if (input != null) {
                var field = layout.numberField();
                boolean focused = number != null && number.isFocused();
                number = addRenderableWidget(new CatalogueSearch(font, leftPos + field.x(), topPos + field.y(),
                        field.width(), field.height(), input, number));
                number.numbersOnly();
                if (focused) setFocused(number);
            }
        }
        if (recipeBook != null) recipeBook.init(width, height, leftPos, topPos, this::addRenderableWidget);
    }

    void numberInput(NativeScreens.Message message) {
        if (layout.numberField() == null || input != null
                || !message.input().chars().allMatch(c -> c >= '0' && c <= '9')) return;
        input = message;
        rebuildWidgets();
    }

    void recipeBookData(ManagedRecipeBook.Data data) {
        if (recipeBook != null && flag(layout.recipeBook().enabledWhen())) recipeBook.accept(data);
    }

    void recipeBookReply(ManagedRecipeBook.Reply reply) {
        if (recipeBook != null) recipeBook.reply(reply);
    }

    @Override protected void containerTick() {
        super.containerTick();
        if (recipeBook != null) recipeBook.tick(state());
        if (number != null) number.tickSearch();
        for (var child : children()) {
            if (child instanceof TextureButton button) button.updateVisibility();
        }
    }

    @Override protected void extractTooltip(GuiGraphicsExtractor graphics, int mx, int my) {
        if (recipeBook != null && recipeBook.ghostAndTooltips(graphics, mx, my, state())) return;
        if (recipeBook != null && recipeBook.hideMenu()) return;
        var gauge = gaugeState();
        if (gauge != null && layout.fluidGauge().contains(mx - leftPos, my - topPos)) {
            List<Component> tooltip = gauge.fluid().isEmpty()
                    ? List.of(Component.literal(gauge.capacityText()))
                    : List.of(gauge.name(), Component.literal(gauge.capacityText()));
            graphics.setComponentTooltipForNextFrame(font, tooltip, mx, my);
            return;
        }
        for (var position : layout.slots()) {
            if (position.emptyHint() == null) continue;
            var slot = menu.getSlot(position.index());
            int x = mx - leftPos - slot.x, y = my - topPos - slot.y;
            if (x >= 0 && x < 16 && y >= 0 && y < 16 && slot.isActive() && !slot.hasItem()) {
                graphics.setTooltipForNextFrame(font,
                        Component.literal(position.emptyHint()).withStyle(ChatFormatting.GRAY), mx, my);
                return;
            }
        }
        super.extractTooltip(graphics, mx, my);
    }

    @Override public boolean mouseClicked(MouseButtonEvent event, boolean doubleClick) {
        gaugeCaptured = gaugeAt(event.x(), event.y());
        gaugePress = null;
        if (gaugeCaptured) {
            if (event.button() == InputConstants.MOUSE_BUTTON_LEFT && currentGaugePlayer()
                    && menu.getCarried().getCount() <= 1) {
                var slot = menu.getSlot(layout.fluidGauge().slot());
                gaugePress = new GaugePress(menu.getStateId(), menu.getCarried().copy(), slot.getItem().copy());
            }
            return true;
        }
        if (number != null && number.isFocused() && !number.isMouseOver(event.x(), event.y())) {
            number.submit();
            setFocused(null);
        }
        recipeClick = recipeBook != null && recipeBook.click(event);
        return recipeClick || super.mouseClicked(event, doubleClick);
    }

    @Override public boolean mouseScrolled(double mx, double my, double horizontal, double vertical) {
        if (vertical != 0 && minecraft.gameMode != null && minecraft.player != null) {
            for (var position : layout.slots()) {
                if (!position.scrollCount()) continue;
                var slot = menu.slots.get(position.index());
                if (!slot.isActive() || !slot.hasItem()
                        || !isHovering(slot.x, slot.y, 16, 16, mx, my)) continue;
                int count = slot.getItem().getCount();
                if (vertical > 0 ? count >= 64 : count <= 1) break;
                // The server handles these as ordinary right and shift-right sample clicks.
                minecraft.gameMode.handleContainerInput(menu.containerId, slot.index, 1,
                        vertical > 0 ? ContainerInput.PICKUP : ContainerInput.QUICK_MOVE, minecraft.player);
                return true;
            }
        }
        return super.mouseScrolled(mx, my, horizontal, vertical);
    }

    @Override public boolean mouseReleased(MouseButtonEvent event) {
        if (gaugeCaptured) {
            var press = gaugePress;
            gaugePress = null;
            gaugeCaptured = false;
            var slot = menu.getSlot(layout.fluidGauge().slot());
            if (press != null && event.button() == InputConstants.MOUSE_BUTTON_LEFT
                    && currentGaugePlayer() && gaugeAt(event.x(), event.y())
                    && press.revision() == menu.getStateId()
                    && ItemStack.matches(menu.getCarried(), press.cursor())
                    && ItemStack.matches(slot.getItem(), press.marker())) {
                // The existing physical gauge slot is the only server result authority.
                slotClicked(slot, slot.index, 0, ContainerInput.PICKUP);
            }
            return true;
        }
        if (recipeClick) { recipeClick = false; return true; }
        return super.mouseReleased(event);
    }

    @Override public boolean mouseDragged(MouseButtonEvent event, double dx, double dy) {
        if (gaugeCaptured) {
            // This opted-in control supports a deliberate primary click, not dragging an offer.
            gaugePress = null;
            return true;
        }
        return recipeClick || super.mouseDragged(event, dx, dy);
    }

    @Override public boolean keyPressed(KeyEvent event) {
        if (number != null && number.capture(event)) return true;
        return recipeBook != null && recipeBook.escape(event) || super.keyPressed(event);
    }

    @Override public void onClose() {
        gaugePress = null;
        gaugeCaptured = false;
        if (number != null) number.submit();
        super.onClose();
    }

    @Override protected boolean hasClickedOutside(double mx, double my, int left, int top) {
        return (recipeBook == null || !recipeBook.contains(mx, my)) && super.hasClickedOutside(mx, my, left, top);
    }

    @Override protected void slotClicked(Slot slot, int index, int button, ContainerInput action) {
        super.slotClicked(slot, index, button, action);
        if (recipeBook != null) recipeBook.clearGhost(index);
    }

    @Override public void extractBackground(GuiGraphicsExtractor graphics, int mx, int my, float partialTick) {
        super.extractBackground(graphics, mx, my, partialTick);
        if (recipeBook != null) {
            recipeBook.background(graphics, mx, my);
            if (recipeBook.hideMenu()) return;
        }
        if (layout.plainPanel() == null) {
            blit(graphics, leftPos, topPos, 0, 0, layout.width(), layout.height(), 0xffffffff);
        } else {
            var gauge = gaugeState();
            extractPlainPanel(graphics, gauge);
            if (gauge != null) extractFluidGauge(graphics, gauge);
        }
        var state = state();
        for (var layer : layout.layers()) {
            if (layer.emptySlot() != null && menu.slots.get(layer.emptySlot()).hasItem()) continue;
            if (layer.visibleWhen() != null && state.getIntOr(layer.visibleWhen(), 0) == 0) continue;
            int limit = layer.horizontal() ? layer.width() : layer.height();
            int fill = layer.fill() == null ? limit : Math.clamp(state.getIntOr(layer.fill(), 0), 0, limit);
            if (fill == 0) continue;
            int width = layer.horizontal() ? fill : layer.width();
            int height = layer.horizontal() ? layer.height() : fill;
            int offset = layer.height() - height;
            blit(graphics, leftPos + layer.x(), topPos + layer.y() + offset,
                    layer.u(), layer.v() + offset, width, height, 0xffffffff);
        }
        for (var position : layout.slots()) {
            if (position.frame() == null || !menu.slots.get(position.index()).isActive()) continue;
            var frame = layout.atlases().get(position.frame());
            var sprite = Identifier.fromNamespaceAndPath(texture.getNamespace(), frame.texture());
            graphics.blit(RenderPipelines.GUI_TEXTURED, sprite, leftPos + position.x() - 1, topPos + position.y() - 1,
                    0, 0, 18, 18, frame.width(), frame.height(), 0xffffffff);
        }
        if (layout.colorBars() != null) for (var bar : layout.colorBars()) {
            if (bar.visibleWhen() != null && state.getIntOr(bar.visibleWhen(), 0) == 0) continue;
            int x = leftPos + bar.x(), y = topPos + bar.y();
            graphics.fill(x, y, x + bar.width(), y + bar.height(), bar.background());
            int fill = Math.clamp(state.getIntOr(bar.fill(), 0), 0, bar.width());
            if (fill > 0) graphics.fill(x, y, x + fill, y + bar.height(), bar.foreground());
        }
        if (layout.preview() != null) extractPreview(graphics, state, mx, my, partialTick);
        rotatingPreviewShown = extractRotatingPreview(graphics, partialTick);
    }

    private void extractPlainPanel(GuiGraphicsExtractor graphics, FluidGaugeState gauge) {
        var panel = layout.plainPanel();
        int x = leftPos + panel.x(), y = topPos + panel.y();
        graphics.fill(x, y, x + panel.width(), y + panel.height(), 0xff373737);
        graphics.fill(x + 1, y + 1, x + panel.width() - 1, y + panel.height() - 1, 0xffc6c6c6);
        for (var slot : menu.slots) {
            if (!slot.isActive() || (gauge != null && slot.index == layout.fluidGauge().slot())) continue;
            int sx = leftPos + slot.x, sy = topPos + slot.y;
            graphics.fill(sx - 1, sy - 1, sx + 17, sy + 17, 0xff525252);
            graphics.fill(sx, sy, sx + 17, sy + 17, 0xff8b8b8b);
        }
    }

    private void extractFluidGauge(GuiGraphicsExtractor graphics, FluidGaugeState gauge) {
        var region = layout.fluidGauge();
        int gx = leftPos + region.x(), gy = topPos + region.y();
        graphics.fill(gx, gy, gx + ScreenLayout.FluidGauge.WIDTH, gy + region.height(), 0xff525252);
        int x = gx + 1, y = gy + 1, height = region.height() - 2;
        graphics.fill(x, y, x + 16, y + height, 0xff8b8b8b);
        int filled = gauge.filledHeight(height);
        if (filled == 0) return;
        var texture = gaugeTexture(gauge);
        if (texture == null) {
            // The exact same area and payment remain usable on a missing or
            // unsupported fluid sprite, with the previous authored fill.
            int color = gauge.fluid().equals("minecraft:water") ? 0xff326fbd : 0xffd66d24;
            graphics.fill(x, y + height - filled, x + 16, y + height, color);
            return;
        }
        var sprite = texture.sprite();
        int tileY = y + height - filled;
        int remaining = filled;
        while (remaining > 0) {
            int section = Math.min(16, remaining);
            graphics.blit(RenderPipelines.GUI_TEXTURED, sprite.atlasLocation(), x, tileY,
                    texture.u(), texture.v(),
                    16, section, texture.width(), texture.height(), texture.color());
            tileY += section;
            remaining -= section;
        }
    }

    private boolean extractRotatingPreview(GuiGraphicsExtractor graphics, float delta) {
        var definition = layout.rotatingPreview();
        if (definition == null || minecraft.level == null || !FabricLoader.getInstance().isModLoaded("geckolib"))
            return false;
        var item = menu.getSlot(definition.slot()).getItem().get(DataComponents.ITEM_MODEL);
        var choice = item == null ? null : definition.choices().get(item.toString());
        if (choice == null) return false;
        if (rotatingPreview == null) rotatingPreview = new DisplayRigs.Preview();
        var frame = rotatingPreview.extractStatic(Identifier.parse(choice.model()), delta);
        if (frame == null) return false;
        float angle = ((minecraft.level.getGameTime() % 360000L + delta) * definition.degreesPerTick()) % 360f;
        var rotation = new Quaternionf().rotateZ((float)Math.PI).rotateY((float)Math.toRadians(angle));
        int x = leftPos + definition.x(), y = topPos + definition.y();
        var translation = new Vector3f(choice.offsetX() / choice.scale(),
                (definition.height() / 2f + choice.offsetY()) / choice.scale(), 0);
        graphics.enableScissor(x, y, x + definition.width(), y + definition.height());
        try {
            graphics.entity(new GuiRigState(frame), choice.scale(), translation, rotation, new Quaternionf(),
                    x, y, x + definition.width(), y + definition.height());
        } finally {
            graphics.disableScissor();
        }
        return true;
    }

    private void extractPreview(GuiGraphicsExtractor graphics, CompoundTag state, int mx, int my, float delta) {
        var definition = layout.preview();
        String uuid = state.getStringOr("uuid", "");
        if (uuid.isEmpty() || minecraft.level == null) return;
        var entity = minecraft.level.getEntity(state.getIntOr("entity", -1));
        if (!(entity instanceof LivingEntity living) || !living.getUUID().toString().replace("-", "").equals(uuid)) return;
        if (FabricLoader.getInstance().isModLoaded("geckolib")) {
            if (preview == null) preview = new DisplayRigs.Preview();
            var frame = preview.extract(Identifier.parse(definition.model()), "", uuid, delta);
            if (frame != null) {
                int x = leftPos + definition.x(), y = topPos + definition.y();
                float yaw = (float)Math.atan((x + definition.width() / 2f - mx) / 40f);
                float pitch = (float)Math.atan((y + definition.height() / 2f - my) / 40f);
                var rotation = new Quaternionf().rotateZ((float)Math.PI)
                        .rotateX(pitch * (float)Math.toRadians(20)).rotateY(-yaw * (float)Math.toRadians(20));
                graphics.enableScissor(x, y, x + definition.width(), y + definition.height());
                try {
                    graphics.entity(new GuiRigState(frame), definition.scale(),
                            new Vector3f(0, definition.height() / (2f * definition.scale()), 0),
                            rotation, new Quaternionf(), x, y, x + definition.width(), y + definition.height());
                } finally { graphics.disableScissor(); }
            }
        }
        if (layout.vitals() == null) return;
        for (var vital : layout.vitals()) {
            boolean health = vital.kind().equals("health");
            float value = health ? living.getHealth() : armor();
            float maximum = health ? living.getMaxHealth() : 20;
            int fill = Math.round(44 * Math.clamp(value / Math.max(maximum, 1), 0, 1));
            int x = leftPos + vital.x(), y = topPos + vital.y();
            blit(graphics, x, y, vital.iconU(), vital.iconV(), 9, 9, 0xffffffff);
            blit(graphics, x + 12, y, vital.barU(), vital.barV(), 62, 8, 0xffffffff);
            if (fill > 0) blit(graphics, x + 15, y + 3, vital.fillU(), vital.fillV(), fill, 2, 0xffffffff);
            String label = Integer.toString(Math.round(value));
            graphics.text(font, label, leftPos + vital.valueX() - font.width(label), y, 0xff000000, false);
        }
        extractEffects(graphics, living, mx, my);
    }

    private void extractEffects(GuiGraphicsExtractor graphics, LivingEntity living, int mx, int my) {
        var effects = new ArrayList<>(living.getActiveEffects());
        // The released Ivy inventory also displays the two passive binder effects
        // before the next server aura refresh, with no duration for synthetic icons.
        if (hasBoundBinder()) {
            for (var effect : java.util.List.of(MobEffects.RESISTANCE, MobEffects.ABSORPTION)) {
                if (effects.stream().noneMatch(instance -> instance.getEffect().equals(effect)))
                    effects.add(new MobEffectInstance(effect, 0, 0, false, false, false));
            }
        }
        effects.sort(Comparator.comparing(effect -> effect.getEffect().value().getDescriptionId()));
        int x = leftPos - 18 - 24, y = topPos + 7;
        for (var effect : effects) {
            graphics.blitSprite(RenderPipelines.GUI_TEXTURED, Hud.getMobEffectSprite(effect.getEffect()), x, y, 18, 18);
            if (mx >= x && mx < x + 18 && my >= y && my < y + 18) {
                Component name = effect.getEffect().value().getDisplayName();
                if (effect.getAmplifier() > 0) name = Component.translatable("potion.withAmplifier", name,
                        Component.translatable("potion.potency." + effect.getAmplifier()));
                var lines = new ArrayList<Component>();
                lines.add(name);
                if (effect.getDuration() > 0)
                    lines.add(MobEffectUtil.formatDuration(effect, 1f, minecraft.level.tickRateManager().tickrate()));
                graphics.setComponentTooltipForNextFrame(font, lines, mx, my);
            }
            y += 22;
        }
        CustomEffects.drawInventory(graphics, mx, my, x, y);
    }

    private boolean hasBoundBinder() {
        var binder = Identifier.parse("saintsdragons:stegonaut_binder");
        for (int slot = 0; slot < layout.containerSlots(); slot++) {
            var stack = menu.getSlot(slot).getItem();
            if (!binder.equals(stack.get(DataComponents.ITEM_MODEL))) continue;
            var custom = stack.get(DataComponents.CUSTOM_DATA);
            if (custom == null) continue;
            var data = custom.copyTag();
            if (data.getBooleanOr("IsBound", false) && data.getIntArray("BoundDragonUUID")
                    .isPresent() && data.getIntArray("BoundDragonUUID").get().length == 4) return true;
        }
        return false;
    }

    private float armor() {
        EquipmentSlot[] slots = {EquipmentSlot.HEAD, EquipmentSlot.CHEST, EquipmentSlot.LEGS, EquipmentSlot.FEET};
        double[] total = {0};
        for (int i = 0; i < slots.length; i++) menu.getSlot(i).getItem().forEachModifier(slots[i], (attribute, modifier) -> {
            if (attribute.equals(Attributes.ARMOR) && modifier.operation() == AttributeModifier.Operation.ADD_VALUE)
                total[0] += modifier.amount();
        });
        return (float)total[0];
    }

    @Override protected void extractLabels(GuiGraphicsExtractor graphics, int mx, int my) {
        if (recipeBook != null && recipeBook.hideMenu()) return;
        if (namedTitle != null && (layout.titleStyle() == null || !layout.titleStyle().hidden())) {
            var style = layout.titleStyle();
            int x = style == null ? 12 : style.x(), y = style == null ? 8 : style.y();
            graphics.text(font, Component.literal(font.plainSubstrByWidth(namedTitle.getString(), layout.width() - x * 2)),
                    x, y, style == null ? 0xfff2e6c9 : style.color(), false);
        }
        if (layout.plainPanel() != null) {
            graphics.text(font, playerInventoryTitle, layout.inventory().x(), layout.inventory().y() - 12,
                    0xff404040, false);
        }
        var gauge = gaugeState();
        if (gauge != null) {
            var region = layout.fluidGauge();
            int x = region.x() + 24, y = region.y() + 2;
            graphics.text(font, gauge.name(), x, y, 0xff404040, false);
            int space = layout.plainPanel().x() + layout.plainPanel().width() - x - 8;
            graphics.text(font, Component.literal(font.plainSubstrByWidth(gauge.amountText(), space)),
                    x, y + 11, 0xff404040, false);
        }
        for (var label : layout.labels()) {
            int x = label.centered() ? label.x() - font.width(label.text()) / 2 : label.x();
            graphics.text(font, Component.literal(label.text()), x, label.y(), label.color(), false);
        }
        if (layout.stateLabels() != null) {
            var state = state();
            for (var label : layout.stateLabels()) {
                int space = label.centered() ? 2 * Math.min(label.x(), layout.width() - label.x()) : layout.width() - label.x();
                String value = font.plainSubstrByWidth(state.getStringOr(label.key(), ""), space);
                int x = label.centered() ? label.x() - font.width(value) / 2 : label.x();
                graphics.text(font, Component.literal(value), x, label.y(), label.color(), false);
            }
        }
    }

    private void blit(GuiGraphicsExtractor graphics, int x, int y, int u, int v, int w, int h, int color) {
        graphics.blit(RenderPipelines.GUI_TEXTURED, texture, x, y, u, v, w, h,
                layout.textureWidth(), layout.textureHeight(), color);
    }

    private final class TextureButton extends AbstractWidget {
        private final ScreenLayout.Button definition;
        private final ScreenLayout.Atlas atlas;
        private final Identifier atlasTexture;
        private boolean pressed;

        TextureButton(ScreenLayout.Button definition) {
            super(leftPos + definition.x(), topPos + definition.y(), definition.width(), definition.height(),
                    definition.labelKey() == null ? Component.literal(definition.label())
                            : Component.translatableWithFallback(definition.labelKey(), definition.label()));
            this.definition = definition;
            atlas = layout.buttonAtlas(definition);
            atlasTexture = definition.vanilla() ? null : Identifier.fromNamespaceAndPath(texture.getNamespace(), atlas.texture());
            updateVisibility();
        }

        private void updateVisibility() {
            visible = definition.visibleWhen() == null || flag(definition.visibleWhen());
        }

        @Override protected void extractWidgetRenderState(GuiGraphicsExtractor graphics, int mx, int my, float partialTick) {
            active = enabled(definition);
            if (definition.vanilla()) {
                String sprite = !active ? "widget/button_disabled" : isHovered() || isFocused()
                        ? "widget/button_highlighted" : "widget/button";
                graphics.blitSprite(RenderPipelines.GUI_TEXTURED, Identifier.withDefaultNamespace(sprite),
                        getX(), getY(), getWidth(), getHeight());
                graphics.text(font, getMessage(), getX() + (getWidth() - font.width(getMessage())) / 2,
                        getY() + (getHeight() - 8) / 2, active ? 0xffffffff : 0xffa0a0a0, true);
                return;
            }
            boolean hover = active && !pressed && (definition.hoverU() == null ? isHovered() : isHoveredOrFocused());
            int u = hover && definition.hoverU() != null ? definition.hoverU() : definition.u();
            int v = !active ? definition.v() : pressed ? definition.pressedV() : hover ? definition.hoverV() : definition.v();
            graphics.blit(RenderPipelines.GUI_TEXTURED, atlasTexture, getX(), getY(), u, v,
                    getWidth(), getHeight(), atlas.width(), atlas.height(), active ? 0xffffffff : 0xff737373);
            var icon = definition.icon();
            if (icon != null) {
                boolean on = flag(icon.when());
                graphics.blit(RenderPipelines.GUI_TEXTURED, atlasTexture, getX(), getY(),
                        on ? icon.activeU() : icon.u(), on ? icon.activeV() : icon.v(),
                        getWidth(), getHeight(), atlas.width(), atlas.height(), 0xffffffff);
            }
            if (definition.textKey() != null) {
                String value = font.plainSubstrByWidth(state().getStringOr(definition.textKey(), ""), getWidth());
                graphics.centeredText(font, Component.literal(value), getX() + getWidth() / 2,
                        getY() + (getHeight() - 8) / 2, definition.textColor() == null ? 0xffffffff : definition.textColor());
            }
        }

        @Override public boolean mouseClicked(MouseButtonEvent event, boolean doubleClick) {
            active = enabled(definition);
            return super.mouseClicked(event, doubleClick);
        }

        @Override public void onClick(MouseButtonEvent event, boolean doubleClick) {
            if (!visible || !enabled(definition) || minecraft.gameMode == null || minecraft.player == null) return;
            pressed = true;
            minecraft.gameMode.handleContainerInput(menu.containerId, definition.slot(), 0, ContainerInput.PICKUP, minecraft.player);
        }

        @Override public void onRelease(MouseButtonEvent event) { pressed = false; }
        @Override protected void updateWidgetNarration(NarrationElementOutput output) { defaultButtonNarrationText(output); }
    }
}
