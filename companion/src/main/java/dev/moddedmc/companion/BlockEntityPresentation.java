package dev.moddedmc.companion;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.mojang.math.Transformation;
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Properties;
import java.util.concurrent.ConcurrentHashMap;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientChunkEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.components.toasts.SystemToast;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.resources.model.geometry.BakedQuad;
import net.minecraft.client.resources.model.sprite.SpriteId;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.particles.ParticleTypes;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.Registries;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.NbtOps;
import net.minecraft.nbt.NbtUtils;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.chat.Component;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.RegistryOps;
import net.minecraft.util.ProblemReporter;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.Display.BlockDisplay;
import net.minecraft.world.entity.Display.ItemDisplay;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntityTypes;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.entity.animal.golem.IronGolem;
import net.minecraft.world.entity.monster.zombie.Zombie;
import net.minecraft.world.entity.monster.zombie.ZombieVillager;
import net.minecraft.world.entity.npc.villager.Villager;
import net.minecraft.world.entity.npc.villager.VillagerData;
import net.minecraft.world.item.BlockItem;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.BedBlock;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BedPart;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.world.level.block.state.properties.IntegerProperty;
import net.minecraft.world.level.storage.TagValueInput;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector3f;

/** Client-only models for public block entity snapshots. */
public final class BlockEntityPresentation {
    private static final int MAX_PACKET = 8192;
    private static final Map<BlockPos, View> DISPLAYS = new HashMap<>();
    private static final Map<BlockPos, SignStyle> SIGNS = new ConcurrentHashMap<>();
    private static final Map<BlockPos, Marker> MARKERS = new HashMap<>();
    private static final Map<BlockPos, BlockState> BRUSH_TARGETS = new HashMap<>();
    private static final Map<BlockPos, BrushView> BRUSHING = new HashMap<>();
    private static Properties visualSettings = new Properties();
    private static ClientLevel level;
    private static int nextId = -1;

    record Marker(boolean claimed, boolean decay, boolean refresh) {}
    record Brush(int hits, Direction face, String item) {}
    private record BrushView(Identifier kind, BlockState source, Brush brush, long received, int shown,
                             List<Entity> displays) {}

    record Resident(Identifier type, Identifier profession, int level, boolean baby, boolean zombified) {}
    record State(BlockPos pos, Identifier kind, Identifier itemModel, Integer cropAge,
                 List<Resident> residents, SignStyle sign, boolean shown, Direction stationFacing, boolean golem,
                 Marker marker, Brush brush, Boolean potBreak, JsonObject nativeData,
                 HeldRangeOutlines.Spec rangeOutline, ChassisHover.Data chassisHover) {
        String station() {
            return shown && kind.getNamespace().equals("easy_villagers") ? kind.getPath() : "";
        }
        State displayState() {
            return rangeOutline == null ? this : new State(pos, kind, itemModel, cropAge, residents, sign,
                    shown, stationFacing, golem, marker, brush, potBreak, nativeData, null, chassisHover);
        }
    }
    private record View(State state, List<Entity> displays) {}

    public record SignStyle(Identifier sprite, Identifier editor, float textBrightness) {}

    public static SignStyle sign(BlockPos pos) {
        return SIGNS.get(pos);
    }

    public static BakedQuad canvasQuad(BakedQuad quad, SignStyle style) {
        var source = quad.materialInfo().sprite();
        var id = source.contents().name();
        // The geometry and UV orientation come from the stock spruce sign model.
        if (!id.getNamespace().equals("minecraft")
                || !(id.getPath().equals("block/spruce_sign") || id.getPath().equals("block/spruce_hanging_sign"))) {
            return quad;
        }
        var target = Minecraft.getInstance().getAtlasManager().get(new SpriteId(source.atlasLocation(), style.sprite()));
        return target.contents().name().equals(style.sprite()) ? ConnectedTextures.retile(quad, target, 0, 1) : quad;
    }

