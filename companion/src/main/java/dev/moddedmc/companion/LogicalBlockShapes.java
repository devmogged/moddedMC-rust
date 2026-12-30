package dev.moddedmc.companion;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.zip.ZipFile;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientChunkEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.renderer.chunk.RenderSectionRegion;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.WallBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.LevelChunk;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.slf4j.LoggerFactory;

/** Logical state identities are scoped to a loaded section of one client world. */
public final class LogicalBlockShapes {
    static final String ENTRY = "assets/moddedmc/moddedmc/logical_block_shapes.json";
    private static final int MAX_BYTES = 32 * 1024 * 1024;
    private static final int HEADER = 16;
    private static final int SECTION_VOLUME = 4096;
    private static final int ENTRY_VERSION = 1;
    private static final int RUN_VERSION = 2;
    private static final int ENTRY_BYTES = 6;
    private static final int RUN_BYTES = 8;
    private static final int MAX_PACKET = HEADER + SECTION_VOLUME * ENTRY_BYTES;

    record Shape(BlockState carrier, VoxelShape outline, VoxelShape collision,
                 VoxelShape playerCollision, Block miningMaterial, Double playerRestitution) {}
    record EmptyHandMining(BlockState carrier, float hardness) {}
    record Catalog(Map<Integer, Shape> shapes, Map<Integer, BlockState> terrainOverrides,
                   Set<Integer> fixedTripwire, Set<BlockState> miningCarriers,
                   Map<Integer, EmptyHandMining> emptyHandMining) {
        static final Catalog EMPTY = new Catalog(Map.of(), Map.of(), Set.of(), Set.of(), Map.of());
    }
    record ShapePair(VoxelShape outline, VoxelShape collision, VoxelShape playerCollision,
                     Double playerRestitution) {}
    record Section(int x, int y, int z) {}
    record Update(Section section, boolean replace, Map<Integer, Integer> states) {}

    private static final Map<Section, Map<Integer, Integer>> SECTIONS = new ConcurrentHashMap<>();
    private static volatile ClientLevel level;

