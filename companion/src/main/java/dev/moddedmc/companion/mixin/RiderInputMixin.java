package dev.moddedmc.companion.mixin;

import dev.moddedmc.companion.PlayerActions;
import net.minecraft.client.player.ClientInput;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.entity.player.Input;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

@Mixin(LocalPlayer.class)
abstract class RiderInputMixin {
    // Filter the same value for the packet and vanilla's last-sent comparison.
    @Redirect(method = "sendChanges", at = @At(value = "FIELD",
            target = "Lnet/minecraft/client/player/ClientInput;keyPresses:Lnet/minecraft/world/entity/player/Input;"),
            require = 3)
    private Input moddedmc$mountedSneak(ClientInput input) {
        return PlayerActions.ridingInput((LocalPlayer) (Object) this, input.keyPresses);
    }
}
