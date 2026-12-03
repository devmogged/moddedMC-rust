package dev.moddedmc.companion;

import com.geckolib.cache.BakedModelCache;
import com.geckolib.cache.GeckoLibResources;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.resources.sounds.AbstractTickableSoundInstance;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.FileToIdConverter;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.entity.Display.ItemDisplay;

/** A rig may declare a positional loop while its display model is tracked. */
final class BlockDisplayAudio {
    private record Loop(Identifier id, float volume, float pitch) {}
    private static final FileToIdConverter FILES = FileToIdConverter.json("moddedmc/rigs");
    private static final Map<BlockPos, BlockSound> ACTIVE = new HashMap<>();
    private static Map<Identifier, Loop> loops = Map.of();
    private static BakedModelCache cache;
    private static ClientLevel level;

    static void register() {
        ClientTickEvents.END_CLIENT_TICK.register(BlockDisplayAudio::tick);
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear(client));
    }

    private static void clear(Minecraft client) {
        ACTIVE.values().forEach(client.getSoundManager()::stop);
        ACTIVE.clear();
        level = null;
    }

    private static void refresh(Minecraft client) {
        var current = GeckoLibResources.getBakedModels();
        if (current == cache) return;
        cache = current;
        var found = new HashMap<Identifier, Loop>();
        FILES.listMatchingResources(client.getResourceManager()).forEach((file, resource) -> {
            try (var reader = resource.openAsReader()) {
                var rig = JsonParser.parseReader(reader).getAsJsonObject();
                if (!rig.has("loop_sound")) return;
                var sound = rig.getAsJsonObject("loop_sound");
                var id = Identifier.tryParse(sound.get("id").getAsString());
                float volume = sound.get("volume").getAsFloat();
                float pitch = sound.get("pitch").getAsFloat();
                if (id != null && Float.isFinite(volume) && volume > 0
                        && Float.isFinite(pitch) && pitch > 0) {
                    found.put(FILES.fileToId(file), new Loop(id, volume, pitch));
                }
            } catch (IOException | RuntimeException ignored) {}
        });
        loops = Map.copyOf(found);
    }

    private static void tick(Minecraft client) {
        if (level != client.level || !Companion.negotiated()) {
            clear(client);
            if (!Companion.negotiated()) return;
            level = client.level;
        }
        if (level == null || client.isPaused()) return;
        refresh(client);
        var present = new HashSet<BlockPos>();
        if (!loops.isEmpty()) {
            for (var entity : level.entitiesForRendering()) {
                if (!(entity instanceof ItemDisplay display) || display.isRemoved()) continue;
                var state = display.itemRenderState();
                if (state == null) continue;
                var model = state.itemStack().get(DataComponents.ITEM_MODEL);
                if (model == null) continue;
                var loop = loops.get(model);
                if (loop == null) continue;
                var pos = display.blockPosition();
                if (!present.add(pos)) continue;
                var existing = ACTIVE.get(pos);
                if (existing != null && existing.loop.equals(loop) && !existing.isStopped()) {
                    existing.display = display;
                    continue;
                }
                if (existing != null) client.getSoundManager().stop(existing);
                var sound = new BlockSound(level, pos, display, loop);
                ACTIVE.put(pos, sound);
                client.getSoundManager().play(sound);
            }
        }
        ACTIVE.entrySet().removeIf(entry -> {
            if (present.contains(entry.getKey())) return false;
            client.getSoundManager().stop(entry.getValue());
            return true;
        });
    }

    private static final class BlockSound extends AbstractTickableSoundInstance {
        private final ClientLevel soundLevel;
        private ItemDisplay display;
        private final Loop loop;

        BlockSound(ClientLevel soundLevel, BlockPos pos, ItemDisplay display, Loop loop) {
            super(SoundEvent.createVariableRangeEvent(loop.id()), SoundSource.BLOCKS, SoundInstance.createUnseededRandom());
            this.soundLevel = soundLevel;
            this.display = display;
            this.loop = loop;
            looping = true;
            relative = false;
            attenuation = Attenuation.LINEAR;
            delay = 0;
            volume = loop.volume();
            pitch = loop.pitch();
            x = pos.getX() + 0.5;
            y = pos.getY() + 0.5;
            z = pos.getZ() + 0.5;
        }

        @Override public void tick() {
            if (Minecraft.getInstance().level != soundLevel || display.isRemoved()
                    || soundLevel.getEntity(display.getId()) != display) {
                stop();
                return;
            }
            var state = display.itemRenderState();
            var model = state == null ? null : state.itemStack().get(DataComponents.ITEM_MODEL);
            if (model == null || !loop.equals(loops.get(model))) stop();
        }
    }
}
