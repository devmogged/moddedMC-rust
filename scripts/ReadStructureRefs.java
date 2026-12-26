// Bounded, read-only NBT inspection for port_structures.py. No mod classes on the classpath.
import java.io.*;
import java.util.BitSet;
import java.util.HashSet;
import java.util.Set;
import java.util.TreeSet;
import java.util.zip.GZIPInputStream;

class ReadStructureRefs {
    static final int MAX_FILE = 8 << 20;
    static final int MAX_NBT = 64 << 20;
    static final int MAX_REFS = 8192;
    static final int MAX_OUTPUT = 32 << 20;

    enum Part { ROOT, BLOCK, BLOCK_DATA, ENTITY, ENTITY_DATA, PALETTES, PALETTE, PROPERTIES, VAULT_CONFIG, OTHER }

    // Only these fixed admission reasons are emitted. Raw IO errors may
    // include malformed input and remain the existing generic diagnostic.
    static final class AdmissionReview extends IOException {
        AdmissionReview(String reason) { super(reason); }
    }

    // The native connector test uses the block's palette state, not a field
    // called "pool" in an unrelated block entity. The palette can follow the
    // block list, so retain only bounded, deduplicated deferred observations.
    record TextField(String value, boolean invalid) {}
    record DeferredField(int state, TextField field) {}
    record TrialFields(Set<String> loot, boolean invalid) {}
    record BlockFields(String id, TextField pool, TextField vaultLoot, TrialFields trialLoot) {}

    static class TrialLoot {
        final TreeSet<String> loot = new TreeSet<>();
        boolean invalid;

        void add(String name) {
            if (!validRef(name) || (!loot.contains(name) && loot.size() >= MAX_REFS)) invalid = true;
            else loot.add(name);
        }
    }

    static final class TrialState extends TrialLoot {
        boolean ejectSeen, spawnSeen;
    }

    static final class TrialScan extends TrialLoot {
        boolean normalSeen, ominousSeen, keySeen, namedConfig, inline, stateSeen;
        final TrialState topState = new TrialState();
        TrialState nestedState;

        TrialFields finish() {
            // A recognized full named key takes precedence over inline modes
            // in native code. We do not resolve that registry key here.
            if (((keySeen || namedConfig) && inline) || (keySeen && namedConfig)) invalid = true;
            // TrialSpawner::load prefers the nested state compound, even an
            // empty one. Only the selected state contributes observations.
            TrialState state = nestedState != null ? nestedState : topState;
            invalid |= state.invalid;
            for (String name : state.loot) add(name);
            return loot.isEmpty() && !invalid ? null : new TrialFields(Set.copyOf(loot), invalid);
        }
    }

    final TreeSet<String> refs = new TreeSet<>();
    final BitSet jigsawStates = new BitSet(), vaultStates = new BitSet(), trialStates = new BitSet();
    final HashSet<DeferredField> deferredPools = new HashSet<>(), deferredVaults = new HashSet<>(),
        deferredTrials = new HashSet<>();
    final DataInputStream in;
    boolean palette, blocks, size, entities;
    int paletteLimit = Integer.MAX_VALUE, maxState = -1, paletteIndex;
    int sizeX, sizeY, sizeZ;
    int minX = Integer.MAX_VALUE, minY = Integer.MAX_VALUE, minZ = Integer.MAX_VALUE;
    int maxX = Integer.MIN_VALUE, maxY = Integer.MIN_VALUE, maxZ = Integer.MIN_VALUE;
    boolean hasBlockPosition;

    ReadStructureRefs(byte[] data) {
        in = new DataInputStream(new ByteArrayInputStream(data));
    }

    static byte[] unpack(byte[] raw) throws IOException {
        if (raw.length < 2 || raw[0] != 31 || raw[1] != -117) return raw;
        try (var gzip = new GZIPInputStream(new ByteArrayInputStream(raw))) {
            var data = gzip.readNBytes(MAX_NBT + 1);
            if (data.length > MAX_NBT) throw new IOException();
            return data;
        }
    }

    int count() throws IOException {
        int count = in.readInt();
        if (count < 0 || count > in.available()) throw new IOException();
        return count;
    }

    int coordinateType() throws IOException {
        int kind = in.readUnsignedByte();
        if (count() != 3) throw new IOException();
        return kind;
    }

