import java.lang.instrument.Instrumentation;
import java.lang.reflect.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;

/** Reads the actual loaded block registry after server readiness, before loader teardown. */
public final class StateAuditAgent {
    public static void premain(String options, Instrumentation instrumentation) {
        Path output = Path.of(options);
        Path trigger = Path.of(options + ".ready");
        Thread worker = new Thread(() -> {
            try {
                while (!Files.exists(trigger)) Thread.sleep(100);
                dump(instrumentation, output);
            } catch (Throwable e) {
                e.printStackTrace(System.err);
                System.err.println("state-audit: failed: " + e);
            }
        }, "block-state-audit");
        worker.setDaemon(true);
        worker.start();
    }

    private static Class<?> loaded(Instrumentation ins, String... names) throws ClassNotFoundException {
        for (Class<?> c : ins.getAllLoadedClasses()) {
            for (String name : names) if (c.getName().equals(name)) return c;
        }
        throw new ClassNotFoundException(Arrays.toString(names));
    }

    private static void open(Instrumentation ins, Class<?> c) {
        Module target = c.getModule();
        Module own = StateAuditAgent.class.getModule();
        if (target.isNamed() && !target.isOpen(c.getPackageName(), own)) {
            ins.redefineModule(target, Set.of(), Map.of(), Map.of(c.getPackageName(), Set.of(own)), Set.of(), Map.of());
        }
    }

    private static Object call(Instrumentation ins, Class<?> owner, Object receiver, String[] names, Object... args) throws ReflectiveOperationException {
        // Inspect only the Minecraft base type: mod subclasses may declare methods
        // whose signatures reference absent client-only classes on a dedicated server.
        for (String name : names) for (Method method : owner.getMethods()) {
            if (method.getParameterCount() != args.length || !name.equals(method.getName())) continue;
            Class<?>[] parameters = method.getParameterTypes();
            boolean fits = true;
            for (int i = 0; i < args.length; i++) {
                if (args[i] != null && !parameters[i].isInstance(args[i])) fits = false;
            }
            if (!fits) continue;
            open(ins, method.getDeclaringClass());
            method.setAccessible(true);
            return method.invoke(receiver, args);
        }
        throw new NoSuchMethodException(receiver.getClass().getName() + Arrays.toString(names));
    }

    private static void dump(Instrumentation ins, Path path) throws Exception {
        Class<?> registries = loaded(ins, "net.minecraft.core.registries.BuiltInRegistries", "net.minecraft.class_7923");
        Class<?> registryType = loaded(ins, "net.minecraft.core.Registry", "net.minecraft.class_2378");
        Class<?> blockType = loaded(ins, "net.minecraft.world.level.block.Block", "net.minecraft.class_2248");
        Class<?> definitionType = loaded(ins, "net.minecraft.world.level.block.state.StateDefinition", "net.minecraft.class_2689");
        open(ins, registries);
        Field field = null;
        for (String name : new String[]{"BLOCK", "field_41175", "f_256975_"}) {
            try { field = registries.getDeclaredField(name); break; } catch (NoSuchFieldException ignored) {}
        }
        if (field == null) throw new NoSuchFieldException("block registry");
        field.setAccessible(true);
        Object registry = field.get(null);
        if (!(registry instanceof Iterable<?> iterable)) throw new IllegalStateException("Block registry not iterable");
        TreeMap<String, Integer> counts = new TreeMap<>();
        for (Object block : iterable) {
            Object id = call(ins, registryType, registry, new String[]{"getKey", "getId", "method_10221", "m_7981_"}, block);
            if (id == null || !id.toString().matches("[a-z0-9_.-]+:[a-z0-9_./-]+")) throw new IllegalStateException("Invalid registry key: " + id);
            Object definition = call(ins, blockType, block, new String[]{"getStateDefinition", "getStateManager", "method_9595", "m_49965_"});
            Object states = call(ins, definitionType, definition, new String[]{"getPossibleStates", "getStates", "method_11662", "m_61056_"});
            if (!(states instanceof Collection<?> list) || list.isEmpty()) throw new IllegalStateException("Empty state definition: " + id);
            if (counts.put(id.toString(), list.size()) != null) throw new IllegalStateException("Duplicate registry key: " + id);
        }
        if (!counts.containsKey("minecraft:air") || counts.size() < 1000) throw new IllegalStateException("Registry incomplete: " + counts.size());
        List<String> lines = new ArrayList<>();
        lines.add("block,states");
        counts.forEach((id, count) -> lines.add(id + "," + count));
        Path temp = Path.of(path + ".tmp");
        Files.write(temp, lines, StandardCharsets.UTF_8, StandardOpenOption.CREATE_NEW);
        Files.move(temp, path, StandardCopyOption.ATOMIC_MOVE);
        System.out.println("state-audit: dumped " + counts.size() + " blocks / " + counts.values().stream().mapToLong(Integer::longValue).sum() + " states to " + path);
    }
}
