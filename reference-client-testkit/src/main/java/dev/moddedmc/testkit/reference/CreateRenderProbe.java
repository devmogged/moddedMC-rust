package dev.moddedmc.testkit.reference;

import com.simibubi.create.AllPartialModels;
import com.simibubi.create.content.kinetics.base.RotatingInstance;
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
    private record Frame(long sequence, float seconds) {}
    record Sample(String block, String model, String renderer, long frame, float seconds,
                  float degreesPerSecond, Quaternionf rotation) {}

    public static void recordFrame(float seconds) {
        frame = new Frame(++sequence, seconds);
    }

    static Sample sample(Minecraft client, BlockPos pos) {
        Frame observed = frame;
        if (observed == null || client.level == null || !client.level.hasChunkAt(pos)) return null;
        var manager = VisualizationManager.get(client.level);
        if (manager == null || !(manager.blockEntities() instanceof VisualManagerImpl<?, ?> impl)
                || !(impl.getStorage() instanceof BlockEntityStorage storage)) return null;
        var visual = storage.visualAtPos(pos.asLong());
        if (!(visual instanceof CreateVisualAccess access)) return null;
        RotatingInstance instance = access.testkit$instance();
        if (instance == null || !instance.handle().isVisible()) return null;

        // Model identity is the actual object supplied to the visual's instancer,
        // compared with the release's reload-aware partial model cache.
        PartialModel partial = null;
        for (PartialModel candidate : new PartialModel[]{AllPartialModels.SHAFT, AllPartialModels.COGWHEEL}) {
            if (access.testkit$model() == Models.partial(candidate)) { partial = candidate; break; }
        }
        if (partial == null) return null; // Other Create visual families are not covered yet.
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

    private static void checkSprites(BakedModel model, Direction side) {
        for (var quad : model.getQuads(null, side, RandomSource.create(42))) {
            if (quad.getSprite().contents().name().toString().equals("minecraft:missingno"))
                throw new IllegalStateException("Missing kinetic model sprite");
        }
    }
}
