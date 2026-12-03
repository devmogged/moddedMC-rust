package dev.moddedmc.testkit.reference;

import com.simibubi.create.AllPartialModels;
import com.simibubi.create.content.kinetics.base.RotatingInstance;
import com.mojang.logging.LogUtils;
import dev.engine_room.flywheel.api.backend.BackendManager;
import dev.engine_room.flywheel.backend.engine.InstanceHandleImpl;
import dev.engine_room.flywheel.backend.engine.indirect.IndirectInstancer;
import dev.engine_room.flywheel.api.visualization.VisualizationManager;
import dev.engine_room.flywheel.impl.visualization.VisualManagerImpl;
import dev.engine_room.flywheel.impl.visualization.storage.BlockEntityStorage;
import dev.engine_room.flywheel.lib.model.Models;
import dev.engine_room.flywheel.lib.model.baked.PartialModel;
import net.minecraft.client.Minecraft;
import net.minecraft.client.resources.model.BakedModel;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.util.RandomSource;
import org.joml.Quaternionf;

/** Observe the actual live Flywheel instance and the shader's frame uniform.
 * Never substitute a server block entity's speed for a rendered instance.
 */
public final class CreateRenderProbe {
    private static volatile Frame frame;
    private static long sequence;
    private static String lastUnavailable;
    private record Frame(long sequence, float seconds) {}
    record Sample(String block, String model, String renderer, long frame, float seconds,
                  float degreesPerSecond, Quaternionf rotation) {}

    public static void recordFrame(float seconds) {
        frame = new Frame(++sequence, seconds);
    }

    static Sample sample(Minecraft client, BlockPos pos) {
        Frame observed = frame;
        if (client.level == null || !client.level.hasChunkAt(pos)) return unavailable("chunk not loaded");
        if (observed == null) return unavailable("frame uniform not observed; backend=" + BackendManager.currentBackend().getClass().getName());
        var manager = VisualizationManager.get(client.level);
        if (manager == null || !(manager.blockEntities() instanceof VisualManagerImpl<?, ?> impl)
                || !(impl.getStorage() instanceof BlockEntityStorage storage)) return unavailable("no block visual storage; backend=" + BackendManager.currentBackend().getClass().getName());
        var visual = storage.visualAtPos(pos.asLong());
        if (!(visual instanceof CreateVisualAccess access)) return unavailable("no matching visual at " + pos + ": " + (visual == null ? "null" : visual.getClass().getName()));
        RotatingInstance instance = access.testkit$instance();
        if (instance == null || !isDrawable(instance)) return unavailable("rotating instance not visible at " + pos);

        // Model identity is the actual object supplied to the visual's instancer,
        // compared with the release's reload-aware partial model cache.
        PartialModel partial = null;
        for (PartialModel candidate : new PartialModel[]{AllPartialModels.SHAFT, AllPartialModels.COGWHEEL}) {
            if (access.testkit$model() == Models.partial(candidate)) { partial = candidate; break; }
        }
        if (partial == null) return unavailable("unrecognized partial model at " + pos);
        BakedModel baked = partial.get();
        if (baked == null || baked == client.getModelManager().getMissingModel()
                || access.testkit$model().meshes().isEmpty()) throw new IllegalStateException("Missing kinetic partial model");
        // A missing sprite in the actual baked geometry must not pass.
        for (Direction side : Direction.values()) checkSprites(baked, side);
        checkSprites(baked, null);

        float x = instance.rotationAxisX, y = instance.rotationAxisY, z = instance.rotationAxisZ;
        float length = (float) Math.sqrt(x*x + y*y + z*z);
        if (length == 0) throw new IllegalStateException("Kinetic instance has no rotation axis");
        float degrees = instance.rotationOffset + observed.seconds() * instance.rotationalSpeed;
        // Exact rotating.vert composition: kinetic rotation * base orientation.
        Quaternionf rotation = new Quaternionf().rotationAxis((float) Math.toRadians(degrees),
                x/length, y/length, z/length).mul(instance.rotation).normalize();
        return new Sample(BuiltInRegistries.BLOCK.getKey(client.level.getBlockState(pos).getBlock()).toString(),
                partial.modelLocation().toString(), visual.getClass().getName(), observed.sequence(), observed.seconds(),
                instance.rotationalSpeed, rotation);
    }

    private static Sample unavailable(String reason) {
        if (!reason.equals(lastUnavailable)) {
            lastUnavailable = reason;
            LogUtils.getLogger().info("Create render probe waiting: {}", reason);
        }
        return null;
    }

    private static boolean isDrawable(RotatingInstance instance) {
        var handle = instance.handle();
        if (handle.isVisible()) return true;
        // Flywheel 1.0.6's isVisible checks AbstractInstancer, but the indirect
        // backend stores live handles in InstancePage (not AbstractInstancer).
        // fromState resolves only a live page; hidden/deleted handles do not
        // resolve to an instancer. Do not bypass visibility for those states.
        if (handle instanceof InstanceHandleImpl<?> internal && internal.index >= 0) {
            var instancer = IndirectInstancer.fromState(internal.state);
            return instancer != null && !instancer.draws().isEmpty();
        }
        return false;
    }

    private static void checkSprites(BakedModel model, Direction side) {
        for (var quad : model.getQuads(null, side, RandomSource.create(42))) {
            if (quad.getSprite().contents().name().toString().equals("minecraft:missingno"))
                throw new IllegalStateException("Missing kinetic model sprite");
        }
    }
}
