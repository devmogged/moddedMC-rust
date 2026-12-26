package dev.moddedmc.companion;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.zip.ZipFile;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.core.component.DataComponents;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.sounds.BlockSoundSet;
import net.minecraft.world.level.block.state.BlockState;
import org.slf4j.LoggerFactory;

/** Sound profiles belong to the negotiated pack, not the global vanilla registry. */
record BlockSoundProfiles(Map<BlockState, BlockSoundSet> states,
                          Map<BlockState, Map<Identifier, BlockSoundSet>> displays,
                          Map<Integer, BlockSoundSet> logical) {
    static final BlockSoundProfiles EMPTY = new BlockSoundProfiles(Map.of(), Map.of(), Map.of());
    private static final int MAX_BYTES = 8 * 1024 * 1024;

    static BlockSoundProfiles load(Path pack) {
        try (var zip = new ZipFile(pack.toFile())) {
            var entry = zip.getEntry("assets/moddedmc/moddedmc/block_sound_profiles.json");
            if (entry == null) return EMPTY;
            try (var stream = zip.getInputStream(entry)) {
                var bytes = stream.readNBytes(MAX_BYTES + 1);
                if (bytes.length > MAX_BYTES) throw new IOException("Sound profile catalog too large");
                var root = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
                var states = new HashMap<BlockState, BlockSoundSet>();
                var displays = new HashMap<BlockState, Map<Identifier, BlockSoundSet>>();
                var logical = new HashMap<Integer, BlockSoundSet>();
                for (var row : root.getAsJsonObject("states").entrySet()) {
                    states.put(state(row.getKey()), profile(row.getValue().getAsJsonObject()));
                }
                for (var row : root.getAsJsonObject("displays").entrySet()) {
                    var models = new HashMap<Identifier, BlockSoundSet>();
                    for (var model : row.getValue().getAsJsonObject().entrySet()) {
                        models.put(Identifier.parse(model.getKey()), profile(model.getValue().getAsJsonObject()));
                    }
                    displays.put(state(row.getKey()), Map.copyOf(models));
                }
                if (root.has("logical")) {
                    for (var row : root.getAsJsonObject("logical").entrySet()) {
                        int id = Integer.parseInt(row.getKey());
                        if (id <= 0) throw new IOException("Invalid logical sound state " + id);
                        logical.put(id, profile(row.getValue().getAsJsonObject()));
                    }
                }
                return new BlockSoundProfiles(Map.copyOf(states), Map.copyOf(displays), Map.copyOf(logical));
            }
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read block sound profiles", error);
            return EMPTY;
        }
    }

    private static BlockState state(String key) throws IOException {
        int id = Integer.parseInt(key);
        var state = Block.stateById(id);
        if (id < 0 || Block.getId(state) != id) throw new IOException("Invalid sound carrier " + id);
        return state;
    }

    private static SoundEvent event(JsonObject profile, String key) {
        return SoundEvent.createVariableRangeEvent(Identifier.parse(profile.get(key).getAsString()));
    }

    private static BlockSoundSet profile(JsonObject json) throws IOException {
        float volume = json.get("volume").getAsFloat();
        float pitch = json.get("pitch").getAsFloat();
        if (!Float.isFinite(volume) || !Float.isFinite(pitch) || volume < 0 || pitch < 0)
            throw new IOException("Invalid block sound volume or pitch");
        return new BlockSoundSet(volume, pitch, Holder.direct(event(json, "break")), Holder.direct(event(json, "step")),
                Holder.direct(event(json, "place")), Holder.direct(event(json, "hit")), Holder.direct(event(json, "fall")));
    }

    BlockSoundSet at(BlockState state, BlockPos pos) {
        var direct = states.get(state);
        if (direct != null) return direct;
        var level = Minecraft.getInstance().level;
        if (level == null) return null;
        if (!logical.isEmpty()) {
            var logicalId = LogicalBlockShapes.stateId(level, pos);
            if (logicalId != null) {
                var byLogical = logical.get(logicalId);
                if (byLogical != null) return byLogical;
            }
        }
        var candidates = displays.get(state);
        if (candidates == null) return null;
        for (var entity : level.entitiesForRendering()) {
            if (!(entity instanceof ItemDisplay display) || display.isRemoved()
                    || !display.blockPosition().equals(pos)) continue;
            var render = display.itemRenderState();
            if (render == null) continue;
            var model = render.itemStack().get(DataComponents.ITEM_MODEL);
            if (model == null) continue;
            var profile = candidates.get(model);
            if (profile != null) return profile;
        }
        return null;
    }
}
