package dev.moddedmc.testkit.reference;

import java.util.function.BiFunction;
import net.minecraft.client.Minecraft;
import net.minecraft.core.BlockPos;

/** Compiled only for the Create oracle. */
final class ReferenceProfile {
    static final String ID = "create";
    static final String NAME = "Create";
    static final String VERSION = "6.0.10";
    static final BiFunction<Minecraft, BlockPos, KineticSample> KINETICS = CreateRenderProbe::sample;
}
