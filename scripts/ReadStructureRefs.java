// Bounded, read-only NBT inspection for port_structures.py. No mod classes on the classpath.
import java.io.*;
import java.nio.charset.StandardCharsets;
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
    record TrialFields(Set<String> loot, Set<String> entities, Set<String> kinds,
                       String fullConfig, String normalConfig, String ominousConfig,
                       boolean invalid, boolean identityInvalid) {}
    record DeferredTrialRef(int state, String kind, TextField field) {}
    record HiveFields(Set<String> loot, boolean invalid) {}
    record SpawnTarget(String entity, String customKind, boolean invalid) {}
    record SpawnerFields(SpawnTarget target, boolean invalid) {}
    record DeferredSpawner(int state, SpawnerFields fields) {}
    record BlockFields(String id, TextField pool, TextField finalState, TextField vaultLoot, TrialFields trialLoot,
                       SpawnerFields spawner, HiveFields hiveLoot, boolean connectorInvalid) {}

    static final class SpawnerScan {
        SpawnTarget data, potential;
        String legacy;
        final HashSet<String> numbers = new HashSet<>();
        boolean invalid, dataSeen, potentialSeen, legacySeen;

        SpawnerFields finish() {
            if (data != null) invalid |= data.invalid();
            if (potential != null) invalid |= potential.invalid();
            String entity = data == null ? null : data.entity();
            String custom = data == null ? null : data.customKind();
            if (potential != null) {
                // Native retains only SpawnData/the first potential identity.
                // A different subsequent pool, or a logical kind that cannot
                // be reconstructed from a potential, needs explicit porting.
                if (custom != null || potential.customKind() != null) invalid = true;
                if (entity == null) entity = potential.entity();
                else if (potential.entity() != null && !entity.equals(potential.entity())) invalid = true;
            }
            if (entity == null) entity = legacy;
            else if (legacy != null && !entity.equals(legacy)) invalid = true;
            if (custom != null && entity == null) invalid = true;
            return entity == null && !invalid ? null :
                new SpawnerFields(new SpawnTarget(entity, custom, false), invalid);
        }
    }

    static class TrialLoot {
        final TreeSet<String> loot = new TreeSet<>(), entities = new TreeSet<>(), kinds = new TreeSet<>();
        boolean invalid, identityInvalid;

        boolean addBounded(Set<String> target, String name) {
            if (!validRef(name) || (!target.contains(name)
                    && loot.size() + entities.size() + kinds.size() >= MAX_REFS)) return false;
            target.add(name);
            return true;
        }

        void add(String name) {
            if (!addBounded(loot, name)) invalid = true;
        }

        void addEntity(String name) {
            if (!addBounded(entities, name)) identityInvalid = true;
        }

        void addKind(String name) {
            if (!addBounded(kinds, name)) identityInvalid = true;
        }
    }

    static final class HiveScan {
        final TreeSet<String> loot = new TreeSet<>();
        boolean invalid, occupantsSeen;

        void add(String key) {
            if (!validRef(key) || (!loot.contains(key) && loot.size() >= MAX_REFS)) invalid = true;
            else loot.add(key);
        }

        HiveFields finish() {
            return loot.isEmpty() && !invalid ? null : new HiveFields(Set.copyOf(loot), invalid);
        }
    }

    static final class TrialState extends TrialLoot {
        boolean ejectSeen, spawnSeen;
    }

    static final class TrialScan extends TrialLoot {
        boolean normalSeen, ominousSeen, keySeen, namedConfig, inline, stateSeen;
        String fullConfig, normalConfig, ominousConfig;
        final TrialState topState = new TrialState();
        TrialState nestedState;

        TrialFields finish() {
            // A recognized full named key takes precedence over inline modes
            // in native code. We do not resolve that registry key here.
            if (((keySeen || namedConfig) && (inline || normalSeen || ominousSeen))
                    || (keySeen && namedConfig)) invalid = true;
            // TrialSpawner::load prefers the nested state compound, even an
            // empty one. Only the selected state contributes observations.
            TrialState state = nestedState != null ? nestedState : topState;
            invalid |= state.invalid;
            identityInvalid |= state.identityInvalid;
            for (String name : state.loot) add(name);
            for (String name : state.entities) addEntity(name);
            for (String name : state.kinds) addKind(name);
            return loot.isEmpty() && entities.isEmpty() && kinds.isEmpty()
                    && fullConfig == null && normalConfig == null && ominousConfig == null
                    && !invalid && !identityInvalid ? null :
                new TrialFields(Set.copyOf(loot), Set.copyOf(entities), Set.copyOf(kinds),
                    fullConfig, normalConfig, ominousConfig, invalid, identityInvalid);
        }
    }

    final TreeSet<String> refs = new TreeSet<>();
    final BitSet jigsawStates = new BitSet(), vaultStates = new BitSet(), trialStates = new BitSet(),
        spawnerStates = new BitSet(), hiveStates = new BitSet();
    final HashSet<DeferredField> deferredPools = new HashSet<>(), deferredVaults = new HashSet<>(),
        deferredHives = new HashSet<>(), deferredFinalStates = new HashSet<>();
    final HashSet<DeferredTrialRef> deferredTrials = new HashSet<>();
    final HashSet<DeferredSpawner> deferredSpawners = new HashSet<>();
    final BitSet deferredConnectorReviews = new BitSet();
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

    int deferredCount() {
        return deferredPools.size() + deferredVaults.size() + deferredTrials.size()
            + deferredSpawners.size() + deferredHives.size() + deferredFinalStates.size();
    }

    void poolRef(int state, TextField field) throws IOException {
        if (!palette) {
            deferredPools.add(new DeferredField(state, field));
            if (deferredCount() > MAX_REFS) throw new IOException();
        } else if (jigsawStates.get(state)) {
            if (field.invalid()) throw new IOException();
            // An empty/absent pool is terminal in native placement.
            if (field.value() != null && !field.value().isEmpty()) ref("pool", field.value());
        }
    }

    static boolean connectorField(String key) {
        return switch (key) {
            case "name", "target", "joint", "selection_priority", "placement_priority" -> true;
            default -> false;
        };
    }

    static boolean priorityField(String key) {
        return key.equals("selection_priority") || key.equals("placement_priority");
    }

    static boolean connectorName(String name) {
        // Native attachment uses the authored string exactly. Missing fields
        // keep their native path-specific defaults, and an empty authored
        // name/target does not imply a named resource to resolve.
        // This is an opaque connector label, not a dependency reference;
        // the native string has no 256-character reference cap.
        return name.isEmpty() || name.matches("(?:[a-z0-9_.-]+:)?[a-z0-9_./-]+");
    }

    void connectorReview(int state) throws IOException {
        if (!palette) {
            // Only one bit per state is needed, unlike deferred dependency
            // objects. A later palette needs at least state+1 encoded
            // bytes, so even a forged huge index cannot make BitSet
            // allocate above the bounded NBT input (at most MAX_NBT/8 bytes).
            if (state >= in.available()) throw new IOException();
            deferredConnectorReviews.set(state);
        } else if (jigsawStates.get(state)) {
            throw new AdmissionReview("malformed or duplicate jigsaw connector metadata");
        }
    }

    static String finalStateBlock(String state) {
        if (state.length() > 4096) return null;
        int open = state.indexOf('['), close = state.indexOf(']');
        String name = open < 0 ? state : state.substring(0, open);
        if (!validRef(name) || !name.matches("(?:[a-z0-9_.-]+:)?[a-z0-9_./-]+")) return null;
        if (open < 0) return close < 0 ? name : null;
        // The native parser takes the last closing bracket without checking
        // its order relative to the first opening bracket. Reject malformed
        // bounds and ambiguous properties before admitting this template.
        if (close != state.length() - 1 || open >= close || state.indexOf('[', open + 1) >= 0)
            return null;
        String properties = state.substring(open + 1, close);
        if (properties.isEmpty()) return name;
        if (!properties.matches("[a-z0-9_ \\t=,-]+")) return null;
        HashSet<String> seen = new HashSet<>();
        for (String pair : properties.split(",", -1)) {
            String[] parts = pair.split("=", -1);
            if (parts.length != 2) return null;
            String key = parts[0].trim(), value = parts[1].trim();
            if (!key.matches("[a-z0-9_]+") || !value.matches("[a-z0-9_-]+") || !seen.add(key))
                return null;
        }
        return name;
    }

    void finalStateRef(int state, TextField field) throws IOException {
        if (!palette) {
            deferredFinalStates.add(new DeferredField(state, field));
            if (deferredCount() > MAX_REFS) throw new IOException();
        } else if (jigsawStates.get(state)) {
            if (field.invalid()) throw new AdmissionReview("malformed or duplicate jigsaw final_state");
            // Record the same block identity observation as a normal palette
            // entry. Actual block/property registry resolution is not proven.
            ref("block", field.value());
        }
    }

    void vaultLootRef(TextField field) throws IOException {
        if (field.invalid()) throw new AdmissionReview("invalid or duplicate vault config loot_table");
        ref("loot", field.value());
    }

    void fallbackVaultLoot(int state, TextField field) throws IOException {
        if (!palette) {
            deferredVaults.add(new DeferredField(state, field));
            if (deferredCount() > MAX_REFS) throw new IOException();
        } else if (vaultStates.get(state)) {
            vaultLootRef(field);
        }
    }

    void trialRef(String kind, TextField field) throws IOException {
        if (field.invalid()) {
            if (kind.equals("trial_spawner_entity"))
                throw new AdmissionReview("invalid or missing trial spawner entity identity");
            throw new AdmissionReview("malformed or ambiguous trial spawner loot configuration");
        }
        ref(kind, field.value());
    }

    void fallbackTrialRef(int state, String kind, TextField field) throws IOException {
        if (!palette) {
            deferredTrials.add(new DeferredTrialRef(state, kind, field));
            if (deferredCount() > MAX_REFS) throw new IOException();
        } else if (trialStates.get(state)) {
            trialRef(kind, field);
        }
    }

    void blockTrialRef(int state, String id, String kind, TextField field) throws IOException {
        if (id == null) fallbackTrialRef(state, kind, field);
        else trialRef(kind, field);
    }

    void blockTrialLoot(int state, String id, TrialFields fields) throws IOException {
        if (fields == null || (id != null && !id.equals("minecraft:trial_spawner"))) return;
        if (fields.invalid()) {
            blockTrialRef(state, id, "loot", new TextField(null, true));
            return;
        }
        if (fields.identityInvalid()) {
            blockTrialRef(state, id, "trial_spawner_entity", new TextField(null, true));
            return;
        }
        for (String name : fields.loot())
            blockTrialRef(state, id, "loot", new TextField(name, false));
        for (String name : fields.entities())
            blockTrialRef(state, id, "trial_spawner_entity", new TextField(name, false));
        for (String name : fields.kinds())
            blockTrialRef(state, id, "trial_spawner_kind", new TextField(name, false));
        if (fields.fullConfig() != null)
            blockTrialRef(state, id, "trial_full_config", new TextField(fields.fullConfig(), false));
        if (fields.normalConfig() != null)
            blockTrialRef(state, id, "trial_normal_config", new TextField(fields.normalConfig(), false));
        if (fields.ominousConfig() != null)
            blockTrialRef(state, id, "trial_ominous_config", new TextField(fields.ominousConfig(), false));
    }

    void hiveLootRef(TextField field) throws IOException {
        if (field.invalid()) throw new AdmissionReview("malformed or ambiguous authored hive occupant loot");
        ref("loot", field.value());
    }

    void fallbackHiveLoot(int state, TextField field) throws IOException {
        if (!palette) {
            deferredHives.add(new DeferredField(state, field));
            if (deferredCount() > MAX_REFS) throw new IOException();
        } else if (hiveStates.get(state)) {
            hiveLootRef(field);
        }
    }

    void blockHiveLoot(int state, String id, HiveFields fields) throws IOException {
        if (fields == null || (id != null && !id.equals("minecraft:beehive"))) return;
        if (fields.invalid()) {
            TextField invalid = new TextField(null, true);
            if (id == null) fallbackHiveLoot(state, invalid);
            else hiveLootRef(invalid);
            return;
        }
        for (String key : fields.loot()) {
            TextField field = new TextField(key, false);
            if (id == null) fallbackHiveLoot(state, field);
            else hiveLootRef(field);
        }
    }

    void hiveOccupantData(int depth, HiveScan scan) throws IOException {
        if (depth > 64) throw new IOException();
        boolean idSeen = false, lootSeen = false, seedSeen = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("id")) {
                if (idSeen || type != 8) scan.invalid = true;
                idSeen = true;
                if (type == 8) {
                    String id = in.readUTF();
                    // Beehive restores only BeeEntity; a missing id defaults
                    // to bee. Other identity or malformed authored data is review.
                    if (!id.equals("minecraft:bee") && !id.equals("bee")) scan.invalid = true;
                } else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("DeathLootTable")) {
                if (lootSeen || type != 8) scan.invalid = true;
                lootSeen = true;
                if (type == 8) scan.add(in.readUTF());
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("DeathLootTableSeed")) {
                if (seedSeen || type != 4) scan.invalid = true;
                seedSeen = true;
                if (type == 4) in.readLong();
                else value(type, depth + 1, Part.OTHER);
            } else {
                // The restoration path strips equipment and passengers.
                // Do not infer dependencies from arbitrary nested fields.
                value(type, depth + 1, Part.OTHER);
            }
        }
    }

    void hiveOccupant(int depth, HiveScan scan) throws IOException {
        if (depth > 64) throw new IOException();
        boolean dataSeen = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("entity_data") || key.equals("EntityData")) {
                // Native chooses the modern compound first, then the legacy
                // alias. An authored mix is conservatively manual review.
                if (dataSeen || type != 10) scan.invalid = true;
                dataSeen = true;
                if (type == 10) hiveOccupantData(depth + 1, scan);
                else value(type, depth + 1, Part.OTHER);
            } else value(type, depth + 1, Part.OTHER);
        }
        if (!dataSeen) scan.invalid = true;
    }

    void hiveOccupants(int depth, HiveScan scan) throws IOException {
        if (depth > 64) throw new IOException();
        int type = in.readUnsignedByte(), length = count();
        if (type > 12 || (length > 0 && type == 0)) throw new IOException();
        if ((length > 0 && type != 10) || length > MAX_REFS) scan.invalid = true;
        for (int i = 0; i < length; i++) {
            if (type == 10 && i < MAX_REFS) hiveOccupant(depth + 1, scan);
            else value(type, depth + 1, Part.OTHER);
        }
    }

    static boolean spawnerNumber(String key) {
        return switch (key) {
            case "Delay", "MinSpawnDelay", "MaxSpawnDelay", "SpawnCount", "SpawnRange",
                 "MaxNearbyEntities", "RequiredPlayerRange" -> true;
            default -> false;
        };
    }

    void spawnerNumber(String key, int type, int depth, SpawnerScan scan) throws IOException {
        if (!scan.numbers.add(key)) scan.invalid = true;
        int number;
        switch (type) {
            case 1 -> number = in.readByte();
            case 2 -> number = in.readShort();
            case 3 -> number = in.readInt();
            default -> {
                scan.invalid = true;
                value(type, depth + 1, Part.OTHER);
                return;
            }
        }
        // parse_spawner_nbt accepts all three types, but the native save
        // writes seven signed shorts. Wider Ints cannot survive a restart.
        if (number < Short.MIN_VALUE || number > Short.MAX_VALUE) scan.invalid = true;
    }

    static String canonicalEntity(String id) {
        return id.indexOf(':') < 0 ? "minecraft:" + id : id;
    }

    SpawnTarget spawnerEntity(int depth) throws IOException {
        if (depth > 64) throw new IOException();
        String entity = null, custom = null;
        boolean idSeen = false, customSeen = false, invalid = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("id")) {
                if (idSeen || type != 8) invalid = true;
                idSeen = true;
                if (type == 8) {
                    String id = in.readUTF();
                    if (!validRef(id)) invalid = true;
                    else entity = canonicalEntity(id);
                } else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("pumpkin:custom_spawn_kind")) {
                if (customSeen || type != 8) invalid = true;
                customSeen = true;
                if (type == 8) {
                    String name = in.readUTF();
                    if (!validRef(name)) invalid = true;
                    else custom = name;
                } else value(type, depth + 1, Part.OTHER);
            } else {
                // The ordinary spawner only reconstructs the physical and
                // optional logical identity, not arbitrary authored entity NBT.
                invalid = true;
                value(type, depth + 1, Part.OTHER);
            }
        }
        return new SpawnTarget(entity, custom, invalid);
    }

    SpawnTarget spawnerData(int depth) throws IOException {
        if (depth > 64) throw new IOException();
        SpawnTarget nested = null;
        String direct = null;
        boolean idSeen = false, entitySeen = false, invalid = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("entity")) {
                if (entitySeen || type != 10) invalid = true;
                entitySeen = true;
                if (type == 10) nested = spawnerEntity(depth + 1);
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("id")) {
                if (idSeen || type != 8) invalid = true;
                idSeen = true;
                if (type == 8) {
                    String id = in.readUTF();
                    if (!validRef(id)) invalid = true;
                    else direct = canonicalEntity(id);
                } else value(type, depth + 1, Part.OTHER);
            } else {
                // Equipment, spawn rules and other data are not applied by
                // MobSpawnerBlockEntity; require a real port rather than drop them.
                invalid = true;
                value(type, depth + 1, Part.OTHER);
            }
        }
        String entity = nested == null ? null : nested.entity();
        String custom = nested == null ? null : nested.customKind();
        if (nested != null) invalid |= nested.invalid();
        if (entity == null) entity = direct;
        else if (direct != null && !entity.equals(direct)) invalid = true;
        if (custom != null && entity == null) invalid = true;
        return new SpawnTarget(entity, custom, invalid);
    }

    SpawnTarget spawnerPotential(int depth) throws IOException {
        if (depth > 64) throw new IOException();
        SpawnTarget modern = null, legacy = null;
        boolean dataSeen = false, entitySeen = false, weightSeen = false, invalid = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("data")) {
                if (dataSeen || type != 10) invalid = true;
                dataSeen = true;
                if (type == 10) modern = spawnerData(depth + 1);
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("entity")) {
                if (entitySeen || type != 10) invalid = true;
                entitySeen = true;
                if (type == 10) legacy = spawnerEntity(depth + 1);
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("weight")) {
                if (weightSeen || type != 3) invalid = true;
                weightSeen = true;
                if (type == 3) {
                    if (in.readInt() <= 0) invalid = true;
                } else value(type, depth + 1, Part.OTHER);
            } else {
                invalid = true;
                value(type, depth + 1, Part.OTHER);
            }
        }
        if (modern != null && legacy != null) invalid = true;
        SpawnTarget selected = modern != null ? modern : legacy;
        // Current native fallback reads only an entity ID, not custom_kind.
        if (selected == null || selected.entity() == null || selected.customKind() != null)
            return new SpawnTarget(null, null, true);
        return new SpawnTarget(selected.entity(), null, invalid || selected.invalid());
    }

    SpawnTarget spawnerPotentials(int depth) throws IOException {
        if (depth > 64) throw new IOException();
        int type = in.readUnsignedByte(), length = count();
        if (type > 12 || (length > 0 && type == 0)) throw new IOException();
        if (length == 0) return null;
        SpawnTarget selected = null;
        for (int i = 0; i < length; i++) {
            if (i == 0 && type == 10) selected = spawnerPotential(depth + 1);
            else value(type, depth + 1, Part.OTHER);
        }
        if (selected == null || length != 1) return new SpawnTarget(null, null, true);
        return selected;
    }

    void ordinarySpawnerRef(SpawnerFields fields) throws IOException {
        if (fields.invalid()) throw new AdmissionReview("ordinary spawner has unsupported or ambiguous authored spawn data");
        if (fields.target().entity() != null) ref("spawner_entity", fields.target().entity());
        if (fields.target().customKind() != null) ref("spawner_kind", fields.target().customKind());
    }

    void fallbackSpawner(int state, SpawnerFields fields) throws IOException {
        if (!palette) {
            deferredSpawners.add(new DeferredSpawner(state, fields));
            if (deferredCount() > MAX_REFS)
                throw new IOException();
        } else if (spawnerStates.get(state)) {
            ordinarySpawnerRef(fields);
        }
    }

    void blockSpawner(int state, String id, SpawnerFields fields) throws IOException {
        if (fields == null || (id != null && !id.equals("minecraft:mob_spawner"))) return;
        if (id == null) fallbackSpawner(state, fields);
        else ordinarySpawnerRef(fields);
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

    SpawnTarget trialSpawnEntity(int depth) throws IOException {
        if (depth > 64) throw new IOException();
        String entity = null, custom = null;
        boolean idSeen = false, customSeen = false, invalid = false;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("id")) {
                if (idSeen || type != 8) invalid = true;
                idSeen = true;
                if (type == 8) {
                    String name = in.readUTF();
                    if (!validRef(name)) invalid = true;
                    else entity = canonicalEntity(name);
                } else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("pumpkin:custom_spawn_kind")) {
                if (customSeen || type != 8) invalid = true;
                customSeen = true;
                if (type == 8) {
                    String name = in.readUTF();
                    if (!validRef(name)) invalid = true;
                    else custom = name;
                } else value(type, depth + 1, Part.OTHER);
            } else value(type, depth + 1, Part.OTHER);
        }
        return new SpawnTarget(entity, custom, invalid);
    }

    void trialSpawnData(int depth, TrialLoot scan) throws IOException {
        if (depth > 64) throw new IOException();
        boolean equipmentSeen = false, entitySeen = false, idSeen = false;
        SpawnTarget nested = null;
        String direct = null;
        for (int type; (type = in.readUnsignedByte()) != 0;) {
            String key = in.readUTF();
            if (key.equals("equipment")) {
                if (equipmentSeen || type != 10) scan.invalid = true;
                equipmentSeen = true;
                if (type == 10) trialEquipment(depth + 1, scan);
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("entity")) {
                if (entitySeen || type != 10) scan.identityInvalid = true;
                entitySeen = true;
                if (type == 10) nested = trialSpawnEntity(depth + 1);
                else value(type, depth + 1, Part.OTHER);
            } else if (key.equals("id")) {
                if (idSeen || type != 8) scan.identityInvalid = true;
                idSeen = true;
                if (type == 8) {
                    String name = in.readUTF();
                    if (!validRef(name)) scan.identityInvalid = true;
                    else direct = canonicalEntity(name);
                } else value(type, depth + 1, Part.OTHER);
            } else {
                // No generic walk of arbitrary entity NBT or custom rules.
                value(type, depth + 1, Part.OTHER);
            }
        }
        // Native takes the nested physical id first, falling back to a direct
        // legacy id. A present SpawnData with neither cannot spawn anything.
        // Preserve the exact declared logical kind, not a guessed carrier.
        String entity = nested == null ? null : nested.entity();
        if (nested != null) scan.identityInvalid |= nested.invalid();
        if (entity == null) entity = direct;
        else if (direct != null && !entity.equals(direct)) scan.identityInvalid = true;
        if (entity == null) scan.identityInvalid = true;
        else scan.addEntity(entity);
        if (nested != null && nested.customKind() != null) scan.addKind(nested.customKind());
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
        boolean lootSeedSeen = false, lootSeedInvalid = false, deathLootSeen = false, deathSeedSeen = false;
        boolean configSeen = false, vaultLootInvalid = false, finalSeen = false, finalInvalid = false;
        String finalBlock = null;
        HashSet<String> connectorFields = null;
        boolean connectorInvalid = false;
        // The native block palette accepts string properties and otherwise
        // silently loses the malformed values. Shape validation only; the
        // exact registry still owns property-name/value resolution.
        HashSet<String> propertyKeys = part == Part.PROPERTIES ? new HashSet<>() : null;
        int stateIndex = -1;
        BlockFields blockFields = null;
        TextField vaultConfig = null;
        TrialScan trial = null;
        SpawnerScan spawner = null;
        HiveScan hive = null;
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
                for (var observation : deferredFinalStates) finalStateRef(observation.state(), observation.field());
                deferredFinalStates.clear();
                if (deferredConnectorReviews.intersects(jigsawStates))
                    throw new AdmissionReview("malformed or duplicate jigsaw connector metadata");
                deferredConnectorReviews.clear();
                for (var observation : deferredVaults) fallbackVaultLoot(observation.state(), observation.field());
                deferredVaults.clear();
                for (var observation : deferredTrials)
                    fallbackTrialRef(observation.state(), observation.kind(), observation.field());
                deferredTrials.clear();
                for (var observation : deferredSpawners) fallbackSpawner(observation.state(), observation.fields());
                deferredSpawners.clear();
                for (var observation : deferredHives) fallbackHiveLoot(observation.state(), observation.field());
                deferredHives.clear();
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
            } else if (part == Part.BLOCK_DATA && connectorField(key)) {
                if (connectorFields == null) connectorFields = new HashSet<>();
                if (!connectorFields.add(key)) connectorInvalid = true;
                if (priorityField(key)) {
                    // Native NbtTag::extract_int accepts only Int and the
                    // Jigsaw priority fields are signed i32, with no narrower
                    // admission limit inferred from placement order.
                    if (type == 3) in.readInt();
                    else {
                        connectorInvalid = true;
                        value(type, depth + 1, Part.OTHER);
                    }
                } else if (type == 8) {
                    // All admitted connector labels/joints are ASCII. Read
                    // the bounded raw bytes without a modified-UTF decoder
                    // that can throw on unrelated ordinary UTF-8 fields.
                    // Non-ASCII is only a review on an actual Jigsaw state.
                    int length = in.readUnsignedShort();
                    byte[] raw = in.readNBytes(length);
                    if (raw.length != length) throw new IOException();
                    String field = new String(raw, StandardCharsets.ISO_8859_1);
                    if (key.equals("joint")) {
                        if (!field.equals("aligned") && !field.equals("rollable")) connectorInvalid = true;
                    } else if (!connectorName(field)) connectorInvalid = true;
                } else {
                    connectorInvalid = true;
                    value(type, depth + 1, Part.OTHER);
                }
            } else if (part == Part.BLOCK_DATA && key.equals("final_state")) {
                if (finalSeen || type != 8) finalInvalid = true;
                finalSeen = true;
                if (type == 8) {
                    String block = finalStateBlock(in.readUTF());
                    if (block == null) finalInvalid = true;
                    else finalBlock = block;
                } else value(type, depth + 1, Part.OTHER);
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
                        else trial.fullConfig = name;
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
                    String name = in.readUTF();
                    if (!validRef(name)) trial.invalid = true;
                    else trial.fullConfig = name;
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
                    // Retain exact named mode selectors. The host's generated
                    // registry owns resolution, including full-key fallback.
                    String name = in.readUTF();
                    if (!validRef(name)) trial.invalid = true;
                    else if (key.equals("normal_config")) trial.normalConfig = name;
                    else trial.ominousConfig = name;
                } else {
                    trial.invalid = true;
                    value(type, depth + 1, Part.OTHER);
                }
            } else if (part == Part.BLOCK_DATA && (key.equals("bees") || key.equals("Bees"))) {
                if (hive == null) hive = new HiveScan();
                // The ordinary hive loader prefers the modern list, then
                // its legacy alias. Admitting both would hide authored data.
                if (hive.occupantsSeen || type != 9) hive.invalid = true;
                hive.occupantsSeen = true;
                if (type == 9) hiveOccupants(depth + 1, hive);
                else value(type, depth + 1, Part.OTHER);
            } else if (part == Part.BLOCK_DATA && key.equals("SpawnData")) {
                if (spawner == null) spawner = new SpawnerScan();
                if (spawner.dataSeen || type != 10) spawner.invalid = true;
                spawner.dataSeen = true;
                if (type == 10) spawner.data = spawnerData(depth + 1);
                else value(type, depth + 1, Part.OTHER);
            } else if (part == Part.BLOCK_DATA && key.equals("SpawnPotentials")) {
                if (spawner == null) spawner = new SpawnerScan();
                if (spawner.potentialSeen || type != 9) spawner.invalid = true;
                spawner.potentialSeen = true;
                if (type == 9) spawner.potential = spawnerPotentials(depth + 1);
                else value(type, depth + 1, Part.OTHER);
            } else if (part == Part.BLOCK_DATA && key.equals("EntityId")) {
                if (spawner == null) spawner = new SpawnerScan();
                if (spawner.legacySeen || type != 8) spawner.invalid = true;
                spawner.legacySeen = true;
                if (type == 8) {
                    String name = in.readUTF();
                    if (!validRef(name)) spawner.invalid = true;
                    else spawner.legacy = canonicalEntity(name);
                } else value(type, depth + 1, Part.OTHER);
            } else if (part == Part.BLOCK_DATA && spawnerNumber(key)) {
                if (spawner == null) spawner = new SpawnerScan();
                spawnerNumber(key, type, depth, spawner);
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
            } else if ((part == Part.BLOCK_DATA || part == Part.ENTITY_DATA) && key.equals("LootTableSeed")) {
                // The native container loot slot reads a Long only when a
                // direct LootTable is present. Field order does not matter.
                if (lootSeedSeen || type != 4) lootSeedInvalid = true;
                lootSeedSeen = true;
                if (type == 4) in.readLong();
                else value(type, depth + 1, Part.OTHER);
            } else if (part == Part.ENTITY_DATA && key.equals("DeathLootTable")) {
                if (deathLootSeen || type != 8) throw new AdmissionReview("invalid or duplicate DeathLootTable field");
                deathLootSeen = true;
                String table = in.readUTF();
                if (!validRef(table)) throw new AdmissionReview("invalid or duplicate DeathLootTable field");
                ref("loot", table);
            } else if (part == Part.ENTITY_DATA && key.equals("DeathLootTableSeed")) {
                // MobEntity reads this Long independently of the override
                // table; it can select a seed for the default death loot too.
                if (deathSeedSeen || type != 4) throw new AdmissionReview("invalid or duplicate DeathLootTableSeed field");
                deathSeedSeen = true;
                in.readLong();
            } else {
                value(type, depth + 1, Part.OTHER);
            }
        }
        if ((part == Part.BLOCK_DATA || part == Part.ENTITY_DATA) && lootSeen && lootSeedInvalid)
            throw new AdmissionReview("invalid or duplicate LootTableSeed field");
        if (part == Part.BLOCK) {
            if (!pos || !state) throw new IOException();
            if (blockFields != null) {
                if (blockFields.pool() != null) poolRef(stateIndex, blockFields.pool());
                if (blockFields.finalState() != null) finalStateRef(stateIndex, blockFields.finalState());
                if (blockFields.connectorInvalid()) connectorReview(stateIndex);
                if (blockFields.vaultLoot() != null) {
                    // Native placement seeds the block entity ID from the
                    // final block, then an authored NBT id overrides it.
                    // Use the raw palette fallback only when no id is given.
                    if ("minecraft:vault".equals(blockFields.id())) vaultLootRef(blockFields.vaultLoot());
                    else if (blockFields.id() == null) fallbackVaultLoot(stateIndex, blockFields.vaultLoot());
                }
                blockTrialLoot(stateIndex, blockFields.id(), blockFields.trialLoot());
                blockSpawner(stateIndex, blockFields.id(), blockFields.spawner());
                blockHiveLoot(stateIndex, blockFields.id(), blockFields.hiveLoot());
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
            if (id.equals("minecraft:spawner") || id.equals("spawner")) spawnerStates.set(paletteIndex);
            if (id.equals("minecraft:beehive") || id.equals("beehive")
                    || id.equals("minecraft:bee_nest") || id.equals("bee_nest")) hiveStates.set(paletteIndex);
        }
        if (part == Part.ENTITY_DATA && id != null) ref("entity", id);
        if (part == Part.BLOCK_DATA) {
            TrialFields trialFields = trial == null ? null : trial.finish();
            SpawnerFields spawnerFields = spawner == null ? null : spawner.finish();
            HiveFields hiveFields = hive == null ? null : hive.finish();
            if (poolSeen || finalSeen || connectorInvalid || vaultConfig != null
                    || trialFields != null || spawnerFields != null || hiveFields != null)
                return new BlockFields(id, poolSeen ? new TextField(pool, poolInvalid) : null,
                    finalSeen ? new TextField(finalBlock, finalInvalid) : null,
                    vaultConfig, trialFields, spawnerFields, hiveFields, connectorInvalid);
        }
        if (part == Part.VAULT_CONFIG) {
            return new BlockFields(null, null, null, lootSeen ? new TextField(vaultLoot, vaultLootInvalid) : null, null, null, null, false);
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

    static final class FramedOutput extends OutputStream {
        private final DataOutputStream wire;
        private final byte[] buffer = new byte[65536];
        private int used;

        FramedOutput(DataOutputStream wire) { this.wire = wire; }

        @Override
        public void write(int value) throws IOException {
            if (used == buffer.length) flush();
            buffer[used++] = (byte) value;
        }

        @Override
        public void write(byte[] value, int start, int count) throws IOException {
            while (count > 0) {
                if (used == buffer.length) flush();
                int amount = Math.min(count, buffer.length - used);
                System.arraycopy(value, start, buffer, used, amount);
                start += amount;
                count -= amount;
                used += amount;
            }
        }

        @Override
        public void flush() throws IOException {
            if (used == 0) return;
            wire.writeInt(used);
            wire.write(buffer, 0, used);
            wire.flush();
            used = 0;
        }

        void finish() throws IOException {
            flush();
            wire.writeInt(0);
            wire.flush();
        }
    }

    static void readRequest(DataInputStream stream) throws IOException {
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

    public static void main(String[] args) throws IOException {
        var stream = new DataInputStream(new BufferedInputStream(System.in));
        if (args.length == 1 && args[0].equals("--request-stream")) {
            var original = System.out;
            var wire = new DataOutputStream(original);
            while (true) {
                int count;
                try {
                    count = stream.readInt();
                } catch (EOFException e) {
                    return;
                }
                if (count != 0) throw new IOException("Invalid reader options");
                var output = new FramedOutput(wire);
                var response = new PrintStream(output, false, original.charset());
                System.setOut(response);
                try {
                    readRequest(stream);
                    if (response.checkError()) throw new IOException("Structure response failed");
                    output.finish();
                } finally {
                    System.setOut(original);
                }
            }
        }
        readRequest(stream);
    }
}
