package dev.moddedmc.companion;

import com.mojang.blaze3d.platform.InputConstants;
import com.google.gson.Gson;
import com.google.gson.JsonParser;
import io.netty.buffer.Unpooled;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.function.Consumer;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.AbstractButton;
import net.minecraft.client.gui.components.AbstractWidget;
import net.minecraft.client.gui.components.EditBox;
import net.minecraft.client.gui.components.Tooltip;
import net.minecraft.client.gui.narration.NarrationElementOutput;
import net.minecraft.client.gui.screens.inventory.tooltip.DefaultTooltipPositioner;
import net.minecraft.client.input.InputWithModifiers;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.inventory.ChestMenu;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;

/** Generic, server-authoritative recipe book decorating a pack-defined native inventory. */
public final class ManagedRecipeBook {
    private static final int MAX_BYTES = 512 * 1024;
    private static final int PAGE_SIZE = 20;
    private static final Gson GSON = new Gson();
    private static final Identifier BACKGROUND = Identifier.withDefaultNamespace("textures/gui/recipe_book.png");
    private static final int PANEL_WIDTH = 147, PANEL_HEIGHT = 166;

    public record Tab(String category, List<String> icons) {}
    public record HeatTooltip(int x, int y, int width, int height, String flag, String heated, String cold) {}
    public record MealTooltip(int slot, String stateKey, String label) {}
    public record Layout(String enabledWhen, int buttonX, int buttonY, String filterOn, String filterOff,
                         String filterOnHover, String filterOffHover, String filterLabel, List<Tab> tabs,
                         HeatTooltip heat, MealTooltip meal) {
        boolean valid(int width, int height, int slots) {
            if (enabledWhen == null || !enabledWhen.matches("[a-z0-9_.-]{1,64}")
                    || !rect(buttonX, buttonY, 20, 18, width, height)
                    || !id(filterOn) || !id(filterOff) || !id(filterOnHover) || !id(filterOffHover)
                    || filterLabel == null || filterLabel.length() > 128
                    || tabs == null || tabs.isEmpty() || tabs.size() > 5) return false;
            var categories = new HashSet<String>();
            for (var tab : tabs) {
                if (tab == null || tab.category == null || !tab.category.matches("[a-z0-9_.-]{1,64}")
                        || !categories.add(tab.category) || tab.icons == null || tab.icons.isEmpty()
                        || tab.icons.size() > 2 || !tab.icons.stream().allMatch(ManagedRecipeBook::id)) return false;
            }
            if (heat != null && (!rect(heat.x, heat.y, heat.width, heat.height, width, height)
                    || !key(heat.flag) || !key(heat.heated) || !key(heat.cold))) return false;
            return meal == null || meal.slot >= 0 && meal.slot < slots && key(meal.stateKey) && key(meal.label);
        }
    }
    private static boolean key(String value) { return value != null && value.matches("[a-zA-Z0-9_.-]{1,128}"); }
    private static boolean id(String value) {
        return value != null && value.length() <= 256 && Identifier.tryParse(value) != null && value.contains(":");
    }
    private static boolean rect(int x, int y, int w, int h, int width, int height) {
        return x >= 0 && y >= 0 && w > 0 && h > 0 && w <= width && h <= height && x <= width - w && y <= height - h;
    }
    private static boolean hit(double mx, double my, int x, int y, int w, int h) {
        return mx >= x && my >= y && mx < x + w && my < y + h;
    }
    private record EntryWire(String id, String group, String category, List<List<String>> ingredients,
                             int[] result, int[] container, boolean craftable) {}
    private record Message(int menu, long token, long generation, int[] inputs, int resultSlot,
                           Integer containerSlot, Map<String, int[]> items, List<EntryWire> recipes) {}
    record Reply(int menu, long token, int sequence, String id, boolean placed) {}
    private record Selection(int menu, long token, long generation, int sequence, String id, boolean all) {}
    private record Entry(String id, String group, String category, List<List<ItemStack>> ingredients,
                         ItemStack result, ItemStack container, boolean craftable) {}
    record Data(int menu, long token, long generation, int[] inputs, int resultSlot,
                        Integer containerSlot, Map<String, ItemStack> items, List<Entry> entries) {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayConnectionEvents.JOIN.register((listener, sender, client) -> {
            if (Companion.negotiated()) listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[]{1, 0})));
        });
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            byte[] bytes = packet.bytes();
            if (bytes.length < 3 || bytes[0] != 1 || (bytes[1] != 1 && bytes[1] != 4)) return;
            try {
                var json = JsonParser.parseString(new String(bytes, 2, bytes.length - 2, StandardCharsets.UTF_8));
                context.client().execute(() -> {
                    if (!Companion.negotiated() || !(context.client().gui.screen() instanceof PackScreen screen)) return;
                    try {
                        if (bytes[1] == 1) {
                            var data = decode(GSON.fromJson(json, Message.class), screen.getMenu());
                            if (data != null) screen.recipeBookData(data);
                        } else {
                            var reply = GSON.fromJson(json, Reply.class);
                            if (reply != null && id(reply.id)) screen.recipeBookReply(reply);
                        }
                    } catch (RuntimeException ignored) {}
                });
            } catch (RuntimeException ignored) {}
        });
    }

    private static ItemStack stack(int[] wire) {
        var client = Minecraft.getInstance();
        if (client.level == null || wire == null || wire.length == 0 || wire.length > 65536) return ItemStack.EMPTY;
        byte[] bytes = new byte[wire.length];
        for (int i = 0; i < wire.length; i++) {
            if (wire[i] < 0 || wire[i] > 255) return ItemStack.EMPTY;
            bytes[i] = (byte)wire[i];
        }
        var buffer = new RegistryFriendlyByteBuf(Unpooled.wrappedBuffer(bytes), client.level.registryAccess());
        try {
            var stack = ItemStack.OPTIONAL_UNTRUSTED_STREAM_CODEC.decode(buffer);
            return buffer.isReadable() ? ItemStack.EMPTY : stack;
        } catch (RuntimeException ignored) { return ItemStack.EMPTY; }
        finally { buffer.release(); }
    }

    private static Data decode(Message message, ChestMenu menu) {
        if (message == null || message.menu != menu.containerId || message.token <= 0 || message.generation < 0
                || message.inputs == null || message.inputs.length < 1 || message.inputs.length > 9
                || message.items == null || message.items.size() > 4096 || message.recipes == null
                || message.recipes.size() > 512) return null;
        int slots = menu.slots.size() - 36;
        var used = new HashSet<Integer>();
        for (int slot : message.inputs) if (slot < 0 || slot >= slots || !used.add(slot)) return null;
        if (message.resultSlot < 0 || message.resultSlot >= slots || !used.add(message.resultSlot)
                || message.containerSlot != null && (message.containerSlot < 0 || message.containerSlot >= slots
                || !used.add(message.containerSlot))) return null;
        var items = new HashMap<String, ItemStack>();
        for (var item : message.items.entrySet()) {
            if (!id(item.getKey())) return null;
            var decoded = stack(item.getValue());
            if (decoded.isEmpty()) return null;
            items.put(item.getKey(), decoded);
        }
        var entries = new ArrayList<Entry>();
        var ids = new HashSet<String>();
        for (var recipe : message.recipes) {
            if (recipe == null || !id(recipe.id) || !ids.add(recipe.id)
                    || recipe.group == null || recipe.group.length() > 128 || !key(recipe.category)
                    || recipe.ingredients == null || recipe.ingredients.isEmpty()
                    || recipe.ingredients.size() > message.inputs.length) return null;
            var result = stack(recipe.result);
            var container = recipe.container == null ? ItemStack.EMPTY : stack(recipe.container);
            if (result.isEmpty() || recipe.container != null && container.isEmpty()) return null;
            var ingredients = new ArrayList<List<ItemStack>>();
            for (var group : recipe.ingredients) {
                if (group == null || group.size() > 128) return null;
                var alternatives = new ArrayList<ItemStack>();
                for (var name : group) {
                    var item = items.get(name);
                    if (item == null) return null;
                    alternatives.add(item);
                }
                ingredients.add(List.copyOf(alternatives));
            }
            entries.add(new Entry(recipe.id, recipe.group, recipe.category, List.copyOf(ingredients),
                    result, container, recipe.craftable));
        }
        return new Data(message.menu, message.token, message.generation, message.inputs.clone(),
                message.resultSlot, message.containerSlot, Map.copyOf(items), List.copyOf(entries));
    }

    private static void send(byte[] bytes) {
        var client = Minecraft.getInstance();
        if (Companion.negotiated() && client.getConnection() != null)
            client.getConnection().send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
    }
    private static void query(int menu) { send(new byte[]{1, 2, (byte)menu}); }
    private static void select(Selection selection) {
        byte[] json = GSON.toJson(selection).getBytes(StandardCharsets.UTF_8);
        if (json.length > 1022) return;
        var bytes = new byte[json.length + 2];
        bytes[0] = 1; bytes[1] = 3;
        System.arraycopy(json, 0, bytes, 2, json.length);
        send(bytes);
    }
    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "managed_recipe_book"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    if (buf.readableBytes() > MAX_BYTES) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }

    static final class Panel {
        final Layout layout;
        final ChestMenu menu;
        final Font font;
        private final Runnable rebuild;
        private Data data;
        private AbstractButton toggle;
        private EditBox search;
        private boolean open, filter, narrow;
        private String searchText = "", category = "search", ghost, pending;
        private int page, sequence, ticks, x, y, left, top;
        private List<List<Entry>> expanded = List.of();
        private int expandedAt = -1;

        Panel(Layout layout, ChestMenu menu, Font font, Runnable rebuild) {
            this.layout = layout; this.menu = menu; this.font = font; this.rebuild = rebuild;
        }
        boolean visible() { return data != null && open; }
        boolean hideMenu() { return visible() && narrow; }
        int left(int width, int imageWidth) { return visible() && width >= 379
                ? 177 + (width - imageWidth - 200) / 2 : (width - imageWidth) / 2; }

        void init(int width, int height, int left, int top, Consumer<AbstractWidget> add) {
            this.left = left; this.top = top;
            narrow = width < 379;
            x = (width - PANEL_WIDTH) / 2 - (narrow ? 0 : 86);
            y = (height - PANEL_HEIGHT) / 2;
            toggle = new AbstractButton(left + layout.buttonX, top + layout.buttonY, 20, 18,
                    Component.translatable("gui.recipebook.toggleRecipes")) {
                @Override public void onPress(InputWithModifiers input) {
                    if (data == null) return;
                    open = !open;
                    expandedAt = -1;
                    if (open) query(menu.containerId);
                    rebuild.run();
                }
                @Override protected void extractContents(GuiGraphicsExtractor graphics) {
                    sprite(graphics, "recipe_book/button", getX(), getY(), 20, 18);
                }
                @Override protected void updateWidgetNarration(NarrationElementOutput out) { defaultButtonNarrationText(out); }
            };
            toggle.setVisible(data != null && !hideMenu());
            add.accept(toggle);
            if (visible()) {
                search = new EditBox(font, x + 25, y + 13, 80, 14, Component.translatable("gui.recipebook.search_hint"));
                search.setBordered(false);
                search.setMaxLength(50);
                search.setValue(searchText);
                search.setHint(Component.translatable("gui.recipebook.search_hint"));
                search.setResponder(text -> { searchText = text; page = 0; expandedAt = -1; });
                add.accept(search);
            } else search = null;
        }

        void accept(Data next) {
            if (next.menu != menu.containerId || data != null && data.token != next.token) return;
            if (data != null && data.generation != next.generation) { ghost = null; pending = null; expandedAt = -1; }
            data = next;
            if (toggle != null) toggle.setVisible(!hideMenu());
            page = Math.min(page, Math.max(0, (groups().size() - 1) / PAGE_SIZE));
            if (ghost != null && entry(ghost) == null) ghost = null;
        }
        void reply(Reply reply) {
            if (data == null || reply.menu != menu.containerId || reply.token != data.token
                    || reply.sequence != sequence || !reply.id.equals(pending)) return;
            ghost = reply.placed ? null : reply.id;
            pending = null;
            if (reply.placed && hideMenu()) { open = false; rebuild.run(); }
        }
        void tick(CompoundTag state) {
            if (state.getIntOr(layout.enabledWhen, 0) == 0) {
                if (data != null) { data = null; ghost = pending = null; open = false; rebuild.run(); }
                return;
            }
            if (++ticks % 20 == 1 && (data == null || visible())) query(menu.containerId);
        }
        private Entry entry(String id) {
            return data == null ? null : data.entries.stream().filter(r -> r.id.equals(id)).findFirst().orElse(null);
        }
        private List<List<Entry>> groups() {
            if (data == null) return List.of();
            var result = new LinkedHashMap<String, List<Entry>>();
            String q = searchText.toLowerCase(Locale.ROOT).trim();
            for (var recipe : data.entries) {
                if ((!category.equals("search") && !category.equals(recipe.category))
                        || filter && !recipe.craftable
                        || !q.isEmpty() && !recipe.result.getHoverName().getString().toLowerCase(Locale.ROOT).contains(q)
                        && !recipe.id.contains(q)) continue;
                var group = recipe.group.isEmpty() ? recipe.id : recipe.category + "/" + recipe.group;
                result.computeIfAbsent(group, ignored -> new ArrayList<>()).add(recipe);
            }
            return new ArrayList<>(result.values());
        }

        void background(GuiGraphicsExtractor graphics, int mx, int my) {
            if (!visible()) return;
            graphics.blit(GuiPipeline.TEXTURED, BACKGROUND, x, y, 1, 1, PANEL_WIDTH, PANEL_HEIGHT, 256, 256, 0xffffffff);
            String filterSprite = filter ? (hit(mx,my,x+110,y+12,26,16) ? layout.filterOnHover : layout.filterOn)
                    : (hit(mx,my,x+110,y+12,26,16) ? layout.filterOffHover : layout.filterOff);
            graphics.blitSprite(GuiPipeline.TEXTURED, Identifier.parse(filterSprite), x+110, y+12, 26, 16);
            if (hit(mx,my,x+110,y+12,26,16)) graphics.setTooltipForNextFrame(Component.translatable(
                    filter ? layout.filterLabel : "gui.recipebook.toggleRecipes.all"), mx, my);
            int tabIndex = 0;
            for (var tab : layout.tabs) {
                if (!tab.category.equals("search") && data.entries.stream().noneMatch(r -> r.category.equals(tab.category))) continue;
                int ty = y + 3 + 27 * tabIndex++;
                sprite(graphics, tab.category.equals(category) ? "recipe_book/tab_selected" : "recipe_book/tab", x - 30, ty, 35, 27);
                int offset = tab.icons.size() == 1 ? 9 : 2;
                for (String item : tab.icons) {
                    graphics.fakeItem(icon(item), x-30+offset, ty+5);
                    offset += 14;
                }
            }
            var groups = groups();
            int pages = Math.max(1, (groups.size()+PAGE_SIZE-1)/PAGE_SIZE);
            page = Math.min(page, pages - 1);
            for (int i = 0; i < PAGE_SIZE && page*PAGE_SIZE+i < groups.size(); i++) {
                var choices = groups.get(page*PAGE_SIZE+i);
                var recipe = choices.get((ticks/30) % choices.size());
                int rx = x+11+(i%5)*25, ry=y+31+(i/5)*25;
                tile(graphics, recipe, choices.size()>1, rx,ry,mx,my);
            }
            if (pages > 1) {
                if (page > 0) sprite(graphics, "recipe_book/page_backward", x+38,y+137,12,17);
                if (page+1 < pages) sprite(graphics, "recipe_book/page_forward", x+93,y+137,12,17);
                graphics.centeredText(font, Component.translatable("gui.recipebook.page",page+1,pages), x+73,y+141,0xffffffff);
            }
            if (expandedAt >= 0 && !expanded.isEmpty()) {
                int startX=x+6, startY=y+31;
                graphics.fill(startX,startY,x+141,startY+27*((expanded.size()+4)/5),0xff303030);
                for (int i=0;i<expanded.size();i++) tile(graphics, expanded.get(i).getFirst(), false,
                        startX+3+(i%5)*26,startY+2+(i/5)*27,mx,my);
            }
        }
        private void tile(GuiGraphicsExtractor graphics, Entry recipe, boolean many, int rx, int ry, int mx, int my) {
            sprite(graphics, "recipe_book/slot_" + (many ? "many_" : "") + (recipe.craftable ? "craftable" : "uncraftable"), rx, ry, 25, 25);
            graphics.fakeItem(recipe.result, rx+4, ry+4);
            graphics.itemDecorations(font, recipe.result, rx+4, ry+4);
            if (hit(mx,my,rx,ry,25,25)) {
                var lines = new ArrayList<Component>();
                lines.add(recipe.result.getHoverName());
                if (!recipe.container.isEmpty() && layout.meal != null)
                    lines.add(Component.translatable(layout.meal.label, recipe.container.getHoverName()).withStyle(ChatFormatting.GRAY));
                if (many) lines.add(Component.translatable("gui.recipebook.moreRecipes").withStyle(ChatFormatting.GRAY));
                graphics.setComponentTooltipForNextFrame(font, lines, mx, my);
            }
        }
        private ItemStack icon(String id) {
            var stack = data.items.get(id);
            if (stack != null) return stack;
            var identifier = Identifier.parse(id);
            var nativeItem = BuiltInRegistries.ITEM.getOptional(identifier);
            if (nativeItem.isPresent()) return new ItemStack(nativeItem.get());
            var custom = new ItemStack(Items.PAPER);
            custom.set(DataComponents.ITEM_MODEL, identifier);
            return custom;
        }
        private void place(Entry recipe, boolean all) {
            if (data == null || pending != null || !menu.getCarried().isEmpty()) return;
            pending = recipe.id;
            select(new Selection(menu.containerId,data.token,data.generation,++sequence,recipe.id,all));
        }
        boolean contains(double mx, double my) {
            return visible() && hit(mx,my,x-30,y,177,PANEL_HEIGHT);
        }
        boolean click(MouseButtonEvent event) {
            if (!visible()) return false;
            double mx=event.x(), my=event.y();
            if (search != null && hit(mx,my,search.getX(),search.getY(),search.getWidth(),search.getHeight())) return false;
            if (!contains(mx,my)) return hideMenu();
            if (event.button()!=InputConstants.MOUSE_BUTTON_LEFT && event.button()!=InputConstants.MOUSE_BUTTON_RIGHT) return true;
            if (expandedAt >= 0) {
                int cellX=(int)(mx-(x+9)), cellY=(int)(my-(y+33));
                if (cellX >= 0 && cellX < 130 && cellY >= 0 && cellX%26<25 && cellY%27<25) {
                    int index=cellX/26+5*(cellY/27);
                    if (index<expanded.size()) place(expanded.get(index).getFirst(),event.hasShiftDown());
                }
                expandedAt=-1;
                return true;
            }
            if (hit(mx,my,x+110,y+12,26,16)) { filter=!filter; page=0; return true; }
            int t=0;
            for (var tab:layout.tabs) {
                if (!tab.category.equals("search") && data.entries.stream().noneMatch(r->r.category.equals(tab.category))) continue;
                if (hit(mx,my,x-30,y+3+27*t++,30,27)) { category=tab.category; page=0; return true; }
            }
            var groups=groups();
            if (hit(mx,my,x+38,y+137,12,17) && page>0) { page--; return true; }
            if (hit(mx,my,x+93,y+137,12,17) && (page+1)*PAGE_SIZE<groups.size()) { page++; return true; }
            int dx=(int)(mx-(x+11)), dy=(int)(my-(y+31));
            if (mx>=x+11 && my>=y+31 && dx<125 && dy<100) {
                int index=page*PAGE_SIZE+dx/25+5*(dy/25);
                if(index<groups.size()) {
                    var group=groups.get(index);
                    if(event.button()==InputConstants.MOUSE_BUTTON_RIGHT && group.size()>1) {
                        expanded=group.stream().map(List::of).toList(); expandedAt=index;
                    } else place(group.get((ticks/30)%group.size()),event.hasShiftDown());
                }
            }
            return true;
        }
        boolean escape(KeyEvent event) {
            if (visible() && event.key()==256) { open=false; expandedAt=-1; rebuild.run(); return true; }
            return false;
        }
        void clearGhost(int slot) {
            if (data != null && Arrays.stream(data.inputs).anyMatch(i -> i == slot)) ghost = null;
        }
        boolean ghostAndTooltips(GuiGraphicsExtractor graphics, int mx, int my, CompoundTag state) {
            if (hideMenu()) return false;
            boolean tooltip = false;
            var recipe=entry(ghost);
            if (visible() && recipe!=null) {
                for (int i=0;i<recipe.ingredients.size();i++) {
                    var alternatives=recipe.ingredients.get(i);
                    if(!alternatives.isEmpty()) tooltip |= drawGhost(graphics,menu.getSlot(data.inputs[i]),
                            alternatives.get((ticks/30)%alternatives.size()),mx,my);
                }
                if (!recipe.result.isEmpty()) tooltip |= drawGhost(graphics,menu.getSlot(data.resultSlot),recipe.result,mx,my);
                if(data.containerSlot!=null && !recipe.container.isEmpty())
                    tooltip |= drawGhost(graphics,menu.getSlot(data.containerSlot),recipe.container,mx,my);
            }
            if(layout.heat!=null && hit(mx,my,left+layout.heat.x,top+layout.heat.y,layout.heat.width,layout.heat.height)) {
                graphics.setTooltipForNextFrame(Component.translatable(state.getIntOr(layout.heat.flag,0)!=0
                        ? layout.heat.heated : layout.heat.cold),mx,my);
                return true;
            }
            if(layout.meal!=null && menu.getCarried().isEmpty()) {
                var slot=menu.getSlot(layout.meal.slot);
                if(slot.hasItem() && hit(mx,my,left+slot.x,top+slot.y,16,16)) {
                    var lines=new ArrayList<Component>();
                    lines.add(slot.getItem().getHoverName());
                    String serving=state.getStringOr(layout.meal.stateKey,"");
                    if(id(serving)) {
                        var item=Identifier.parse(serving);
                        Component name=BuiltInRegistries.ITEM.getOptional(item)
                                .map(i->new ItemStack(i).getHoverName())
                                .orElseGet(()->Component.translatable("item."+item.getNamespace()+"."+item.getPath().replace('/','.')));
                        lines.add(Component.translatable(layout.meal.label,name).withStyle(ChatFormatting.GRAY));
                    }
                    // The slot has already queued its ordinary item tooltip.
                    graphics.setTooltipForNextFrame(font,lines.stream().map(Component::getVisualOrderText).toList(),
                            DefaultTooltipPositioner.INSTANCE,mx,my,true);
                    return true;
                }
            }
            return tooltip;
        }
        private boolean drawGhost(GuiGraphicsExtractor graphics, Slot slot, ItemStack stack, int mx, int my) {
            if(slot.hasItem()) return false;
            int sx=left+slot.x, sy=top+slot.y;
            graphics.fill(sx,sy,sx+16,sy+16,0x30ff0000);
            graphics.fakeItem(stack,sx,sy);
            graphics.fill(sx,sy,sx+16,sy+16,0x30ffffff);
            if(!hit(mx,my,sx,sy,16,16)) return false;
            graphics.setTooltipForNextFrame(font,stack,mx,my);
            return true;
        }
        private static void sprite(GuiGraphicsExtractor graphics, String path, int x,int y,int w,int h) {
            graphics.blitSprite(GuiPipeline.TEXTURED, Identifier.withDefaultNamespace(path),x,y,w,h);
        }
    }
}
