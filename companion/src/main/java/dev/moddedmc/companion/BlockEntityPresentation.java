package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonParser;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientChunkEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.Registries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityTypes;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.entity.monster.zombie.ZombieVillager;
import net.minecraft.world.entity.npc.villager.Villager;
import net.minecraft.world.entity.npc.villager.VillagerData;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;

/** Client-only models for public block entity snapshots. */
final class BlockEntityPresentation {
    private static final int MAX_PACKET = 8192;
    private static final Map<BlockPos, List<Entity>> DISPLAYS = new HashMap<>();
    private static ClientLevel level;
    private static int nextId = -1;

    record Resident(Identifier type, Identifier profession, boolean baby, boolean zombified) {}
    record State(BlockPos pos, Identifier kind, Identifier itemModel, List<Resident> residents) {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            updateLevel(context.client());
            if (!Companion.negotiated() || level == null) return;
            var state = decode(packet.bytes());
            if (state == null) return;
            var previous = DISPLAYS.remove(state.pos());
            if (previous != null) previous.forEach(Entity::discard);
            var pos = state.pos();
            if (!level.hasChunk(pos.getX() >> 4, pos.getZ() >> 4)) return;
            var visuals = new ArrayList<Entity>(3);
            if (state.itemModel() != null) {
                var display = new PresentationDisplay(level);
                var stack = new ItemStack(Items.PAPER);
                stack.set(DataComponents.ITEM_MODEL, state.itemModel());
                display.getSlot(0).set(stack);
                add(display, pos, 0.5, state.residents().isEmpty() ? 1.25 : 1.85);
                visuals.add(display);
            }
            for (int index = 0; index < state.residents().size(); index++) {
                var visual = renderResident(state.residents().get(index));
                double x = state.residents().size() == 1 ? 0.5 : 0.28 + index * 0.44;
                add(visual, pos, x, 1.0);
                visuals.add(visual);
            }
            if (!visuals.isEmpty()) DISPLAYS.put(pos, visuals);
        });
        ClientChunkEvents.CHUNK_UNLOAD.register((world, chunk) -> {
            if (world != level) return;
            DISPLAYS.entrySet().removeIf(entry -> {
                var pos = entry.getKey();
                if (pos.getX() >> 4 != chunk.getPos().x() || pos.getZ() >> 4 != chunk.getPos().z()) return false;
                entry.getValue().forEach(Entity::discard);
                return true;
            });
        });
        ClientTickEvents.END_CLIENT_TICK.register(BlockEntityPresentation::updateLevel);
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear());
    }

    private static void updateLevel(Minecraft client) {
        if (level != client.level) {
            clear();
            level = client.level;
        }
    }

    private static void clear() {
        DISPLAYS.values().forEach(entities -> entities.forEach(Entity::discard));
        DISPLAYS.clear();
        level = null;
        nextId = -1;
    }

    private static void add(Entity visual, BlockPos pos, double x, double y) {
        // Server entities use positive IDs. Keep visual-only entities out of that namespace.
        while (level.getEntity(nextId) != null) nextId--;
        visual.setId(nextId--);
        visual.snapTo(pos.getX() + x, pos.getY() + y, pos.getZ() + 0.5);
        visual.setOldPosAndRot();
        level.addEntity(visual);
    }

    private static LivingEntity renderResident(Resident state) {
        var fallback = Villager.createDefaultVillagerData();
        var registries = level.registryAccess();
        var type = registries.lookupOrThrow(Registries.VILLAGER_TYPE).get(state.type()).orElse(null);
        var profession = registries.lookupOrThrow(Registries.VILLAGER_PROFESSION)
                .get(state.profession()).orElse(null);
        var data = new VillagerData(type == null ? fallback.type() : type,
                profession == null ? fallback.profession() : profession, 1);
        LivingEntity visual;
        if (state.zombified()) {
            var zombie = new PresentationZombie(level);
            zombie.setVillagerData(data);
            zombie.setBaby(state.baby());
            visual = zombie;
        } else {
            var villager = new PresentationVillager(level);
            villager.setVillagerData(data);
            villager.setBaby(state.baby());
            visual = villager;
        }
        var scale = visual.getAttribute(Attributes.SCALE);
        if (scale != null) scale.setBaseValue(0.4);
        visual.refreshDimensions();
        visual.setSilent(true);
        return visual;
    }

    private static final class PresentationVillager extends Villager {
        PresentationVillager(ClientLevel level) { super(EntityTypes.VILLAGER, level); }

        @Override public boolean isPickable() { return false; }
        @Override public boolean isPushable() { return false; }
        @Override public boolean canCollideWith(Entity entity) { return false; }
        @Override public boolean canBeCollidedWith(Entity entity) { return false; }
        @Override public void tick() { setYHeadRot((float) Math.sin(tickCount * 0.05) * 20); }
    }

    private static final class PresentationZombie extends ZombieVillager {
        PresentationZombie(ClientLevel level) { super(EntityTypes.ZOMBIE_VILLAGER, level); }

        @Override public boolean isPickable() { return false; }
        @Override public boolean isPushable() { return false; }
        @Override public boolean canCollideWith(Entity entity) { return false; }
        @Override public boolean canBeCollidedWith(Entity entity) { return false; }
        @Override public void tick() { setYHeadRot((float) Math.sin(tickCount * 0.05) * 20); }
    }

    private static final class PresentationDisplay extends ItemDisplay {
        PresentationDisplay(ClientLevel level) {
            super(EntityTypes.ITEM_DISPLAY, level);
        }

        @Override public boolean isPickable() { return false; }

        // The server enforces each mod's range through show/clear packets (at most 128 blocks).
        // Allow the display to render throughout that range, including its offset from the block.
        @Override public boolean shouldRenderAtSqrDistance(double distance) {
            return distance <= 130.0 * 130.0;
        }
    }

    static State decode(byte[] bytes) {
        if (bytes.length == 0 || bytes.length > MAX_PACKET) return null;
        try {
            var data = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            if (integer(data.get("version")) != 1) return null;
            var pos = new BlockPos(integer(data.get("x")), integer(data.get("y")), integer(data.get("z")));
            var kind = identifier(data.get("kind"));
            if (kind == null) return null;
            var snapshot = data.get("snapshot");
            if (snapshot.isJsonNull()) return new State(pos, kind, null, List.of());
            var fields = snapshot.getAsJsonObject();
            var model = fields.get("item_model");
            var residents = new ArrayList<Resident>(2);
            var images = fields.get("residents");
            if (images != null) {
                var entries = images.getAsJsonArray();
                if (entries.size() > 2) return null;
                for (var entry : entries) {
                    var resident = entry.getAsJsonObject();
                    var type = identifier(resident.get("type"));
                    var profession = identifier(resident.get("profession"));
                    if (type == null || profession == null) return null;
                    residents.add(new Resident(type, profession,
                            bool(resident.get("baby")), bool(resident.get("zombified"))));
                }
            }
            return new State(pos, kind, model == null || model.isJsonNull() ? null : identifier(model),
                    List.copyOf(residents));
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    private static boolean bool(JsonElement value) {
        if (!value.getAsJsonPrimitive().isBoolean()) throw new IllegalArgumentException();
        return value.getAsBoolean();
    }

    private static int integer(JsonElement value) {
        if (!value.getAsJsonPrimitive().isNumber()) throw new IllegalArgumentException();
        return value.getAsBigDecimal().intValueExact();
    }

    private static Identifier identifier(JsonElement value) {
        return value.getAsJsonPrimitive().isString() ? Identifier.tryParse(value.getAsString()) : null;
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "block_entity_presentation"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes),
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