    static void register() {
        PayloadTypeRegistry.clientboundPlay().register(Packet.TYPE, Packet.CODEC);
        ClientPlayNetworking.registerGlobalReceiver(Packet.TYPE, (packet, context) -> {
            updateLevel(context.client());
            if (!Companion.negotiated() || level == null) return;
            var state = decode(packet.bytes());
            if (state == null) return;
            var pos = state.pos();
            var sign = state.sign();
            boolean loaded = level.hasChunk(state.pos().getX() >> 4, state.pos().getZ() >> 4);
            if (state.chassisHover() != null) {
                if (loaded) ChassisHover.receive(level, pos, state.chassisHover());
                return;
            }
            if (state.potBreak() != null) {
                if (loaded) NativeContainerPresentation.breakPot(level, pos, state.potBreak());
                return;
            }
            if (state.brush() != null) {
                if (loaded) {
                    var previous = BRUSHING.remove(pos);
                    if (previous != null) previous.displays().forEach(Entity::discard);
                    if (state.brush().hits() != 0) {
                        var view = new BrushView(state.kind(), level.getBlockState(pos), state.brush(),
                                level.getGameTime(), 0, List.of());
                        BRUSHING.put(pos, showBrush(pos, view, view.brush().hits()));
                    }
                }
                return;
            }
            if (loaded) {
                NativeContainerPresentation.update(level, pos, state.kind(), state.nativeData(),
                        state.marker() != null && state.marker().claimed());
            }
            GroupedBlockAudio.update(pos, loaded ? state.nativeData() : null);
            TimedBlockModels.update(level, pos, loaded ? state.nativeData() : null);
            HeldRangeOutlines.update(level, pos, state.kind(), loaded ? state.rangeOutline() : null);
            if (loaded && state.marker() != null) {
                MARKERS.put(pos, state.marker());
                if (brushable(state.kind())) BRUSH_TARGETS.put(pos, level.getBlockState(pos));
                else BRUSH_TARGETS.remove(pos);
            } else {
                MARKERS.remove(pos);
                BRUSH_TARGETS.remove(pos);
            }
            var before = sign == null || !loaded ? SIGNS.remove(state.pos()) : SIGNS.put(state.pos(), sign);
            if (loaded && !Objects.equals(before, sign)) {
                level.setSectionDirtyWithNeighbors(pos.getX() >> 4, pos.getY() >> 4, pos.getZ() >> 4);
            }
            var displayState = state.displayState();
            var previous = DISPLAYS.get(pos);
            if (previous != null) {
                if (previous.state().equals(displayState)) return;
                previous.displays().forEach(Entity::discard);
                DISPLAYS.remove(pos);
            }
            if (!loaded) return;
            var visuals = new ArrayList<Entity>(4);
            var station = state.station();
            var crop = cropState(state);
            if (crop != null) {
                placeBlock(visuals, state, crop, 0.0, 0.125, 0.45f);
            } else if (state.itemModel() != null) {
                boolean trader = station.equals("trader") || station.equals("auto_trader");
                var display = new PresentationDisplay(level, trader ? 0.45f : 1.0f);
                var stack = new ItemStack(Items.PAPER);
                stack.set(DataComponents.ITEM_MODEL, state.itemModel());
                if (trader) {
                    place(visuals, state, display, new Pose(0, 0.17, 0.125, 0, 0.45f));
                } else {
                    add(display, pos, 0.5, 1.25, 0.5);
                    visuals.add(display);
                }
                display.getSlot(0).set(stack);
            }
            for (int index = 0; index < state.residents().size(); index++) {
                var resident = renderResident(state.residents().get(index));
                place(visuals, state, resident, residentPose(station, index));
            }
            if (station.equals("breeder")) {
                var bed = Blocks.BED.red().defaultBlockState();
                placeBlock(visuals, state, bed.setValue(BedBlock.PART, BedPart.FOOT), 0, 0.1875, 0.4f);
                placeBlock(visuals, state, bed.setValue(BedBlock.PART, BedPart.HEAD), 0, -0.2125, 0.4f);
            }
            if (station.equals("converter") || station.equals("iron_farm")) {
                boolean iron = station.equals("iron_farm");
                place(visuals, state, new StationZombie(level),
                        new Pose(0.3125, 0, iron ? -0.3125 : 0, 90, iron ? 0.3f : 0.4f));
                if (iron && state.golem()) {
                    place(visuals, state, new StationGolem(level), new Pose(0, 0, 0.1875, 0, 0.3f));
                }
            }
            if (!visuals.isEmpty()) DISPLAYS.put(pos, new View(displayState, visuals));
        });
        ClientChunkEvents.CHUNK_UNLOAD.register((world, chunk) -> {
            if (world != level) return;
            SIGNS.keySet().removeIf(pos -> pos.getX() >> 4 == chunk.getPos().x() && pos.getZ() >> 4 == chunk.getPos().z());
            NativeContainerPresentation.unload(chunk.getPos().x(), chunk.getPos().z());
            GroupedBlockAudio.unload(chunk.getPos().x(), chunk.getPos().z());
            TimedBlockModels.unload(chunk.getPos().x(), chunk.getPos().z());
            HeldRangeOutlines.unload(chunk.getPos().x(), chunk.getPos().z());
            MARKERS.keySet().removeIf(pos -> inChunk(pos, chunk.getPos().x(), chunk.getPos().z()));
            BRUSH_TARGETS.keySet().removeIf(pos -> inChunk(pos, chunk.getPos().x(), chunk.getPos().z()));
            BRUSHING.entrySet().removeIf(entry -> {
                if (!inChunk(entry.getKey(), chunk.getPos().x(), chunk.getPos().z())) return false;
                entry.getValue().displays().forEach(Entity::discard);
                return true;
            });
            DISPLAYS.entrySet().removeIf(entry -> {
                var pos = entry.getKey();
                if (pos.getX() >> 4 != chunk.getPos().x() || pos.getZ() >> 4 != chunk.getPos().z()) return false;
                entry.getValue().displays().forEach(Entity::discard);
                return true;
            });
        });
        ClientTickEvents.END_CLIENT_TICK.register(client -> {
            updateLevel(client);
            if (level != null && Companion.negotiated()) {
                tickOverlays();
                GroupedBlockAudio.tick(client);
                TimedBlockModels.tick(client);
            }
            HeldRangeOutlines.tick(client);
            ChassisHover.tick(client);
        });
        ClientPlayConnectionEvents.DISCONNECT.register((listener, client) -> clear());
    }

