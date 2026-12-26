package dev.moddedmc.companion.mixin;

import java.util.List;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Vec3i;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.levelgen.structure.templatesystem.StructureTemplate;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Invoker;

/** The public factory requires a ServerLevel. Local Quill exports read the client's loaded blocks. */
@Mixin(StructureTemplate.class)
public interface StructureTemplateAccessor {
    @Invoker("<init>") static StructureTemplate moddedmc$create() {
        throw new AssertionError();
    }

    @Invoker("fillFromWorld")
    void moddedmc$fillFromWorld(Level level, BlockPos min, Vec3i size, boolean entities, List<Block> ignored);
}
