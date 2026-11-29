package net.fabricmc.loader.api;

import java.nio.file.Path;
import java.nio.file.Paths;

import moddedmc.rt.Host;

public interface FabricLoader {
    static FabricLoader getInstance() {
        return Instance.LOADER;
    }

    /** The server's shared config/ folder, as in Fabric. Mods run as trusted native code and nothing confines their writes. */
    default Path getConfigDir() {
        return Paths.get(Host.text(Host.TEXT_CONFIG_DIR, 0));
    }

    final class Instance {
        static final FabricLoader LOADER = new FabricLoader() {};

        private Instance() {}
    }
}