    private static void updateLevel(Minecraft client) {
        if (level != client.level) {
            clear();
            level = client.level;
            visualSettings = new Properties();
            if (level != null) {
                var path = FabricLoader.getInstance().getConfigDir().resolve("lootr-client.properties");
                try (var input = Files.newBufferedReader(path)) {
                    visualSettings.load(input);
                } catch (IOException | IllegalArgumentException ignored) {
                    visualSettings.clear();
                }
            }
        }
    }

    private static void clear() {
        DISPLAYS.values().forEach(view -> view.displays().forEach(Entity::discard));
        DISPLAYS.clear();
        SIGNS.clear();
        NativeContainerPresentation.clear();
        GroupedBlockAudio.clear(Minecraft.getInstance());
        TimedBlockModels.clear();
        HeldRangeOutlines.clear();
        ChassisHover.clear();
        MARKERS.clear();
        BRUSH_TARGETS.clear();
        BRUSHING.values().forEach(view -> view.displays().forEach(Entity::discard));
        BRUSHING.clear();
        level = null;
        nextId = -1;
    }

    public static boolean interceptNotice(Component text) {
        if (!Companion.negotiated()) return false;
        String insertion = text.getStyle().getInsertion();
        if (insertion == null || !insertion.startsWith("lootr:notice:")) return false;
        var client = Minecraft.getInstance();
        updateLevel(client);
        String[] notice = insertion.substring("lootr:notice:".length()).split(":", 2);
        long seconds;
        try {
            seconds = Long.parseLong(notice[0]);
            int maximum = Integer.parseInt(visualSettings.getProperty("maximum_notification_delay", "600"));
            if (setting("disable_notifications", false) || (maximum >= 0 && seconds > maximum / 20L)) {
                return true;
            }
        } catch (NumberFormatException ignored) {
            return false;
        }
        if (!setting("display_toast", true)) return false;
        if (notice.length == 2 && LootrNoticeToast.show(client, notice[1], seconds)) return true;
        SystemToast.add(client.gui.toastManager(), SystemToast.SystemToastId.PERIODIC_NOTIFICATION,
                Component.literal("Lootr"), text);
        return true;
    }

