package dev.moddedmc.companion;

import dev.moddedmc.companion.mixin.OptionsAccessor;
import dev.moddedmc.companion.mixin.InventoryWidgetPosition;
import dev.moddedmc.companion.mixin.KeyMappingAccessor;
import dev.moddedmc.companion.mixin.KeyCategoryAccessor;
import dev.moddedmc.companion.rig.DisplayRigs;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientConfigurationConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.CameraType;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.gui.screens.inventory.MerchantScreen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.gui.components.AbstractButton;
import net.minecraft.client.gui.components.ImageButton;
import net.minecraft.client.gui.narration.NarrationElementOutput;
import net.minecraft.client.input.InputWithModifiers;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.gui.components.Tooltip;
import net.minecraft.client.gui.components.WidgetSprites;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.gui.screens.inventory.InventoryScreen;
import net.minecraft.client.gui.screens.inventory.CreativeModeInventoryScreen;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemUseAnimation;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.player.Input;
import net.minecraft.world.item.component.SwingAnimation;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.EntityHitResult;

public final class PlayerActions {
    private static final int VERSION = 1, PRESSED = 1, HELD = 2, RELEASED = 4;
    private static final int MAX_ACTIONS = 128, MAX_PACKET = 42000;
    private static volatile boolean enabled;
    private static final ActionKeyMappings keys = new ActionKeyMappings();
    private static final Map<String, Binding> active = new LinkedHashMap<>();
    private static final Map<String, Definition> mounted = new HashMap<>();
    private static final String ATTACK = "moddedmc:mounted_attack", USE = "moddedmc:mounted_use";
    private static final String INVENTORY = "moddedmc:mounted_inventory";
    private static final String[] DIRECTIONS = {"forward", "back", "left", "right"};
    private static final String INVENTORY_BUTTON = "moddedmc:inventory_button/";
    private static final String WORN_INVENTORY = "moddedmc:worn_inventory/";
    private static final String WORN_INVENTORY_UNLOCKED = "moddedmc:worn_inventory_unlocked/";
    private record WornInventory(Definition action, boolean lockDisplay) {}
    private static final Map<Identifier, WornInventory> wornInventories = new HashMap<>();
    private static Screen wornRequestScreen;
    private static boolean wornRequestPending;
    private static final String ATTACK_CLICK = "moddedmc:attack_click/";
    private static final Map<Identifier, Definition> attackClicks = new HashMap<>();
    private static final String ACTIVE_USE_ATTACK = "moddedmc:active_use_attack/";
    private static final Map<Identifier, Definition> activeUseAttack = new HashMap<>();
    private static final String ITEM_ATTACK = "moddedmc:item_attack/";
    private static final String ITEM_SCROLL = "moddedmc:shift_scroll/";
    private static final String ITEM_CTRL_SCROLL = "moddedmc:ctrl_scroll/";
    private static final String ITEM_CTRL_USE = "moddedmc:ctrl_use/";
    private static final Map<Identifier, Definition> itemCtrlUse = new HashMap<>();
    private static final String MERCHANT_KEY = "moddedmc:merchant/";
    private static final String CYCLE_TRADES = "easy_villagers:cycle_trades";
    private static final Identifier CYCLE_TEXTURE =
            Identifier.fromNamespaceAndPath("easy_villagers", "textures/gui/container/arrow_button.png");
    private static final Map<ItemScroll, Definition> itemScroll = new HashMap<>();
    private static final Map<ItemAttack, Definition> passengerAttack = new HashMap<>();
    private static final List<InventoryButton> inventoryButtons = new ArrayList<>();
    // Optional ordinary action bound to the attack mapping only for one
    // server-identified mount. Older clients ignore this unknown mapping.
    private static final String MOUNT_ATTACK_KIND = "moddedmc:mounted_attack/";
    private static final Map<Identifier, Definition> mountAttacks = new HashMap<>();
    private static boolean clickedMountAttack;
    private static final String BUILTIN_KEY = "moddedmc:mounted";
    private static final String MOUNTED_USE_KEY = "moddedmc:mounted_use";
    private static final String MOUNTED_JUMP_KEY = "moddedmc:mounted_jump";
    private static final MountedInput mountedInput = new MountedInput();
    private static final Map<String, Definition> mountControls = new HashMap<>();
    private static final MountedInput scopedInput = new MountedInput();
    private static Entity scopedMount;
    private static ItemDisplay scopedMarker;
    private static int markerRetry;
    private static int mountTipsUntil;
    private static int scopedScroll;
    private static final ArrayDeque<Integer> directDetents = new ArrayDeque<>();
    private static boolean scopedAiming, scopedClick;
    private static CameraType savedCamera;
    private static int queriedVehicle;
    private static boolean confirmedVehicle;
    private static boolean mountReplyReceived;
    private static int queryTicks;
    private static SneakAction sneakAction;
    private static int boostTicks;
    private static int boostGrace;
    private static int lastBoneReportTick = Integer.MIN_VALUE;
    private static int lastBoneReportEntity = -1;
    private static final Properties saved = new Properties();
    private static final java.nio.file.Path SAVE = FabricLoader.getInstance().getConfigDir()
            .resolve("moddedmc-player-actions.properties");

    static void negotiated(boolean value) { enabled = value; }

