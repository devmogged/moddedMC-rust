package dev.moddedmc.companion;

import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.Proxy;
import java.net.SocketTimeoutException;
import java.net.URI;
import java.net.URISyntaxException;
import java.net.URL;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.TimeUnit;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.networking.v1.ClientConfigurationConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientConfigurationNetworking;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.color.block.BlockTintSource;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.MultiblockChestResources;
import net.minecraft.client.renderer.block.BlockAndTintGetter;
import net.minecraft.client.renderer.block.FluidRenderer;
import net.minecraft.client.renderer.chunk.ChunkSectionLayer;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.sprite.SpriteId;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.ServerboundCustomPayloadPacket;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.block.DoorBlock;
import net.minecraft.world.level.block.TrapDoorBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.ChestType;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

public final class Companion implements ClientModInitializer {
    private static final Logger LOGGER = LoggerFactory.getLogger("moddedmc-companion");
    // Keep most of configuration's 30-second timeout available to download and reload the ZIP.
    private static final long INCREMENTAL_DOWNLOAD_NANOS = TimeUnit.SECONDS.toNanos(8);
    private static volatile Session session;
    private static volatile boolean negotiated;
    private static volatile int capabilities;

    private static final class Session {
        private final Protocol.Offer offer;
        private final GamePackFetch gamePack;
        private final PackCache.ArchiveOffer archive;
        private final WholePackZip.Offer wholeZip;
        private volatile boolean fallbackZip;
        private volatile byte[] creativeCatalog;
        private volatile Map<BlockState, ScaffoldingCatalog.Entry> scaffolding = Map.of();
        private volatile TrapdoorCatalog trapdoors = TrapdoorCatalog.EMPTY;
        private volatile Map<BlockState, Identifier> opaqueConnectedTextures = Map.of();
        private volatile SlidingDoorShapes slidingDoors = SlidingDoorShapes.EMPTY;
        private volatile CarrierShapes carrierShapes = CarrierShapes.EMPTY;
        private volatile Set<BlockState> noteCarriers = Set.of();
        private volatile BlockSoundProfiles blockSounds = BlockSoundProfiles.EMPTY;
        private volatile DisplayVisibility displayVisibility = DisplayVisibility.EMPTY;
        private volatile Map<Integer, LogicalBlockShapes.Shape> logicalShapes = Map.of();
        private volatile Map<Integer, BlockState> terrainOverrides = Map.of();
        private volatile Set<Integer> fixedTripwire = Set.of();
        private volatile Set<BlockState> miningCarriers = Set.of();
        private volatile Map<Integer, MultiblockChestResources<SpriteId>> chestMaterials = Map.of();
        private volatile Map<BlockState, FurnaceAnimations> furnaceAnimations = Map.of();
        private volatile Map<BlockState, CrystalParticles> crystalParticles = Map.of();
        private volatile Set<BlockState> largeLogicalCollisionCarriers = Set.of();
        private volatile GlassRendering glassRendering = GlassRendering.EMPTY;
        private volatile NativeFluidRendering nativeFluids = NativeFluidRendering.EMPTY;
        private volatile Map<BlockState, Integer> beaconColors = Map.of();
        private volatile Map<BlockState, List<BlockTintSource>> modelTints = Map.of();
        private volatile Map<Identifier, Map<Integer, ModelTints.Tint>> itemModelTints = Map.of();
        private volatile Map<Identifier, ItemGauges.Gauge> itemGauges = Map.of();
        private volatile Map<Identifier, ItemEnergyGauges.Gauge> itemEnergyGauges = Map.of();
        private volatile Map<Identifier, MeasurementTools.Tool> measurementTools = Map.of();

        private Session(Protocol.Offer offer, GamePackFetch gamePack, int archiveBytes, Protocol.WholeZipOffer whole) {
            this.offer = offer;
            this.gamePack = gamePack;
            this.archive = archiveBytes == 0 ? null : new PackCache.ArchiveOffer(archiveBytes, offer.zipSha1());
            this.wholeZip = whole == null ? null : new WholePackZip.Offer(whole.bytes(), whole.sha256(), offer.zipSha1());
        }
    }

