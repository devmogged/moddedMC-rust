package dev.moddedmc.companion;

import net.minecraft.resources.Identifier;
import org.junit.jupiter.api.Test;
import static org.junit.jupiter.api.Assertions.*;

class LootrArtTest {
    @Test
    void vanillaTextureOptionProjectsOnlyReleaseConfigurableModels() {
        for (String path : new String[]{"chest", "trapped_chest", "copper_chest",
                "exposed_copper_chest", "weathered_copper_chest", "oxidized_copper_chest",
                "barrel", "shulker_box"}) {
            assertEquals(Identifier.parse("minecraft:" + path),
                    LootrArt.vanillaItemModel(Identifier.parse("lootr:" + path)));
        }
        for (String id : new String[]{"lootr:trophy", "lootr:decorated_pot",
                "lootr:suspicious_sand", "minecraft:chest", "other:barrel"}) {
            assertNull(LootrArt.vanillaItemModel(Identifier.parse(id)));
        }
        assertNull(LootrArt.vanillaItemModel(null));
    }
}
