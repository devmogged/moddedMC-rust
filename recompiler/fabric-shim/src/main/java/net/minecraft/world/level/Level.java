package net.minecraft.world.level;

import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;

public class Level {
    // Registries.DIMENSION
    private static final Identifier DIMENSION_REGISTRY = Identifier.parse("minecraft:dimension");

    private final ResourceKey<Level> dimension;

    protected Level(String dimension) {
        this.dimension = new ResourceKey<>(DIMENSION_REGISTRY, Identifier.parse(dimension));
    }

    public ResourceKey<Level> dimension() {
        return dimension;
    }
}