    @Override
    public void onInitializeClient() {
        PlayerActions.register();
        WornCargoScreens.register();
        BlockDisplayUse.register();
        PackScreens.register();
        ManagedRecipeBook.register();
        MachineRecipeGuide.register();
        RecipeKeys.register();
        ExploredTerrain.register();
        NamedStatistics.register();
        NativeScreens.register();
        LoopMusic.register();
        EntityAudio.register();
        CarrierDimensions.register();
        MobIdentity.register();
        LogicalBlockShapes.register();
        MobPresentation.register();
        ActorUsePrediction.register();
        BlockEntityPresentation.register();
        MobModels.register();
        dev.moddedmc.companion.rig.DisplayMeshes.register();
        BlockDisplayAudio.register();
        EntityChatter.register();
        CameraImpulse.register();
        PotatoCannonPresentation.register();
        BoatAcceleration.register();
        dev.moddedmc.companion.rig.MountedView.register();
        LocalFov.register();
        MountHint.register();
        MountChoices.register();
        EntityTeleport.register();
        CustomParticles.register();
        net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents.END_CLIENT_TICK
                .register(MusketPresentation::tick);
        net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents.END_CLIENT_TICK
                .register(BacktankHud::tick);
        ScreenShake.register();
        RemoteView.register();
        DragonDebug.register();
        PlayerAfterimages.register();
        CustomEffects.register();
        DisplayVisibility.register();
        PrivateMeshes.register();
        WorldMeshes.register();
        PlacementPresentations.register();
        BlockTooltips.register();
        NativeMapCanvas.register();
        dev.moddedmc.companion.rig.DragonCamera.register();
        dev.moddedmc.companion.rig.MountedCamera.register();
        ArmorCatalog.register();
        EquipmentOverlays.register();
        SoundVolumes.register();
        GlidingIndicator.register();
        DistantTerrain.register();
        CompactChunk.register();
        CompactEntityAnimation.register();
        DisplaySpin.register();
        dev.moddedmc.companion.ponder.PonderIndex.register();
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clearSession());
        ClientPlayConnectionEvents.JOIN.register((listener, sender, client) -> {
            CustomEffects.request();
            DisplayVisibility.request();
            DistantTerrain.request();
        });
        ClientConfigurationConnectionEvents.INIT.register((listener, client) -> clearSession());
        ClientConfigurationConnectionEvents.DISCONNECT.register((listener, client) -> clearSession());
        PayloadTypeRegistry.clientboundConfiguration().register(Negotiate.TYPE, Negotiate.CODEC);
        PayloadTypeRegistry.serverboundConfiguration().register(Negotiate.TYPE, Negotiate.CODEC);
        PayloadTypeRegistry.clientboundConfiguration().register(PackPayload.TYPE, PackPayload.CODEC);
        PayloadTypeRegistry.serverboundConfiguration().register(PackPayload.TYPE, PackPayload.CODEC);
        ClientConfigurationNetworking.registerGlobalReceiver(PackPayload.TYPE, (packet, context) -> {
            var current = session;
            if (current != null && current.gamePack != null && current.gamePack.owns(context.packetListener()))
                current.gamePack.receive(packet.bytes());
        });
        ClientConfigurationNetworking.registerGlobalReceiver(Negotiate.TYPE, (packet, context) -> {
            if (packet.bytes().length == 0) {
                context.packetListener().send(new ServerboundCustomPayloadPacket(new Negotiate(Protocol.hello())));
                return;
            }
            var answer = Protocol.answer(packet.bytes());
            if (answer != null) {
                capabilities = answer.flags();
                negotiated = true;
                var listener = context.packetListener();
                GamePackFetch fetch = (answer.flags() & Protocol.GAME_PACK_ASSETS) == 0 ? null
                        : new GamePackFetch(listener, bytes -> listener.send(
                                new ServerboundCustomPayloadPacket(new PackPayload(bytes))));
                var previous = session;
                session = answer.offer() == null ? null : new Session(answer.offer(), fetch, answer.archiveBytes(), answer.wholeZip());
                if (previous != null && previous.gamePack != null) previous.gamePack.close();
                PlayerActions.negotiated((answer.flags() & Protocol.PLAYER_ACTIONS) != 0);
                LOGGER.info("moddedMC companion protocol {}, active capabilities {}", Protocol.VERSION, answer.flags());
            }
        });
    }

    private static void clearSession() {
        var previous = session;
        session = null;
        if (previous != null && previous.gamePack != null) previous.gamePack.close();
        negotiated = false;
        capabilities = 0;
        CustomEffects.clear();
        RecipeKeys.clear();
        CatalogueSearch.shareViewerText(false);
        DisplayVisibility.clear();
        MeasurementTools.clear();
        LogicalBlockModels.clear();
        DistantTerrain.clear();
        CompactEntityAnimation.clear();
        DisplaySpin.clear();
    }

    static boolean machineRecipes() {
        return negotiated && (capabilities & Protocol.MACHINE_RECIPES) != 0;
    }

    static boolean typedMachineRecipes() {
        return negotiated && (capabilities & Protocol.TYPED_MACHINE_RECIPES) != 0;
    }

    public static boolean negotiated() {
        return negotiated;
    }

    static boolean customEffectsNegotiated() {
        return negotiated && (capabilities & Protocol.CUSTOM_EFFECTS) != 0;
    }

    static boolean displayVisibilityTagsNegotiated() {
        return negotiated && (capabilities & Protocol.DISPLAY_VISIBILITY_TAGS) != 0;
    }

    public static boolean canUsePreUseRay() {
        return negotiated && (capabilities & Protocol.PRE_USE_RAY) != 0;
    }

    static boolean canUseLogicalShapes() {
        return negotiated && (capabilities & Protocol.LOGICAL_SHAPES) != 0;
    }

    static boolean canUseLogicalBlockModels() {
        return negotiated && (capabilities & Protocol.LOGICAL_BLOCK_MODELS) != 0;
    }

    static boolean canUseMobIdentity() {
        return negotiated && (capabilities & Protocol.MOB_IDENTITY) != 0;
    }

    static boolean canUseDistantTerrainLod() {
        return negotiated && (capabilities & Protocol.DISTANT_TERRAIN_LOD) != 0;
    }

    static boolean canUseCompactChunks() {
        return negotiated && (capabilities & Protocol.COMPACT_CHUNKS) != 0;
    }

    public static boolean canUseStreamCompression() {
        return negotiated && (capabilities & Protocol.STREAM_COMPRESSION) != 0;
    }

    public static boolean canUseCompactEntityAnimation() {
        return negotiated && (capabilities & Protocol.COMPACT_ENTITY_ANIMATION) != 0;
    }

    static boolean canUseBlockDisplays() {
        var current = session;
        return current != null && (!current.trapdoors.states().isEmpty() || !current.slidingDoors.states().isEmpty())
                && (capabilities & Protocol.BLOCK_DISPLAY_USE) != 0;
    }

    static byte[] creativeCatalog() {
        var current = session;
        return current == null ? null : current.creativeCatalog;
    }

    public static ScaffoldingCatalog.Entry scaffold(BlockState state) {
        var current = session;
        return current == null ? null : current.scaffolding.get(state);
    }

    public static VoxelShape slidingDoorShape(BlockState state) {
        var current = session;
        return current == null || !(state.getBlock() instanceof DoorBlock) ? null : current.slidingDoors.shapes().get(state);
    }

    public static VoxelShape slidingDoorShape(BlockState state, BlockGetter world, BlockPos pos) {
        if (!(state.getBlock() instanceof DoorBlock)) return null;
        var shape = LogicalBlockShapes.lookup(state, world, pos, true);
        return shape == null ? slidingDoorShape(state) : shape;
    }

    public static VoxelShape carrierShape(BlockState state) {
        var current = session;
        return current == null ? null : current.carrierShapes.shapes().get(state);
    }

    public static boolean isNoteCarrier(BlockState state) {
        var current = session;
        return current != null && canUsePreUseRay() && current.noteCarriers.contains(state);
    }

    public static boolean carrierMayHaveLargeCollision(BlockState state) {
        var current = session;
        return current != null
                && ((canUseLogicalShapes() && current.largeLogicalCollisionCarriers.contains(state))
                    || LogicalBlockShapes.extendsBeyondCell(current.carrierShapes.shapes().get(state)));
    }

    public static VoxelShape carrierOutline(BlockState state) {
        var current = session;
        return current == null ? null : current.carrierShapes.outlines().getOrDefault(state,
                current.carrierShapes.shapes().get(state));
    }

    public static boolean nonOccludingCarrier(BlockState state) {
        var current = session;
        return current != null && current.carrierShapes.nonOccluding(state);
    }

    public static boolean opaqueLeafCarrier(BlockState state) {
        var current = session;
        return current != null && current.carrierShapes.opaqueLeaf(state);
    }

    public static boolean darkCarrier(BlockState state) {
        var current = session;
        return current != null && current.carrierShapes.darkCarriers().contains(state);
    }

    static LogicalBlockShapes.Shape logicalShape(int id) {
        var current = session;
        return current == null ? null : current.logicalShapes.get(id);
    }

    static boolean mayHaveMiningMaterial(BlockState state) {
        var current = session;
        return current != null && current.miningCarriers.contains(state);
    }

    static boolean fixedTripwire(int id) {
        var current = session;
        return current != null && current.fixedTripwire.contains(id);
    }

    static Map<Integer, BlockState> terrainOverrides() {
        var current = session;
        return current == null ? Map.of() : current.terrainOverrides;
    }

    public static SpriteId chestMaterial(ClientLevel level, BlockPos pos, ChestType type) {
        var current = session;
        if (current == null || current.chestMaterials.isEmpty()) return null;
        var id = LogicalBlockShapes.stateId(level, pos);
        var material = id == null ? null : current.chestMaterials.get(id);
        return material == null ? null : material.select(type);
    }

    public static boolean tessellateNativeFluid(BlockAndTintGetter level, BlockPos pos, BlockState state,
            FluidRenderer.Output output) {
        var current = session;
        return current != null && current.nativeFluids.tessellate(level, pos, state, output);
    }

    public static ChunkSectionLayer glassLayer(BlockState state) {
        var current = session;
        return current == null ? null : current.glassRendering.layer(state);
    }

    public static BakedQuad connectPillarGlass(BakedQuad quad, BlockAndTintGetter level, BlockPos pos, BlockState state) {
        var current = session;
        return current == null ? quad : current.glassRendering.connectPillar(quad, level, pos, state);
    }

    public static Boolean glassSkipRendering(BlockState state, BlockState neighbor) {
        var current = session;
        return current == null ? null : current.glassRendering.skipRendering(state, neighbor);
    }

    public static List<BlockTintSource> modelTints(BlockState state) {
        var current = session;
        return current == null ? null : current.modelTints.get(state);
    }

    public static Integer itemModelTint(ItemStack stack, int index, ClientLevel level) {
        var current = session;
        if (current == null) return null;
        var id = stack.get(DataComponents.ITEM_MODEL);
        if (id == null) return null;
        var tints = current.itemModelTints.get(id);
        if (tints == null) return null;
        var tint = tints.get(index);
        if (tint == null) return null;
        var custom = stack.get(DataComponents.CUSTOM_DATA);
        int[] pos = custom == null ? null : custom.copyTag().getIntArray("moddedmc:block_tint_pos").orElse(null);
        if (pos != null && pos.length == 3) {
            return tint.colorInWorld(null, level, new BlockPos(pos[0], pos[1], pos[2]));
        }
        return tint.positionNoise() == null ? 0xff000000 | tint.itemRgb() : ModelTints.itemColor(tint.positionNoise());
    }

    public static ItemGauges.Gauge itemGauge(ItemStack stack) {
        var current = session;
        var id = stack.get(DataComponents.ITEM_MODEL);
        return current == null || id == null ? null : current.itemGauges.get(id);
    }

    public static ItemEnergyGauges.Gauge itemEnergyGauge(ItemStack stack) {
        var current = session;
        var id = stack.get(DataComponents.ITEM_MODEL);
        return current == null || id == null ? null : current.itemEnergyGauges.get(id);
    }

    static MeasurementTools.Tool measurementTool(Identifier id) {
        var current = session;
        return current == null || id == null ? null : current.measurementTools.get(id);
    }

    public static Integer beaconColor(BlockState state) {
        var current = session;
        return current == null ? null : current.beaconColors.get(state);
    }

    static boolean hasSlidingDoorShapes() {
        var current = session;
        return current != null && !current.slidingDoors.shapes().isEmpty();
    }

    static boolean isDisplayDoor(BlockState state) {
        var current = session;
        return current != null && (current.trapdoors.states().contains(state)
                || current.slidingDoors.states().contains(state));
    }

    public static boolean isServerTrapdoor(BlockState state) {
        var current = session;
        return current != null && current.trapdoors.states().contains(state);
    }

    public static Set<Identifier> trapdoorTextures(BlockState state) {
        var current = session;
        if (current == null || !(state.getBlock() instanceof TrapDoorBlock)) return Set.of();
        var trapdoors = current.trapdoors;
        return trapdoors.textures().isEmpty() || !trapdoors.states().contains(state)
                ? Set.of() : trapdoors.textures();
    }

    public static Identifier opaqueConnectedSprite(BlockState state) {
        var current = session;
        return current == null ? null : current.opaqueConnectedTextures.get(state);
    }

    public static boolean connectsTrapdoor(BlockState state, BlockState neighbor, Direction direction) {
        return TrapdoorCatalog.connects(state, neighbor, direction);
    }

    public static Path materialize(Path downloads, URL url, String zipSha1, Proxy proxy, int maxSize) throws IOException {
        var current = session;
        if (current == null || !current.offer.zipSha1().equals(zipSha1)) return null;
        Path cache = FabricLoader.getInstance().getGameDir().resolve("moddedmc");
        if (current.wholeZip != null) {
            if (current.gamePack == null) throw new IOException("Whole resource ZIP was not negotiated");
            long deadline = System.nanoTime() + GamePackFetch.SESSION_NANOS;
            Path local = PackCache.materializeWhole(cache, downloads, current.wholeZip, maxSize, deadline,
                    current.gamePack.wholeWindow(deadline, current.wholeZip));
            if (session != current) {
                PackCache.releaseDownload(local);
                throw new IOException("Disconnected during resource ZIP delivery");
            }
            loadCatalogs(current, local);
            LOGGER.info("Loaded verified whole moddedMC resource ZIP over the game connection {}", current.wholeZip.sha256());
            return local;
        }
        if (current.offer.manifest() == null) return null;
        // Vanilla creates this download job only after accepting the resource-pack offer.
        if (current.gamePack != null) {
            long deadline = System.nanoTime() + GamePackFetch.SESSION_NANOS;
            Path local = PackCache.materialize(cache, downloads, current.offer.manifest(),
                    current.gamePack.window(deadline, GamePackFetch.NO_PROGRESS_NANOS, current.archive));
            loadCatalogs(current, local);
            LOGGER.info("Loaded verified moddedMC assets over the game connection {}", current.offer.manifest());
            return local;
        }
        URI base;
        try {
            base = url.toURI();
        } catch (URISyntaxException error) {
            throw new IOException("Invalid pack URL", error);
        }
        if (current.fallbackZip) return null;
        long deadline = System.nanoTime() + INCREMENTAL_DOWNLOAD_NANOS;
        Path local;
        try {
            local = PackCache.materialize(cache, downloads, current.offer.manifest(), key -> {
                long remaining = deadline - System.nanoTime();
                if (remaining <= 0) throw new SocketTimeoutException("Incremental resource pack deadline");
                int timeout = (int) Math.clamp(TimeUnit.NANOSECONDS.toMillis(remaining), 1, 5000);
                return open(base.resolve(key), proxy, timeout);
            });
        } catch (SocketTimeoutException timedOut) {
            current.fallbackZip = true;
            LOGGER.info("Incremental resource pack download timed out, downloading ZIP");
            return null;
        }
        loadCatalogs(current, local);
        LOGGER.info("Loaded verified moddedMC asset pack {}", current.offer.manifest());
        return local;
    }

    /** Called only after Minecraft's download worker has verified the expected ZIP hash. */
    public static void loadVerifiedZip(Path local, String zipSha1) {
        var current = session;
        if (!isFallbackZip(current, zipSha1)) return;
        loadCatalogs(current, local);
        if (current.fallbackZip) {
            Path cache = FabricLoader.getInstance().getGameDir().resolve("moddedmc");
            PackCache.rememberVerifiedZip(cache, current.offer.manifest(), local);
        }
        LOGGER.info("Loaded verified moddedMC fallback ZIP {}", zipSha1);
    }

    public static boolean isFallbackZip(String sha1) {
        return isFallbackZip(session, sha1);
    }

    private static boolean isFallbackZip(Session current, String sha1) {
        return current != null && (current.offer.manifest() == null || current.fallbackZip)
                && current.offer.zipSha1().equals(sha1);
    }

    private static void loadCatalogs(Session current, Path local) {
        current.creativeCatalog = CreativeCatalog.load(local);
        current.scaffolding = ScaffoldingCatalog.load(local);
        current.trapdoors = TrapdoorCatalog.load(local);
        current.opaqueConnectedTextures = OpaqueConnectedTextures.load(local);
        current.slidingDoors = SlidingDoorShapes.load(local);
        current.carrierShapes = CarrierShapes.load(local);
        current.noteCarriers = NoteCarriers.load(local);
        current.blockSounds = BlockSoundProfiles.load(local);
        current.displayVisibility = DisplayVisibility.load(local);
        var logical = LogicalBlockShapes.load(local);
        current.logicalShapes = logical.shapes();
        current.terrainOverrides = logical.terrainOverrides();
        current.fixedTripwire = logical.fixedTripwire();
        current.miningCarriers = logical.miningCarriers();
        current.chestMaterials = ChestMaterials.load(local);
        current.furnaceAnimations = FurnaceAnimations.load(local);
        current.crystalParticles = CrystalParticles.load(local);
        current.largeLogicalCollisionCarriers = LogicalBlockShapes.largeCollisionCarriers(current.logicalShapes);
        current.glassRendering = GlassRendering.load(local);
        current.nativeFluids = NativeFluidRendering.load(local);
        current.beaconColors = BeaconColors.load(local);
        current.modelTints = ModelTints.load(local);
        current.itemModelTints = ModelTints.loadItems(local);
        current.itemGauges = ItemGauges.load(local);
        current.itemEnergyGauges = ItemEnergyGauges.load(local);
        current.measurementTools = MeasurementTools.load(local);
    }

    public static net.minecraft.world.level.block.SoundType blockSound(BlockState state) {
        var current = session;
        return current == null ? null : current.blockSounds.states().get(state);
    }

    public static boolean hidesDisplay(ItemStack stack) {
        var current = session;
        return current != null && current.displayVisibility.hidden(stack);
    }

    public static boolean animateBlock(BlockState state, net.minecraft.world.level.Level level,
            net.minecraft.core.BlockPos pos, net.minecraft.util.RandomSource random) {
        var current = session;
        if (current == null) return false;
        var crystal = current.crystalParticles.get(state);
        if (crystal != null) {
            crystal.tick(state, level, pos, random);
            return true;
        }
        var furnace = current.furnaceAnimations.get(state);
        if (furnace == null) return false;
        furnace.tick(level, pos, random);
        return true;
    }

    public static net.minecraft.world.level.block.SoundType blockSound(BlockState state, net.minecraft.core.BlockPos pos) {
        var current = session;
        return current == null ? null : current.blockSounds.at(state, pos);
    }

    private static InputStream open(URI uri, Proxy proxy, int timeout) throws IOException {
        if (!"http".equalsIgnoreCase(uri.getScheme()) && !"https".equalsIgnoreCase(uri.getScheme())) {
            throw new IOException("Invalid pack URL");
        }
        var connection = (HttpURLConnection) uri.toURL().openConnection(proxy);
        connection.setConnectTimeout(timeout);
        connection.setReadTimeout(timeout);
        connection.setInstanceFollowRedirects(false);
        if (connection.getResponseCode() != 200) {
            connection.disconnect();
            throw new IOException("Pack HTTP request failed");
        }
        return connection.getInputStream();
    }

    private record PackPayload(byte[] bytes) implements CustomPacketPayload {
        private static final Type<PackPayload> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "game_pack"));
        private static final StreamCodec<FriendlyByteBuf, PackPayload> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    int length = buf.readableBytes();
                    if (length > PackFrames.FRAME_BYTES) {
                        buf.skipBytes(length);
                        return new PackPayload(new byte[0]);
                    }
                    var bytes = new byte[length];
                    buf.readBytes(bytes);
                    return new PackPayload(bytes);
                });

        @Override
        public Type<PackPayload> type() {
            return TYPE;
        }
    }

    private record Negotiate(byte[] bytes) implements CustomPacketPayload {
        private static final Type<Negotiate> TYPE = new Type<>(Identifier.fromNamespaceAndPath("moddedmc", "negotiate"));
        private static final StreamCodec<FriendlyByteBuf, Negotiate> CODEC = StreamCodec.of(
                (buf, packet) -> buf.writeBytes(packet.bytes()),
                buf -> {
                    if (buf.readableBytes() > 64) {
                        buf.skipBytes(buf.readableBytes());
                        return new Negotiate(new byte[] {-1});
                    }
                    var bytes = new byte[buf.readableBytes()];
                    buf.readBytes(bytes);
                    return new Negotiate(bytes);
                });

        @Override
        public Type<Negotiate> type() {
            return TYPE;
        }
    }
}