    int integerCoordinate(int kind) throws IOException {
        return switch (kind) {
            case 1 -> in.readByte();
            case 2 -> in.readShort();
            case 3 -> in.readInt();
            case 4 -> {
                long value = in.readLong();
                // Native extract_int narrows a Long; do not silently stage an
                // out-of-range coordinate that would wrap on import.
                if (value < Integer.MIN_VALUE || value > Integer.MAX_VALUE) throw new IOException();
                yield (int) value;
            }
            default -> throw new IOException();
        };
    }

    void integerPosition(boolean block) throws IOException {
        int kind = coordinateType();
        int x = integerCoordinate(kind), y = integerCoordinate(kind), z = integerCoordinate(kind);
        if (block) {
            // NBT tag order is arbitrary: compare extrema after reading size.
            // Keep no per-block position cache and do not constrain entity anchors.
            hasBlockPosition = true;
            minX = Math.min(minX, x); minY = Math.min(minY, y); minZ = Math.min(minZ, z);
            maxX = Math.max(maxX, x); maxY = Math.max(maxY, y); maxZ = Math.max(maxZ, z);
        }
    }

    void entityPosition() throws IOException {
        int kind = coordinateType();
        for (int i = 0; i < 3; i++) {
            double value = switch (kind) {
                case 3 -> in.readInt();
                case 4 -> in.readLong();
                case 5 -> in.readFloat();
                case 6 -> in.readDouble();
                default -> throw new IOException();
            };
            // A nonfinite value is not a meaningful position even though
            // the native numeric tag decoder itself can represent it.
            if (!Double.isFinite(value)) throw new IOException();
        }
    }

    static boolean validRef(String key) {
        return key.length() <= 256 && key.matches("[a-z0-9_./:-]+");
    }

    void ref(String kind, String key) throws IOException {
        if (!validRef(key)) throw new IOException();
        refs.add(kind + " " + key);
        if (refs.size() > MAX_REFS) throw new IOException();
    }

    void poolRef(int state, TextField field) throws IOException {
        if (!palette) {
            deferredPools.add(new DeferredField(state, field));
            if (deferredPools.size() + deferredVaults.size() + deferredTrials.size() > MAX_REFS) throw new IOException();
        } else if (jigsawStates.get(state)) {
            if (field.invalid()) throw new IOException();
            // An empty/absent pool is terminal in native placement.
            if (field.value() != null && !field.value().isEmpty()) ref("pool", field.value());
        }
    }

    void vaultLootRef(TextField field) throws IOException {
        if (field.invalid()) throw new AdmissionReview("invalid or duplicate vault config loot_table");
        ref("loot", field.value());
    }

    void fallbackVaultLoot(int state, TextField field) throws IOException {
        if (!palette) {
            deferredVaults.add(new DeferredField(state, field));
            if (deferredPools.size() + deferredVaults.size() + deferredTrials.size() > MAX_REFS) throw new IOException();
        } else if (vaultStates.get(state)) {
            vaultLootRef(field);
        }
    }

    void trialLootRef(TextField field) throws IOException {
        if (field.invalid()) throw new AdmissionReview("malformed or ambiguous trial spawner loot configuration");
        ref("loot", field.value());
    }

    void fallbackTrialLoot(int state, TextField field) throws IOException {
        if (!palette) {
            deferredTrials.add(new DeferredField(state, field));
            if (deferredPools.size() + deferredVaults.size() + deferredTrials.size() > MAX_REFS)
                throw new IOException();
        } else if (trialStates.get(state)) {
            trialLootRef(field);
        }
    }

    void blockTrialLoot(int state, String id, TrialFields fields) throws IOException {
        if (fields == null || (id != null && !id.equals("minecraft:trial_spawner"))) return;
        if (fields.invalid()) {
            TextField invalid = new TextField(null, true);
            if (id == null) fallbackTrialLoot(state, invalid);
            else trialLootRef(invalid);
            return;
        }
        for (String name : fields.loot()) {
            TextField field = new TextField(name, false);
            if (id == null) fallbackTrialLoot(state, field);
            else trialLootRef(field);
        }
    }

