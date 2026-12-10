package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.TimedBlockModels.CloudParticleTint;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.particle.PlayerCloudParticle;
import net.minecraft.client.particle.SingleQuadParticle;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.util.LightCoordsUtil;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Unique;

/** Only clouds explicitly emitted by a timed model use this tint and light override. */
@Mixin(PlayerCloudParticle.class)
abstract class CloudParticleTintMixin extends SingleQuadParticle implements CloudParticleTint {
    @Unique private boolean moddedmc$fullBright;

    protected CloudParticleTintMixin(ClientLevel level, double x, double y, double z, TextureAtlasSprite sprite) {
        super(level, x, y, z, sprite);
    }

    @Override
    public void moddedmc$tintCloud(float red, float green, float blue) {
        rCol *= red;
        gCol *= green;
        bCol *= blue;
        moddedmc$fullBright = true;
    }

    @Override
    protected int getLightCoords(float partialTick) {
        return moddedmc$fullBright ? LightCoordsUtil.FULL_BRIGHT : super.getLightCoords(partialTick);
    }
}
