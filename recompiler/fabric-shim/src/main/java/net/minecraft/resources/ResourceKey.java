package net.minecraft.resources;

/** Vanilla interns keys, so equal (registry, identifier) pairs must compare equal here too. */
public final class ResourceKey<T> {
    private final Identifier registry;
    private final Identifier identifier;

    public ResourceKey(Identifier registry, Identifier identifier) {
        this.registry = registry;
        this.identifier = identifier;
    }

    public Identifier registry() {
        return registry;
    }

    public Identifier identifier() {
        return identifier;
    }

    @Override
    public boolean equals(Object other) {
        return other instanceof ResourceKey<?> key && key.registry.equals(registry)
                && key.identifier.equals(identifier);
    }

    @Override
    public int hashCode() {
        return 31 * registry.hashCode() + identifier.hashCode();
    }

    @Override
    public String toString() {
        return "ResourceKey[" + registry + " / " + identifier + "]";
    }
}