    void trialEquipment(int depth, TrialLoot scan) throws IOException {
        if (depth > 64) throw new IOException();
        boolean lootSeen = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("loot_table")) {
                if (lootSeen || type != 8) scan.invalid = true;
                lootSeen = true;
                if (type == 8) scan.add(in.readUTF());
                else value(type, depth + 1, Part.OTHER);
            } else {
                value(type, depth + 1, Part.OTHER);
            }
        }
    }

    void trialSpawnData(int depth, TrialLoot scan) throws IOException {
        if (depth > 64) throw new IOException();
        boolean equipmentSeen = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("equipment")) {
                if (equipmentSeen || type != 10) scan.invalid = true;
                equipmentSeen = true;
                if (type == 10) trialEquipment(depth + 1, scan);
                else value(type, depth + 1, Part.OTHER);
            } else {
                // No generic walk of arbitrary entity NBT or custom rules.
                value(type, depth + 1, Part.OTHER);
            }
        }
    }

    int trialWeightedEntry(int depth, TrialLoot scan, boolean spawn) throws IOException {
        if (depth > 64) throw new IOException();
        int weight = 1;
        boolean dataSeen = false, weightSeen = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("data")) {
                if (dataSeen || type != (spawn ? 10 : 8)) scan.invalid = true;
                dataSeen = true;
                if (spawn && type == 10) trialSpawnData(depth + 1, scan);
                else if (!spawn && type == 8) scan.add(in.readUTF());
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("weight")) {
                if (weightSeen || type != 3) scan.invalid = true;
                weightSeen = true;
                if (type == 3) weight = in.readInt();
                else value(type, depth + 1, Part.OTHER);
            } else {
                value(type, depth + 1, Part.OTHER);
            }
        }
        if (!dataSeen || weight <= 0) scan.invalid = true;
        return Math.max(weight, 1);
    }

    void trialWeightedList(int depth, TrialLoot scan, boolean spawn) throws IOException {
        if (depth > 64) throw new IOException();
        int type = in.readUnsignedByte(), length = count();
        if (type > 12 || (length > 0 && type == 0)) throw new IOException();
        if (length > 0 && type != 10) scan.invalid = true;
        if (length > MAX_REFS) scan.invalid = true;
        long total = 0;
        for (int i = 0; i < length; i++) {
            if (type == 10) {
                // Both native trial weighted selectors use positive i32
                // weights and accumulate an i32 total.
                total += trialWeightedEntry(depth + 1, scan, spawn);
                if (total > Integer.MAX_VALUE) scan.invalid = true;
            } else {
                value(type, depth + 1, Part.OTHER);
            }
        }
    }

    void trialInlineRewards(int depth, TrialScan scan) throws IOException {
        if (depth > 64) throw new IOException();
        boolean rewardsSeen = false, itemsSeen = false, spawnSeen = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("loot_tables_to_eject")) {
                if (rewardsSeen || type != 9) scan.invalid = true;
                rewardsSeen = true;
                if (type == 9) trialWeightedList(depth + 1, scan, false);
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("spawn_potentials")) {
                if (spawnSeen || type != 9) scan.invalid = true;
                spawnSeen = true;
                if (type == 9) trialWeightedList(depth + 1, scan, true);
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("items_to_drop_when_ominous")) {
                if (itemsSeen || type != 8) scan.invalid = true;
                itemsSeen = true;
                if (type == 8) scan.add(in.readUTF());
                else value(type, depth + 1, Part.OTHER);
            } else {
                value(type, depth + 1, Part.OTHER);
            }
        }
    }

    void trialStateField(String key, int type, int depth, TrialState scan) throws IOException {
        if (depth > 64) throw new IOException();
        if (key.equals("ejecting_loot_table")) {
            if (scan.ejectSeen || type != 8) scan.invalid = true;
            scan.ejectSeen = true;
            if (type == 8) scan.add(in.readUTF());
            else value(type, depth + 1, Part.OTHER);
        } else if (key.equals("spawn_data")) {
            if (scan.spawnSeen || type != 10) scan.invalid = true;
            scan.spawnSeen = true;
            if (type == 10) trialSpawnData(depth + 1, scan);
            else value(type, depth + 1, Part.OTHER);
        } else {
            value(type, depth + 1, Part.OTHER);
        }
    }

    TrialState trialNestedState(int depth) throws IOException {
        if (depth > 64) throw new IOException();
        TrialState state = new TrialState();
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            trialStateField(key, type, depth, state);
        }
        return state;
    }

    void value(int type, int depth, Part part) throws IOException {
        if (depth > 64) throw new IOException();
        switch (type) {
            case 1 -> in.readByte();
            case 2 -> in.readShort();
            case 3, 5 -> in.readInt();
            case 4, 6 -> in.readLong();
            case 7 -> in.skipNBytes(count());
            case 8 -> in.skipNBytes(in.readUnsignedShort());
            case 9 -> {
                int child = in.readUnsignedByte();
                int length = count();
                if (child > 12 || (length > 0 && child == 0)) throw new IOException();
                if (part == Part.PALETTES && (child != 9 || length == 0)) throw new IOException();
                if ((part == Part.PALETTE || part == Part.BLOCK || part == Part.ENTITY)
                        && length != 0 && child != 10) throw new IOException();
                if (part == Part.PALETTE) paletteLimit = Math.min(paletteLimit, length);
                Part entry = part == Part.PALETTES ? Part.PALETTE : part;
                for (int i = 0; i < length; i++) {
                    if (part == Part.PALETTE) paletteIndex = i;
                    value(child, depth + 1, entry);
                }
            }
            case 10 -> compound(depth, part);
            case 11 -> in.skipNBytes(4L * count());
            case 12 -> in.skipNBytes(8L * count());
            default -> throw new IOException();
        }
    }

    BlockFields compound(int depth, Part part) throws IOException {
        if (depth > 64) throw new IOException();
        String id = null, pool = null, vaultLoot = null;
        boolean pos = false, blockPos = false, state = false, poolSeen = false, poolInvalid = false;
        boolean nbtSeen = false, propertiesSeen = false, lootSeen = false, passengersSeen = false;
        boolean configSeen = false, vaultLootInvalid = false;
        // The native block palette accepts string properties and otherwise
        // silently loses the malformed values. Shape validation only; the
        // exact registry still owns property-name/value resolution.
        HashSet<String> propertyKeys = part == Part.PROPERTIES ? new HashSet<>() : null;
        int stateIndex = -1;
        BlockFields blockFields = null;
        TextField vaultConfig = null;
        TrialScan trial = null;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (part == Part.PROPERTIES) {
                if (type != 8 || !propertyKeys.add(key) || propertyKeys.size() > MAX_REFS)
                    throw new AdmissionReview("invalid or duplicate palette property");
                in.readUTF();
            } else if (part == Part.ROOT && key.equals("size")) {
                if (size || type != 9) throw new IOException();
                int kind = coordinateType();
                int x = integerCoordinate(kind), y = integerCoordinate(kind), z = integerCoordinate(kind);
                if (x <= 0 || y <= 0 || z <= 0) throw new IOException();
                refs.add("size " + x + " " + y + " " + z);
                sizeX = x; sizeY = y; sizeZ = z;
                size = true;
            } else if (part == Part.ROOT && (key.equals("palette") || key.equals("palettes"))) {
                if (palette || type != 9) throw new IOException();
                palette = true;
                value(type, depth + 1, key.equals("palettes") ? Part.PALETTES : Part.PALETTE);
                for (var observation : deferredPools) poolRef(observation.state(), observation.field());
                deferredPools.clear();
                for (var observation : deferredVaults) fallbackVaultLoot(observation.state(), observation.field());
                deferredVaults.clear();
                for (var observation : deferredTrials) fallbackTrialLoot(observation.state(), observation.field());
                deferredTrials.clear();
            } else if (part == Part.ROOT && key.equals("blocks")) {
                if (blocks || type != 9) throw new IOException();
                blocks = true;
                value(type, depth + 1, Part.BLOCK);
            } else if (part == Part.ROOT && key.equals("entities")) {
                if (entities || type != 9) throw new IOException();
                entities = true;
                value(type, depth + 1, Part.ENTITY);
            } else if ((part == Part.BLOCK || part == Part.ENTITY) && key.equals("pos")) {
                if (pos || type != 9) throw new IOException();
                if (part == Part.BLOCK) integerPosition(true);
                else entityPosition();
                pos = true;
            } else if (part == Part.ENTITY && key.equals("blockPos")) {
                if (blockPos || type != 9) throw new IOException();
                integerPosition(false);
                blockPos = true;
            } else if (part == Part.BLOCK && key.equals("state")) {
                if (state || type != 3) throw new IOException();
                stateIndex = in.readInt();
                if (stateIndex < 0) throw new IOException();
                maxState = Math.max(maxState, stateIndex);
                state = true;
            } else if ((part == Part.BLOCK || part == Part.ENTITY) && key.equals("nbt")) {
                if (nbtSeen || type != 10) throw new AdmissionReview("invalid or duplicate block/entity nbt compound");
                nbtSeen = true;
                if (part == Part.BLOCK) {
                    blockFields = compound(depth + 1, Part.BLOCK_DATA);
                } else {
                    value(type, depth + 1, Part.ENTITY_DATA);
                }
            } else if (part == Part.PALETTE && (key.equals("Name") || key.equals("id") || key.isEmpty())) {
                if (id != null || type != 8) throw new IOException();
                id = in.readUTF();
            } else if (part == Part.PALETTE && (key.equals("properties") || key.equals("Properties"))) {
                if (propertiesSeen || type != 10) throw new AdmissionReview("invalid or duplicate palette properties compound");
                propertiesSeen = true;
                value(type, depth + 1, Part.PROPERTIES);
            } else if ((part == Part.BLOCK_DATA || part == Part.ENTITY_DATA) && key.equals("id")) {
                if (id != null || type != 8) throw new IOException();
                id = in.readUTF();
            } else if (part == Part.BLOCK_DATA && key.equals("pool")) {
                if (type == 8) {
                    String candidate = in.readUTF();
                    if (poolSeen || (!candidate.isEmpty() && !validRef(candidate))) poolInvalid = true;
                    else pool = candidate;
                } else {
                    poolInvalid = true;
                    value(type, depth + 1, Part.OTHER);
                }
                poolSeen = true;
            } else if (part == Part.BLOCK_DATA && key.equals("config")) {
                // Only an actual vault uses this nested loot field as a
                // reward lookup. Capture its shape without interpreting
                // unrelated block entity config payloads.
                if (configSeen || type != 8) {
                    // A trial spawner's direct config is a full registry key,
                    // unlike the vault compound. Only a trial ID/fallback
                    // will consume this observation.
                    if (trial == null) trial = new TrialScan();
                    trial.invalid = true;
                }
                if (!configSeen && type == 10) {
                    vaultConfig = compound(depth + 1, Part.VAULT_CONFIG).vaultLoot();
                } else {
                    if (type == 8) {
                        if (trial == null) trial = new TrialScan();
                        String name = in.readUTF();
                        if (configSeen || trial.namedConfig || !validRef(name)) trial.invalid = true;
                        trial.namedConfig = true;
                    } else {
                        value(type, depth + 1, Part.OTHER);
                    }
                    vaultConfig = new TextField(null, true);
                }
                configSeen = true;
            } else if (part == Part.BLOCK_DATA && key.equals("key")) {
                if (trial == null) trial = new TrialScan();
                if (trial.keySeen || type != 8) trial.invalid = true;
                trial.keySeen = true;
                if (type == 8) {
                    if (!validRef(in.readUTF())) trial.invalid = true;
                } else {
                    value(type, depth + 1, Part.OTHER);
                }
            } else if (part == Part.BLOCK_DATA && (key.equals("normal_config") || key.equals("ominous_config"))) {
                if (trial == null) trial = new TrialScan();
                if (key.equals("normal_config")) {
                    if (trial.normalSeen) trial.invalid = true;
                    trial.normalSeen = true;
                } else {
                    if (trial.ominousSeen) trial.invalid = true;
                    trial.ominousSeen = true;
                }
                if (type == 10) {
                    trial.inline = true;
                    trialInlineRewards(depth + 1, trial);
                } else if (type == 8) {
                    // Registry-backed mode identifiers are opaque in this
                    // inline-reward pass; preserve well-formed string data.
                    if (!validRef(in.readUTF())) trial.invalid = true;
                } else {
                    trial.invalid = true;
                    value(type, depth + 1, Part.OTHER);
                }
            } else if (part == Part.BLOCK_DATA && key.equals("spawner_data")) {
                if (trial == null) trial = new TrialScan();
                if (trial.stateSeen || type != 10) trial.invalid = true;
                trial.stateSeen = true;
                if (type == 10) trial.nestedState = trialNestedState(depth + 1);
                else value(type, depth + 1, Part.OTHER);
            } else if (part == Part.BLOCK_DATA && (key.equals("ejecting_loot_table") || key.equals("spawn_data"))) {
                if (trial == null) trial = new TrialScan();
                trialStateField(key, type, depth, trial.topState);
            } else if (part == Part.VAULT_CONFIG && key.equals("loot_table")) {
                if (type == 8) {
                    String candidate = in.readUTF();
                    if (lootSeen || !validRef(candidate)) vaultLootInvalid = true;
                    else vaultLoot = candidate;
                } else {
                    value(type, depth + 1, Part.OTHER);
                    vaultLootInvalid = true;
                }
                lootSeen = true;
            } else if (part == Part.ENTITY_DATA && key.equals("Passengers")) {
                // Structure spawning uses the static entity loader, not the
                // general recursive passenger loader. Custom initialization
                // could provide its own handling, but cannot be inferred from
                // this NBT. Preserve empty lists; review nonempty or malformed.
                if (passengersSeen || type != 9) throw new AdmissionReview("invalid or duplicate entity Passengers list");
                passengersSeen = true;
                int child = in.readUnsignedByte();
                if (child > 12) throw new AdmissionReview("invalid entity Passengers list type");
                if (count() != 0) throw new AdmissionReview("nonempty entity Passengers needs native behavior review");
            } else if ((part == Part.BLOCK_DATA || part == Part.ENTITY_DATA) && key.equals("LootTable")) {
                if (lootSeen || type != 8) throw new AdmissionReview("invalid or duplicate LootTable field");
                lootSeen = true;
                ref("loot", in.readUTF());
            } else {
                value(type, depth + 1, Part.OTHER);
            }
        }
        if (part == Part.BLOCK) {
            if (!pos || !state) throw new IOException();
            if (blockFields != null) {
                if (blockFields.pool() != null) poolRef(stateIndex, blockFields.pool());
                if (blockFields.vaultLoot() != null) {
                    // Native placement seeds the block entity ID from the
                    // final block, then an authored NBT id overrides it.
                    // Use the raw palette fallback only when no id is given.
                    if ("minecraft:vault".equals(blockFields.id())) vaultLootRef(blockFields.vaultLoot());
                    else if (blockFields.id() == null) fallbackVaultLoot(stateIndex, blockFields.vaultLoot());
                }
                blockTrialLoot(stateIndex, blockFields.id(), blockFields.trialLoot());
            }
        }
        if (part == Part.ENTITY && (!pos || !blockPos)) throw new IOException();
        if (part == Part.PALETTE) {
            if (id == null) throw new IOException();
            ref("block", id);
            // Conservatively include a connector if any saved palette variant
            // marks this block-state index as a jigsaw.
            if (id.equals("minecraft:jigsaw")) jigsawStates.set(paletteIndex);
            if (id.equals("minecraft:vault") || id.equals("vault")) vaultStates.set(paletteIndex);
            if (id.equals("minecraft:trial_spawner") || id.equals("trial_spawner")) trialStates.set(paletteIndex);
        }
        if (part == Part.ENTITY_DATA && id != null) ref("entity", id);
        if (part == Part.BLOCK_DATA) {
            TrialFields trialFields = trial == null ? null : trial.finish();
            if (poolSeen || vaultConfig != null || trialFields != null)
                return new BlockFields(id, poolSeen ? new TextField(pool, poolInvalid) : null, vaultConfig, trialFields);
        }
        if (part == Part.VAULT_CONFIG) {
            return new BlockFields(null, null, lootSeen ? new TextField(vaultLoot, vaultLootInvalid) : null, null);
        }
        return null;
    }

    void read() throws IOException {
        if (in.readUnsignedByte() != 10) throw new IOException();
        in.readUTF();
        value(10, 0, Part.ROOT);
        if (in.available() != 0 || !size || !blocks || !palette || maxState >= paletteLimit) throw new IOException();
        // The native piece bounding box uses the declared size while
        // placement consumes raw local block positions. Refuse ambiguous
        // geometry rather than certify a block lying outside that box.
        if (hasBlockPosition && (minX < 0 || minY < 0 || minZ < 0
                || maxX >= sizeX || maxY >= sizeY || maxZ >= sizeZ))
            throw new AdmissionReview("block position outside declared template size");
    }

    public static void main(String[] args) throws IOException {
        var stream = new DataInputStream(new BufferedInputStream(System.in));
        long budget = 1L << 30;
        int output = MAX_OUTPUT;
        for (int length; (length = stream.readInt()) != 0;) {
            if (length < 0 || length > MAX_FILE) throw new IOException("Oversized template");
            var raw = new byte[length];
            stream.readFully(raw);
            try {
                if (budget <= 0 || output <= 0) throw new IOException();
                var data = unpack(raw);
                budget -= data.length;
                if (budget < 0) throw new IOException();
                var reader = new ReadStructureRefs(data);
                reader.read();
                for (String ref : reader.refs) output -= ref.length() + 2;
                if (output < 0) throw new IOException();
                for (String ref : reader.refs) System.out.println(ref);
            } catch (AdmissionReview e) {
                System.out.println("review invalid or oversized structure NBT: " + e.getMessage());
            } catch (IOException e) {
                System.out.println("review invalid or oversized structure NBT");
            }
            System.out.println("=");
        }
    }
}