    private static boolean inChunk(BlockPos pos, int x, int z) {
        return pos.getX() >> 4 == x && pos.getZ() >> 4 == z;
    }

    private static boolean setting(String key, boolean fallback) {
        return Boolean.parseBoolean(visualSettings.getProperty(key, Boolean.toString(fallback)));
    }

    static boolean vanillaLootrTextures() {
        return setting("vanilla_textures", false);
    }

    private static void tickOverlays() {
        long now = level.getGameTime();
        for (var entry : MARKERS.entrySet()) {
            var pos = entry.getKey();
            if (Math.floorMod(now + pos.hashCode(), 24) != 0) continue;
            var marker = entry.getValue();
            var particle = marker.decay() && setting("decay_particles", true) ? ParticleTypes.SMOKE
                    : marker.refresh() && setting("refresh_particles", true) ? ParticleTypes.END_ROD
                    : !marker.claimed() && setting("unopened_particles", true) ? ParticleTypes.WAX_ON
                    : marker.claimed() && !setting("vanilla_textures", false) ? ParticleTypes.WAX_OFF
                    : null;
            if (particle != null) {
                level.addParticle(particle, pos.getX() + 0.5, pos.getY() + 1, pos.getZ() + 0.5, 0, 0.02, 0);
            }
        }
        var iterator = BRUSHING.entrySet().iterator();
        while (iterator.hasNext()) {
            var entry = iterator.next();
            var pos = entry.getKey();
            var view = entry.getValue();
            long idle = now - view.received();
            int remaining = idle < 40 ? view.brush().hits()
                    : Math.max(0, view.brush().hits() - 2 * (int) Math.min(5, (idle - 40) / 4 + 1));
            if (remaining == 0 || level.getBlockState(pos) != view.source()) {
                view.displays().forEach(Entity::discard);
                iterator.remove();
            } else if (remaining != view.shown()) {
                view.displays().forEach(Entity::discard);
                entry.setValue(showBrush(pos, view, remaining));
            }
        }
    }

    private static boolean brushable(Identifier kind) {
        return kind.getNamespace().equals("lootr")
                && (kind.getPath().equals("suspicious_sand") || kind.getPath().equals("suspicious_gravel"));
    }

    public static boolean useOffhandBrush(Minecraft client) {
        if (level == null || client.level != level || client.player == null || client.gameMode == null
                || client.player.isSpectator() || !client.player.getMainHandItem().isEmpty()
                || !client.player.getOffhandItem().is(Items.BRUSH)
                || !(client.hitResult instanceof BlockHitResult hit)
                || hit.getType() != HitResult.Type.BLOCK
                || BRUSH_TARGETS.get(hit.getBlockPos()) != level.getBlockState(hit.getBlockPos())) {
            return false;
        }
        // The vanilla carrier may consume the empty main-hand action before the brush is tried.
        client.gameMode.useItemOn(client.player, InteractionHand.OFF_HAND, hit);
        return true;
    }

    private static BrushView showBrush(BlockPos pos, BrushView view, int hits) {
        int stage = hits < 3 ? 1 : hits < 6 ? 2 : 3;
        var block = view.kind().getPath().equals("suspicious_sand") ? Blocks.SUSPICIOUS_SAND : Blocks.SUSPICIOUS_GRAVEL;
        var face = view.brush().face();
        var dust = new PresentationCrop(level,
                block.defaultBlockState().setValue(BlockStateProperties.DUSTED, stage), pos.relative(face));
        add(dust, pos, -0.001, -0.001, -0.001);
        dust.tick();
        var displays = new ArrayList<Entity>(2);
        displays.add(dust);
        var item = brushItem(view.brush().item());
        if (!item.isEmpty()) {
            var display = new PresentationDisplay(level, 0.5f);
            display.getSlot(0).set(item);
            double extension = 0.46 + stage * 0.09;
            add(display, pos, 0.5 + face.getStepX() * extension,
                    0.5 + face.getStepY() * extension, 0.5 + face.getStepZ() * extension);
            display.tick();
            displays.add(display);
        }
        return new BrushView(view.kind(), view.source(), view.brush(), view.received(), hits, displays);
    }

