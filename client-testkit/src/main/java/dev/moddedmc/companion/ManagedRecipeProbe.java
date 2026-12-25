package dev.moddedmc.companion;

import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import net.minecraft.resources.Identifier;
import net.minecraft.world.inventory.ChestMenu;

/** Testkit-only bridge. Keep the companion optional at compile time. */
public final class ManagedRecipeProbe {
    private ManagedRecipeProbe() {}

    public static boolean select(ChestMenu menu, Identifier recipe) {
        try {
            return (boolean) Sender.TRANSFER.invokeExact(menu, recipe, true);
        } catch (RuntimeException | Error error) {
            throw error;
        } catch (Throwable error) {
            throw new IllegalStateException("Managed recipe sender", error);
        }
    }

    private static final class Sender {
        static final MethodHandle TRANSFER = sender();
        private static MethodHandle sender() {
            try {
                var lookup = MethodHandles.lookup();
                var type = MethodType.methodType(boolean.class, ChestMenu.class, Identifier.class, boolean.class);
                return lookup.findStatic(lookup.findClass("dev.moddedmc.companion.NativeScreens"), "transfer", type);
            } catch (ReflectiveOperationException error) {
                throw new IllegalStateException("Managed recipe sender unavailable", error);
            }
        }
    }
}
