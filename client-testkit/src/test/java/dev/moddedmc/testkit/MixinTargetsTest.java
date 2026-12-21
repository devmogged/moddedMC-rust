package dev.moddedmc.testkit;

import com.google.gson.JsonParser;
import java.io.IOException;
import java.io.InputStreamReader;
import java.util.ArrayList;
import java.util.List;
import java.util.TreeSet;
import org.junit.jupiter.api.Test;
import org.objectweb.asm.ClassReader;
import org.objectweb.asm.Type;
import org.objectweb.asm.tree.ClassNode;

import static org.junit.jupiter.api.Assertions.assertEquals;

/** Applies every testkit mixin to the pinned Minecraft and, once built, the companion. */
class MixinTargetsTest {
    @Test void everyMixinApplies() throws IOException {
        var loader = MixinTargetsTest.class.getClassLoader();
        var targets = new TreeSet<String>();
        try (var in = new InputStreamReader(loader.getResourceAsStream("moddedmc-testkit.mixins.json"))) {
            var config = JsonParser.parseReader(in).getAsJsonObject();
            String base = config.get("package").getAsString().replace('.', '/') + "/";
            for (var name : config.getAsJsonArray("client")) targets.addAll(targets(loader, base + name.getAsString()));
        }
        var broken = new ArrayList<String>();
        boolean companion = loader.getResource("moddedmc-companion.mixins.json") != null;
        for (var target : targets) {
            if (!companion && target.startsWith("dev.moddedmc.companion.")) continue;
            try {
                Class.forName(target, false, loader);
            } catch (Throwable error) {
                var cause = error;
                while (cause.getCause() != null) cause = cause.getCause();
                broken.add(target + ": " + cause);
            }
        }
        assertEquals(List.of(), broken, () -> String.join("\n", broken));
    }

    private static List<String> targets(ClassLoader loader, String mixin) throws IOException {
        var node = new ClassNode();
        try (var in = loader.getResourceAsStream(mixin + ".class")) {
            new ClassReader(in).accept(node, ClassReader.SKIP_CODE);
        }
        var result = new ArrayList<String>();
        for (var annotation : node.invisibleAnnotations) {
            if (!annotation.desc.endsWith("/Mixin;")) continue;
            for (int i = 0; i < annotation.values.size(); i += 2) {
                if (!(annotation.values.get(i + 1) instanceof List<?> values)) continue;
                for (var value : values) {
                    if (value instanceof Type type) result.add(type.getClassName());
                    else if (annotation.values.get(i).equals("targets")) result.add(((String) value).replace('/', '.'));
                }
            }
        }
        return result;
    }
}