    private static ItemStack brushItem(String hex) {
        if (hex.isEmpty() || hex.length() > 3600) return ItemStack.EMPTY;
        try (var input = new DataInputStream(new ByteArrayInputStream(HexFormat.of().parseHex(hex)))) {
            var nbt = NbtIo.read(input, NbtAccounter.create(16_384));
            var ops = RegistryOps.create(NbtOps.INSTANCE, level.registryAccess());
            return ItemStack.CODEC.parse(ops, nbt).result().orElse(ItemStack.EMPTY);
        } catch (IOException | IllegalArgumentException ignored) {
            return ItemStack.EMPTY;
        }
    }

    private static void add(Entity visual, BlockPos pos, double x, double y, double z) {
        // Server entities use positive IDs. Keep visual-only entities out of that namespace.
        while (level.getEntity(nextId) != null) nextId--;
        visual.setId(nextId--);
        visual.snapTo(pos.getX() + x, pos.getY() + y, pos.getZ() + z);
        visual.setOldPosAndRot();
        level.addEntity(visual);
    }

    private record Pose(double x, double y, double z, float yaw, float scale) {}

    private static Pose residentPose(String station, int index) {
        return switch (station) {
            case "breeder" -> new Pose(index == 0 ? -0.3125 : 0.3125, 0, 0,
                    index == 0 ? -90 : 90, 0.45f);
            case "converter" -> new Pose(-0.3125, 0, 0, -90, 0.4f);
            case "iron_farm" -> new Pose(-0.3125, 0, -0.3125, -90, 0.3f);
            case "trader", "auto_trader", "farmer" -> new Pose(0, 0, -0.25, 0, 0.45f);
            default -> new Pose(0, 0, 0, 0, 0.45f);
        };
    }

    private static void placeBlock(List<Entity> visuals, State state, BlockState model,
                                   double x, double z, float scale) {
        place(visuals, state, new PresentationBlock(level, model, scale), new Pose(x, 0, z, 0, scale));
    }

    private static void place(List<Entity> visuals, State state, Entity entity, Pose pose) {
        Direction facing = state.stationFacing();
        // Older packs used an opaque barrel and placed the scene on its lid.
        double floor = facing == null ? 1.0 : 1.0 / 16;
        if (facing == null) {
            var carrier = level.getBlockState(state.pos());
            facing = carrier.hasProperty(BlockStateProperties.FACING)
                    ? carrier.getValue(BlockStateProperties.FACING) : Direction.SOUTH;
        }
        float baseYaw = facing.getAxis().isHorizontal() ? facing.toYRot() : 0;
        double angle = Math.toRadians(baseYaw);
        double x = pose.x() * Math.cos(angle) - pose.z() * Math.sin(angle);
        double z = pose.x() * Math.sin(angle) + pose.z() * Math.cos(angle);
        float yaw = baseYaw + pose.yaw();
        entity.setYRot(yaw);
        if (entity instanceof LivingEntity living) {
            var scale = living.getAttribute(Attributes.SCALE);
            if (scale != null) scale.setBaseValue(pose.scale());
            living.refreshDimensions();
            living.setSilent(true);
            living.setYBodyRot(yaw);
            living.setYHeadRot(yaw);
        }
        add(entity, state.pos(), 0.5 + x, floor + pose.y(), 0.5 + z);
        visuals.add(entity);
    }

    private static BlockState cropState(State state) {
        if (state.cropAge() == null || state.itemModel() == null
                || !(BuiltInRegistries.ITEM.getValue(state.itemModel()) instanceof BlockItem seed)) return null;
        var crop = seed.getBlock().defaultBlockState();
        for (var property : crop.getProperties()) {
            if (property instanceof IntegerProperty age && "age".equals(age.getName())
                    && age.getPossibleValues().contains(state.cropAge())) return crop.setValue(age, state.cropAge());
        }
        return null;
    }

    private static LivingEntity renderResident(Resident state) {
        var fallback = Villager.createDefaultVillagerData();
        var registries = level.registryAccess();
        var type = registries.lookupOrThrow(Registries.VILLAGER_TYPE).get(state.type()).orElse(null);
        var profession = registries.lookupOrThrow(Registries.VILLAGER_PROFESSION)
                .get(state.profession()).orElse(null);
        var data = new VillagerData(type == null ? fallback.type() : type,
                profession == null ? fallback.profession() : profession, state.level());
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
        return visual;
    }