    private LogicalBlockShapes() {}

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            var world = context.client().level;
            if (!Companion.canUseLogicalShapes() || world == null) return;
            if (level != world) {
                SECTIONS.clear();
                level = world;
            }
            var update = decode(packet.bytes());
            if (update == null || !world.hasChunk(update.section.x, update.section.z)) return;
            var before = SECTIONS.get(update.section);
            var after = apply(before, update);
            if (after == null) SECTIONS.remove(update.section);
            else SECTIONS.put(update.section, after);
            var hidden = Companion.terrainOverrides();
            boolean dirty = update.replace
                    ? hiddenChanged(before, after, hidden) || LogicalBlockModels.sectionChanged(before, after)
                    : hiddenDeltaChanged(before, update.states, hidden)
                        || LogicalBlockModels.deltaChanged(before, update.states);
            if (dirty) {
                world.setSectionDirtyWithNeighbors(update.section.x, update.section.y, update.section.z);
            }
        });
        ClientChunkEvents.CHUNK_UNLOAD.register((world, chunk) -> {
            if (world == level) {
                SECTIONS.keySet().removeIf(key -> key.x == chunk.getPos().x() && key.z == chunk.getPos().z());
            }
        });
        ClientChunkEvents.CHUNK_LOAD.register((world, chunk) -> {
            if (world == level) {
                SECTIONS.keySet().removeIf(key -> key.x == chunk.getPos().x() && key.z == chunk.getPos().z());
            }
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> {
            level = null;
            SECTIONS.clear();
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            if (level != client.level) {
                SECTIONS.clear();
                level = client.level;
            }
        });
    }

    static Update decode(byte[] bytes) {
        if (bytes.length < HEADER || bytes.length > MAX_PACKET) return null;
        var buf = ByteBuffer.wrap(bytes);
        int version = Byte.toUnsignedInt(buf.get());
        int mode = Byte.toUnsignedInt(buf.get());
        boolean runs = version == RUN_VERSION;
        if ((version != ENTRY_VERSION && !runs) || mode > 1 || (runs && mode != 0)) return null;
        var section = new Section(buf.getInt(), buf.getInt(), buf.getInt());
        int count = Short.toUnsignedInt(buf.getShort());
        int recordBytes = runs ? RUN_BYTES : ENTRY_BYTES;
        if (count > SECTION_VOLUME || buf.remaining() != count * recordBytes) return null;
        var states = new HashMap<Integer, Integer>();
        for (int i = 0; i < count; i++) {
            int index = Short.toUnsignedInt(buf.getShort());
            int length = runs ? Short.toUnsignedInt(buf.getShort()) : 1;
            int state = buf.getInt();
            if (length == 0 || index + length > SECTION_VOLUME || state < 0 || (runs && state == 0)) return null;
            for (int position = index; position < index + length; position++) {
                if (states.putIfAbsent(position, state) != null) return null;
            }
        }
        return new Update(section, mode == 0, Map.copyOf(states));
    }

    static Map<Integer, Integer> apply(Map<Integer, Integer> old, Update update) {
        var next = update.replace || old == null
                ? new HashMap<Integer, Integer>() : new HashMap<>(old);
        update.states.forEach((position, state) -> {
            if (state == 0) next.remove(position);
            else next.put(position, state);
        });
        return next.isEmpty() ? null : Map.copyOf(next);
    }

    static boolean hiddenChanged(Map<Integer, Integer> before, Map<Integer, Integer> after,
                                 Map<Integer, BlockState> hidden) {
        if (hidden.isEmpty()) return false;
        return changedHiddenEntries(before, after, hidden) || changedHiddenEntries(after, before, hidden);
    }

    static boolean hiddenDeltaChanged(Map<Integer, Integer> before, Map<Integer, Integer> delta,
                                      Map<Integer, BlockState> hidden) {
        if (hidden.isEmpty()) return false;
        for (var entry : delta.entrySet()) {
            int previous = before == null ? 0 : before.getOrDefault(entry.getKey(), 0);
            if (hidden.get(previous) != hidden.get(entry.getValue())) return true;
        }
        return false;
    }

    private static boolean changedHiddenEntries(Map<Integer, Integer> source, Map<Integer, Integer> other,
                                                Map<Integer, BlockState> hidden) {
        if (source == null) return false;
        for (var entry : source.entrySet()) {
            var carrier = hidden.get(entry.getValue());
            if (carrier != null && (other == null
                    || carrier != hidden.get(other.getOrDefault(entry.getKey(), 0)))) return true;
        }
        return false;
    }

    /** Only terrain geometry is hidden; the carrier still owns physics and fluid rendering. */
    public static boolean hideBaked(BlockAndTintGetter world, BlockPos pos, BlockState carrier) {
        if (!(carrier.getBlock() instanceof WallBlock)) return false;
        var id = stateId(world, pos);
        return id != null && Companion.terrainOverrides().get(id) == carrier;
    }

    private static boolean coversSupport(BlockState carrier) {
        return carrier.is(Blocks.DAYLIGHT_DETECTOR) || carrier.is(Blocks.SCULK_SENSOR)
                || carrier.is(Blocks.CALIBRATED_SCULK_SENSOR) || carrier.is(Blocks.FARMLAND);
    }

    /** A partial logical block leaves part of the supporting face visible. */
    public static boolean exposesSupport(BlockAndTintGetter world, BlockPos pos, BlockState neighbor) {
        if (!coversSupport(neighbor)) return false;
        var id = stateId(world, pos);
        return id != null && Companion.terrainOverrides().get(id) == neighbor;
    }

    static Integer stateId(BlockAndTintGetter world, BlockPos pos) {
        var current = level;
        if (current == null || !Companion.canUseLogicalShapes()
                || (world != current && !(world instanceof RenderSectionRegion region
                    && region.getLightEngine() == current.getLightEngine()))) return null;
        // ClientLevel also implements BlockAndTintGetter, which would select this overload again.
        return stateId((BlockGetter) current, pos);
    }

    public static VoxelShape lookup(BlockState carrier, BlockGetter world, BlockPos pos, boolean collision) {
        var shape = lookupShape(carrier, world, pos);
        return shape == null ? null : collision ? shape.collision : shape.outline;
    }

    /** Select contextual movement geometry without a second logical state lookup. */
    public static VoxelShape movementCollision(BlockState carrier, BlockGetter world, BlockPos pos, boolean player) {
        var shape = lookupShape(carrier, world, pos);
        if (shape == null) return null;
        // An explicit empty player shape still wins; null alone means fallback.
        return player && shape.playerCollision != null ? shape.playerCollision : shape.collision;
    }

    /** Match the live logical supporting cell before overriding local landing restitution. */
    public static Double registeredPlayerRestitution(BlockGetter world, BlockPos pos) {
        var id = stateId(world, pos);
        if (id == null) return null;
        var shape = Companion.logicalShape(id);
        return shape != null && shape.playerRestitution != null && world.getBlockState(pos) == shape.carrier
                ? shape.playerRestitution : null;
    }

    public static double playerRestitution(BlockGetter world, BlockPos pos, double carrier) {
        Double registered = registeredPlayerRestitution(world, pos);
        return registered == null ? carrier : registered;
    }

    /** Only an explicitly registered legacy rebound replaces the final vertical motion. */
    public static double legacyPlayerLandingY(double incoming, double vanilla, boolean suppressing,
            Double restitution) {
        if (restitution == null) return vanilla;
        if (suppressing) return 0.0;
        return incoming < 0.0 ? -incoming * restitution : incoming;
    }

    private static Shape lookupShape(BlockState carrier, BlockGetter world, BlockPos pos) {
        Integer state = stateId(world, pos);
        if (state == null) return null;
        var shape = Companion.logicalShape(state);
        return shape == null || shape.carrier != carrier ? null : shape;
    }

    /** Only a declared native cell may suppress the wire carrier's local connection-bit prediction. */
    public static boolean retainTripwire(BlockGetter world, BlockPos pos, BlockState state) {
        if (!(world instanceof ClientLevel client) || client != level
                || !client.hasChunkAt(pos) || client.getBlockState(pos) != state) return false;
        var id = stateId(world, pos);
        if (id == null || !Companion.fixedTripwire(id)) return false;
        var shape = Companion.logicalShape(id);
        return shape != null && shape.carrier == state;
    }

    private static boolean chestCarrier(BlockState state) {
        return state.is(Blocks.TRIPWIRE) || state.is(Blocks.SCULK_SENSOR) || state.is(Blocks.CALIBRATED_SCULK_SENSOR);
    }

    private static Integer miningStateId(BlockGetter world, BlockPos pos, BlockState carrier) {
        if (!Companion.mayHaveMiningMaterial(carrier) || !(world instanceof ClientLevel client)
                || client != level || !client.hasChunkAt(pos) || client.getBlockState(pos) != carrier) return null;
        return stateId(world, pos);
    }

    public static Block miningMaterial(BlockGetter world, BlockPos pos, BlockState carrier) {
        Integer id = miningStateId(world, pos, carrier);
        var shape = id == null ? null : Companion.logicalShape(id);
        return shape != null && shape.carrier == carrier ? shape.miningMaterial : null;
    }

    public static Float emptyHandMiningHardness(BlockGetter world, BlockPos pos, BlockState carrier) {
        Integer id = miningStateId(world, pos, carrier);
        var mining = id == null ? null : Companion.emptyHandMining(id);
        return mining != null && mining.carrier == carrier ? mining.hardness : null;
    }

    public static float emptyHandMiningProgress(float speed, float hardness) {
        return MiningReservation.emptyHandProgress(speed, hardness);
    }

    static Integer stateId(BlockGetter world, BlockPos pos) {
        var current = level;
        // Movement queries can pass the loaded chunk directly.
        if (current == null || (world != current && !(world instanceof LevelChunk chunk && chunk.getLevel() == current))
                || !Companion.canUseLogicalShapes()) return null;
        var states = SECTIONS.get(new Section(pos.getX() >> 4, pos.getY() >> 4, pos.getZ() >> 4));
        if (states == null) return null;
        int index = (pos.getX() & 15) | ((pos.getZ() & 15) << 4) | ((pos.getY() & 15) << 8);
        return states.get(index);
    }

    private static Double restitution(com.google.gson.JsonElement entry) throws IOException {
        if (entry == null) return null;
        if (!entry.isJsonPrimitive() || !entry.getAsJsonPrimitive().isNumber())
            throw new IOException("Invalid logical player restitution");
        double value = entry.getAsDouble();
        if (!Double.isFinite(value) || value < 0.0 || value > 1.0)
            throw new IOException("Logical player restitution outside [0,1]");
        return value;
    }

    static Set<BlockState> largeCollisionCarriers(Map<Integer, Shape> shapes) {
        var carriers = new HashSet<BlockState>();
        for (var shape : shapes.values()) {
            if (extendsBeyondCell(shape.collision)) carriers.add(shape.carrier);
        }
        return Set.copyOf(carriers);
    }

    static boolean extendsBeyondCell(VoxelShape shape) {
        if (shape == null || shape.isEmpty()) return false;
        var bounds = shape.bounds();
        return bounds.minX < 0 || bounds.minY < 0 || bounds.minZ < 0
                || bounds.maxX > 1 || bounds.maxY > 1 || bounds.maxZ > 1;
    }

    static Catalog load(Path verifiedPack) {
        try (var zip = new ZipFile(verifiedPack.toFile())) {
            var entry = zip.getEntry(ENTRY);
            if (entry == null) return Catalog.EMPTY;
            byte[] bytes;
            try (var input = zip.getInputStream(entry)) {
                bytes = input.readNBytes(MAX_BYTES + 1);
            }
            if (bytes.length > MAX_BYTES) throw new IOException("Logical shape catalog too large");
            var catalog = JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
            var entries = catalog.getAsJsonObject("states");
            var definitions = catalog.getAsJsonArray("shapes");
            if (entries.size() > 1_000_000 || definitions.size() > 100_000)
                throw new IOException("Too many logical shapes");
            var pairs = new ShapePair[definitions.size()];
            for (int i = 0; i < pairs.length; i++) {
                var definition = definitions.get(i).getAsJsonObject();
                pairs[i] = new ShapePair(boxes(definition.getAsJsonArray("outline")),
                        boxes(definition.getAsJsonArray("collision")),
                        definition.has("player_collision")
                                ? boxes(definition.getAsJsonArray("player_collision"), 0.0, 1.0) : null,
                        restitution(definition.get("player_restitution")));
            }
            var mining = miningIds(catalog, "chest_mining", entries.size());
            var woolMining = miningIds(catalog, "wool_mining", entries.size());
            var woodMining = miningWires(catalog, "dual_tool_wood_mining", entries.size());
            var dispenserMining = miningWires(catalog, "dispenser_mining", entries.size());
            var brewingMining = miningWires(catalog, "brewing_stand_mining", entries.size());
            var result = new HashMap<Integer, Shape>();
            var miningCarriers = new HashSet<BlockState>();
            for (var indexed : entries.entrySet()) {
                int id = Integer.parseInt(indexed.getKey());
                var value = indexed.getValue().getAsJsonArray();
                if (value.size() != 2) throw new IOException("Invalid logical shape reference");
                int carrierId = value.get(0).getAsBigDecimal().intValueExact();
                int shapeIndex = value.get(1).getAsBigDecimal().intValueExact();
                var carrier = Block.stateById(carrierId);
                if (id <= 0 || carrierId < 0 || Block.getId(carrier) != carrierId
                        || shapeIndex < 0 || shapeIndex >= pairs.length) {
                    throw new IOException("Invalid logical shape identity");
                }
                var shape = pairs[shapeIndex];
                var reservation = MiningReservation.select(carrierId, mining.remove(id), woolMining.remove(id),
                        chestCarrier(carrier), carrier.is(Blocks.DISPENSER), carrier.is(Blocks.TRIPWIRE),
                        woodMining.remove(id), dispenserMining.remove(id), brewingMining.remove(id));
                Block material = switch (reservation) {
                    case CHEST -> Blocks.CHEST;
                    case WOOL -> Blocks.WOOL.white();
                    case WOOD -> Blocks.STRIPPED_SPRUCE_WOOD;
                    case DISPENSER -> Blocks.DISPENSER;
                    case BREWING_STAND -> Blocks.BREWING_STAND;
                    case NONE -> null;
                };
                if (material != null) miningCarriers.add(carrier);
                result.put(id, new Shape(carrier, shape.outline, shape.collision, shape.playerCollision,
                        material, shape.playerRestitution));
            }
            if (!mining.isEmpty() || !woolMining.isEmpty() || !woodMining.isEmpty()
                    || !dispenserMining.isEmpty() || !brewingMining.isEmpty())
                throw new IOException("Unknown logical mining state");
            // These exact mining identities need not have a geometry entry.
            // They still bind to the same authenticated section ID and issued wire.
            var emptyHand = new HashMap<Integer, EmptyHandMining>();
            if (catalog.has("empty_hand_mining")) {
                var declared = catalog.getAsJsonObject("empty_hand_mining");
                if (declared.size() > 512) throw new IOException("Too many empty-hand mining identities");
                for (var row : declared.entrySet()) {
                    int id = Integer.parseInt(row.getKey());
                    var value = row.getValue().getAsJsonArray();
                    if (id <= 0 || value.size() != 2 || !value.get(1).isJsonPrimitive()
                            || !value.get(1).getAsJsonPrimitive().isNumber())
                        throw new IOException("Invalid empty-hand mining identity");
                    int carrierId = value.get(0).getAsBigDecimal().intValueExact();
                    var carrier = Block.stateById(carrierId);
                    float hardness = value.get(1).getAsFloat();
                    var shape = result.get(id);
                    MiningReservation.validateEmptyHand(
                            carrierId, Block.getId(carrier), hardness,
                            shape != null && shape.miningMaterial != null);
                    if (shape != null && shape.carrier != carrier)
                        throw new IOException("Mismatched empty-hand mining shape carrier");
                    if (emptyHand.putIfAbsent(id, new EmptyHandMining(carrier, hardness)) != null)
                        throw new IOException("Duplicate empty-hand mining identity");
                    miningCarriers.add(carrier);
                }
            }
            var hidden = new HashMap<Integer, BlockState>();
            if (catalog.has("hidden_carriers")) {
                var entriesToHide = catalog.getAsJsonObject("hidden_carriers");
                if (entriesToHide.size() > 1_000_000) throw new IOException("Too many hidden carriers");
                for (var indexed : entriesToHide.entrySet()) {
                    int id = Integer.parseInt(indexed.getKey());
                    int carrierId = indexed.getValue().getAsBigDecimal().intValueExact();
                    var carrier = Block.stateById(carrierId);
                    if (id <= 0 || carrierId < 0 || Block.getId(carrier) != carrierId)
                        throw new IOException("Invalid hidden carrier identity");
                    hidden.put(id, carrier);
                }
            }
            // Include support visibility in the same section invalidation as hidden walls.
            // Vanilla neighbors have no logical ID and keep their original culling.
            result.forEach((id, shape) -> {
                if (coversSupport(shape.carrier)
                        && !Block.isFaceFull(shape.outline, Direction.DOWN)) {
                    hidden.put(id, shape.carrier);
                }
            });
            var fixed = new HashSet<Integer>();
            if (catalog.has("fixed_tripwire")) {
                var declared = catalog.getAsJsonArray("fixed_tripwire");
                if (declared.size() > result.size()) throw new IOException("Too many fixed tripwire identities");
                for (var value : declared) {
                    int id = value.getAsBigDecimal().intValueExact();
                    var shape = result.get(id);
                    if (shape == null || !shape.carrier.is(net.minecraft.world.level.block.Blocks.TRIPWIRE) || !fixed.add(id))
                        throw new IOException("Invalid fixed tripwire identity");
                }
            }
            return new Catalog(Map.copyOf(result), Map.copyOf(hidden), Set.copyOf(fixed),
                    Set.copyOf(miningCarriers), Map.copyOf(emptyHand));
        } catch (IOException | RuntimeException error) {
            LoggerFactory.getLogger("moddedmc-companion").warn("Could not read logical block shapes", error);
            return Catalog.EMPTY;
        }
    }

    private static Map<Integer, Integer> miningWires(com.google.gson.JsonObject catalog, String key, int limit) throws IOException {
        var result = new HashMap<Integer, Integer>();
        if (!catalog.has(key)) return result;
        var issued = catalog.getAsJsonObject(key);
        if (issued.size() > limit) throw new IOException("Too many logical mining wire reservations");
        for (var row : issued.entrySet()) {
            int id = Integer.parseInt(row.getKey());
            int wire = row.getValue().getAsBigDecimal().intValueExact();
            if (id <= 0 || wire < 0 || result.putIfAbsent(id, wire) != null)
                throw new IOException("Invalid logical mining wire reservation");
        }
        return result;
    }

    private static Set<Integer> miningIds(com.google.gson.JsonObject catalog, String key, int limit) throws IOException {
        var result = new HashSet<Integer>();
        if (!catalog.has(key)) return result;
        var ids = catalog.getAsJsonArray(key);
        if (ids.size() > limit) throw new IOException("Too many logical mining states");
        for (var value : ids) {
            int id = value.getAsBigDecimal().intValueExact();
            if (id <= 0 || !result.add(id)) throw new IOException("Invalid logical mining state");
        }
        return result;
    }

    private static VoxelShape boxes(com.google.gson.JsonArray boxes) throws IOException {
        return boxes(boxes, -1.0, 2.0);
    }

    private static VoxelShape boxes(com.google.gson.JsonArray boxes, double min, double max) throws IOException {
        if (boxes.size() > 32) throw new IOException("Too many logical shape boxes");
        var result = Shapes.empty();
        for (var value : boxes) {
            var box = value.getAsJsonArray();
            if (box.size() != 6) throw new IOException("Invalid logical shape bounds");
            var c = new double[6];
            for (int i = 0; i < 6; i++) {
                c[i] = box.get(i).getAsDouble();
                if (!Double.isFinite(c[i]) || c[i] < min || c[i] > max)
                    throw new IOException("Invalid logical shape coordinate");
            }
            if (c[0] >= c[3] || c[1] >= c[4] || c[2] >= c[5]) throw new IOException("Empty logical shape box");
            result = Shapes.or(result, Shapes.box(c[0], c[1], c[2], c[3], c[4], c[5]));
        }
        return result;
    }

    private record Packet(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Packet> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "logical_shapes"));
        private static final StreamCodec<FriendlyByteBuf, Packet> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    int length = buf.readableBytes();
                    if (length > MAX_PACKET) {
                        buf.skipBytes(length);
                        return new Packet(new byte[0]);
                    }
                    byte[] bytes = new byte[length];
                    buf.readBytes(bytes);
                    return new Packet(bytes);
                });
        @Override public Type<Packet> type() { return TYPE; }
    }
}
