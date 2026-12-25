package dev.moddedmc.companion;

import java.nio.ByteBuffer;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.StandardCharsets;
import java.util.HashSet;
import java.util.Set;
import java.util.UUID;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientConfigurationConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.InventoryScreen;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.ItemStack;

/** Only a negotiated server-confirmed native player inventory may install worn cargo. */
final class WornCargoScreens {
    private static final org.slf4j.Logger LOGGER =
            org.slf4j.LoggerFactory.getLogger("moddedmc-companion/worn-cargo");
    private static final int VERSION = 1, HELLO = 0, OFFER = 1, ACK = 2,
            ACCEPT = 3, REJECT = 4, EXIT = 5, CANCEL = 6;
    private static final int MAX_ID = 128, MAX_BLOCKED = 256;
    private static final int HEADER = 2 + 16 + 1;
    private static final int MAX_PACKET = HEADER + 1 + MAX_ID + 2 + MAX_BLOCKED * (1 + MAX_ID);
    private static final long PENDING_NANOS = 10_000_000_000L;
    private static ClientPacketListener connection;
    private static Pending pending;
    private static Active active;

    private WornCargoScreens() {}

    private record Token(UUID id, int sync) {}
    private record Offer(Token token, Identifier owner, Set<Identifier> blocked) {}
    private record Pending(Offer offer, LocalPlayer player, InventoryScreen source,
                           ItemStack ownerBefore, WornCargoInventory.Prepared prepared, long deadline) {}
    private static final class Active {
        final Token token;
        final LocalPlayer player;
        final WornCargoInventory.Prepared prepared;
        boolean paidExit;
        Active(Token token, LocalPlayer player, WornCargoInventory.Prepared prepared) {
            this.token = token;
            this.player = player;
            this.prepared = prepared;
        }
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        PayloadTypeRegistry.serverboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientConfigurationConnectionEvents.INIT.register((listener, client) -> clear());
        ClientConfigurationConnectionEvents.DISCONNECT.register((listener, client) -> clear());
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear());
        ClientPlayConnectionEvents.JOIN.register((listener, sender, client) -> {
            clear();
            if (Companion.negotiated()) {
                connection = listener;
                listener.send(new ServerboundCustomPayloadPacket(
                        new Packet(new byte[] {VERSION, HELLO})));
            }
        });
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (message, context) -> {
            var sourceConnection = context.client().getConnection();
            var sourcePlayer = context.player();
            context.client().execute(() -> {
                var client = context.client();
                if (sourceConnection == connection && sourceConnection == client.getConnection()
                        && sourcePlayer == client.player && available(client)) {
                    receive(client, message.bytes());
                }
            });
        });
        ClientTickEvents.END_CLIENT_TICK.register(WornCargoScreens::tick);
    }

    static boolean available(Minecraft client) {
        return connection != null && client.getConnection() == connection && Companion.negotiated();
    }

    private static void clear() {
        connection = null;
        pending = null;
        active = null;
    }

    private static Token token(ByteBuffer in) {
        var id = new UUID(in.getLong(), in.getLong());
        int sync = Byte.toUnsignedInt(in.get());
        if ((id.getMostSignificantBits() == 0 && id.getLeastSignificantBits() == 0)
                || sync < 1 || sync > 100) throw new IllegalArgumentException("invalid worn token");
        return new Token(id, sync);
    }

    private static Identifier identifier(ByteBuffer in) throws CharacterCodingException {
        int length = Byte.toUnsignedInt(in.get());
        if (length == 0 || length > MAX_ID || length > in.remaining())
            throw new IllegalArgumentException("invalid worn identifier length");
        var bytes = new byte[length];
        in.get(bytes);
        var raw = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString();
        var id = Identifier.tryParse(raw);
        if (id == null || !raw.equals(id.toString())) throw new IllegalArgumentException("invalid worn identifier");
        return id;
    }

    private static Offer decodeOffer(ByteBuffer in) throws CharacterCodingException {
        var token = token(in);
        var owner = identifier(in);
        if ("minecraft".equals(owner.getNamespace())) throw new IllegalArgumentException("unowned worn item");
        int count = Short.toUnsignedInt(in.getShort());
        if (count > MAX_BLOCKED) throw new IllegalArgumentException("oversized worn tag");
        var blocked = new HashSet<Identifier>();
        for (int i = 0; i < count; i++) {
            if (!blocked.add(identifier(in))) throw new IllegalArgumentException("duplicate worn tag entry");
        }
        if (in.hasRemaining()) throw new IllegalArgumentException("trailing worn offer");
        return new Offer(token, owner, Set.copyOf(blocked));
    }

    private static void receive(Minecraft client, byte[] bytes) {
        if (bytes.length < 2 || bytes.length > MAX_PACKET || bytes[0] != VERSION) return;
        int opcode = Byte.toUnsignedInt(bytes[1]);
        var in = ByteBuffer.wrap(bytes);
        in.position(2);
        try {
            if (opcode == OFFER) {
                offer(client, decodeOffer(in));
                return;
            }
            if (bytes.length != HEADER || (opcode != ACCEPT && opcode != REJECT && opcode != EXIT)) return;
            var token = token(in);
            if (opcode == EXIT) {
                if (active != null && active.token.equals(token)
                        && active.player == client.player
                        && active.prepared.menu() == client.player.containerMenu
                        && active.prepared.screen() == client.gui.screen()) {
                    active.paidExit = true;
                }
                return;
            }
            if (pending == null || !pending.offer().token().equals(token)) return;
            var old = pending;
            pending = null;
            if (opcode == REJECT) {
                PlayerActions.finishWornRequest(old.source());
                return;
            }
            if (!stillExact(client, old)) {
                send(client, CANCEL, token);
                PlayerActions.finishWornRequest(old.source());
                return;
            }
            // ACCEPT is deliberately before the real native 73-slot contents.
            // The adapter may now install the prepared InventoryMenu exactly
            // once. Never install a view or mutate the original E on OFFER.
            boolean installed;
            try {
                installed = old.prepared().install(client);
            } catch (RuntimeException invalid) {
                LOGGER.warn("Worn cargo native installation failed; cancelling exact menu", invalid);
                installed = false;
            }
            if (!installed) {
                send(client, CANCEL, token);
                PlayerActions.finishWornRequest(old.source());
                return;
            }
            active = new Active(token, old.player(), old.prepared());
            PlayerActions.finishWornRequest(old.source());
        } catch (CharacterCodingException | java.nio.BufferUnderflowException | IllegalArgumentException invalid) {
            // Invalid packet cannot close, install, or change a physical menu.
        }
    }

    private static void offer(Minecraft client, Offer offer) {
        if (active != null || client.player == null
                || !(client.gui.screen() instanceof InventoryScreen source)
                || source.getClass() != InventoryScreen.class
                || !PlayerActions.wornRequestMatches(client, offer.owner())
                || source.getMenu() != client.player.inventoryMenu
                || source.getMenu() != client.player.containerMenu) return;
        if (pending != null && !stillExact(client, pending)) {
            var old = pending;
            pending = null;
            send(client, CANCEL, old.offer().token());
            PlayerActions.finishWornRequest(old.source());
        }
        if (pending != null) {
            // A second offered token cannot replace a live prepared one.
            // It was not ACKed and expires server-side.
            return;
        }
        var owner = client.player.getItemBySlot(EquipmentSlot.CHEST);
        if (owner.getCount() != 1 || !offer.owner().equals(owner.get(DataComponents.ITEM_MODEL))) return;
        var snapshot = owner.copy();
        WornCargoInventory.Prepared prepared;
        try {
            prepared = WornCargoInventory.prepare(client, source, offer.token().sync(),
                    stack -> !blocked(offer.blocked(), stack));
        } catch (RuntimeException invalid) {
            LOGGER.warn("Worn cargo native preparation failed; ordinary inventory preserved", invalid);
            PlayerActions.finishWornRequest(source);
            return;
        }
        if (prepared == null || prepared.menu().containerId != offer.token().sync()
                || prepared.menu().slots.size() != WornCargoLayout.TOTAL
                || prepared.screen().getMenu() != prepared.menu()
                || client.player.containerMenu != source.getMenu()
                || client.gui.screen() != source) {
            PlayerActions.finishWornRequest(source);
            return;
        }
        var next = new Pending(offer, client.player, source, snapshot, prepared,
                System.nanoTime() + PENDING_NANOS);
        if (!stillExact(client, next)) {
            PlayerActions.finishWornRequest(source);
            return;
        }
        pending = next;
        send(client, ACK, offer.token());
    }

    private static boolean stillExact(Minecraft client, Pending p) {
        if (!available(client) || client.player != p.player()
                || client.gui.screen() != p.source()
                || client.player.containerMenu != p.source().getMenu()
                || client.player.inventoryMenu != p.source().getMenu()
                || !PlayerActions.wornRequestMatches(client, p.offer().owner())
                || System.nanoTime() - p.deadline() >= 0) return false;
        var owner = client.player.getItemBySlot(EquipmentSlot.CHEST);
        return owner.getCount() == 1 && ItemStack.isSameItemSameComponents(p.ownerBefore(), owner);
    }

    private static boolean blocked(Set<Identifier> blocked, ItemStack stack) {
        if (stack.isEmpty()) return false;
        var wireModel = stack.get(DataComponents.ITEM_MODEL);
        // Registered mod items have their logical wire model. Ordinary
        // vanilla stacks have the real native item ID. This is prediction
        // only; the Host always checks the exact current native tag and item,
        // including any component-modified model.
        if (wireModel != null && !"minecraft".equals(wireModel.getNamespace()))
            return blocked.contains(wireModel);
        return blocked.contains(BuiltInRegistries.ITEM.getKey(stack.getItem()));
    }

    private static void tick(Minecraft client) {
        if (!available(client)) return;
        if (pending != null && !stillExact(client, pending)) {
            var old = pending;
            pending = null;
            // Exact token only. The native Host either removes its pending
            // offer or closes its matching installed menu, not another menu.
            send(client, CANCEL, old.offer().token());
            PlayerActions.finishWornRequest(old.source());
        }
        if (active == null) return;
        var current = active;
        if (client.player != current.player) {
            active = null;
            return;
        }
        if (client.player.containerMenu == current.prepared.menu()) return;
        active = null;
        if (current.paidExit && client.player.containerMenu == client.player.inventoryMenu
                && client.gui.screen() == null && client.player.isAlive()
                && !client.player.isCreative() && !client.player.isSpectator()) {
            // Native stock close has already restored the actual base menu;
            // ordinary user close or stale/refused close must never reopen E.
            client.gui.setScreen(new InventoryScreen(client.player));
        }
    }

    private static void send(Minecraft client, int opcode, Token token) {
        if (!available(client)) return;
        var bytes = ByteBuffer.allocate(HEADER).put((byte) VERSION).put((byte) opcode)
                .putLong(token.id().getMostSignificantBits()).putLong(token.id().getLeastSignificantBits())
                .put((byte) token.sync()).array();
        connection.send(new ServerboundCustomPayloadPacket(new Packet(bytes)));
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(
                Identifier.fromNamespaceAndPath("moddedmc", "worn_cargo"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
                buf -> {
                    int size = buf.readableBytes();
                    if (size > MAX_PACKET) {
                        buf.skipBytes(size);
                        return new Packet(new byte[0]);
                    }
                    var bytes = new byte[size];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