    private static final class PresentationVillager extends Villager {
        PresentationVillager(ClientLevel level) { super(EntityTypes.VILLAGER, level); }

        @Override public boolean isPickable() { return false; }
        @Override public boolean isPushable() { return false; }
        @Override public boolean canCollideWith(Entity entity) { return false; }
        @Override public boolean canBeCollidedWith(Entity entity) { return false; }
        @Override public void tick() {}
    }

    // ConverterRenderer switches models by timer. Its zombie render state
    // carries the profession and age, without a vanilla conversion shake.
    private static final class PresentationZombie extends ZombieVillager {
        PresentationZombie(ClientLevel level) { super(EntityTypes.ZOMBIE_VILLAGER, level); }

        @Override public boolean isPickable() { return false; }
        @Override public boolean isPushable() { return false; }
        @Override public boolean canCollideWith(Entity entity) { return false; }
        @Override public boolean canBeCollidedWith(Entity entity) { return false; }
        @Override public void tick() {}
    }

    private static final class StationZombie extends Zombie {
        StationZombie(ClientLevel level) { super(EntityTypes.ZOMBIE, level); }

        @Override public boolean isPickable() { return false; }
        @Override public boolean isPushable() { return false; }
        @Override public boolean canCollideWith(Entity entity) { return false; }
        @Override public boolean canBeCollidedWith(Entity entity) { return false; }
        @Override public void tick() {}
    }

    private static final class PresentationCrop extends BlockDisplay {
        private final Vec3 lightProbe;

        PresentationCrop(ClientLevel level, BlockState crop, BlockPos exposedFace) {
            super(EntityTypes.BLOCK_DISPLAY, level);
            lightProbe = Vec3.atCenterOf(exposedFace);
            var data = new CompoundTag();
            data.put("block_state", NbtUtils.writeBlockState(crop));
            data.put("transformation", scaled(1.002f, false));
            readAdditionalSaveData(TagValueInput.create(ProblemReporter.DISCARDING, level.registryAccess(), data));
        }

        @Override public Vec3 getLightProbePosition(float partialTick) { return lightProbe; }

        @Override public boolean isPickable() { return false; }
    }

    private static final class StationGolem extends IronGolem {
        StationGolem(ClientLevel level) { super(EntityTypes.IRON_GOLEM, level); }

        @Override public boolean isPickable() { return false; }
        @Override public boolean isPushable() { return false; }
        @Override public boolean canCollideWith(Entity entity) { return false; }
        @Override public boolean canBeCollidedWith(Entity entity) { return false; }
        @Override public void tick() { hurtTime = tickCount % 20 < 10 ? 1 : 0; }
    }

    private static net.minecraft.nbt.Tag scaled(float scale, boolean centerBlock) {
        var offset = centerBlock ? new Vector3f(-scale / 2, 0, -scale / 2) : null;
        var transform = new Transformation(offset, null, new Vector3f(scale), null);
        return Transformation.CODEC.encodeStart(NbtOps.INSTANCE, transform).getOrThrow();
    }

    private static final class PresentationBlock extends BlockDisplay {
        PresentationBlock(ClientLevel level, BlockState model, float scale) {
            super(EntityTypes.BLOCK_DISPLAY, level);
            var data = new CompoundTag();
            data.put("block_state", NbtUtils.writeBlockState(model));
            data.put("transformation", scaled(scale, true));
            readAdditionalSaveData(TagValueInput.create(ProblemReporter.DISCARDING, level.registryAccess(), data));
        }

        @Override public boolean isPickable() { return false; }
        @Override public boolean shouldRenderAtSqrDistance(double distance) {
            return distance <= 130.0 * 130.0;
        }
    }

