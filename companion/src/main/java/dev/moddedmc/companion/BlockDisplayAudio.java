package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.resource.v1.ResourceLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.resources.sounds.AbstractTickableSoundInstance;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.FileToIdConverter;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.Resource;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.server.packs.resources.ResourceManagerReloadListener;
import net.minecraft.world.entity.Display.ItemDisplay;

/** Plays positional loops while their display models are tracked. */
final class BlockDisplayAudio {
    private record Loop(Identifier id, float volume, float pitch, int fadeInTicks, float initialVolume) {}
    private static final FileToIdConverter RIGS = FileToIdConverter.json("moddedmc/rigs");
    private static final FileToIdConverter PARTS = FileToIdConverter.json("items/moddedmc/parts");
    private static final Map<BlockPos, BlockSound> ACTIVE = new HashMap<>();
    private static Map<Identifier, Loop> loops = Map.of();
    private static ClientLevel level;

    static void register() {
        ResourceLoader.get(PackType.CLIENT_RESOURCES).registerReloadListener(
                Identifier.parse("moddedmc:block_display_audio"),
                (ResourceManagerReloadListener) BlockDisplayAudio::reload);
        ClientTickEvents.END_CLIENT_TICK.register(BlockDisplayAudio::tick);
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear(client));
    }

    private static void clear(Minecraft client) {
        ACTIVE.values().forEach(client.getSoundManager()::stop);
        ACTIVE.clear();
        level = null;
    }

    private static void reload(ResourceManager resources) {
        var found = new HashMap<Identifier, Loop>();
        RIGS.listMatchingResources(resources).forEach((file, resource) ->
                readLoop(found, RIGS.fileToId(file), resource));
        PARTS.listMatchingResources(resources).forEach((file, resource) -> {
            var part = PARTS.fileToId(file);
            readLoop(found, part.withPath("moddedmc/parts/" + part.getPath()), resource);
        });
        loops = Map.copyOf(found);
    }

    private static void readLoop(Map<Identifier, Loop> found, Identifier model, Resource resource) {
        try (var reader = resource.openAsReader()) {
            var definition = JsonParser.parseReader(reader).getAsJsonObject();
            if (!definition.has("loop_sound")) return;
            var sound = definition.getAsJsonObject("loop_sound");
            var id = Identifier.tryParse(sound.get("id").getAsString());
            float volume = sound.get("volume").getAsFloat();
            float pitch = sound.get("pitch").getAsFloat();
            int fadeInTicks = sound.has("fade_in_ticks") ? sound.get("fade_in_ticks").getAsInt() : 0;
            float initial = sound.has("initial_volume") ? sound.get("initial_volume").getAsFloat() : 0;
            if (id != null && Float.isFinite(initial) && initial >= 0 && initial <= volume
                    && Float.isFinite(volume) && volume > 0
                    && Float.isFinite(pitch) && pitch > 0 && fadeInTicks >= 0 && fadeInTicks <= 1200) {
                found.put(model, new Loop(id, volume, pitch, fadeInTicks, initial));
            }
        } catch (IOException | RuntimeException ignored) {}
    }

    private static void tick(Minecraft client) {
        if (level != client.level || !Companion.negotiated()) {
            clear(client);
            if (!Companion.negotiated()) return;
            level = client.level;
        }
        if (level == null || client.isPaused()) return;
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
                var data = state.itemStack().get(DataComponents.CUSTOM_DATA);
                boolean atFullVolume = data != null && data.copyTag().getBooleanOr("moddedmc:loop_full_volume", false);
                var sound = new BlockSound(level, pos, display, loop, atFullVolume);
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
        private int fadeAge;

        BlockSound(ClientLevel soundLevel, BlockPos pos, ItemDisplay display, Loop loop, boolean atFullVolume) {
            super(SoundEvent.createVariableRangeEvent(loop.id()), SoundSource.BLOCKS, SoundInstance.createUnseededRandom());
            this.soundLevel = soundLevel;
            this.display = display;
            this.loop = loop;
            looping = true;
            relative = false;
            attenuation = Attenuation.LINEAR;
            delay = 0;
            fadeAge = atFullVolume ? loop.fadeInTicks() : 0;
            volume = fadeAge == loop.fadeInTicks() ? loop.volume() : loop.initialVolume();
            pitch = loop.pitch();
            x = pos.getX() + 0.5;
            y = pos.getY() + 0.5;
            z = pos.getZ() + 0.5;
        }

        @Override public boolean canStartSilent() {
            return true;
        }

        @Override public void tick() {
            if (Minecraft.getInstance().level != soundLevel || display.isRemoved()
                    || soundLevel.getEntity(display.getId()) != display) {
                stop();
                return;
            }
            var state = display.itemRenderState();
            var model = state == null ? null : state.itemStack().get(DataComponents.ITEM_MODEL);
            if (model == null || !loop.equals(loops.get(model))) {
                stop();
            } else if (fadeAge < loop.fadeInTicks()) {
                volume = loop.volume() * ++fadeAge / loop.fadeInTicks();
            }
        }
    }
}