    static void register() {
        try (var input = Files.newInputStream(SAVE)) { saved.load(input); }
        catch (IOException ignored) {}
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientConfigurationConnectionEvents.INIT.register((listener, client) -> enabled = false);
        ClientPlayConnectionEvents.JOIN.register((listener, sender, client) -> {
            MultipartTargeting.clear();
            WideMenuCounts.clear();
            clearBindings(client);
            resetMounted();
            boostTicks = 0;
            lastBoneReportTick = Integer.MIN_VALUE;
            lastBoneReportEntity = -1;
            if (enabled) {
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[] {VERSION, 0})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[] {VERSION, 9})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[] {VERSION, 12})));
                listener.send(new ServerboundCustomPayloadPacket(new Packet(new byte[] {VERSION, 14})));
            }
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> {
            MultipartTargeting.clear();
            WideMenuCounts.clear();
            clearBindings(client);
            resetMounted();
            boostTicks = 0;
            enabled = false;
        });
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            byte[] bytes = packet.bytes();
            if (bytes.length >= 2 && bytes[0] == VERSION && bytes[1] == 32) {
                context.client().execute(() -> {
                    if (enabled) WideMenuCounts.receive(context.client(), bytes);
                });
                return;
            }
            if (bytes.length >= 23 && bytes[0] == VERSION && bytes[1] == 7) {
                context.client().execute(() -> {
                    if (enabled) MultipartTargeting.receive(context.client(), bytes);
                });
                return;
            }
            if (bytes.length == 6 && bytes[0] == VERSION && bytes[1] == 5) {
                int ticks = ByteBuffer.wrap(bytes, 2, 4).getInt();
                context.client().execute(() -> {
                    if (enabled && ticks >= 0 && ticks <= 1200) {
                        boostTicks = ticks;
                        boostGrace = 5;
                    }
                });
                return;
            }
            if (bytes.length == 7 && bytes[0] == VERSION && bytes[1] == 4) {
                int id = ByteBuffer.wrap(bytes, 2, 4).getInt();
                boolean allowed = bytes[6] == 1;
                context.client().execute(() -> {
                    if (enabled && queriedVehicle == id && vehicleId(context.client()) == id) {
                        confirmedVehicle = allowed;
                        mountReplyReceived = true;
                    }
                });
                return;
            }
            var actions = decode(packet.bytes());
            if (actions != null) context.client().execute(() -> {
                if (enabled && context.client().getConnection() != null) install(context.client(), actions);
            });
        });
        ClientTickEvents.START_CLIENT_TICK.register(PlayerActions::tickActiveUseAttack);
        ClientTickEvents.START_CLIENT_TICK.register(PlayerActions::tickMounted);
        ClientTickEvents.END_CLIENT_TICK.register(PlayerActions::tick);
    }

    /** Send one aggregated pointer frame for the current leased vehicle. */
    public static void sendMountedPointer(Minecraft client, Entity mount, float x, float y, int wheel) {
        if (!enabled || client.getConnection() == null) return;
        UUID uuid = mount.getUUID();
        var data = ByteBuffer.allocate(31).put((byte) VERSION).put((byte) 13)
                .putInt(mount.getId()).putLong(uuid.getMostSignificantBits()).putLong(uuid.getLeastSignificantBits())
                .putFloat(x).putFloat(y).put((byte) wheel);
        client.getConnection().send(new ServerboundCustomPayloadPacket(new Packet(data.array())));
    }

    private record Definition(String id, String translation, String key, int phases, boolean targeted, boolean hover) {}

    private record InventoryButton(Definition action, int x, int y, int creativeX, int creativeY) {
        static InventoryButton parse(Definition action) {
            if (action.targeted || action.phases != PRESSED) return null;
            String[] fields = action.key.substring(INVENTORY_BUTTON.length()).split("/", -1);
            if (fields.length != 4) return null;
            var offsets = new int[4];
            for (int i = 0; i < offsets.length; i++) {
                try {
                    offsets[i] = Integer.parseInt(fields[i]);
                } catch (NumberFormatException e) {
                    return null;
                }
                if (offsets[i] < -1024 || offsets[i] > 1024) return null;
            }
            return new InventoryButton(action, offsets[0], offsets[1], offsets[2], offsets[3]);
        }
    }

    public static List<InventoryWidget> inventoryWidgets(Screen screen) {
        if (!enabled || !(screen instanceof InventoryScreen || screen instanceof CreativeModeInventoryScreen)) {
            return List.of();
        }
        var container = (AbstractContainerScreen<?>) screen;
        return inventoryButtons.stream().map(definition -> new InventoryWidget(container, definition)).toList();
    }

    public static final class InventoryWidget extends ImageButton {
        private final AbstractContainerScreen<?> screen;
        private final InventoryButton definition;

        private InventoryWidget(AbstractContainerScreen<?> screen, InventoryButton definition) {
            this(screen, definition, Identifier.parse(definition.action.id).withPrefix("inventory_button/"));
        }

        private InventoryWidget(AbstractContainerScreen<?> screen, InventoryButton definition, Identifier sprite) {
            super(0, 0, 16, 16, new WidgetSprites(sprite, sprite.withSuffix("_highlighted")), widget -> {
                var client = Minecraft.getInstance();
                if (enabled && client.getConnection() != null && client.gui.screen() == screen
                        && inventoryButtons.contains(definition)) {
                    send(client, definition.action, PRESSED);
                }
            }, Component.translatable(definition.action.translation));
            this.screen = screen;
            this.definition = definition;
            setTooltip(Tooltip.create(getMessage()));
            updatePosition();
        }

        public void updatePosition() {
            boolean creative = screen instanceof CreativeModeInventoryScreen;
            visible = !creative || ((CreativeModeInventoryScreen) screen).isInventoryOpen();
            var position = (InventoryWidgetPosition) screen;
            setX(position.moddedmc$left() + (creative ? definition.creativeX : definition.x));
            setY(position.moddedmc$top() + (creative ? definition.creativeY : definition.y));
        }
    }

    record AttackClick(Identifier model) {
        static AttackClick parse(String key, boolean targeted, int phases) {
            if (!key.startsWith(ATTACK_CLICK) || !targeted || phases != PRESSED) return null;
            var model = Identifier.tryParse(key.substring(ATTACK_CLICK.length()));
            return model == null || model.getNamespace().equals("minecraft") ? null : new AttackClick(model);
        }
    }

    private static boolean attackTargetWithHeldItem(Minecraft client) {
        var player = client.player;
        if (!enabled || attackClicks.isEmpty() || player == null || !player.isAlive()
                || player.isSpectator() || player.isBlocking() || client.gui.screen() != null
                || client.getConnection() == null || !(client.hitResult instanceof EntityHitResult)) return false;
        var model = player.getMainHandItem().get(DataComponents.ITEM_MODEL);
        var action = model == null ? null : attackClicks.get(model);
        if (action == null) return false;
        send(client, action, PRESSED);
        player.swing(InteractionHand.MAIN_HAND, SwingAnimation.DEFAULT, false);
        return true;
    }

    private static void tickActiveUseAttack(Minecraft client) {
        var player = client.player;
        if (!enabled || activeUseAttack.isEmpty() || player == null || !player.isAlive()
                || player.isSpectator() || !player.isUsingItem() || client.gui.screen() != null
                || client.getConnection() == null) return;
        var model = player.getUseItem().get(DataComponents.ITEM_MODEL);
        var action = model == null ? null : activeUseAttack.get(model);
        if (action == null) return;
        boolean clicked = client.options.keyAttack.consumeClick();
        while (client.options.keyAttack.consumeClick()) {}
        if (clicked) send(client, action, PRESSED);
    }

    private record ItemScroll(Identifier model, char step, boolean control) {
        static ItemScroll parse(Definition action) {
            if (action.targeted || action.hover || action.phases != PRESSED) return null;
            boolean control = action.key.startsWith(ITEM_CTRL_SCROLL);
            String binding = action.key.substring((control ? ITEM_CTRL_SCROLL : ITEM_SCROLL).length());
            int suffix = binding.lastIndexOf('/');
            if (suffix <= 0 || suffix != binding.length() - 2) return null;
            char step = binding.charAt(suffix + 1);
            if (step != '+' && step != '-' && !(control && step == '~')) return null;
            var model = Identifier.tryParse(binding.substring(0, suffix));
            return model == null ? null : new ItemScroll(model, step, control);
        }
    }

    public static boolean scrollHeldItem(double vertical) {
        if (!enabled || vertical == 0 || !Double.isFinite(vertical) || itemScroll.isEmpty()) return false;
        var client = Minecraft.getInstance();
        var player = client.player;
        if (client.gui.screen() != null || client.getConnection() == null || player == null
                || !player.isAlive()) return false;
        var model = player.getMainHandItem().get(DataComponents.ITEM_MODEL);
        if (model == null) return false;
        char step = vertical > 0 ? '+' : '-';
        if (client.hasControlDown()) {
            var action = itemScroll.get(new ItemScroll(model, step, true));
            if (action != null && !player.isSpectator()) {
                // Positive fractional motion means a face step, but not a
                // distance step; the server knows which phase the tool is in.
                double magnitude = Math.abs(vertical);
                double steps = vertical > 0 ? Math.floor(magnitude) : Math.ceil(magnitude);
                for (int i = 0, limit = (int) Math.min(steps, 16); i < limit; i++) send(client, action, PRESSED);
                if (vertical > 0 && magnitude != steps && steps < 16) {
                    var fraction = itemScroll.get(new ItemScroll(model, '~', true));
                    if (fraction != null) send(client, fraction, PRESSED);
                }
                return true;
            }
        }
        var action = player.isShiftKeyDown() ? itemScroll.get(new ItemScroll(model, step, false)) : null;
        if (action == null) return false;
        send(client, action, PRESSED);
        return true;
    }

    public static boolean controlUseHeldItem(Minecraft client) {
        var player = client.player;
        if (!enabled || itemCtrlUse.isEmpty() || !client.hasControlDown()
                || player == null || !player.isAlive() || player.isSpectator()
                || player.isShiftKeyDown() || client.gui.screen() != null || client.getConnection() == null) return false;
        var model = player.getMainHandItem().get(DataComponents.ITEM_MODEL);
        var action = model == null ? null : itemCtrlUse.get(model);
        if (action == null) return false;
        send(client, action, PRESSED);
        return true;
    }

    record ItemAttack(Identifier model, Identifier passenger) {
        static ItemAttack parse(String key, boolean targeted, int phases) {
            if (!key.startsWith(ITEM_ATTACK) || targeted || phases != PRESSED) return null;
            String binding = key.substring(ITEM_ATTACK.length());
            int slash = binding.lastIndexOf('/');
            if (slash <= 0 || slash == binding.length() - 1) return null;
            var model = Identifier.tryParse(binding.substring(0, slash));
            var passenger = Identifier.tryParse(binding.substring(slash + 1));
            return model == null || passenger == null ? null : new ItemAttack(model, passenger);
        }
    }

    public static boolean attackHeldItem(Minecraft client) {
        if (attackTargetWithHeldItem(client)) return true;
        var player = client.player;
        if (!enabled || passengerAttack.isEmpty() || client.getConnection() == null || player == null
                || client.gui.screen() != null || player.isBlocking() || player.isSpectator() || !player.isAlive() || !player.isVehicle()) return false;
        var model = player.getMainHandItem().get(DataComponents.ITEM_MODEL);
        if (model == null) return false;
        for (var passenger : player.getPassengers()) {
            var type = BuiltInRegistries.ENTITY_TYPE.getKey(passenger.getType());
            var action = passengerAttack.get(new ItemAttack(model, type));
            if (action != null) {
                send(client, action, PRESSED);
                return true;
            }
        }
        return false;
    }

    private record SneakAction(Entity vehicle, int tick, String id) {}

    private static List<Definition> decode(byte[] bytes) {
        try {
            var data = ByteBuffer.wrap(bytes);
            if (data.get() != VERSION || data.get() != 1) return null;
            int count = Short.toUnsignedInt(data.getShort());
            if (count > MAX_ACTIONS) return null;
            var result = new ArrayList<Definition>();
            var ids = new java.util.HashSet<String>();
            for (int i = 0; i < count; i++) {
                String id = field(data), translation = field(data), key = field(data);
                int phases = Byte.toUnsignedInt(data.get());
                boolean targeted = (phases & 128) != 0;
                boolean hover = (phases & 64) != 0;
                phases &= 63;
                if (!id.matches("[a-z0-9_.-]+:[a-z0-9_./-]+") || !ids.add(id)
                        || id.length() > 128 || translation.isEmpty() || translation.length() > 128
                        || key.isEmpty() || key.length() > 64 || phases == 0 || (phases & ~7) != 0) return null;
                if (targeted && hover) return null;
                result.add(new Definition(id, translation, key, phases, targeted, hover));
            }
            return data.hasRemaining() ? null : result;
        } catch (RuntimeException invalid) { return null; }
    }

    private static String field(ByteBuffer data) {
        byte[] bytes = new byte[Byte.toUnsignedInt(data.get())];
        data.get(bytes);
        return new String(bytes, StandardCharsets.UTF_8);
    }

    private static void install(Minecraft client, List<Definition> definitions) {
        clearBindings(client);
        resetMounted();
        var mappings = new ArrayList<>(Arrays.asList(client.options.keyMappings));
        for (var action : definitions) {
            if (action.id.equals(SoulCandles.ACTION)) {
                SoulCandles.enabled = true;
                continue;
            }
            if (action.key.startsWith(ATTACK_CLICK)) {
                var binding = AttackClick.parse(action.key, action.targeted, action.phases);
                if (binding != null) attackClicks.putIfAbsent(binding.model, action);
                continue;
            }
            if (action.key.startsWith(ACTIVE_USE_ATTACK)) {
                var model = Identifier.tryParse(action.key.substring(ACTIVE_USE_ATTACK.length()));
                if (model != null && !model.getNamespace().equals("minecraft")
                        && !action.targeted && action.phases == PRESSED) {
                    activeUseAttack.putIfAbsent(model, action);
                }
                continue;
            }
            if (action.key.startsWith(ITEM_ATTACK)) {
                var binding = ItemAttack.parse(action.key, action.targeted, action.phases);
                if (binding != null) passengerAttack.putIfAbsent(binding, action);
                continue;
            }
            if (action.key.startsWith(ITEM_CTRL_USE)) {
                var model = Identifier.tryParse(action.key.substring(ITEM_CTRL_USE.length()));
                if (model != null && !model.getNamespace().equals("minecraft")
                        && !action.targeted && !action.hover && action.phases == PRESSED) {
                    itemCtrlUse.putIfAbsent(model, action);
                }
                continue;
            }
            if (action.key.startsWith(ITEM_SCROLL) || action.key.startsWith(ITEM_CTRL_SCROLL)) {
                var binding = ItemScroll.parse(action);
                if (binding != null) itemScroll.putIfAbsent(binding, action);
                continue;
            }
            if (action.key.startsWith(WORN_INVENTORY) || action.key.startsWith(WORN_INVENTORY_UNLOCKED)) {
                boolean lockDisplay = action.key.startsWith(WORN_INVENTORY);
                var raw = action.key.substring((lockDisplay ? WORN_INVENTORY : WORN_INVENTORY_UNLOCKED).length());
                var item = Identifier.tryParse(raw);
                if (item != null && raw.equals(item.toString())
                        && !item.getNamespace().equals("minecraft")
                        && !action.targeted && !action.hover && action.phases == PRESSED) {
                    wornInventories.putIfAbsent(item, new WornInventory(action, lockDisplay));
                }
                continue;
            }
            if (action.key.startsWith(INVENTORY_BUTTON)) {
                var button = InventoryButton.parse(action);
                if (button != null) inventoryButtons.add(button);
                continue;
            }
            if (action.key.equals("moddedmc:mount_control")) {
                if (!action.targeted) mountControls.put(action.id, action);
                continue;
            }
            if (action.key.startsWith(MOUNT_ATTACK_KIND)) {
                var text = action.key.substring(MOUNT_ATTACK_KIND.length());
                var kind = Identifier.tryParse(text);
                if (!action.targeted && !action.hover && kind != null && text.equals(kind.toString())
                        && !kind.getNamespace().equals("minecraft") && (action.phases & PRESSED) != 0) {
                    mountAttacks.putIfAbsent(kind, action);
                }
                continue;
            }
            if (action.key.equals(BUILTIN_KEY)) {
                if (action.id.equals(ATTACK) || action.id.equals(USE) || action.id.equals(INVENTORY)
                        || Arrays.stream(DIRECTIONS).anyMatch(dir -> action.id.equals("moddedmc:double_tap/" + dir))) {
                    mounted.put(action.id, action);
                }
                continue;
            }
            boolean merchant = action.key.startsWith(MERCHANT_KEY);
            if (merchant && (action.targeted || action.phases != PRESSED)) continue;
            if (action.key.equals(MOUNTED_USE_KEY) || action.key.equals(MOUNTED_JUMP_KEY)) {
                var mapping = action.key.equals(MOUNTED_USE_KEY) ? client.options.keyUse : client.options.keyJump;
                active.put(action.id, new Binding(action, mapping, false, false, true));
                continue;
            }
            boolean ctrl = action.key.startsWith("ctrl+");
            boolean alt = action.key.startsWith("alt+");
            String keyName = merchant ? action.key.substring(MERCHANT_KEY.length())
                    : ctrl ? action.key.substring(5) : alt ? action.key.substring(4) : action.key;
            var mapping = keys.add(action.id, action.translation, keyName, saved, mappings);
            if (mapping == null) continue;
            if (action.id.equals(AutoWalk.ACTION)) AutoWalk.bind(mapping, saved);
            else if (action.id.equals(BackKey.ACTION)) BackKey.bind(mapping);
            else active.put(action.id, new Binding(action, mapping, ctrl, alt, false));
        }
        ((OptionsAccessor) client.options).moddedmc$setKeyMappings(mappings.toArray(KeyMapping[]::new));
        KeyMapping.resetMapping();
        var screen = client.gui.screen();
        if (!inventoryButtons.isEmpty()
                && (screen instanceof InventoryScreen || screen instanceof CreativeModeInventoryScreen)) {
            screen.resize(screen.width, screen.height);
        }
    }

    private static void clearBindings(Minecraft client) {
        persist();
        AutoWalk.clear(client);
        BackKey.bind(null);
        SoulCandles.enabled = false;
        active.clear();
        inventoryButtons.clear();
        wornInventories.clear();
        wornRequestScreen = null;
        wornRequestPending = false;
        itemScroll.clear();
        itemCtrlUse.clear();
        passengerAttack.clear();
        attackClicks.clear();
        activeUseAttack.clear();
        mountControls.clear();
        if (keys.isEmpty()) return;
        var mappings = new ArrayList<>(Arrays.asList(client.options.keyMappings));
        keys.clear(mappings, KeyMappingAccessor.moddedmc$getAll(), KeyCategoryAccessor.moddedmc$getSortOrder());
        ((OptionsAccessor) client.options).moddedmc$setKeyMappings(mappings.toArray(KeyMapping[]::new));
    }

    private static void resetMounted() {
        mounted.clear();
        mountAttacks.clear();
        clickedMountAttack = false;
        clearScoped(Minecraft.getInstance());
        queriedVehicle = 0;
        confirmedVehicle = false;
        mountReplyReceived = false;
        queryTicks = 0;
        sneakAction = null;
        mountedInput.reset();
    }

    private static int vehicleId(Minecraft client) {
        if (client.player == null || !client.player.isAlive() || client.player.getVehicle() == null) return 0;
        return client.player.getVehicle().getId();
    }

    private static String mountedSneakAction(LocalPlayer player) {
        Entity mount = player.getVehicle();
        if (!enabled || mount == null || mount.getFirstPassenger() != player) return "";
        if (sneakAction == null || sneakAction.vehicle() != mount || sneakAction.tick() != player.tickCount) {
            var action = displaySneakAction(mount);
            sneakAction = new SneakAction(mount, player.tickCount, active.containsKey(action) ? action : "");
        }
        return sneakAction.id();
    }

    /** A rig can route the controlling passenger's sneak key to a mounted action. */
    private static String displaySneakAction(Entity mount) {
        var level = Minecraft.getInstance().level;
        if (level == null || mount.level() != level) return "";
        for (Entity entity : level.entitiesForRendering()) {
            if (!(entity instanceof ItemDisplay display) || display.isRemoved() || display.itemRenderState() == null) continue;
            var data = display.itemRenderState().itemStack().get(DataComponents.CUSTOM_DATA);
            if (data == null) continue;
            var tag = data.copyTag();
            if (tag.getIntOr("moddedmc:rig_mount", -1) == mount.getId()) {
                var action = tag.getStringOr("moddedmc:rig_sneak_action", "");
                if (!action.isEmpty()) return action;
            }
        }
        return "";
    }

    public static Input ridingInput(LocalPlayer player, Input input) {
        if (!input.shift() || mountedSneakAction(player).isEmpty()) return input;
        return new Input(input.forward(), input.backward(), input.left(), input.right(),
                input.jump(), false, input.sprint());
    }

    private static boolean mountedEligible(Minecraft client) {
        return enabled && client.getConnection() != null && confirmedVehicle
                && queriedVehicle != 0 && queriedVehicle == vehicleId(client)
                && client.gui.screen() == null;
    }

    private static Definition matchingMountAttack(Minecraft client) {
        if (!enabled || client.getConnection() == null || mountAttacks.isEmpty() || client.player == null
                || !client.player.isAlive() || client.gui.screen() != null) return null;
        var vehicle = client.player.getVehicle();
        if (vehicle == null || vehicle.getFirstPassenger() != client.player) return null;
        return mountAttacks.get(MobPresentation.registryIdentity(vehicle));
    }

    public static boolean suppressAttack(Minecraft client) {
        return matchingMountAttack(client) != null || mountedEligible(client) && mounted.containsKey(ATTACK);
    }

    public static boolean suppressAttackPress(Minecraft client) {
        if (matchingMountAttack(client) != null) {
            // Vanilla may have consumed a quick click before the mounted tick.
            clickedMountAttack = true;
            return true;
        }
        return mountedEligible(client) && mounted.containsKey(ATTACK);
    }

    public static boolean suppressUse(Minecraft client) {
        if (scopedUse(client) != null) {
            scopedClick = true;
            return true;
        }
        if (mountedEligible(client) && mounted.containsKey(USE)) return true;
        if (!enabled || client.getConnection() == null) return false;
        var binding = active.get(dev.moddedmc.companion.rig.MountedView.offeredUse(client));
        if (binding == null || !binding.eligible(client)) return false;
        // Vanilla can dispatch a click that started and ended before the
        // action tick. Capture it once, then let the action tick release it.
        if (!binding.down) {
            send(client, binding.definition, PRESSED);
            binding.down = true;
            binding.ticks = 0;
        }
        return true;
    }

    private static CompoundTag controlTag(Entity vehicle, ItemDisplay marker) {
        if (vehicle == null || marker == null || marker.isRemoved()
                || marker.level() != vehicle.level() || marker.itemRenderState() == null) return null;
        var data = marker.itemRenderState().itemStack().get(DataComponents.CUSTOM_DATA);
        if (data == null) return null;
        var tag = data.copyTag();
        return tag.getIntOr("moddedmc:control_mount", -1) == vehicle.getId()
                && tag.getStringOr("moddedmc:control_uuid", "")
                    .equals(vehicle.getUUID().toString().replace("-", "")) ? tag : null;
    }

    private static CompoundTag scopedTag(Minecraft client) {
        var rider = client.player;
        if (!enabled || client.gui.screen() != null || rider == null || !rider.isAlive()
                || scopedMount == null || rider.getVehicle() != scopedMount
                || scopedMount.getFirstPassenger() != rider) return null;
        return controlTag(scopedMount, scopedMarker);
    }

    static CompoundTag trainCabTag(Minecraft client) {
        if (client.player == null || client.player.isSpectator()) return null;
        var tag = scopedTag(client);
        return tag != null && tag.contains("create:cab_speed") ? tag : null;
    }

    private static Definition scopedUse(Minecraft client) {
        var tag = scopedTag(client);
        return tag == null ? null : mountControls.get(tag.getStringOr("moddedmc:mount_use", ""));
    }

    private static void clearScoped(Minecraft client) {
        if (savedCamera != null && client.options.getCameraType() == CameraType.THIRD_PERSON_BACK) {
            client.options.setCameraType(savedCamera);
        }
        savedCamera = null;
        scopedMount = null;
        scopedMarker = null;
        markerRetry = 0;
        mountTipsUntil = 0;
        scopedScroll = 0;
        directDetents.clear();
        scopedAiming = false;
        scopedClick = false;
        scopedInput.reset();
        TrainCabHud.tick(client, null);
    }

    private static void tickScoped(Minecraft client) {
        var rider = client.player;
        var vehicle = rider.getVehicle();
        if (scopedMount != vehicle) {
            clearScoped(client);
            scopedMount = vehicle;
        }
        if (vehicle == null || client.level == null || mountControls.isEmpty()) return;
        if (vehicle instanceof ItemDisplay display && controlTag(vehicle, display) != null) {
            // An invisible control seat can carry its own scope.
            scopedMarker = display;
        } else if (controlTag(vehicle, scopedMarker) == null && markerRetry++ % 5 == 0) {
            scopedMarker = null;
            for (Entity entity : client.level.entitiesForRendering()) {
                if (entity instanceof ItemDisplay display && controlTag(vehicle, display) != null) {
                    scopedMarker = display;
                    break;
                }
            }
        }
        var tag = scopedTag(client);
        TrainCabHud.tick(client, trainCabTag(client));
        if (alwaysScroll(tag) && !rider.isSpectator()) {
            // Preserve input order even around the server's minimum and maximum.
            var step = directDetents.pollFirst();
            var scroll = step == null ? null : scrollAction(tag, step);
            if (scroll != null) send(client, scroll, PRESSED);
            return;
        }
        directDetents.clear();
        var use = scopedUse(client);
        if (use == null || tag == null) {
            scopedAiming = false;
            scopedScroll = 0;
            scopedInput.reset();
            return;
        }
        if (mountTipsUntil == 0) {
            mountTipsUntil = rider.tickCount + 200;
            if ("chase".equals(tag.getStringOr("moddedmc:mount_camera", ""))) {
                savedCamera = client.options.getCameraType();
                client.options.setCameraType(CameraType.THIRD_PERSON_BACK);
            }
        }
        var key = client.options.keyUse;
        boolean clicked = key.consumeClick() || scopedClick;
        scopedClick = false;
        while (key.consumeClick()) {}
        scopedInput.mouse(1, key.isDown(), clicked, phase -> {
            if (phase == PRESSED) {
                var held = rider.getMainHandItem().get(DataComponents.ITEM_MODEL);
                scopedAiming = held == null || !held.toString().equals(tag.getStringOr("moddedmc:mount_load_item", ""));
                send(client, use, phase);
            } else if (phase == HELD && scopedAiming) {
                send(client, use, phase);
            } else if (phase == RELEASED) scopedAiming = false;
        });
        sendScroll(client, tag);
    }

    private static void sendScroll(Minecraft client, CompoundTag tag) {
        // Send at most one detent each tick to respect the server's action limiter.
        int step = Integer.signum(scopedScroll);
        var scroll = scrollAction(tag, step);
        if (step != 0 && scroll != null) {
            send(client, scroll, PRESSED);
            scopedScroll -= step;
        }
    }

    public static boolean scrollMounted(double delta) {
        if (!Double.isFinite(delta) || delta == 0) return false;
        var client = Minecraft.getInstance();
        var tag = scopedTag(client);
        if (alwaysScroll(tag) && !client.player.isSpectator()
                && client.getConnection() != null && scrollAction(tag, delta) != null) {
            // One original detent per event, even on a fractional trackpad.
            if (directDetents.size() < 50) directDetents.addLast(delta > 0 ? 1 : -1);
            return true;
        }
        if (!scopedAiming) return false;
        if (tag == null || !client.options.keyUse.isDown() || client.getConnection() == null
                || scrollAction(tag, delta) == null) return false;
        scopedScroll = Math.clamp(scopedScroll + (int) Math.clamp(delta, -50, 50), -50, 50);
        return true;
    }

    private static boolean alwaysScroll(CompoundTag tag) {
        return tag != null && "always".equals(tag.getStringOr("moddedmc:mount_scroll_mode", ""));
    }

    private static Definition scrollAction(CompoundTag tag, double step) {
        return mountControls.get(tag.getStringOr(step > 0 ? "moddedmc:mount_scroll_up" : "moddedmc:mount_scroll_down", ""));
    }

    public record AimCamera(Vec3 position, float yaw, float pitch) {}

    private static boolean useSight(Minecraft client) {
        if (!scopedAiming || !client.options.keyUse.isDown()) return false;
        var tag = scopedTag(client);
        return tag != null && "aim".equals(tag.getStringOr("moddedmc:mount_camera", ""));
    }

    public static boolean hideMountHands() {
        return useSight(Minecraft.getInstance());
    }

    public static void drawMountTips(GuiGraphicsExtractor graphics) {
        var client = Minecraft.getInstance();
        if (mountTipsUntil == 0 || client.player == null || client.gui.hud.isHidden()) return;
        int remaining = mountTipsUntil - client.player.tickCount;
        if (remaining <= 0) return;
        var tag = scopedTag(client);
        if (tag == null) return;
        String camera = tag.getStringOr("moddedmc:mount_camera", "");
        var aim = client.options.keyUse.getTranslatedKeyMessage();
        var fire = client.options.keyJump.getTranslatedKeyMessage();
        Component special = switch (camera) {
            case "chase" -> Component.translatable("moddedmc.mount.adjust_range", aim);
            case "aim" -> Component.translatable("moddedmc.mount.load_bolt", aim);
            default -> null;
        };
        if (special == null) return;
        int color = ((255 * Math.min(remaining, 40) / 40) << 24) | 0xFFFFFF;
        int x = Math.max(6, graphics.guiWidth() / 2 - 90);
        int height = graphics.guiHeight();
        int y = Math.min(height * 4 / 5, height - 83);
        graphics.text(client.font, special, x, y, color, true);
        graphics.text(client.font, Component.translatable("moddedmc.mount.draw_or_fire", fire), x, y - 11, color, true);
        graphics.text(client.font, Component.translatable("moddedmc.mount.aim", aim), x, y - 22, color, true);
    }

    public static AimCamera aimCamera(Entity rider, float partial) {
        var client = Minecraft.getInstance();
        if (rider != client.player || !useSight(client)) return null;
        float yaw = rider.getViewYRot(partial);
        float pitch = Math.clamp(rider.getViewXRot(partial), -40, 40);
        double radians = Math.toRadians(yaw);
        Vec3 position = scopedMount.getPosition(partial).add(-Math.sin(radians) * .15, 1.6, Math.cos(radians) * .15);
        return new AimCamera(position, yaw, pitch);
    }

    private static void tickMounted(Minecraft client) {
        if (!enabled || client.getConnection() == null || (mounted.isEmpty() && mountAttacks.isEmpty())) return;
        int vehicle = vehicleId(client);
        if (vehicle != queriedVehicle) {
            queriedVehicle = vehicle;
            confirmedVehicle = false;
            mountReplyReceived = false;
            queryTicks = 0;
            clickedMountAttack = false;
            mountedInput.reset();
        }
        // A query can be rate-limited; retry until the server acknowledges this vehicle.
        if (vehicle != 0 && !mountReplyReceived && queryTicks++ % 10 == 0) {
            var query = ByteBuffer.allocate(6).put((byte) VERSION).put((byte) 3).putInt(vehicle);
            client.getConnection().send(new ServerboundCustomPayloadPacket(new Packet(query.array())));
        }
        if (vehicle == 0) return;
        // A tracked, server-identified actor can have a scoped attack even
        // when the older query declines general registered-mob controls.
        var scopedAttack = matchingMountAttack(client);
        if (!confirmedVehicle && scopedAttack == null) return;
        var inventory = confirmedVehicle ? mounted.get(INVENTORY) : null;
        // Use the player's vanilla inventory mapping (including rebindings).
        // If vanilla opened it before this tick, replace it as the release does.
        var screen = client.gui.screen();
        boolean ownInventory = screen instanceof InventoryScreen || screen instanceof CreativeModeInventoryScreen;
        if (inventory != null && (ownInventory || screen == null && client.options.keyInventory.isDown())
                && client.player.getVehicle().getFirstPassenger() == client.player
                && DisplayRigs.hasMountedInventory(client.player.getVehicle())) {
            boolean clicked = client.options.keyInventory.consumeClick();
            if (ownInventory || clicked) {
                while (client.options.keyInventory.consumeClick()) {}
                if (ownInventory) client.gui.setScreen(null);
                send(client, inventory, PRESSED);
                return;
            }
        }
        boolean eligible = mountedEligible(client);
        var attack = scopedAttack == null ? mounted.get(ATTACK) : scopedAttack;
        boolean quickAttack = scopedAttack != null && clickedMountAttack;
        clickedMountAttack = false;
        var use = mounted.get(USE);
        if (attack != null) mouse(client, attack, client.options.keyAttack, 0, eligible || scopedAttack != null, quickAttack);
        else mountedInput.mouse(0, false, false, ignored -> {});
        if (use != null) mouse(client, use, client.options.keyUse, 1, eligible && scopedUse(client) == null, false);
        if (!eligible) {
            mountedInput.resetDirections();
            return;
        }
        var keys = new KeyMapping[] {client.options.keyUp, client.options.keyDown,
                client.options.keyLeft, client.options.keyRight};
        long now = System.nanoTime();
        for (int i = 0; i < keys.length; i++) {
            var action = mounted.get("moddedmc:double_tap/" + DIRECTIONS[i]);
            if (mountedInput.tap(i, keys[i].isDown(), now) && action != null) send(client, action, PRESSED);
        }
    }

    private static void mouse(Minecraft client, Definition action, KeyMapping key, int index, boolean eligible,
            boolean quickClick) {
        boolean clicked = eligible && (key.consumeClick() || quickClick);
        if (eligible) while (key.consumeClick()) {}
        mountedInput.mouse(index, eligible && key.isDown(), clicked, phase -> send(client, action, phase));
    }

    public static boolean holding(Minecraft client, String id) {
        var binding = active.get(id);
        return enabled && binding != null && binding.eligible(client) && binding.mapping.isDown();
    }

    public static boolean isMountedUse(String id) {
        var binding = active.get(id);
        return binding != null && binding.definition.key.equals(MOUNTED_USE_KEY);
    }

    private static final class Binding {
        final Definition definition;
        final KeyMapping mapping;
        final boolean ctrl, alt, sharedMapping;
        boolean down;
        int ticks;

        Binding(Definition definition, KeyMapping mapping, boolean ctrl, boolean alt, boolean sharedMapping) {
            this.definition = definition;
            this.mapping = mapping;
            this.ctrl = ctrl;
            this.alt = alt;
            this.sharedMapping = sharedMapping;
        }

        boolean eligible(Minecraft client) {
            if (client.gui.screen() != null || client.player == null || !client.player.isAlive()
                    || (ctrl && !client.hasControlDown()) || (alt && !client.hasAltDown())) return false;
            if (!sharedMapping) return true;
            if (client.player.getVehicle() == null) return false;
            return !definition.key.equals(MOUNTED_USE_KEY)
                    || (client.player.getMainHandItem().getUseAnimation() == ItemUseAnimation.NONE
                     && client.player.getOffhandItem().getUseAnimation() == ItemUseAnimation.NONE);
        }
    }

    public static AbstractButton merchantCycleButton(Screen screen) {
        var client = Minecraft.getInstance();
        var binding = active.get(CYCLE_TRADES);
        String location = saved.getProperty("easy_villagers:cycle_trades_button_location", "top_left");
        if (!enabled || binding == null || !(screen instanceof MerchantScreen merchant)
                || location.equals("none") || client.getResourceManager().getResource(CYCLE_TEXTURE).isEmpty()) {
            return null;
        }
        var panel = (InventoryWidgetPosition) (Object) merchant;
        int x = panel.moddedmc$left() + (location.equals("top_right") ? 250 : 107);
        return new AbstractButton(x, panel.moddedmc$top() + 8, 18, 14, Component.literal("Cycle Trades")) {
            {
                setTooltip(Tooltip.create(getMessage()));
            }

            @Override public void extractContents(GuiGraphicsExtractor graphics) {
                active = eligible();
                if (!active) return;
                graphics.blit(GuiPipeline.TEXTURED, CYCLE_TEXTURE, getX(), getY(),
                        0, isHighlighted() ? 14 : 0, getWidth(), getHeight(), 32, 32);
            }

            @Override public void onPress(InputWithModifiers input) {
                if (eligible() && client.getConnection() != null && client.gui.screen() == merchant) {
                    send(client, binding.definition, PRESSED);
                }
            }

            private boolean eligible() {
                var menu = merchant.getMenu();
                return enabled && PlayerActions.active.get(CYCLE_TRADES) == binding
                        && menu.showProgressBar() && menu.getTraderXp() <= 0;
            }

            @Override protected void updateWidgetNarration(NarrationElementOutput output) {
                defaultButtonNarrationText(output);
            }
        };
    }

    public static boolean merchantKey(Screen screen, KeyEvent event) {
        var client = Minecraft.getInstance();
        if (!enabled || client.getConnection() == null || client.gui.screen() != screen
                || !(screen instanceof MerchantScreen)) return false;
        for (var binding : active.values()) {
            if (binding.definition.key.startsWith(MERCHANT_KEY) && binding.mapping.matches(event)) {
                send(client, binding.definition, PRESSED);
                return true;
            }
        }
        return false;
    }

    public static boolean inventoryHoverKey(Screen screen, KeyEvent event) {
        var client = Minecraft.getInstance();
        if (!enabled || client.getConnection() == null || client.gui.screen() != screen
                || client.player == null || !client.player.isAlive()
                || !(screen instanceof AbstractContainerScreen<?> container)
                || screen instanceof CreativeModeInventoryScreen) return false;
        var slot = ((InventoryWidgetPosition) (Object) container).moddedmc$hoveredSlot();
        int sync = container.getMenu().containerId;
        int index = slot == null ? 65535 : slot.slot().index;
        if (sync < 0 || sync > 255 || index < 0 || index > 65535) return false;
        for (var binding : active.values()) {
            if (!binding.definition.hover || !binding.mapping.matches(event)
                    || (binding.ctrl && !client.hasControlDown())
                    || (binding.alt && !client.hasAltDown())) continue;
            byte[] id = binding.definition.id.getBytes(StandardCharsets.UTF_8);
            var data = ByteBuffer.allocate(6 + id.length);
            data.put((byte) VERSION).put((byte) 15).put((byte) id.length).put(id)
                    .put((byte) sync).putShort((short) index);
            client.getConnection().send(new ServerboundCustomPayloadPacket(new Packet(data.array())));
            return true;
        }
        return false;
    }

    public static boolean wornInventoryLocks(ItemStack stack) {
        if (!enabled || stack.isEmpty()) return false;
        // Stock sees the real wire carrier item (paper for Quark Backpack),
        // while ITEM_MODEL carries the exact server-declared mod identity.
        var model = stack.get(DataComponents.ITEM_MODEL);
        var binding = model == null ? null : wornInventories.get(model);
        return binding != null && binding.lockDisplay();
    }

    static boolean wornRequestMatches(Minecraft client, Identifier model) {
        if (!enabled || !wornRequestPending || client.player == null
                || client.gui.screen() != wornRequestScreen) return false;
        var worn = client.player.getItemBySlot(EquipmentSlot.CHEST);
        return client.player.isAlive() && !client.player.isCreative() && !client.player.isSpectator()
                && !worn.isEmpty() && model.equals(worn.get(DataComponents.ITEM_MODEL))
                && wornInventories.containsKey(model);
    }

    static void finishWornRequest(Screen source) {
        // The actual negotiated native response owns install/refusal. Do not
        // keep issuing a rejected request every tick on the same stock screen.
        if (wornRequestScreen == source) wornRequestPending = false;
    }

    private static boolean openWornInventory(Minecraft client) {
        // The existing mounted action gets first opportunity. Only replace
        // ordinary InventoryScreen, not Creative, horse or another mod menu.
        var screen = client.gui.screen();
        if (screen != wornRequestScreen) {
            wornRequestScreen = null;
            wornRequestPending = false;
        }
        if (!WornCargoScreens.available(client) || screen == null || screen.getClass() != InventoryScreen.class
                || ((InventoryScreen) screen).getMenu() != client.player.inventoryMenu
                || client.player.containerMenu != client.player.inventoryMenu
                || !client.player.isAlive() || client.player.isCreative() || client.player.isSpectator()) {
            return false;
        }
        var worn = client.player.getItemBySlot(EquipmentSlot.CHEST);
        if (worn.isEmpty()) return false;
        var model = worn.get(DataComponents.ITEM_MODEL);
        var action = model == null ? null : wornInventories.get(model);
        if (action == null || wornRequestScreen == screen) return false;
        wornRequestScreen = screen;
        wornRequestPending = true;
        while (client.options.keyInventory.consumeClick()) {}
        // Keep the actual ordinary native screen/cursor/grid intact until
        // the server-confirmed extended menu is installed. Never prematurely
        // close InventoryScreen, which could trigger real cursor/grid return.
        send(client, action.action(), PRESSED);
        return true;
    }

    private static void tick(Minecraft client) {
        if (!enabled || client.getConnection() == null || client.player == null) return;
        tickScoped(client);
        if (openWornInventory(client)) return;
        if (boostTicks > 0 && !client.isPaused()) {
            var player = client.player;
            if (!player.isAlive() || player.isSpectator() || player.isPassenger()
                    || player.onGround() || player.getAbilities().flying
                    || player.isInWater() || player.onClimbable()) {
                boostTicks = 0;
            } else if (player.isFallFlying()) {
                var look = player.getLookAngle().normalize();
                var motion = player.getDeltaMovement();
                player.setDeltaMovement(motion.scale(0.5).add(look.scale(0.85)));
                player.resetFallDistance();
                boostTicks--;
                boostGrace = 0;
            } else if (boostGrace-- <= 0) {
                boostTicks = 0;
            }
        }
        if (sneakAction != null && sneakAction.vehicle() != client.player.getVehicle()) sneakAction = null;
        String sneak = client.player.input.keyPresses.shift() ? mountedSneakAction(client.player) : "";
        for (var binding : active.values()) {
            boolean clicked = !binding.sharedMapping && binding.mapping.consumeClick();
            if (!binding.sharedMapping) {
                while (binding.mapping.consumeClick()) {}
            }
            boolean eligible = !binding.definition.key.startsWith(MERCHANT_KEY) && binding.eligible(client);
            boolean down = eligible && (binding.mapping.isDown() || binding.definition.id.equals(sneak));
            if (!binding.down && (down || (eligible && clicked))) {
                send(client, binding.definition, PRESSED);
                binding.ticks = 0;
                if (!down) send(client, binding.definition, RELEASED);
            }
            if (down && ++binding.ticks % 4 == 0) send(client, binding.definition, HELD);
            if (binding.down && !down) send(client, binding.definition, RELEASED);
            binding.down = down;
        }
        persist();
    }

    private static void send(Minecraft client, Definition action, int phase) {
        if ((action.phases & phase) == 0) return;
        if (phase == PRESSED && dev.moddedmc.companion.rig.MountedAbilityHud.toggle(client, action.id)) return;
        byte[] id = action.id.getBytes(StandardCharsets.UTF_8);
        if (action.targeted) {
            if (!(client.hitResult instanceof EntityHitResult hit)) return;
            Entity target = hit.getEntity();
            UUID uuid = target.getUUID();
            var data = ByteBuffer.allocate(24 + id.length);
            data.put((byte) VERSION).put((byte) 10).put((byte) phase).put((byte) id.length).put(id)
                    .putInt(target.getId()).putLong(uuid.getMostSignificantBits()).putLong(uuid.getLeastSignificantBits());
            client.getConnection().send(new ServerboundCustomPayloadPacket(new Packet(data.array())));
            return;
        }
        var data = ByteBuffer.allocate(4 + id.length);
        data.put((byte) VERSION).put((byte) 2).put((byte) phase).put((byte) id.length).put(id);
        client.getConnection().send(new ServerboundCustomPayloadPacket(new Packet(data.array())));
    }

    static boolean attackMultipart(Minecraft client, Entity parent) {
        if (!enabled || client.getConnection() == null) return false;
        UUID id = parent.getUUID();
        var data = ByteBuffer.allocate(22).put((byte) VERSION).put((byte) 8)
                .putInt(parent.getId()).putLong(id.getMostSignificantBits()).putLong(id.getLeastSignificantBits());
        client.getConnection().send(new ServerboundCustomPayloadPacket(new Packet(data.array())));
        return true;
    }

    public static void preUseGesture(Minecraft client, boolean active) {
        if (Companion.canUsePreUseRay() && client.getConnection() != null) {
            client.getConnection().send(new ServerboundCustomPayloadPacket(
                    new Packet(new byte[] {VERSION, 11, (byte) (active ? 1 : 0)})));
        }
    }

    /** Report an animated world-space locator from the controlling rider, at most once per tick. */
    public static void reportRigBone(Entity mount, String bone, Vec3 position) {
        var client = Minecraft.getInstance();
        if (!enabled || client.player == null || client.getConnection() == null
                || client.player.getVehicle() != mount || mount.getPassengers().isEmpty()
                || mount.getPassengers().getFirst() != client.player) return;
        int tick = client.player.tickCount;
        if (lastBoneReportTick == tick && lastBoneReportEntity == mount.getId()) return;
        byte[] data = Protocol.rigBone(mount.getId(), bone, position.x, position.y, position.z);
        if (data == null) return;
        lastBoneReportTick = tick;
        lastBoneReportEntity = mount.getId();
        client.getConnection().send(new ServerboundCustomPayloadPacket(new Packet(data)));
    }

    private static void persist() {
        if (keys.updatePreferences(saved)) {
            try {
                Files.createDirectories(SAVE.getParent());
                try (var output = Files.newOutputStream(SAVE)) { saved.store(output, "moddedMC player action keys"); }
            } catch (IOException ignored) {}
        }
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "player_actions"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    if (buf.readableBytes() > MAX_PACKET) {
                        buf.skipBytes(buf.readableBytes());
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