    private static final class PresentationDisplay extends ItemDisplay {
        PresentationDisplay(ClientLevel level, float scale) {
            super(EntityTypes.ITEM_DISPLAY, level);
            if (scale == 1.0f) return;
            var data = new CompoundTag();
            data.put("transformation", scaled(scale, false));
            readAdditionalSaveData(TagValueInput.create(ProblemReporter.DISCARDING, level.registryAccess(), data));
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
            if (snapshot.isJsonNull()) {
                return new State(pos, kind, null, null, List.of(), null, false, null, false, null, null, null, null, null, null);
            }
            var fields = snapshot.getAsJsonObject();
            if (data.has("transient") && bool(data.get("transient"))) {
                if (ChassisHover.chassis(kind)) {
                    var hover = ChassisHover.decode(fields.get("chassis_hover"));
                    return hover == null ? null : new State(pos, kind, null, null, List.of(), null,
                            false, null, false, null, null, null, null, null, hover);
                }
                if (kind.getNamespace().equals("lootr") && kind.getPath().equals("decorated_pot")) {
                    return new State(pos, kind, null, null, List.of(), null, false, null, false,
                            null, null, bool(fields.get("pot_break")), null, null, null);
                }
                if (!brushable(kind)) {
                    return null;
                }
                int hits = integer(fields.get("brush_hits"));
                if (hits < 0 || hits > 9) return null;
                int face = hits == 0 ? 0 : integer(fields.get("brush_face"));
                if (face < 0 || face > 5) return null;
                String item = hits == 0 ? "" : fields.get("brush_item").getAsString();
                return new State(pos, kind, null, null, List.of(), null, false, null, false, null,
                        new Brush(hits, Direction.from3DDataValue(face), item), null, null, null, null);
            }
            Marker marker = null;
            if (fields.has("claim_marker")) {
                var raw = fields.get("claim_marker").getAsString();
                if (!raw.equals("available") && !raw.equals("claimed")) return null;
                marker = new Marker(raw.equals("claimed"), fields.has("decay") && bool(fields.get("decay")),
                        fields.has("refresh") && bool(fields.get("refresh")));
            }
            var model = fields.get("item_model");
            var ageField = fields.get("crop_age");
            Integer age = ageField == null || ageField.isJsonNull() ? null : integer(ageField);
            if (age != null && age < 0) return null;
            Direction stationFacing = null;
            if (kind.getNamespace().equals("easy_villagers") && fields.has("facing")) {
                int face = integer(fields.get("facing"));
                if (face < 2 || face > 5) return null;
                stationFacing = Direction.from3DDataValue(face);
            }
            var residents = new ArrayList<Resident>(2);
            var images = fields.get("residents");
            if (images != null) {
                var entries = images.getAsJsonArray();
                if (entries.size() > 2) return null;
                for (var entry : entries) {
                    var resident = entry.getAsJsonObject();
                    var type = identifier(resident.get("type"));
                    var profession = identifier(resident.get("profession"));
                    int level = resident.has("level") ? integer(resident.get("level")) : 1;
                    if (type == null || profession == null || level < 1 || level > 5) return null;
                    residents.add(new Resident(type, profession, level,
                            bool(resident.get("baby")), bool(resident.get("zombified"))));
                }
            }
            var rawSign = fields.get("sign");
            SignStyle sign = null;
            if (rawSign != null && rawSign.isJsonObject()) {
                var style = rawSign.getAsJsonObject();
                var sprite = identifier(style.get("sprite"));
                var editor = identifier(style.get("editor"));
                float brightness = style.get("text_brightness").getAsFloat();
                if (sprite != null && editor != null && Float.isFinite(brightness)
                        && brightness >= 0.0f && brightness <= 1.0f) {
                    sign = new SignStyle(sprite, editor, brightness);
                }
            }
            JsonObject nativeData = (stationFacing == null && fields.has("facing"))
                    || fields.has("ambient_loop") || fields.has("timed_model") ? fields : null;
            // Existing display, audio and container comparisons must not see outline-only updates.
            if (nativeData != null && fields.has("range_outline")) {
                nativeData = fields.deepCopy();
                nativeData.remove("range_outline");
            }
            return new State(pos, kind, model == null || model.isJsonNull() ? null : identifier(model),
                    age, List.copyOf(residents), sign, true,
                    stationFacing, optionalBool(fields.get("golem")), marker, null, null,
                    nativeData, HeldRangeOutlines.decode(fields), null);
        } catch (RuntimeException ignored) {
            return null;
        }
    }

    private static boolean optionalBool(JsonElement value) {
        return value != null && bool(value);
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
